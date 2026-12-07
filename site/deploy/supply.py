#!/usr/bin/env python3
"""ICT supply figures for listing sites (CoinGecko, CoinMarketCap and others).

  sudo python3 supply.py update          # read the chain once and write the files
  sudo python3 supply.py install-timer   # once: update every 15 minutes

Writes, under the web root:
  api/supply/total.txt         total ICT issued, as one plain number
  api/supply/circulating.txt   total minus ICT held by protocol accounts, one plain number
  api/supply/max.txt           21000000
  api/supply/index.json        all of it, with the time and block it was read at

"Circulating" uses the same rule as the runtime's governance electorate
(runtime/src/governance.rs): total issuance minus the free and reserved balance of
the launch vault, development fund, subnet pot, validator stake, work bonds and
subnet registry accounts.

Only the Python standard library is used. The chain is read over HTTP JSON-RPC.
"""
import datetime, json, os, shutil, subprocess, sys, tempfile, urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from videos import webroot  # noqa: E402

RPCS = [u for u in os.environ.get("ICT_RPC", "").split(",") if u] or [
    "http://127.0.0.1:9944", "https://rpc.incentium.org", "https://rpc2.incentium.org"]
DECIMALS = 9
MAX_SUPPLY = 21_000_000
# twox128("Balances") ++ twox128("TotalIssuance")
KEY_TOTAL = "0xc2261276cc9d1f8598ea4b6a74b15c2f57c875e4cff74148e4628f264b974c80"
# System.Account(account): twox128("System") ++ twox128("Account") ++ blake2_128(account) ++ account,
# for the pallet accounts "modl" ++ id, zero padded to 32 bytes (runtime/src/configs.rs).
PROTOCOL = {
    "Launch vault": "0x26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da9c42c81f677193620c17757ce70a57f4a6d6f646c6963742f6c6e63680000000000000000000000000000000000000000",
    "Development fund": "0x26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da92e66bdb9032d9d2dff597df6234eeaf96d6f646c6963742f66756e640000000000000000000000000000000000000000",
    "Subnet pot": "0x26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da9f7658e42430deb1063a3c525c114330b6d6f646c6963742f73706f740000000000000000000000000000000000000000",
    "Validator stake": "0x26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da9efa5a68d37137705a2425c8910b2a65f6d6f646c6963742f7374616b0000000000000000000000000000000000000000",
    "Work bonds": "0x26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da9386c1fa2b260a793885e21bf19d9e9866d6f646c6963742f776f726b0000000000000000000000000000000000000000",
    "Subnet registry": "0x26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da97761ebd3405227598d33399a5697d7286d6f646c6963742f726567690000000000000000000000000000000000000000",
}


def rpc(url, method, params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    req = urllib.request.Request(url, body, {"Content-Type": "application/json", "User-Agent": "incentium-supply"})
    with urllib.request.urlopen(req, timeout=20) as r:
        out = json.loads(r.read())
    if "error" in out:
        raise RuntimeError(out["error"])
    return out["result"]


def u128(hexval, offset=0):
    raw = bytes.fromhex(hexval[2:]) if hexval else b""
    return int.from_bytes(raw[offset:offset + 16], "little") if len(raw) >= offset + 16 else 0


def read():
    last = None
    for url in RPCS:
        try:
            head = rpc(url, "chain_getFinalizedHead", [])
            number = int(rpc(url, "chain_getHeader", [head])["number"], 16)
            total = u128(rpc(url, "state_getStorage", [KEY_TOTAL, head]))
            held = {}
            for name, key in PROTOCOL.items():
                info = rpc(url, "state_getStorage", [key, head])
                # AccountInfo: nonce, consumers, providers, sufficients (4 x u32), then free, reserved (u128)
                held[name] = u128(info, 16) + u128(info, 32)
            if total <= 0:
                raise RuntimeError("total issuance read as 0")
            return url, head, number, total, held
        except Exception as e:  # try the next endpoint
            last = e
    raise SystemExit(f"could not read the chain from {RPCS}: {last}")


def fmt(planck):
    whole, frac = divmod(planck, 10 ** DECIMALS)
    s = f"{whole}.{frac:0{DECIMALS}d}".rstrip("0").rstrip(".")
    return s


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path))
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)
    os.chmod(tmp, 0o644)
    os.replace(tmp, path)


def update(quiet=False):
    url, head, number, total, held = read()
    circulating = max(0, total - sum(held.values()))
    root = os.environ.get("WEBROOT") or webroot()
    d = os.path.join(root, "api", "supply")
    write(os.path.join(d, "total.txt"), fmt(total) + "\n")
    write(os.path.join(d, "circulating.txt"), fmt(circulating) + "\n")
    write(os.path.join(d, "max.txt"), f"{MAX_SUPPLY}\n")
    info = {
        "coin": "ICT", "decimals": DECIMALS, "max_supply": MAX_SUPPLY,
        "total_supply": fmt(total), "circulating_supply": fmt(circulating),
        "held_by_protocol": {k: fmt(v) for k, v in held.items()},
        "circulating_rule": "total issuance minus the free and reserved balance of the protocol accounts listed in held_by_protocol",
        "block": number, "block_hash": head,
        "updated": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
        "ict_on_base": "0x47Ed7dC5024CD3a57EEDE3e27284b999409bDa28",
        "note": "ICT on Base is bridged 1:1 from ICT locked on Incentium; its ERC-20 totalSupply shows only the bridged amount.",
    }
    write(os.path.join(d, "index.json"), json.dumps(info, indent=2) + "\n")
    if not quiet:
        print(f"block {number}: total {fmt(total)} ICT, circulating {fmt(circulating)} ICT  ({url})")
        print(f"written to {d}")


def install_timer():
    if os.geteuid() != 0:
        sys.exit("run with sudo: sudo python3 supply.py install-timer")
    here = os.path.dirname(os.path.abspath(__file__))
    lib = "/usr/local/lib/incentium-supply"
    os.makedirs(lib, exist_ok=True)
    for f in ("supply.py", "videos.py"):
        shutil.copyfile(os.path.join(here, f), os.path.join(lib, f))
    root = webroot()
    open("/etc/systemd/system/incentium-supply.service", "w").write(f"""[Unit]
Description=Write ICT supply figures for listing sites
After=network-online.target

[Service]
Type=oneshot
Environment=WEBROOT={root}
ExecStart=/usr/bin/python3 {lib}/supply.py update --quiet
""")
    open("/etc/systemd/system/incentium-supply.timer", "w").write("""[Unit]
Description=Update ICT supply figures every 15 minutes

[Timer]
OnBootSec=2min
OnCalendar=*:5/15
Persistent=true

[Install]
WantedBy=timers.target
""")
    subprocess.run(["systemctl", "daemon-reload"], check=True)
    subprocess.run(["systemctl", "enable", "--now", "incentium-supply.timer"], check=True)
    update()
    print("timer on: every 15 minutes. Check: https://incentium.org/api/supply/total.txt")


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    if cmd == "update":
        update("--quiet" in sys.argv)
    elif cmd == "install-timer":
        install_timer()
    else:
        sys.exit(__doc__)
