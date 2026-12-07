"""Incentium newsroom: write news for incentium.org/news/ and publish it now or at a set time.

Runs on the server that serves incentium.org, behind Caddy at https://incentium.org/adm/.
Caddy lets a request through only for a signed-in Incentium admin (auth service, /verify?admin=1),
so this service listens on 127.0.0.1 only and trusts that check. Standard library only.

  python3 newsroom.py serve [--port 8310] [--data ~/incentium-newsroom] [--webroot /var/www/incentium]
  python3 newsroom.py publish-due      # publish what is due once (the service also does it every 20 s)
  python3 newsroom.py list

What publishing does:
  - an item with a text body gets its own page, /news/<slug>/index.html, built from the site's
    news page (same top bar and footer), and the news list links to it;
  - an item without a body links to its source (url), like news.py add;
  - /news/news.json gets the entry (newest first), with "nid" so it can be updated or removed.
The items themselves (drafts, scheduled, published) are kept in <data>/items.json.
"""
from __future__ import annotations

import argparse
import datetime as dt
import html
import json
import os
import re
import secrets
import shutil
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit

try:
    from zoneinfo import ZoneInfo
    TZ = ZoneInfo("Europe/Oslo")
except Exception:  # pragma: no cover
    TZ = dt.timezone(dt.timedelta(hours=1))

HERE = os.path.dirname(os.path.abspath(__file__))
ORIGIN = "https://incentium.org"
MARKER = ".newsroom"          # file in every article folder this service made (it only deletes those)
MAX_SUMMARY = 700
MAX_BODY = 200_000
LOCK = threading.Lock()


# ------------------------------------------------------------------ files
def write_atomic(path: str, text: str, mode=0o644):
    d = os.path.dirname(path)
    os.makedirs(d, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=d, suffix=".tmp")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)
    os.chmod(tmp, mode)
    os.replace(tmp, path)


def read_json(path, default):
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except FileNotFoundError:
        return default


def find_webroot() -> str:
    if os.environ.get("WEBROOT"):
        return os.environ["WEBROOT"]
    sys.path.insert(0, os.path.join(os.path.dirname(HERE), "site", "deploy"))
    from videos import webroot  # the same lookup news.py and videos.py use
    return webroot()


# ------------------------------------------------------------------ text
def slugify(title: str) -> str:
    s = re.sub(r"[^a-z0-9]+", "-", title.lower()).strip("-")
    return (s[:70].rstrip("-") or "news")


def inline(s: str) -> str:
    """Escaped text with **bold**, *italic*, `code` and [links](https://...)."""
    s = html.escape(s, quote=True)
    s = re.sub(r"`([^`]+)`", r"<code>\1</code>", s)
    s = re.sub(r"\*\*(.+?)\*\*", r"<b>\1</b>", s)
    s = re.sub(r"(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*(?![\w*])", r"<i>\1</i>", s)

    def link(m):
        text, url = m.group(1), html.unescape(m.group(2))
        if not re.match(r"^(https?://|/)[^\s\"'<>]*$", url):
            return m.group(0)
        rel = ' rel="noopener"' if url.startswith("http") and not url.startswith(ORIGIN) else ""
        return f'<a href="{html.escape(url, quote=True)}"{rel}>{text}</a>'
    return re.sub(r"\[([^\]]+)\]\(([^)\s]+)\)", link, s)


def render_body(md: str) -> str:
    """A small, safe Markdown: ## headings, paragraphs, - and 1. lists, > quotes, | tables |."""
    out, para, lst, table = [], [], None, []

    def flush():
        nonlocal para, lst, table
        if para:
            out.append("<p>" + "<br>".join(inline(x) for x in para) + "</p>")
        if lst:
            tag, items = lst
            out.append(f"<{tag}>" + "".join(f"<li>{inline(x)}</li>" for x in items) + f"</{tag}>")
        if table:
            rows = [r for r in table if not re.match(r"^\|?\s*:?-{2,}", r)]
            cells = [[c.strip() for c in r.strip().strip("|").split("|")] for r in rows]
            if cells:
                h = "".join(f"<th>{inline(c)}</th>" for c in cells[0])
                b = "".join("<tr>" + "".join(f"<td>{inline(c)}</td>" for c in r) + "</tr>" for r in cells[1:])
                out.append(f'<div class="scroll"><table><tr>{h}</tr>{b}</table></div>')
        para, lst, table = [], None, []

    for raw in md.replace("\r\n", "\n").split("\n"):
        line = raw.rstrip()
        s = line.strip()
        if not s:
            flush(); continue
        m = re.match(r"^(#{1,4})\s+(.*)$", s)
        if m:
            flush(); lvl = 2 if len(m.group(1)) <= 2 else 3
            out.append(f"<h{lvl}>{inline(m.group(2))}</h{lvl}>"); continue
        if s.startswith("|"):
            if para or lst: flush()
            table.append(s); continue
        m = re.match(r"^([-*•])\s+(.*)$", s) or re.match(r"^(\d+)[.)]\s+(.*)$", s)
        if m:
            tag = "ol" if m.group(1).isdigit() else "ul"
            if para or table or (lst and lst[0] != tag): flush()
            if not lst: lst = (tag, [])
            lst[1].append(m.group(2)); continue
        if s.startswith(">"):
            flush(); out.append(f'<blockquote>{inline(s.lstrip("> "))}</blockquote>'); continue
        if lst and raw.startswith((" ", "\t")):
            lst[1][-1] += " " + s; continue
        if lst or table: flush()
        para.append(s)
    flush()
    return "\n".join(out)


