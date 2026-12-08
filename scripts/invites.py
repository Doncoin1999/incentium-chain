"""Invite codes for SN0 miners in the launch period: the operator approves in advance.

Until the launch period ends (1 January 2027) only the launch operator can register neurons.
Instead of approving each miner by hand, the operator makes single-use invite codes and hands
them out. A miner who enters a valid code is registered at once by the registration service
(scripts/register_service.py --invites ...). Requests without a code wait in a list that the
operator can approve by hand (register_service.py approve <hotkey>).

  python scripts/invites.py --book ~/incentium-mainnet/invites.json new 10 --note "Bergen meetup"
  python scripts/invites.py --book ~/incentium-mainnet/invites.json list
  python scripts/invites.py --book ~/incentium-mainnet/invites.json revoke ICT-7K3M-Q9TD
  python scripts/invites.py --book ~/incentium-mainnet/invites.json pending

The book keeps only a SHA-256 of each code, so reading the file does not reveal unused codes.
Each code registers one miner; a code bound to a hotkey stays valid for that hotkey only, so a
miner that retries after a network error is not refused.
"""
from __future__ import annotations

import argparse
import contextlib
import fcntl
import hashlib
import json
import os
import secrets
import threading
import time
from typing import Callable

DAY = 24 * 3600
ALPHABET = "23456789ABCDEFGHJKMNPQRSTUVWXYZ"  # no 0/O, 1/I/L: easy to read out and type
PREFIX = "ICT"


def normalise(code: str) -> str:
    """'ict 7k3m-q9td' -> 'ICT-7K3M-Q9TD'. Anything that is not a well-formed code -> ''."""
    raw = "".join(ch for ch in str(code).upper() if ch.isalnum())
    if raw.startswith(PREFIX):
        raw = raw[len(PREFIX):]
    if len(raw) != 8 or any(ch not in ALPHABET for ch in raw):
        return ""
    return f"{PREFIX}-{raw[:4]}-{raw[4:]}"


def digest(code: str) -> str:
    return hashlib.sha256(normalise(code).encode()).hexdigest()


def new_code() -> str:
    """8 characters from 31: about 40 bits, far beyond what the attempt limit lets anyone guess."""
    raw = "".join(secrets.choice(ALPHABET) for _ in range(8))
    return f"{PREFIX}-{raw[:4]}-{raw[4:]}"


