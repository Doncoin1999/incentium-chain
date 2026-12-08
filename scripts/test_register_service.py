import hashlib

from faucet import Limits
from register_service import Registrar

from incentium_neuron.setup_miner import registration_message

GEN = "0xabc"


def sign(hotkey, msg):
    return hashlib.sha256(hotkey.encode() + msg).hexdigest()


def verify(hotkey, msg, sig):
    return sign(hotkey, msg) == sig


def make(open_=True, daily=3):
    registered, calls = set(), []

    def register(hk):
        calls.append(hk)
        registered.add(hk)
        return 7

    r = Registrar(GEN, register, verify, lambda hk: hk in registered, lambda: open_,
                  lambda a: a.startswith("5"), Limits(None, daily))
    return r, calls


def req(r, hk, ip, good=True):
    sig = sign(hk if good else "mallory", registration_message(GEN, hk))
    return r.handle(hk, sig, ip)


def test_registers_signed_requests_once_per_ip_and_day():
    r, calls = make()
    assert req(r, "nope", "1.1.1.1")[0] == 400
    assert req(r, "5Alice", "1.1.1.1", good=False)[0] == 403
    assert req(r, "5Alice", "1.1.1.1") == (200, {"hotkey": "5Alice", "block": 7})
    assert req(r, "5Alice", "2.2.2.2") == (200, {"hotkey": "5Alice", "already": True})
    assert req(r, "5Bob", "1.1.1.1")[0] == 429  # same IP within 24 h
    assert req(r, "5Bob", "2.2.2.2")[0] == 200
    assert req(r, "5Carol", "3.3.3.3")[0] == 200
    assert req(r, "5Dave", "4.4.4.4")[0] == 429  # daily total of 3 reached
    assert calls == ["5Alice", "5Bob", "5Carol"]


def test_signature_is_bound_to_the_network():
    r, _ = make()
    other = sign("5Alice", registration_message("0xother", "5Alice"))
    assert r.handle("5Alice", other, "1.1.1.1")[0] == 403


def test_closed_after_the_launch_period():
    r, calls = make(open_=False)
    assert req(r, "5Alice", "1.1.1.1")[0] == 409
    assert calls == []


# ---------------------------------------------------------------- invite mode (mainnet)
from invites import InviteBook, normalise  # noqa: E402


def make_invites(daily=50, fail_on=()):
    registered, calls = set(), []
    clock = {"t": 1_000_000.0}

    def register(hk):
        if hk in fail_on:
            raise RuntimeError("node down")
        calls.append(hk)
        registered.add(hk)
        return 9

    book = InviteBook(None, now=lambda: clock["t"])
    r = Registrar(GEN, register, verify, lambda hk: hk in registered, lambda: True,
                  lambda a: a.startswith("5"), Limits(None, daily, now=lambda: clock["t"]), "mainnet", book)
    return r, book, calls, clock


def ireq(r, hk, ip, invite="", contact=None):
    return r.handle(hk, sign(hk, registration_message(GEN, hk)), ip, invite, contact)


def test_valid_code_registers_at_once_and_only_once():
    r, book, calls, _ = make_invites()
    a, b = book.create(2, "meetup")
    assert ireq(r, "5Alice", "1.1.1.1", a) == (200, {"hotkey": "5Alice", "block": 9})
    # same household, second computer, second code: fine (no per-IP rule for invites)
    assert ireq(r, "5Bob", "1.1.1.1", b.lower().replace("-", " "))[0] == 200
    # a used code does not work for anyone else
    code, body = ireq(r, "5Carol", "2.2.2.2", a)
    assert code == 403 and "already been used" in body["error"]
    # the owner retrying is answered "already"
    assert ireq(r, "5Alice", "1.1.1.1", a) == (200, {"hotkey": "5Alice", "already": True})
    assert calls == ["5Alice", "5Bob"]


def test_no_code_waits_for_approval_by_hand():
    r, book, calls, _ = make_invites()
    code, body = ireq(r, "5Alice", "1.1.1.1", contact={"name": "Alice", "email": "a@example.org"})
    assert code == 202 and "waiting" in body["message"]
    assert book.data["pending"]["5Alice"]["email"] == "a@example.org" and calls == []
    # later she gets a code: registered, and her waiting request is cleared
    c = book.create(1)[0]
    assert ireq(r, "5Alice", "1.1.1.1", c)[0] == 200
    assert "5Alice" not in book.data["pending"]


def test_wrong_codes_are_limited_per_ip():
    r, book, calls, clock = make_invites()
    good = book.create(1)[0]
    for _ in range(10):
        assert ireq(r, "5Mallory", "6.6.6.6", "ICT-2222-2222")[0] == 403
    assert ireq(r, "5Mallory", "6.6.6.6", good)[0] == 429  # blocked even with a good code
    assert ireq(r, "5Alice", "1.1.1.1", good)[0] == 200    # other people are not affected
    clock["t"] += 24 * 3600 + 1
    assert ireq(r, "5Mallory", "6.6.6.6", "ICT-2222-2222")[0] == 403  # a new day