# ------------------------------------------------------------------ store
class Newsroom:
    def __init__(self, data_dir: str, webroot: str):
        self.data, self.web = data_dir, webroot
        os.makedirs(data_dir, exist_ok=True)
        self.path = os.path.join(data_dir, "items.json")

    # items
    def items(self) -> list:
        return read_json(self.path, [])

    def save(self, items):
        write_atomic(self.path, json.dumps(items, indent=1, ensure_ascii=False), 0o600)

    def get(self, nid):
        return next((i for i in self.items() if i["id"] == nid), None)

    @staticmethod
    def clean(d: dict, old: dict | None = None) -> dict:
        it = dict(old or {})
        title = str(d.get("title", "")).strip()
        summary = re.sub(r"\s+", " ", str(d.get("summary", ""))).strip()
        body = str(d.get("body", "")).strip()
        url = str(d.get("url", "")).strip()
        if not title or len(title) > 200:
            raise ValueError("Give the story a title (at most 200 characters).")
        if not summary:
            raise ValueError("Write a short summary: it is what the news list shows.")
        if len(summary) > MAX_SUMMARY:
            raise ValueError(f"The summary is {len(summary)} characters; keep it to {MAX_SUMMARY}.")
        if len(body) > MAX_BODY:
            raise ValueError("The text is too long.")
        if url and not re.match(r"^https?://[^\s\"'<>]+$", url):
            raise ValueError("The link must start with https://")
        if not body and not url:
            raise ValueError("Write the story text, or give a link to where it is published.")
        try:
            at = int(d.get("publish_at") or 0)
        except (TypeError, ValueError):
            raise ValueError("Choose when to publish.")
        if at <= 0:
            raise ValueError("Choose when to publish.")
        it.update(title=title, summary=summary, body=body, url=url,
                  source=str(d.get("source", "")).strip()[:80] or "Incentium",
                  kind="world" if d.get("kind") == "world" else "network",
                  publish_at=at, updated=int(time.time()))
        if d.get("draft"):
            it["status"] = "draft"
        elif it.get("status") in (None, "draft"):
            it["status"] = "scheduled"
        return it

    def create(self, d: dict) -> dict:
        with LOCK:
            items = self.items()
            it = self.clean(d)
            it.update(id=secrets.token_hex(6), created=int(time.time()))
            base, n = slugify(it["title"]), 1
            taken = {i.get("slug") for i in items}
            it["slug"] = base
            while it["slug"] in taken or (os.path.exists(self.page_dir(it["slug"])) and
                                          not os.path.exists(os.path.join(self.page_dir(it["slug"]), MARKER))):
                n += 1; it["slug"] = f"{base}-{n}"
            items.append(it)
            self.save(items)
        self.publish_due()
        return self.get(it["id"])

    def update(self, nid, d: dict) -> dict:
        with LOCK:
            items = self.items()
            for k, it in enumerate(items):
                if it["id"] == nid:
                    items[k] = self.clean(d, it)
                    self.save(items)
                    if items[k]["status"] == "published":
                        self._write_published(items[k])
                    break
            else:
                raise KeyError(nid)
        self.publish_due()
        return self.get(nid)

    def delete(self, nid):
        with LOCK:
            items = self.items()
            it = next((i for i in items if i["id"] == nid), None)
            if not it:
                raise KeyError(nid)
            if it["status"] == "published":
                self._unpublish(it)
            self.save([i for i in items if i["id"] != nid])

    def unpublish(self, nid):
        """Take a published story off the site and keep it as a draft."""
        with LOCK:
            items = self.items()
            for it in items:
                if it["id"] == nid and it["status"] == "published":
                    self._unpublish(it)
                    it["status"] = "draft"
            self.save(items)

    def publish_now(self, nid):
        with LOCK:
            items = self.items()
            for it in items:
                if it["id"] == nid and it["status"] != "published":
                    it["publish_at"] = int(time.time()); it["status"] = "scheduled"
            self.save(items)
        self.publish_due()

    # publishing
    def page_dir(self, slug):
        return os.path.join(self.web, "news", slug)

    def article_url(self, it):
        return f"{ORIGIN}/news/{it['slug']}/" if it.get("body") else it.get("url", "")

    def publish_due(self, now: float | None = None) -> int:
        now = time.time() if now is None else now
        n = 0
        with LOCK:
            items = self.items()
            for it in items:
                if it.get("status") == "scheduled" and it["publish_at"] <= now:
                    self._write_published(it)
                    it["status"], it["published"] = "published", int(now)
                    n += 1
            if n:
                self.save(items)
        return n

    def _news_path(self):
        return os.path.join(self.web, "news", "news.json")

    def _write_published(self, it):
        if it.get("body"):
            self._write_page(it)
        entry = {"date": dt.datetime.fromtimestamp(it["publish_at"], TZ).date().isoformat(),
                 "kind": it["kind"], "title": it["title"], "summary": it["summary"],
                 "source": it["source"], "url": self.article_url(it), "nid": it["id"], "at": it["publish_at"]}
        news = [e for e in read_json(self._news_path(), []) if e.get("nid") != it["id"]]
        news.insert(0, {k: v for k, v in entry.items() if v})
        news.sort(key=lambda e: (str(e.get("date", "")), int(e.get("at", 0))), reverse=True)
        write_atomic(self._news_path(), json.dumps(news[:300], indent=1, ensure_ascii=False))

    def _unpublish(self, it):
        news = [e for e in read_json(self._news_path(), []) if e.get("nid") != it["id"]]
        write_atomic(self._news_path(), json.dumps(news, indent=1, ensure_ascii=False))
        d = self.page_dir(it["slug"])
        if os.path.exists(os.path.join(d, MARKER)):
            shutil.rmtree(d)

    def _template(self):
        """(head up to the end of the top bar, footer) of the site's news page."""
        with open(os.path.join(self.web, "news", "index.html"), encoding="utf-8") as f:
            t = f.read()
        a, b = t.index("<!-- /ic:topbar -->") + len("<!-- /ic:topbar -->"), t.index("<!-- ic:footer -->")
        c = t.index("<!-- /ic:footer -->") + len("<!-- /ic:footer -->")
        return t[:a], t[b:c]

    def _write_page(self, it):
        head, foot = self._template()
        title = html.escape(it["title"])
        head = re.sub(r"<title>.*?</title>", f"<title>{title} · News · Incentium</title>", head, count=1, flags=re.S)
        head = re.sub(r'<meta name="description" content="[^"]*">',
                      f'<meta name="description" content="{html.escape(it["summary"][:300], quote=True)}">', head, count=1)
        head = head.replace("</head>", "<style>.art p,.art li{max-width:44em}.art ul,.art ol{padding-left:22px}.art li{margin:6px 0}"
                            ".art blockquote{border-left:3px solid var(--lamp);margin:16px 0;padding:4px 16px;color:var(--muted)}</style>\n</head>", 1)
        when = dt.datetime.fromtimestamp(it["publish_at"], TZ).strftime("%-d %B %Y")
        src = f" · {html.escape(it['source'])}" if it.get("source") else ""
        link = (f'<p class="note">Source: <a href="{html.escape(it["url"], quote=True)}" rel="noopener">'
                f'{html.escape(urlsplit(it["url"]).hostname or it["url"])}</a></p>') if it.get("url") else ""
        body = (f'\n<div class="wrap art">\n  <p class="note" style="margin-top:36px"><a href="/news/">&larr; News</a> · {when}{src}</p>\n'
                f"  <h1>{title}</h1>\n  <p class=\"lede\">{inline(it['summary'])}</p>\n{render_body(it['body'])}\n{link}\n</div>\n")
        d = self.page_dir(it["slug"])
        write_atomic(os.path.join(d, "index.html"), head + body + foot + "\n</body>\n</html>\n")
        write_atomic(os.path.join(d, MARKER), it["id"] + "\n")


