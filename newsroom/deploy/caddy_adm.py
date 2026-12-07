"""Put incentium.org/adm/ (the newsroom) into Caddy's incentium.org site, behind admin sign-in.

  sudo python3 caddy_adm.py [--port 8310] [--auth https://auth.incentium.org] [--remove]

Finds the incentium.org site block that serves the web folder (the one with `root`), in
/etc/caddy/Caddyfile or /etc/caddy/sites/*.caddy, and adds a `handle /adm*` block to it:
only an Incentium admin gets through (the sign-in service's /verify?admin=1), then the request
goes to the newsroom on 127.0.0.1. A copy of the file is kept as <file>.bak-adm, and the change
is written only when Caddy validates the result.
"""
import argparse
import glob
import os
import re
import shutil
import subprocess
import sys
import tempfile

BEGIN, END = "# incentium-adm begin", "# incentium-adm end"


def block(port: int, auth: str) -> str:
    host = re.sub(r"^https?://", "", auth).rstrip("/")
    return f"""\t{BEGIN}
\thandle /adm* {{
\t\troute {{
\t\t\trequest_header -X-Incentium-User
\t\t\tforward_auth {auth} {{
\t\t\t\turi /verify?admin=1
\t\t\t\theader_up Host {host}
\t\t\t\theader_up X-Incentium-Host {{host}}
\t\t\t\tcopy_headers X-Incentium-User
\t\t\t}}
\t\t\treverse_proxy 127.0.0.1:{port}
\t\t}}
\t}}
\t{END}
"""


def site_blocks(text):
    """(start, end) of each top-level block; end is the index of its closing brace."""
    out, depth, start = [], 0, None
    for i, ch in enumerate(text):
        if ch == "{":
            if depth == 0:
                start = text.rfind("\n", 0, i) + 1
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0 and start is not None:
                out.append((start, i)); start = None
    return out


def find_site(files):
    for path in files:
        try:
            text = open(path, encoding="utf-8").read()
        except OSError:
            continue
        for s, e in site_blocks(text):
            header = text[s:text.find("{", s)]
            if re.search(r"(^|[\s,])(https?://)?incentium\.org(:\d+)?([\s,]|$)", header) and re.search(r"^\s*root\s", text[s:e], re.M):
                return path, text, s, e
    return None


def validate(path):
    r = subprocess.run(["caddy", "validate", "--config", "/etc/caddy/Caddyfile", "--adapter", "caddyfile"],
                       capture_output=True, text=True)
    return r.returncode == 0, (r.stderr or r.stdout)[-1500:]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--port", type=int, default=8310)
    ap.add_argument("--auth", default="https://auth.incentium.org")
    ap.add_argument("--remove", action="store_true")
    a = ap.parse_args()
    files = ["/etc/caddy/Caddyfile"] + sorted(glob.glob("/etc/caddy/sites/*.caddy"))
    found = find_site(files)
    if not found:
        sys.exit("No incentium.org site with a `root` folder found in Caddy's files.")
    path, text, s, e = found
    old = re.search(re.escape("\t" + BEGIN) + r".*?" + re.escape(END) + r"\n", text, re.S)
    if old:
        text = text[:old.start()] + text[old.end():]
        # the site block ends earlier now
        for bs, be in site_blocks(text):
            if bs == s:
                e = be
    new = text if a.remove else text[:e] + block(a.port, a.auth) + text[e:]
    if new == open(path, encoding="utf-8").read():
        print(f"{path}: nothing to change"); return
    shutil.copy2(path, path + ".bak-adm")
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path))
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(new)
    os.chmod(tmp, os.stat(path).st_mode & 0o777)
    os.replace(tmp, path)
    ok, err = validate(path)
    if not ok:
        shutil.copy2(path + ".bak-adm", path)
        sys.exit(f"Caddy did not accept the change; {path} is back as it was.\n{err}")
    print(f"{path}: {'removed' if a.remove else 'added'} /adm (admin sign-in, newsroom on 127.0.0.1:{a.port})")


if __name__ == "__main__":
    main()