def test_revoked_code_and_failed_registration():
    r, book, calls, _ = make_invites(fail_on={"5Bob"})
    a, b = book.create(2)
    assert book.revoke(a)
    assert ireq(r, "5Alice", "1.1.1.1", a)[0] == 403
    assert ireq(r, "5Bob", "2.2.2.2", b)[0] == 503
    # the code was not used up by the failed attempt
    assert book.data["codes"][__import__("invites").digest(b)]["hotkey"] is None


def test_daily_total_applies_to_codes_too():
    r, book, _, _ = make_invites(daily=1)
    a, b = book.create(2)
    assert ireq(r, "5Alice", "1.1.1.1", a)[0] == 200
    code, body = ireq(r, "5Bob", "2.2.2.2", b)
    assert code == 429 and "still works" in body["error"]


def test_codes_are_stored_hashed_and_normalised(tmp_path):
    p = str(tmp_path / "book.json")
    book = InviteBook(p)
    c = book.create(1, "x")[0]
    text = open(p).read()
    assert c not in text and c[-4:] in text  # only a hint of the last four
    assert normalise("ict7k3mq9td") == "ICT-7K3M-Q9TD" and normalise("ICT-0000-0000") == ""
    assert InviteBook(p).check(c, "5Alice", "1.1.1.1") is None  # survives a restart


# ---------------------------------------------------------------- after the launch period
from register_service import Sponsorship  # noqa: E402


def make_sponsored(cap=3, daily=50, fee=10**9, regs=0, launch=False):
    registered, calls = set(), []
    clock = {"t": 2_000_000.0}
    state = {"launch": launch, "fee": fee, "regs": regs}

    def register(hk):
        calls.append(hk)
        registered.add(hk)
        state["regs"] += 1
        return 11

    book = InviteBook(None, now=lambda: clock["t"])
    sponsor = Sponsorship(None, cap, now=lambda: clock["t"])
    r = Registrar(GEN, register, verify, lambda hk: hk in registered, lambda: state["launch"],
                  lambda a: a.startswith("5"), Limits(None, daily, now=lambda: clock["t"]), "mainnet", book,
                  sponsor, lambda: (state["fee"], state["regs"], 300), 2 * 10**9)
    return r, book, sponsor, calls, clock, state


def test_after_the_launch_period_the_service_pays_for_new_miners_without_a_code():
    r, _, sponsor, calls, _, state = make_sponsored()
    assert r.info()["open"] and not r.info()["launch_period"] and r.info()["sponsored_left"] == 3
    code, body = ireq(r, "5Alice", "1.1.1.1")  # no code needed any more
    assert code == 200 and body["sponsored_left"] == 2
    assert ireq(r, "5Bob", "1.1.1.1")[0] == 429  # one per IP and day
    assert ireq(r, "5Bob", "2.2.2.2")[0] == 200
    assert ireq(r, "5Alice", "1.1.1.1") == (200, {"hotkey": "5Alice", "already": True})
    assert calls == ["5Alice", "5Bob"]


def test_it_never_drives_the_fee_up_or_pays_too_much():
    r, _, _, calls, _, state = make_sponsored(regs=3)
    code, body = ireq(r, "5Alice", "1.1.1.1")
    assert code == 429 and "minutes" in body["error"]  # a 4th registration in the interval would double it
    state["regs"], state["fee"] = 0, 3 * 10**9
    assert ireq(r, "5Alice", "1.1.1.1")[0] == 429  # above the 2 ICT it pays at most
    state["fee"] = 10**9
    assert ireq(r, "5Alice", "1.1.1.1")[0] == 200
    assert calls == ["5Alice"]


def test_the_sponsorship_ends_after_the_cap_and_codes_count_towards_it():
    r, book, sponsor, calls, clock, state = make_sponsored(cap=2, launch=True)
    c = book.create(1)[0]
    assert ireq(r, "5Alice", "1.1.1.1", c)[0] == 200  # launch period, with a code
    assert sponsor.left() == 1
    state["launch"] = False
    assert ireq(r, "5Bob", "2.2.2.2")[0] == 200
    code, body = ireq(r, "5Carol", "3.3.3.3")
    assert code == 410 and "own ICT" in body["error"]
    assert not r.info()["open"] and r.info()["sponsored_left"] == 0
    assert calls == ["5Alice", "5Bob"]


def test_sponsorship_survives_a_restart(tmp_path):
    p = str(tmp_path / "s.json")
    s = Sponsorship(p, 1000)
    s.record("5Alice")
    assert Sponsorship(p, 1000).left() == 999


def test_codes_made_while_the_service_runs_are_seen_and_kept(tmp_path):
    p = str(tmp_path / "book.json")
    service_book = InviteBook(p)                 # the running service
    r = Registrar(GEN, lambda hk: 5, verify, lambda hk: False, lambda: True,
                  lambda a: a.startswith("5"), Limits(None, 50), "mainnet", service_book)
    first = InviteBook(p).create(1)[0]           # the operator, in another process, later
    assert ireq(r, "5Mallory", "6.6.6.6", "ICT-2222-2222")[0] == 403  # the service saves a failure
    second = InviteBook(p).create(1)[0]
    assert ireq(r, "5Alice", "1.1.1.1", first)[0] == 200   # not lost by that save
    assert ireq(r, "5Bob", "2.2.2.2", second)[0] == 200
    assert len(InviteBook(p).rows()) == 2