# ------------------------------------------------------------------ http
def make_handler(room: Newsroom, origin: str = ORIGIN):
    with open(os.path.join(HERE, "web", "index.html"), encoding="utf-8") as f:
        page = f.read()

    class H(BaseHTTPRequestHandler):
        server_version = "newsroom"

        def log_message(self, fmt, *a):
            if os.environ.get("NEWSROOM_LOG"):
                super().log_message(fmt, *a)

        def send(self, code, obj=None, ctype="application/json"):
            body = (obj if isinstance(obj, str) else json.dumps(obj, ensure_ascii=False)).encode() if obj is not None else b""
            self.send_response(code)
            self.send_header("Content-Type", ctype + "; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.send_header("X-Frame-Options", "DENY")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def who(self):
            return self.headers.get("X-Incentium-User", "")

        def allowed(self, write):
            # Caddy only forwards admins; the header is its proof. Writes must also come from our own page.
            if not self.who():
                self.send(403, {"error": "Sign in as an Incentium admin."}); return False
            if write and (self.headers.get("Origin") != origin or self.headers.get("X-Newsroom") != "1"):
                self.send(403, {"error": "Refused: not sent from the newsroom page."}); return False
            return True

        def body(self):
            n = int(self.headers.get("Content-Length") or 0)
            if n > MAX_BODY * 2:
                raise ValueError("Too much text in one request.")
            return json.loads(self.rfile.read(n) or b"{}")

        def route(self):
            p = urlsplit(self.path).path
            p = p[len("/adm"):] if p.startswith("/adm") else p
            return p.rstrip("/") or "/"

        def do_GET(self):
            p = self.route()
            if not self.allowed(False):
                return
            if p == "/":
                return self.send(200, page.replace("{{USER}}", html.escape(self.who())), "text/html")
            if p == "/api/items":
                items = sorted(room.items(), key=lambda i: i["publish_at"])
                for i in items:
                    i["link"] = room.article_url(i) if i["status"] == "published" else ""
                return self.send(200, {"user": self.who(), "now": int(time.time()), "items": items})
            if p == "/api/preview":
                return self.send(404, {"error": "use POST"})
            self.send(404, {"error": "not found"})

        def do_POST(self):
            p = self.route()
            if not self.allowed(True):
                return
            try:
                if p == "/api/items":
                    return self.send(200, room.create(self.body()))
                if p == "/api/preview":
                    d = self.body()
                    return self.send(200, {"html": render_body(str(d.get("body", "")))})
                m = re.match(r"^/api/items/([0-9a-f]{12})/(update|delete|publish-now|unpublish)$", p)
                if not m:
                    return self.send(404, {"error": "not found"})
                nid, act = m.groups()
                if act == "update":
                    return self.send(200, room.update(nid, self.body()))
                if act == "delete":
                    room.delete(nid)
                elif act == "publish-now":
                    room.publish_now(nid)
                else:
                    room.unpublish(nid)
                return self.send(200, room.get(nid) or {"deleted": nid})
            except KeyError:
                self.send(404, {"error": "That story no longer exists."})
            except ValueError as e:
                self.send(400, {"error": str(e)})
            except Exception as e:  # pragma: no cover
                print(f"error: {e!r}", flush=True)
                self.send(500, {"error": "Something went wrong on the server; see its log."})

    return H


def scheduler(room: Newsroom, every=20):
    while True:
        try:
            n = room.publish_due()
            if n:
                print(f"published {n} item(s)", flush=True)
        except Exception as e:  # keep going; the next round tries again
            print(f"publish error: {e!r}", flush=True)
        time.sleep(every)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("cmd", choices=["serve", "publish-due", "list"])
    ap.add_argument("--port", type=int, default=8310)
    ap.add_argument("--data", default=os.path.expanduser("~/incentium-newsroom"))
    ap.add_argument("--webroot", default=None)
    a = ap.parse_args()
    room = Newsroom(a.data, a.webroot or find_webroot())
    if a.cmd == "list":
        for i in sorted(room.items(), key=lambda i: i["publish_at"]):
            t = dt.datetime.fromtimestamp(i["publish_at"], TZ).strftime("%Y-%m-%d %H:%M")
            print(f"{i['id']}  {t}  {i['status']:9}  {i['title']}")
    elif a.cmd == "publish-due":
        print(f"published {room.publish_due()} item(s)")
    else:
        threading.Thread(target=scheduler, args=(room,), daemon=True).start()
        srv = ThreadingHTTPServer(("127.0.0.1", a.port), make_handler(room))
        print(f"newsroom on 127.0.0.1:{a.port}, web folder {room.web}, data {room.data}", flush=True)
        srv.serve_forever()


if __name__ == "__main__":
    main()
