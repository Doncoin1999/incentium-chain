#!/usr/bin/env python3
"""News items for incentium.org/news/ (kept in the web folder as /news/news.json, not in git).

Run on the server that serves incentium.org (the testnet server), with sudo:

  sudo python3 news.py add --title "..." --summary "..." --url https://... --source "Site name" [--network] [--date 2027-01-05]
  sudo python3 news.py add-b64 <one line from the daily news draft>
  python3 news.py list
  sudo python3 news.py remove N        # N as shown by list
  sudo python3 news.py clear           # remove every item (a dated backup of news.json is kept)
  sudo python3 news.py sync            # post due items from the daily queue (what the timer runs)
  sudo python3 news.py install-timer   # once: run sync every 15 minutes

The daily queue: a scheduled task writes queue/YYYY-MM-DD.json to the public GitHub repo
Doncoin1999/incentium-news each morning. `sync` reads the last three days' files and posts them:
  "status": "approved"            -> posted at the next run
  "status": "pending" (default)   -> posted automatically from AUTO_HOUR (12:00 Oslo) that day
  "status": "hold" or "rejected"  -> never posted
An item with "skip": true is left out. Edit the file on GitHub to approve, hold or skip.
Items already on the page (same url) are not posted twice, and an item you remove stays removed.
"""
import argparse, base64, datetime as dt, json, os, re, shutil, subprocess, sys, tempfile, urllib.error, urllib.request
from zoneinfo import ZoneInfo

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from videos import webroot  # same way of finding the web folder


def path():
    return os.path.join(webroot(), "news", "news.json")


def load():
    try:
        with open(path(), encoding="utf-8") as f:
            return json.load(f)
    except FileNotFoundError:
        return []


def save(items):
    out = os.path.dirname(path())
    os.makedirs(out, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=out, suffix=".json")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        json.dump(items, f, indent=1, ensure_ascii=False)
    os.chmod(tmp, 0o644)
    os.replace(tmp, path())


def check(item):
    for k in ("title", "summary"):
        if not str(item.get(k, "")).strip():
            sys.exit(f"missing {k}")
    if len(item["summary"]) > 700:
        sys.exit("summary too long (700 characters at most): write it shorter, in your own words")
    url = item.get("url", "")
    if url and not re.match(r"^https?://[^\s\"'<>]+$", url):
        sys.exit("url must start with https://")
    if not re.match(r"^\d{4}-\d{2}-\d{2}$", item.get("date", "")):
        sys.exit("date must be YYYY-MM-DD")
    item["kind"] = "network" if item.get("kind") == "network" else "world"
    return {k: item[k] for k in ("date", "kind", "title", "summary", "source", "url") if item.get(k)}


def add(item):
    item = check(item)
    items = load()
    if item.get("url") and any(i.get("url") == item["url"] for i in items):
        sys.exit("already posted: an item with this url is on the page")
    items.insert(0, item)
    save(items[:300])
    print(f"posted: {item['title']}")


QUEUE = os.environ.get("NEWS_QUEUE", "https://raw.githubusercontent.com/Doncoin1999/incentium-news/main/queue/")
STATE = os.environ.get("NEWS_STATE", "/var/lib/incentium-news/posted.json")
AUTO_HOUR = int(os.environ.get("NEWS_AUTO_HOUR", "12"))
OSLO = ZoneInfo("Europe/Oslo")