class InviteBook:
    """Codes, failed attempts and waiting requests, in one JSON file that survives restarts."""

    def __init__(self, path: str | None, now: Callable[[], float] = time.time, max_failures_per_day: int = 10):
        self.path, self.now, self.max_failures = path, now, max_failures_per_day
        self.lock = threading.RLock()
        self.data = {"codes": {}, "failures": {}, "pending": {}}
        self._reload()

    def _reload(self):
        """Read the file again: the operator adds codes with this script while the registration
        service runs, so the service must never work from (or write back) an old copy."""
        if self.path and os.path.exists(self.path):
            with open(self.path) as f:
                self.data = {"codes": {}, "failures": {}, "pending": {}, **json.load(f)}

    @contextlib.contextmanager
    def _locked(self):
        """One writer at a time, across processes (the service and this script) and threads."""
        with self.lock:
            if not self.path:
                yield
                return
            with open(self.path + ".lock", "a") as lf:
                fcntl.flock(lf, fcntl.LOCK_EX)
                try:
                    self._reload()
                    yield
                finally:
                    fcntl.flock(lf, fcntl.LOCK_UN)

    # -- storage
    def save(self):
        if not self.path:
            return
        tmp = self.path + ".tmp"
        with os.fdopen(os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as f:
            json.dump(self.data, f, indent=1)
        os.replace(tmp, self.path)

    # -- the operator
    def create(self, n: int, note: str = "") -> list[str]:
        with self._locked():
            out = []
            while len(out) < n:
                c = new_code()
                if digest(c) in self.data["codes"]:
                    continue
                self.data["codes"][digest(c)] = {"hint": c[-4:], "note": note[:200], "created": int(self.now()),
                                                 "hotkey": None, "used": None, "revoked": False}
                out.append(c)
            self.save()
            return out

    def revoke(self, code: str) -> bool:
        with self._locked():
            e = self.data["codes"].get(digest(code))
            if not e or e["hotkey"]:
                return False
            e["revoked"] = True
            self.save()
            return True

    def rows(self) -> list[dict]:
        return sorted(self.data["codes"].values(), key=lambda e: e["created"])

    # -- the registration service
    def blocked(self, ip: str) -> str | None:
        """Too many wrong codes from this address in the last 24 h."""
        with self._locked():
            pass
        t = self.now()
        recent = [x for x in self.data["failures"].get(ip, []) if t - x < DAY]
        if len(recent) >= self.max_failures:
            return "Too many wrong invite codes from your network today. Try again tomorrow."
        return None

    def check(self, code: str, hotkey: str, ip: str) -> str | None:
        """None if `code` may register `hotkey`; otherwise the reason (and the failure counts)."""
        with self._locked():
            e = self.data["codes"].get(digest(code)) if normalise(code) else None
            if e and not e["revoked"] and e["hotkey"] in (None, hotkey):
                return None
            t = self.now()
            self.data["failures"][ip] = [x for x in self.data["failures"].get(ip, []) if t - x < DAY] + [t]
            self.save()
            if e and e["revoked"]:
                return "This invite code has been withdrawn."
            if e:
                return "This invite code has already been used."
            return "That invite code is not valid. Check it and try again."

    def use(self, code: str, hotkey: str) -> None:
        with self._locked():
            e = self.data["codes"][digest(code)]
            e["hotkey"], e["used"] = hotkey, int(self.now())
            self.data["pending"].pop(hotkey, None)
            self.save()

    def wait(self, hotkey: str, contact: dict, ip: str) -> None:
        """Keep a request without a code for the operator to approve by hand."""
        with self._locked():
            c = {k: str(contact.get(k, ""))[:n] for k, n in (("name", 100), ("email", 200), ("note", 500))}
            self.data["pending"][hotkey] = {**c, "ip": ip, "at": int(self.now())}
            # Bounded: the oldest requests go first if someone floods the list.
            if len(self.data["pending"]) > 1000:
                oldest = sorted(self.data["pending"], key=lambda h: self.data["pending"][h]["at"])
                for h in oldest[:len(self.data["pending"]) - 1000]:
                    del self.data["pending"][h]
            self.save()

    def done(self, hotkey: str) -> None:
        with self._locked():
            if self.data["pending"].pop(hotkey, None) is not None:
                self.save()


def main():
    ap = argparse.ArgumentParser(description="Invite codes for SN0 miners in the launch period")
    ap.add_argument("--book", default="~/incentium-mainnet/invites.json")
    sub = ap.add_subparsers(dest="cmd", required=True)
    n = sub.add_parser("new", help="make invite codes")
    n.add_argument("count", type=int)
    n.add_argument("--note", default="", help="who the codes are for (kept in the book)")
    sub.add_parser("list", help="all codes: unused, used (by which hotkey) or withdrawn")
    r = sub.add_parser("revoke", help="withdraw an unused code")
    r.add_argument("code")
    sub.add_parser("pending", help="requests without a code, waiting for approval by hand")
    a = ap.parse_args()
    book = InviteBook(os.path.expanduser(a.book))
    if a.cmd == "new":
        if not 1 <= a.count <= 500:
            raise SystemExit("make between 1 and 500 codes at a time")
        codes = book.create(a.count, a.note)
        print("\n".join(codes))
        print(f"\n{len(codes)} new codes. They are shown only now: the book keeps a hash of each.")
    elif a.cmd == "list":
        for e in book.rows():
            when = time.strftime("%Y-%m-%d", time.localtime(e["created"]))
            state = ("withdrawn" if e["revoked"] else f"used by {e['hotkey']}" if e["hotkey"] else "unused")
            print(f"…{e['hint']}  {when}  {state:58}  {e['note']}")
        used = sum(1 for e in book.rows() if e["hotkey"])
        print(f"\n{len(book.rows())} codes, {used} used")
    elif a.cmd == "revoke":
        print("withdrawn" if book.revoke(a.code) else "no unused code like that")
    else:
        for hk, p in sorted(book.data["pending"].items(), key=lambda x: x[1]["at"]):
            when = time.strftime("%Y-%m-%d %H:%M", time.localtime(p["at"]))
            print(f"{when}  {hk}  {p['name']} <{p['email']}>  {p['note']}")
        print(f"\n{len(book.data['pending'])} waiting. Approve one with: "
              "python scripts/register_service.py approve <hotkey> (see docs/INVITES.md)")


if __name__ == "__main__":
    main()
