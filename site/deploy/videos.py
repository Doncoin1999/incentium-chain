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

YouTube: every public video on youtube.com/@Incentium-ai shows up on the page by itself within five
minutes of going public (the channel's public feed is read at each run; nothing else to do).
For a countdown card before a scheduled release or Premiere:
  python3 videos.py upcoming https://youtu.be/VIDEOID --at "2027-01-01 10:00" --title "..."
  python3 videos.py hide VIDEOID         # keep a YouTube video off the page (unhide: show VIDEOID)

--at is Oslo time unless you add --tz (e.g. --tz UTC). Use "now" to publish at the next run.
"""
import argparse, datetime as dt, json, os, re, shutil, subprocess, sys, tempfile, urllib.request
import xml.etree.ElementTree as ET
from zoneinfo import ZoneInfo

HOME = os.path.expanduser(os.environ.get("VIDEOS_HOME", "~/incentium-videos"))
SCHED = os.path.join(HOME, "schedule.json")
FILES = os.path.join(HOME, "files")
SAFE = re.compile(r"[^a-z0-9-]+")
YT_CHANNEL = os.environ.get("YOUTUBE_CHANNEL", "UCw4o-pvdIrhjzOQOJuEjrQQ")   # youtube.com/@Incentium-ai
YT_CACHE = os.path.join(HOME, "youtube.json")
YT_ID = re.compile(r"^[A-Za-z0-9_-]{11}$")
NS = {"a": "http://www.w3.org/2005/Atom", "yt": "http://www.youtube.com/xml/schemas/2015", "m": "http://search.yahoo.com/mrss/"}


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


def yt_id(text):
    m = re.search(r"(?:v=|youtu\.be/|shorts/|live/|embed/)([A-Za-z0-9_-]{11})", text) or re.match(r"^([A-Za-z0-9_-]{11})$", text)
    if not m:
        sys.exit("not a YouTube link or video id")
    return m.group(1)


def yt_load():
    try:
        with open(YT_CACHE, encoding="utf-8") as f:
            return json.load(f)
    except FileNotFoundError:
        return {"videos": {}, "hidden": [], "upcoming": []}


def yt_save(c):
    os.makedirs(HOME, exist_ok=True)
    tmp = YT_CACHE + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(c, f, indent=1, ensure_ascii=False)
    os.replace(tmp, YT_CACHE)
    if os.geteuid() == 0:   # the timer runs as root: leave the files to the user who owns the home folder
        st = os.stat(os.path.dirname(HOME))
        for path in (HOME, YT_CACHE):
            os.chown(path, st.st_uid, st.st_gid)


def yt_fetch(c, quiet):
    """Read the channel's public feed (its 15 newest public videos) and remember every video seen."""
    url = "https://www.youtube.com/feeds/videos.xml?channel_id=" + YT_CHANNEL
    try:
        req = urllib.request.Request(url, headers={"User-Agent": "incentium.org video page"})
        root = ET.fromstring(urllib.request.urlopen(req, timeout=20).read())
    except Exception as e:  # keep what we already know when YouTube cannot be reached
        if not quiet:
            print(f"YouTube feed not read this time ({e}); keeping {len(c['videos'])} known video(s)")
        return
    for e in root.findall("a:entry", NS):
        vid = e.findtext("yt:videoId", "", NS)
        if not YT_ID.match(vid):
            continue
        desc = (e.findtext("m:group/m:description", "", NS) or "").strip()
        if len(desc) > 400:
            desc = desc[:400].rsplit(" ", 1)[0] + " …"
        c["videos"][vid] = {"title": e.findtext("a:title", "", NS), "description": desc,
                            "date": e.findtext("a:published", "", NS)}


def thumb(vid, media, wanted):
    """Keep a copy of the YouTube thumbnail on our own server, so visitors load nothing from Google until they press play."""
    name = f"yt-{vid}.jpg"
    dst = os.path.join(media, name)
    if not os.path.isfile(dst):
        for size in ("maxresdefault", "hqdefault"):
            try:
                data = urllib.request.urlopen(f"https://i.ytimg.com/vi/{vid}/{size}.jpg", timeout=20).read()
                if len(data) > 2000:
                    open(dst + ".part", "wb").write(data)
                    os.replace(dst + ".part", dst)
                    os.chmod(dst, 0o644)
                    break
            except Exception:
                continue
    if os.path.isfile(dst):
        wanted.add(name)
        return "/videos/media/" + name
    return None


def cmd_upcoming(a):
    vid = yt_id(a.url)
    try:
        when = dt.datetime.strptime(a.at, "%Y-%m-%d %H:%M").replace(tzinfo=ZoneInfo(a.tz)).astimezone(dt.timezone.utc)
    except ValueError:
        sys.exit('--at must look like "2027-01-01 10:00"')
    c = yt_load()
    c["upcoming"] = [u for u in c["upcoming"] if u["youtube"] != vid] + [
        {"youtube": vid, "title": a.title, "description": a.desc or "", "at": when.isoformat(timespec="minutes")}]
    yt_save(c)
    print(f"countdown card for {vid} until {when.astimezone(ZoneInfo('Europe/Oslo')).strftime('%d %b %Y %H:%M')} Oslo time")


def cmd_hide(a, show=False):
    vid = yt_id(a.id)
    c = yt_load()
    c["hidden"] = [h for h in c["hidden"] if h != vid] + ([] if show else [vid])
    if not show:
        c["upcoming"] = [u for u in c["upcoming"] if u["youtube"] != vid]
    yt_save(c)
    print(("showing " if show else "hiding ") + vid + " (takes effect at the next run)")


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
    if YT_CHANNEL:
        c = yt_load()
        yt_fetch(c, a.quiet)
        yt_save(c)
        hidden = set(c["hidden"])
        for vid, v in c["videos"].items():
            if vid in hidden:
                continue
            e = {"id": "yt-" + vid, "title": v["title"], "description": v["description"], "date": v["date"], "youtube": vid}
            t = thumb(vid, media, wanted)
            if t:
                e["poster"] = t
            public.append(e)
        for u in c["upcoming"]:
            if u["youtube"] in hidden or u["youtube"] in c["videos"]:
                continue   # already out: the real entry has taken its place
            e = {"id": "yt-" + u["youtube"], "title": u["title"], "description": u["description"], "date": u["at"], "youtube": u["youtube"]}
            if dt.datetime.fromisoformat(u["at"]) > now:
                e["upcoming"] = True
            t = thumb(u["youtube"], media, wanted)
            if t:
                e["poster"] = t
            public.append(e)
        public.sort(key=lambda e: e["date"], reverse=True)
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
    s = sub.add_parser("upcoming"); s.add_argument("url"); s.add_argument("--at", required=True); s.add_argument("--title", required=True)
    s.add_argument("--desc"); s.add_argument("--tz", default="Europe/Oslo"); s.set_defaults(f=cmd_upcoming)
    s = sub.add_parser("hide"); s.add_argument("id"); s.set_defaults(f=cmd_hide)
    s = sub.add_parser("show"); s.add_argument("id"); s.set_defaults(f=lambda a: cmd_hide(a, show=True))
    a = p.parse_args()
    a.f(a)


if __name__ == "__main__":
    main()
