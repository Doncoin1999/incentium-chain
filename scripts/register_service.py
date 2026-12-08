"""Sponsored miner registration for the launch period (spec Section 12).

While the launch period runs, only the launch operator can register neurons. This service lets
anyone who runs the miner install get a hotkey registered in SN0 by the operator, for free:

  GET  /          -> {"network", "genesis", "open"}   open = the service registers now
  POST /register  {"hotkey", "signature"}            signature = the hotkey signing
                  "incentium-register:<genesis>:<hotkey>" (proves the caller owns the key)

Limits: one registration per IP every 24 h, a daily total, tier-0 miners only (they declare no
tier). After the launch period anyone registers directly on chain, and the service answers 409.

Invite mode (--invites FILE, used on mainnet): the operator approves in advance by handing out
single-use invite codes (scripts/invites.py). The request then also carries {"invite": "ICT-…"}:
  * a valid, unused code: registered at once (only the daily total applies, not the per-IP rule,
    so a household with two computers and two codes is fine);
  * a wrong code: 403, and more than 10 wrong codes from one IP in 24 h: 429;
  * no code: 202, the request waits in the book for approval by hand:
      python scripts/register_service.py approve <hotkey> --url ... --operator ...

  python scripts/register_service.py --url ws://127.0.0.1:9954 --port 8202
  python scripts/register_service.py --network mainnet --url ws://127.0.0.1:9944 --port 8203 \
      --operator ~/incentium-mainnet/secrets/registrar.json --invites ~/incentium-mainnet/invites.json
Behind Caddy:  register.incentium.org { reverse_proxy 127.0.0.1:8202 }
               register-mainnet.incentium.org { reverse_proxy 127.0.0.1:8203 }
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Callable

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "neuron"))

from faucet import DAY, Limits, client_ip  # noqa: E402
from invites import InviteBook  # noqa: E402
from incentium_neuron.addr import pubkey  # noqa: E402
from incentium_neuron.setup_miner import registration_message  # noqa: E402


class Registrar:
    def __init__(self, genesis: str, register: Callable[[str], int], verify: Callable[[str, bytes, str], bool],
                 is_registered: Callable[[str], bool], is_open: Callable[[], bool], valid_address: Callable[[str], bool],
                 limits: Limits, network: str = "testnet", invites: InviteBook | None = None):
        self.genesis, self.register, self.verify = genesis, register, verify
        self.is_registered, self.is_open, self.valid_address = is_registered, is_open, valid_address
        self.limits, self.network, self.invites = limits, network, invites
        self.lock = threading.Lock()

    def info(self) -> dict:
        return {"network": self.network, "genesis": self.genesis, "open": self.is_open(),
                "invites": self.invites is not None}

    def _daily_total_reached(self) -> bool:
        t = self.limits.now()
        return sum(a for ts, a in self.limits.sent if t - ts < DAY) + 1 > self.limits.per_day_total

    def handle(self, hotkey: str, signature: str, ip: str, invite: str = "",
               contact: dict | None = None) -> tuple[int, dict]:
        if not hotkey or len(hotkey) > 64 or not self.valid_address(hotkey):
            return 400, {"error": "That is not a valid Incentium address."}
        if not self.verify(hotkey, registration_message(self.genesis, hotkey), signature or ""):
            return 403, {"error": "The signature does not match the hotkey."}
        if not self.is_open():
            return 409, {"error": "The launch period is over: register directly on chain."}
        if self.invites is not None:
            return self._handle_invite(hotkey, ip, (invite or "").strip(), contact or {})
        with self.lock:
            if self.is_registered(hotkey):
                return 200, {"hotkey": hotkey, "already": True}
            err = self.limits.check(pubkey(hotkey), ip, 1)
            if err:
                return 429, {"error": err}
            try:
                block = self.register(hotkey)
            except Exception as e:  # subnet full, node down, ...
                return 503, {"error": f"Registration failed: {e}"}
            self.limits.record(pubkey(hotkey), ip, 1)
        return 200, {"hotkey": hotkey, "block": block}

    def _handle_invite(self, hotkey: str, ip: str, invite: str, contact: dict) -> tuple[int, dict]:
        book = self.invites
        with self.lock:
            if self.is_registered(hotkey):
                book.done(hotkey)
                return 200, {"hotkey": hotkey, "already": True}
            if not invite:
                book.wait(hotkey, contact, ip)
                return 202, {"hotkey": hotkey, "message": "Your request is waiting for approval. "
                             "If you have an invite code, enter it to start at once."}
            err = book.blocked(ip)
            if err:
                return 429, {"error": err}
            err = book.check(invite, hotkey, ip)
            if err:
                return 403, {"error": err}
            if self._daily_total_reached():
                return 429, {"error": "Today's registrations are used up. Your code still works: try again tomorrow."}
            try:
                block = self.register(hotkey)
            except Exception as e:  # subnet full, node down, ...: the code is not used up
                return 503, {"error": f"Registration failed: {e}"}
            book.use(invite, hotkey)
            self.limits.record(pubkey(hotkey), ip, 1)
        return 200, {"hotkey": hotkey, "block": block}


def make_handler(r: Registrar):
    class H(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def _send(self, code, obj):
            body = json.dumps(obj).encode()
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            if self.path == "/":
                return self._send(200, r.info())
            self._send(404, {"error": "not found"})

        def do_POST(self):
            if self.path != "/register":
                return self._send(404, {"error": "not found"})
            try:
                n = int(self.headers.get("Content-Length", "0"))
                d = json.loads(self.rfile.read(min(n, 4096)))
                hotkey, sig = str(d.get("hotkey", "")).strip(), str(d.get("signature", "")).strip()
                invite = str(d.get("invite", "") or "")[:40]
                contact = d.get("contact") if isinstance(d.get("contact"), dict) else {}
            except (ValueError, AttributeError):
                return self._send(400, {"error": "bad request"})
            code, body = r.handle(hotkey, sig, client_ip(self), invite, contact)
            print(f"register {hotkey} from {client_ip(self)}: {code}", flush=True)
            self._send(code, body)

    return H


def main():
    from substrateinterface import Keypair, SubstrateInterface
    from substrateinterface.utils.ss58 import ss58_decode

    sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "neuron"))
    from incentium_neuron.tasks import sr25519_verify

    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", nargs="?", default="serve", choices=["serve", "approve"],
                    help="serve (default), or approve: register one waiting hotkey by hand")
    ap.add_argument("hotkey", nargs="?", help="for approve: the hotkey to register")
    ap.add_argument("--invites", help="invite book (scripts/invites.py): invite mode, for mainnet")
    ap.add_argument("--url", default="ws://127.0.0.1:9954")
    ap.add_argument("--port", type=int, default=8202)
    ap.add_argument("--operator", default="~/incentium-testnet/secrets/operator.json")
    ap.add_argument("--daily-total", type=int, default=50, help="registrations per 24 h for everyone together")
    ap.add_argument("--state", default="~/.incentium/register-state.json")
    ap.add_argument("--network", default="testnet")
    a = ap.parse_args()
    op = Keypair.create_from_mnemonic(json.load(open(os.path.expanduser(a.operator)))["secretPhrase"])
    conn = {"s": SubstrateInterface(url=a.url)}
    send_lock = threading.Lock()

    def q(module, name, params=None):
        for attempt in (1, 2):
            try:
                return conn["s"].query(module, name, params or []).value
            except (BrokenPipeError, ConnectionError, OSError):
                if attempt == 2:
                    raise
                conn["s"] = SubstrateInterface(url=a.url)

    def register(hotkey: str) -> int:
        with send_lock:
            s = conn["s"]
            call = s.compose_call("Registry", "register_neuron", {"netuid": 0, "hotkey": hotkey})
            r = s.submit_extrinsic(s.create_signed_extrinsic(call=call, keypair=op), wait_for_inclusion=True)
            if not r.is_success:
                raise RuntimeError(str(r.error_message))
            return s.get_block_number(r.block_hash)

    def is_open() -> bool:
        until = q("Registry", "BootstrapUntil")
        return bool(until) and conn["s"].get_block_number(None) < until

    def same_key(x: str, y: str) -> bool:
        try:
            return ss58_decode(x) == ss58_decode(y)
        except Exception:
            return False

    def valid(addr: str) -> bool:
        try:
            ss58_decode(addr)  # any SS58 format
            return True
        except Exception:
            return False

    allowed = q("Registry", "BootstrapOperator")
    if allowed and not same_key(allowed, op.ss58_address):
        raise SystemExit(f"{op.ss58_address} is not the account allowed to register in the launch period "
                         f"({allowed}). See docs/INVITES.md, step 1.")
    book = InviteBook(os.path.expanduser(a.invites)) if a.invites else None
    if a.cmd == "approve":
        if not a.hotkey or not valid(a.hotkey):
            raise SystemExit("give the hotkey to approve, e.g. approve 5F...")
        if not is_open():
            raise SystemExit("the launch period is over: anyone registers directly on chain")
        if q("Registry", "NeuronUid", [0, a.hotkey]) is not None:
            print("already registered")
        else:
            print(f"registered {a.hotkey} in block {register(a.hotkey)}")
        if book:
            book.done(a.hotkey)
        return
    genesis = conn["s"].get_block_hash(0)
    reg = Registrar(genesis, register, sr25519_verify, lambda hk: q("Registry", "NeuronUid", [0, hk]) is not None,
                    is_open, valid, Limits(os.path.expanduser(a.state), a.daily_total), a.network, book)
    print(f"registration service for {a.network} (genesis {genesis}), operator {op.ss58_address}"
          + (f", invite book {a.invites}" if book else ""), flush=True)
    ThreadingHTTPServer(("127.0.0.1", a.port), make_handler(reg)).serve_forever()


if __name__ == "__main__":
    main()
