#!/usr/bin/env python3
"""Videos for incentium.org/videos/, published at a date and time you choose.

Run on the server that serves incentium.org (the testnet server). Scheduled videos wait in
~/incentium-videos/ (outside the web folder), so nobody can see them before their time. A timer
runs `publish` every five minutes: a video whose time has come is copied into the site, and
/videos/videos.json (which the page reads) is written again.

  python3 videos.py add FILE.mp4 --title "..." --at "2027-01-01 10:00" [--desc "..."] [--poster IMG]
  python3 videos.py list
  python3 videos.py remove ID            # unpublish and forget a video (its files are deleted)
  python3 videos.py publish              # what the timer runs (needs sudo to write the site)
  sudo python3 videos.py install-timer   # once: publish every five minutes

--at is Oslo time unless you add --tz (e.g. --tz UTC). Use "now" to publish at the next run.
"""
import argparse, datetime as dt, json, os, re, shutil, subprocess, sys, tempfile
from zoneinfo import ZoneInfo

HOME = os.path.expanduser(os.environ.get("VIDEOS_HOME", "~/incentium-videos"))
SCHED = os.path.join(HOME, "schedule.json")
FILES = os.path.join(HOME, "files")
SAFE = re.compile(r"[^a-z0-9-]+")


def load():
    try:
        with open(SCHED, encoding="utf-8") as f:
            return json.load(f)
    except FileNotFoundError:
        return []


def save(items):
    os.makedirs(HOME, exist_ok=True)
    tmp = SCHED + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(items, f, indent=1, ensure_ascii=False)
    os.replace(tmp, SCHED)


def webroot():
    if os.environ.get("WEBROOT"):
        return os.environ["WEBROOT"]
    files = ["/etc/caddy/Caddyfile"] + [os.path.join("/etc/caddy/sites", n) for n in sorted(os.listdir("/etc/caddy/sites"))] if os.path.isdir("/etc/caddy/sites") else ["/etc/caddy/Caddyfile"]
    for path in files:
        try:
            text = open(path, encoding="utf-8").read()
        except OSError:
            continue
        inblock = False
        for line in text.splitlines():
            s = line.strip()
            if re.match(r"^[^#\s].*\{\s*$", line):
                inblock = bool(re.search(r"(^|[ ,])(https?://)?(www\.)?incentium\.org(:\d+)?([ ,{]|$)", line))
            elif inblock and s.startswith("root"):
                for part in s.split()[1:]:
                    if part.startswith("/"):
                        return part
    return "/var/www/incentium-site"


def now_utc():
    return dt.datetime.now(dt.timezone.utc)


def cmd_add(a):
    src = os.path.abspath(a.file)
    if not os.path.isfile(src):
        sys.exit(f"no such file: {src}")
    if not src.lower().endswith((".mp4", ".webm")):
        sys.exit("the video must be an .mp4 or .webm file")
    if a.at == "now":
        when = now_utc()
    else:
        try:
            when = dt.datetime.strptime(a.at, "%Y-%m-%d %H:%M").replace(tzinfo=ZoneInfo(a.tz)).astimezone(dt.timezone.utc)
        except ValueError:
            sys.exit('--at must look like "2027-01-01 10:00" (or "now")')
    items = load()
    base = SAFE.sub("-", a.title.lower()).strip("-")[:50] or "video"
    vid, n = base, 2
    while any(i["id"] == vid for i in items):
        vid, n = f"{base}-{n}", n + 1
    os.makedirs(FILES, exist_ok=True)
    ext = os.path.splitext(src)[1].lower()
    shutil.copy2(src, os.path.join(FILES, vid + ext))
    item = {"id": vid, "title": a.title, "description": a.desc or "", "at": when.isoformat(timespec="minutes"), "file": vid + ext}
    if a.poster:
        p = os.path.abspath(a.poster)
        if not os.path.isfile(p) or not p.lower().endswith((".jpg", ".jpeg", ".png", ".webp")):
            sys.exit("the poster must be a .jpg, .png or .webp file")
        pext = os.path.splitext(p)[1].lower()
        shutil.copy2(p, os.path.join(FILES, vid + "-poster" + pext))
        item["poster"] = vid + "-poster" + pext
    items.append(item)
    save(items)
    local = when.astimezone(ZoneInfo("Europe/Oslo")).strftime("%d %b %Y %H:%M")
    print(f"scheduled '{a.title}' (id {vid}) for {local} Oslo time")


