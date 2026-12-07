#!/usr/bin/env python3
"""Copy the shared top bar (and footer) from the repo's explorer and chat pages into
the copies deployed on a server, without touching anything else in those files.

  python3 patch_shared_parts.py                 # show what would change
  sudo python3 patch_shared_parts.py --apply    # change it (a .bak copy is kept)
  sudo python3 patch_shared_parts.py --apply chat=/path/to/chat/web/index.html
                                                # name a page the search does not find

Run it from a checkout of the repo (it reads explorer/web/index.html and
chat/web/index.html there). It looks for deployed index.html files that carry the
<!-- ic:topbar --> marker under /var/www, /srv and /opt, and treats a file whose
path contains "explorer" or "chat" as that page.
"""
import datetime, os, re, sys

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SOURCES = {"explorer": os.path.join(HERE, "explorer/web/index.html"),
           "chat": os.path.join(HERE, "chat/web/index.html")}
ROOTS = ["/var/www", "/srv", "/opt"]
BLOCK = {name: re.compile(r"<!-- ic:%s -->.*?<!-- /ic:%s -->" % (name, name), re.S) for name in ("topbar", "footer")}


def blocks(text):
    return {n: m.group(0) for n, r in BLOCK.items() for m in [r.search(text)] if m}


def find():
    for root in ROOTS:
        for d, dirs, files in os.walk(root):
            dirs[:] = [x for x in dirs if x not in ("node_modules", ".git") and not x.startswith(".")]
            if "index.html" in files:
                p = os.path.join(d, "index.html")
                try:
                    if "<!-- ic:topbar -->" in open(p, encoding="utf-8", errors="ignore").read():
                        yield p
                except OSError:
                    pass


def main():
    apply = "--apply" in sys.argv
    src = {k: blocks(open(v, encoding="utf-8").read()) for k, v in SOURCES.items()}
    extra = [a.split("=", 1) for a in sys.argv[1:] if "=" in a and a.split("=", 1)[0] in SOURCES]
    found = [(p, None) for p in find()] + [(path, kind) for kind, path in extra]
    if not found:
        print("No deployed page with the top-bar marker found under", ", ".join(ROOTS))
        return 1
    for p, kind in found:
        low = p.lower()
        kind = kind or ("explorer" if "explorer" in low else "chat" if "chat" in low else None)
        if not kind:
            print(f"skip   {p}  (neither explorer nor chat)")
            continue
        old = open(p, encoding="utf-8").read()
        new = old
        for name, part in src[kind].items():
            if BLOCK[name].search(new):
                new = BLOCK[name].sub(lambda _m: part, new, count=1)
        if new == old:
            print(f"same   {p}  ({kind}, already up to date)")
            continue
        if not apply:
            print(f"would  {p}  ({kind})")
            continue
        bak = p + ".bak-" + datetime.datetime.now().strftime("%Y%m%d%H%M")
        open(bak, "w", encoding="utf-8").write(old)
        st = os.stat(p)
        open(p, "w", encoding="utf-8").write(new)
        try:
            os.chown(p, st.st_uid, st.st_gid)
        except OSError:
            pass
        print(f"done   {p}  ({kind}; backup {bak})")
    if not apply:
        print("\nNothing changed yet. Run again with sudo and --apply to update.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
