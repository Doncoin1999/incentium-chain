#!/usr/bin/env python3
"""Bridge guardian: pause the ICT bridge when its books stop balancing, and send e-mail alerts.

Invariant of a lock-and-mint bridge: the synthetic ICT on Base can never exceed the native ICT locked in
the Incentium router. Every honest transfer keeps it (Incentium -> Base locks first and mints later;
Base -> Incentium burns first and releases later). A forged message breaks it in either direction:
minting on Base without a lock raises the supply, releasing on Incentium without a burn lowers the
locked amount. When `supply > locked`, the guardian pauses both Pausable ISMs, so at most about one
daily cap can be lost before the bridge stops.

The guardian also watches the bridge's settings and alerts (without pausing) when any of them changes:
router owner, router security module (ISM), daily cap, and the owner of each pause module. Those can
only change through the owner key, so an unexpected change means the owner key is in use.

E-mail goes out for: invariant broken (with the pause result), a pause module found paused, a settings
change, checks failing for longer than `alert_after_s` (default 600 s), and recovery. Each condition is
mailed once when it starts and once when it ends, not on every check.

The guardian key can only pause/unpause (it owns the two PausableIsm contracts, nothing else). Unpausing
is a manual decision after the cause is known.

  python3 bridge_guardian.py --config guardian.json            # run forever (systemd)
  python3 bridge_guardian.py --config guardian.json --once     # one check, exit 0 ok / 2 paused / 1 error
  python3 bridge_guardian.py --config guardian.json --mail-test # send a test e-mail and exit

guardian.json:
  {"incentium_rpc": "https://evm.incentium.org", "base_rpc": "https://mainnet.base.org",
   "incentium_router": "0x...", "base_router": "0x...",
   "incentium_pausable": "0x...", "base_pausable": "0x...",
   "incentium_ratelimit": "0x...", "base_ratelimit": "0x...",
   "key_file": "/home/guardian/guardian.key", "interval": 30, "tolerance_wei": "0",
   "state_file": "/home/guardian/guardian-state.json",
   "healthcheck_url": "https://hc-ping.com/<uuid>",            (optional dead-man's switch)
   "mail": {"to": "mail@incentium.org", "from": "bridge@incentium.org", "host": "smtp.example.com",
            "port": 587, "user": "bridge@incentium.org", "password_file": "/home/guardian/smtp.pass",
            "security": "starttls"}}                             (starttls | ssl | none)

Pausing uses `cast send` (Foundry) with the key read from key_file (mode 600). Run the guardian under its
own Linux user on a server where no one else logs in: the key is briefly visible in that user's
process list while cast runs.
"""
import argparse
import json
import os
import smtplib
import socket
import ssl
import subprocess
import sys
import time
import urllib.request
from email.message import EmailMessage

SEL_TOTAL_SUPPLY = "0x18160ddd"
SEL_PAUSED = "0x5c975abb"
SEL_OWNER = "0x8da5cb5b"
SEL_ISM = "0xde523cf3"           # interchainSecurityModule()
SEL_MAX_CAPACITY = "0x59b6a0c9"  # maxCapacity()