def cmd_list(a):
    items = sorted(load(), key=lambda i: i["at"])
    if not items:
        print("no videos")
        return
    now = now_utc()
    for i in items:
        when = dt.datetime.fromisoformat(i["at"])
        state = "published" if when <= now else "waiting  "
        print(f"{state}  {when.astimezone(ZoneInfo('Europe/Oslo')).strftime('%Y-%m-%d %H:%M')} Oslo  {i['id']}  {i['title']}")


def cmd_remove(a):
    items = load()
    keep = [i for i in items if i["id"] != a.id]
    if len(keep) == len(items):
        sys.exit(f"no video with id {a.id}")
    gone = [i for i in items if i["id"] == a.id][0]
    for f in [gone["file"], gone.get("poster")]:
        if f:
            try:
                os.remove(os.path.join(FILES, f))
            except FileNotFoundError:
                pass
    save(keep)
    print(f"removed {a.id} from the schedule; run publish (or wait for the timer) to take it off the site")


def cmd_publish(a):
    root = a.webroot or webroot()
    out = os.path.join(root, "videos")
    media = os.path.join(out, "media")
    os.makedirs(media, exist_ok=True)
    now = now_utc()
    due = [i for i in load() if dt.datetime.fromisoformat(i["at"]) <= now]
    wanted = set()
    public = []
    for i in sorted(due, key=lambda i: i["at"], reverse=True):
        entry = {"id": i["id"], "title": i["title"], "description": i.get("description", ""), "date": i["at"]}
        for key in ("file", "poster"):
            name = i.get(key)
            if not name:
                continue
            src, dst = os.path.join(FILES, name), os.path.join(media, name)
            if os.path.isfile(src) and (not os.path.isfile(dst) or os.path.getsize(dst) != os.path.getsize(src)):
                shutil.copyfile(src, dst + ".part")
                os.replace(dst + ".part", dst)
                os.chmod(dst, 0o644)
            if os.path.isfile(dst):
                wanted.add(name)
                entry["video" if key == "file" else "poster"] = "/videos/media/" + name
        if "video" in entry:
            public.append(entry)
    for name in os.listdir(media):          # unpublished or removed videos leave the site
        if name not in wanted:
            os.remove(os.path.join(media, name))
    fd, tmp = tempfile.mkstemp(dir=out, suffix=".json")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        json.dump(public, f, indent=1, ensure_ascii=False)
    os.chmod(tmp, 0o644)
    os.replace(tmp, os.path.join(out, "videos.json"))
    if not a.quiet:
        print(f"{len(public)} video(s) public in {out}")


def cmd_install_timer(a):
    if os.geteuid() != 0:
        sys.exit("run with sudo: sudo python3 videos.py install-timer")
    user = os.environ.get("SUDO_USER") or "administrator"
    home = os.path.expanduser(f"~{user}")
    script = os.path.abspath(__file__)
    dest = "/usr/local/bin/incentium-videos.py"
    shutil.copyfile(script, dest)
    os.chmod(dest, 0o755)
    unit = f"""[Unit]
Description=Publish scheduled incentium.org videos

[Service]
Type=oneshot
Environment=VIDEOS_HOME={home}/incentium-videos
ExecStart=/usr/bin/python3 {dest} publish --quiet
"""
    timer = """[Unit]
Description=Publish scheduled incentium.org videos every five minutes

[Timer]
OnBootSec=2min
OnCalendar=*:0/5
Persistent=true

[Install]
WantedBy=timers.target
"""
    open("/etc/systemd/system/incentium-videos.service", "w").write(unit)
    open("/etc/systemd/system/incentium-videos.timer", "w").write(timer)
    subprocess.run(["systemctl", "daemon-reload"], check=True)
    subprocess.run(["systemctl", "enable", "--now", "incentium-videos.timer"], check=True)
    subprocess.run(["systemctl", "start", "incentium-videos.service"], check=True)
    print(f"timer on: publishes from {home}/incentium-videos every five minutes")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("add"); s.add_argument("file"); s.add_argument("--title", required=True)
    s.add_argument("--at", required=True); s.add_argument("--desc"); s.add_argument("--poster")
    s.add_argument("--tz", default="Europe/Oslo"); s.set_defaults(f=cmd_add)
    sub.add_parser("list").set_defaults(f=cmd_list)
    s = sub.add_parser("remove"); s.add_argument("id"); s.set_defaults(f=cmd_remove)
    s = sub.add_parser("publish"); s.add_argument("--webroot"); s.add_argument("--quiet", action="store_true"); s.set_defaults(f=cmd_publish)
    sub.add_parser("install-timer").set_defaults(f=cmd_install_timer)
    a = p.parse_args()
    a.f(a)


if __name__ == "__main__":
    main()
