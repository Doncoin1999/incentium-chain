#!/usr/bin/env python3
"""Bridge guardian: pause the ICT bridge when its books stop balancing.

Invariant of a lock-and-mint bridge: the synthetic ICT on Base can never exceed the native ICT locked in
the Incentium router. Every honest transfer keeps it (Incentium -> Base locks first and mints later;
Base -> Incentium burns first and releases later). A forged message breaks it in either direction:
minting on Base without a lock raises the supply, releasing on Incentium without a burn lowers the
locked amount. When `supply > locked`, the guardian pauses both Pausable ISMs, so at most about one
daily cap can be lost before the bridge stops.

The guardian key can only pause/unpause (it owns the two PausableIsm contracts, nothing else). Unpausing
is a manual decision after the cause is known.

  python3 bridge_guardian.py --config guardian.json            # run forever (systemd)
  python3 bridge_guardian.py --config guardian.json --once     # one check, exit 0 ok / 2 paused / 1 error

guardian.json:
  {"incentium_rpc": "https://evm.incentium.org", "base_rpc": "https://mainnet.base.org",
   "incentium_router": "0x...", "base_router": "0x...",
   "incentium_pausable": "0x...", "base_pausable": "0x...",
   "key_file": "/home/guardian/guardian.key", "interval": 30,
   "tolerance_wei": "0", "healthcheck_url": "https://hc-ping.com/<uuid>"}

Pausing uses `cast send` (Foundry) with the key read from key_file (mode 600). Run the guardian under its
own Linux user on a server where no one else logs in: the key is briefly visible in that user's
process list while cast runs.
"""
import argparse
import json
import subprocess
import sys
import time
import urllib.request

SEL_TOTAL_SUPPLY = "0x18160ddd"
SEL_PAUSED = "0x5c975abb"


def rpc(url, method, params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    req = urllib.request.Request(url, body, {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=20) as r:
        out = json.load(r)
    if "error" in out:
        raise RuntimeError(f"{method}: {out['error']}")
    return out["result"]


def call(url, to, data):
    return int(rpc(url, "eth_call", [{"to": to, "data": data}, "latest"]), 16)


def ping(cfg, suffix=""):
    u = cfg.get("healthcheck_url")
    if not u:
        return
    try:
        urllib.request.urlopen(u + suffix, timeout=10).read()
    except Exception as e:  # a failed ping must never stop the guardian
        print(f"healthcheck ping failed: {e}", flush=True)


def pause(cfg, rpc_url, ism):
    if call(rpc_url, ism, SEL_PAUSED):
        return "already paused"
    key = open(cfg["key_file"]).read().strip()
    r = subprocess.run(["cast", "send", "--rpc-url", rpc_url, "--private-key", key, ism, "pause()"],
                       capture_output=True, text=True, timeout=180)
    return "paused" if r.returncode == 0 else f"PAUSE FAILED: {r.stderr.strip()[-300:]}"


def check(cfg):
    locked = int(rpc(cfg["incentium_rpc"], "eth_getBalance", [cfg["incentium_router"], "latest"]), 16)
    supply = call(cfg["base_rpc"], cfg["base_router"], SEL_TOTAL_SUPPLY)
    tol = int(cfg.get("tolerance_wei", "0"))
    return locked, supply, supply > locked + tol


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--config", required=True)
    ap.add_argument("--once", action="store_true")
    a = ap.parse_args()
    cfg = json.load(open(a.config))
    while True:
        try:
            locked, supply, broken = check(cfg)
            line = f"locked {locked / 1e18:,.6f} ICT  supply on Base {supply / 1e18:,.6f} ICT"
            if broken:
                r1 = pause(cfg, cfg["base_rpc"], cfg["base_pausable"])
                r2 = pause(cfg, cfg["incentium_rpc"], cfg["incentium_pausable"])
                print(f"INVARIANT BROKEN: {line}. Base side: {r1}. Incentium side: {r2}.", flush=True)
                ping(cfg, "/fail")
                if a.once:
                    sys.exit(2)
            else:
                print(f"ok: {line}", flush=True)
                ping(cfg)
                if a.once:
                    sys.exit(0)
        except Exception as e:
            print(f"check failed: {e}", flush=True)
            if a.once:
                sys.exit(1)
        time.sleep(int(cfg.get("interval", 30)))


if __name__ == "__main__":
    main()