def rpc(url, method, params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    req = urllib.request.Request(url, body, {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=20) as r:
        out = json.load(r)
    if "error" in out:
        raise RuntimeError(f"{method}: {out['error']}")
    return out["result"]


def call_raw(url, to, data):
    return rpc(url, "eth_call", [{"to": to, "data": data}, "latest"])


def call(url, to, data):
    return int(call_raw(url, to, data), 16)


def call_addr(url, to, data):
    return "0x" + call_raw(url, to, data)[-40:].lower()


# ---------------------------------------------------------------- alerts

def ping(cfg, suffix=""):
    u = cfg.get("healthcheck_url")
    if not u:
        return
    try:
        urllib.request.urlopen(u + suffix, timeout=10).read()
    except Exception as e:  # a failed ping must never stop the guardian
        print(f"healthcheck ping failed: {e}", flush=True)


def mail(cfg, subject, text):
    m = cfg.get("mail")
    print(f"ALERT: {subject}", flush=True)
    if not m:
        return
    try:
        msg = EmailMessage()
        msg["Subject"] = f"[ICT bridge] {subject}"
        msg["From"] = m.get("from", m.get("user"))
        msg["To"] = m["to"]
        msg.set_content(f"{text}\n\nServer: {socket.gethostname()}\nTime (UTC): "
                        f"{time.strftime('%Y-%m-%d %H:%M:%S', time.gmtime())}\n")
        sec = m.get("security", "starttls")
        port = int(m.get("port", 465 if sec == "ssl" else 587))
        if sec == "ssl":
            s = smtplib.SMTP_SSL(m["host"], port, context=ssl.create_default_context(), timeout=30)
        else:
            s = smtplib.SMTP(m["host"], port, timeout=30)
            if sec == "starttls":
                s.starttls(context=ssl.create_default_context())
        if m.get("user"):
            s.login(m["user"], open(m["password_file"]).read().strip())
        s.send_message(msg)
        s.quit()
    except Exception as e:  # mail trouble must never stop the guardian
        print(f"mail failed: {e}", flush=True)


# ---------------------------------------------------------------- state

def load_state(cfg):
    p = cfg.get("state_file")
    if p and os.path.exists(p):
        try:
            return json.load(open(p))
        except Exception:
            pass
    return {}


def save_state(cfg, st):
    p = cfg.get("state_file")
    if p:
        tmp = p + ".tmp"
        json.dump(st, open(tmp, "w"), indent=1)
        os.replace(tmp, p)


# ---------------------------------------------------------------- checks

def pause(cfg, rpc_url, ism):
    """Never raises: a failed pause must still be reported by e-mail."""
    try:
        if call(rpc_url, ism, SEL_PAUSED):
            return "already paused"
    except Exception as e:
        print(f"could not read paused(): {e}; trying to pause anyway", flush=True)
    try:
        key = open(cfg["key_file"]).read().strip()
        r = subprocess.run(["cast", "send", "--rpc-url", rpc_url, "--private-key", key, ism, "pause()"],
                           capture_output=True, text=True, timeout=180)
        return "paused" if r.returncode == 0 else f"PAUSE FAILED: {r.stderr.strip()[-300:]}"
    except Exception as e:
        return f"PAUSE FAILED: {e}"


def check(cfg):
    locked = int(rpc(cfg["incentium_rpc"], "eth_getBalance", [cfg["incentium_router"], "latest"]), 16)
    supply = call(cfg["base_rpc"], cfg["base_router"], SEL_TOTAL_SUPPLY)
    tol = int(cfg.get("tolerance_wei", "0"))
    return locked, supply, supply > locked + tol


def settings(cfg):
    """Everything only the owner key (or the guardian, for pauses) can change."""
    s = {}
    for side, url in (("incentium", cfg["incentium_rpc"]), ("base", cfg["base_rpc"])):
        r = cfg[f"{side}_router"]
        s[f"{side} router owner"] = call_addr(url, r, SEL_OWNER)
        s[f"{side} router ISM"] = call_addr(url, r, SEL_ISM)
        if cfg.get(f"{side}_ratelimit"):
            s[f"{side} daily cap (wei)"] = str(call(url, cfg[f"{side}_ratelimit"], SEL_MAX_CAPACITY))
        s[f"{side} pause module owner"] = call_addr(url, cfg[f"{side}_pausable"], SEL_OWNER)
    return s


def paused_flags(cfg):
    return {"base": bool(call(cfg["base_rpc"], cfg["base_pausable"], SEL_PAUSED)),
            "incentium": bool(call(cfg["incentium_rpc"], cfg["incentium_pausable"], SEL_PAUSED))}


def run_once(cfg, st, once):
    """One round. Returns the exit code for --once (0 ok, 2 broken, 1 error)."""
    now = time.time()
    try:
        locked, supply, broken = check(cfg)
        line = f"locked on Incentium {locked / 1e18:,.6f} ICT, supply on Base {supply / 1e18:,.6f} ICT"
        if broken:
            r1 = pause(cfg, cfg["base_rpc"], cfg["base_pausable"])
            r2 = pause(cfg, cfg["incentium_rpc"], cfg["incentium_pausable"])
            print(f"INVARIANT BROKEN: {line}. Base side: {r1}. Incentium side: {r2}.", flush=True)
            ping(cfg, "/fail")
            if not st.get("broken"):
                ok = all(r in ("paused", "already paused") for r in (r1, r2))
                mail(cfg, "INVARIANT BROKEN - bridge paused" if ok else
                     "INVARIANT BROKEN - PAUSE FAILED, pause by hand now",
                     f"More ICT exists on Base than is locked on Incentium.\n{line}\n\n"
                     f"Pause on Base: {r1}\nPause on Incentium: {r2}\n\n"
                     "The bridge stays paused until it is unpaused by hand. Find the cause first.")
            st["broken"] = True
            code = 2
        else:
            print(f"ok: {line}", flush=True)
            if st.get("broken"):
                mail(cfg, "books balance again", f"{line}\nThe pause modules are not changed by this; "
                     "unpause by hand when the cause is known.")
            st["broken"] = False
            ping(cfg)
            code = 0

        # settings watch
        cur = settings(cfg)
        if not st.get("settings"):
            st["settings"] = cur
            print("settings recorded: " + json.dumps(cur), flush=True)
        elif cur != st["settings"]:
            diff = "\n".join(f"- {k}: {st['settings'].get(k)} -> {v}" for k, v in cur.items()
                             if st["settings"].get(k) != v)
            mail(cfg, "bridge settings changed",
                 f"These settings changed:\n{diff}\n\nOnly the owner key can make these changes. "
                 "If you did not do this, pause the bridge and move ownership now.")
            st["settings"] = cur

        # pause flags (someone pressed pause, or it was lifted)
        pf = paused_flags(cfg)
        if st.get("paused") is not None and pf != st["paused"]:
            mail(cfg, "pause state changed", f"Paused now: Base {pf['base']}, Incentium {pf['incentium']} "
                 f"(was Base {st['paused']['base']}, Incentium {st['paused']['incentium']}).")
        st["paused"] = pf

        if st.get("failing_since"):
            if st.get("fail_mailed"):
                mail(cfg, "checks work again", "The guardian can read both chains again.")
            st["failing_since"] = None
            st["fail_mailed"] = False
        return code
    except Exception as e:
        print(f"check failed: {e}", flush=True)
        st.setdefault("failing_since", now)
        if st["failing_since"] is None:
            st["failing_since"] = now
        if not st.get("fail_mailed") and now - st["failing_since"] > int(cfg.get("alert_after_s", 600)):
            mail(cfg, "guardian cannot check the bridge",
                 f"Checks have failed for {int(now - st['failing_since'])} s. Last error: {e}\n"
                 "While checks fail, the guardian cannot pause the bridge automatically.")
            st["fail_mailed"] = True
        return 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--config", required=True)
    ap.add_argument("--once", action="store_true")
    ap.add_argument("--mail-test", action="store_true")
    a = ap.parse_args()
    cfg = json.load(open(a.config))
    if a.mail_test:
        if not cfg.get("mail"):
            sys.exit("no 'mail' section in the config")
        mail(cfg, "test e-mail", "This is a test from the ICT bridge guardian. Alerts will look like this.")
        return
    st = load_state(cfg)
    while True:
        code = run_once(cfg, st, a.once)
        save_state(cfg, st)
        if a.once:
            sys.exit(code)
        time.sleep(int(cfg.get("interval", 30)))


if __name__ == "__main__":
    main()