def fetch_queue(day):
    """The queue file for `day` (YYYY-MM-DD) as a dict, or None if there is none."""
    req = urllib.request.Request(QUEUE + day + ".json", headers={"User-Agent": "incentium-news-sync", "Cache-Control": "no-cache"})
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            return json.loads(r.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        raise


def due(q, day, now):
    status = str(q.get("status", "pending")).lower()
    if status == "approved":
        return True
    if status == "pending":
        return now >= dt.datetime.fromisoformat(day).replace(hour=AUTO_HOUR, tzinfo=OSLO)
    return False


def sync(quiet=False):
    now = dt.datetime.now(OSLO)
    try:
        with open(STATE, encoding="utf-8") as f:
            seen = set(json.load(f))
    except (OSError, ValueError):
        seen = set()
    items, posted = load(), []
    on_page = {i.get("url") for i in items if i.get("url")}
    for back in (2, 1, 0):
        day = (now.date() - dt.timedelta(days=back)).isoformat()
        try:
            q = fetch_queue(day)
        except Exception as e:  # network or bad file: try again at the next run
            print(f"{day}: could not read the queue ({e})", file=sys.stderr)
            continue
        if not q or not due(q, day, now):
            continue
        for raw in q.get("items", []):
            key = raw.get("url") or f"{day}:{raw.get('title')}"
            if raw.get("skip") or key in seen or raw.get("url") in on_page:
                seen.add(key)
                continue
            try:
                item = check({k: raw.get(k, "") for k in ("title", "summary", "source", "url")} | {"date": raw.get("date") or day, "kind": raw.get("kind", "world")})
            except SystemExit as e:
                print(f"{day}: left out \"{raw.get('title')}\": {e}", file=sys.stderr)
                seen.add(key)
                continue
            items.insert(0, item); posted.append(item["title"]); seen.add(key)
    if posted:
        items.sort(key=lambda i: i.get("date", ""), reverse=True)
        save(items[:300])
    os.makedirs(os.path.dirname(STATE), exist_ok=True)
    with open(STATE, "w", encoding="utf-8") as f:
        json.dump(sorted(seen)[-2000:], f)
    for t in posted:
        print(f"posted: {t}")
    if not posted and not quiet:
        print("nothing due")


def install_timer():
    if os.geteuid() != 0:
        sys.exit("run with sudo: sudo python3 news.py install-timer")
    here = os.path.dirname(os.path.abspath(__file__))
    lib = "/usr/local/lib/incentium-news"
    os.makedirs(lib, exist_ok=True)
    for f in ("news.py", "videos.py"):
        shutil.copyfile(os.path.join(here, f), os.path.join(lib, f))
    root = webroot()
    unit = f"""[Unit]
Description=Post due items from the incentium.org daily news queue
After=network-online.target

[Service]
Type=oneshot
Environment=WEBROOT={root}
ExecStart=/usr/bin/python3 {lib}/news.py sync --quiet
"""
    timer = """[Unit]
Description=Check the incentium.org news queue every 15 minutes

[Timer]
OnBootSec=3min
OnCalendar=*:0/15
Persistent=true

[Install]
WantedBy=timers.target
"""
    open("/etc/systemd/system/incentium-news.service", "w").write(unit)
    open("/etc/systemd/system/incentium-news.timer", "w").write(timer)
    subprocess.run(["systemctl", "daemon-reload"], check=True)
    subprocess.run(["systemctl", "enable", "--now", "incentium-news.timer"], check=True)
    subprocess.run(["systemctl", "start", "incentium-news.service"], check=True)
    print(f"timer on: every 15 minutes, posts into {root}/news/news.json")
    print("last runs: journalctl -u incentium-news -n 20")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("add")
    s.add_argument("--title", required=True); s.add_argument("--summary", required=True)
    s.add_argument("--url", default=""); s.add_argument("--source", default="")
    s.add_argument("--network", action="store_true", help="news from the Incentium network itself")
    s.add_argument("--date", default=dt.date.today().isoformat())
    s = sub.add_parser("add-b64"); s.add_argument("data")
    sub.add_parser("list")
    s = sub.add_parser("remove"); s.add_argument("n", type=int)
    sub.add_parser("clear")
    s = sub.add_parser("sync"); s.add_argument("--quiet", action="store_true")
    sub.add_parser("install-timer")
    a = p.parse_args()
    if a.cmd == "add":
        add({"title": a.title, "summary": a.summary, "url": a.url, "source": a.source,
             "kind": "network" if a.network else "world", "date": a.date})
    elif a.cmd == "add-b64":
        try:
            item = json.loads(base64.b64decode(a.data).decode("utf-8"))
        except Exception:
            sys.exit("that line could not be read: copy it whole from the draft")
        add(item)
    elif a.cmd == "list":
        for n, i in enumerate(load(), 1):
            print(f"{n:3}  {i['date']}  {i.get('kind', 'world'):7}  {i['title']}")
    elif a.cmd == "sync":
        sync(a.quiet)
    elif a.cmd == "install-timer":
        install_timer()
    elif a.cmd == "remove":
        items = load()
        if not 1 <= a.n <= len(items):
            sys.exit("no such item")
        gone = items.pop(a.n - 1)
        save(items)
        print(f"removed: {gone['title']}")
    elif a.cmd == "clear":
        items = load()
        if items:
            backup = path() + ".bak-" + dt.datetime.now().strftime("%Y%m%d-%H%M%S")
            with open(backup, "w", encoding="utf-8") as f:
                json.dump(items, f, indent=1, ensure_ascii=False)
            print(f"backup: {backup}")
        save([])
        print(f"removed all {len(items)} items")


if __name__ == "__main__":
    main()
