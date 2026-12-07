#!/usr/bin/env python3
"""News items for incentium.org/news/ (kept in the web folder as /news/news.json, not in git).

Run on the server that serves incentium.org (the testnet server), with sudo:

  sudo python3 news.py add --title "..." --summary "..." --url https://... --source "Site name" [--network] [--date 2027-01-05]
  sudo python3 news.py add-b64 <one line from the daily news draft>
  python3 news.py list
  sudo python3 news.py remove N        # N as shown by list
  sudo python3 news.py clear           # remove every item (a dated backup of news.json is kept)
"""
import argparse, base64, datetime as dt, json, os, re, sys, tempfile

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
