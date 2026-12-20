"""Explorer tests without a node: classification, vault schedule, snapshot + API on a temp database.

  cd explorer && python -m pytest -q
"""
import json
import threading
import urllib.request

import pytest

from indexer import api, common, db, indexer

M = 30 * common.DAY
PROTO = common.protocol_accounts()
BY = {v: k for k, v in PROTO.items()}
CTX = indexer.context(BY)
ALICE = "5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY"
BOB = "5FHneW46xGXgs5mUiveU4sbTyGBzmstUspZC92UhjJM694ty"


def test_launch_unlock_matches_runtime():
    # same points as primitives/ict-economics/src/registry.rs launch_tests
    assert common.launch_unlocked_ppm(2 * M - 1) == 0
    assert common.launch_unlocked_ppm(2 * M) == 100_000      # 2 months after the launch period
    assert common.launch_unlocked_ppm(4 * M) == 200_000
    assert common.launch_unlocked_ppm(20 * M) == 1_000_000   # 20 months after the launch period
    assert common.launch_unlocked_ppm(40 * M) == 1_000_000


def test_vault_schedule():
    v = common.vault_schedule(1_000 * common.UNIT, 0, 648_000, 648_000 + 2 * M)
    assert v["claimable"] == 100 * common.UNIT
    assert v["releases"][0]["block"] == 648_000 + 2 * M
    assert v["releases"][-1]["block"] == 648_000 + 20 * M
    assert v["releases"][-1]["unlocked"] == 1_000 * common.UNIT
    assert common.vault_schedule(1_000, 0, 648_000, 100)["claimable"] == 0


def test_protocol_accounts_are_pallet_accounts():
    from substrateinterface.utils.ss58 import ss58_decode
    raw = bytes.fromhex(ss58_decode(BY["Launch vault"]))
    assert raw == b"modlict/lnch" + b"\0" * 20


def test_normalize_address_any_prefix():
    from substrateinterface.utils.ss58 import ss58_decode, ss58_encode
    polkadot_style = ss58_encode(ss58_decode(ALICE), 0)
    assert common.normalize_address(polkadot_style) == ALICE
    assert common.normalize_address("0x" + ss58_decode(ALICE)) == ALICE
    assert common.normalize_address("nonsense") is None


def T(frm, to, amt):
    return indexer.classify("Balances", "Transfer", {"from": frm, "to": to, "amount": amt}, PROTO, CTX)


def test_classify_transfers():
    assert T(ALICE, BOB, 5) == [(ALICE, "transfer", "Transfer out", BOB, -5, None), (BOB, "transfer", "Transfer in", ALICE, 5, None)]
    r = T(BY["Subnet pot"], ALICE, 7)
    assert r[0] == (ALICE, "reward", "Reward paid", BY["Subnet pot"], 7, None)
    assert T(BY["Subnet pot"], BY["Launch vault"], 9) == []
    assert T(ALICE, CTX["stake"], 100)[0][1:3] == ("stake", "Staked")
    assert T(BY["Launch vault"], ALICE, 3)[0][1:3] == ("vault", "Claimed from launch vault")
    locked = indexer.classify("Consensus", "LaunchRewardLocked", {"who": ALICE, "amount": 21}, PROTO, CTX)
    assert locked == [(ALICE, "reward", "Reward locked in launch vault", BY["Launch vault"], 21, "locked")]


def test_bond_return_vs_pool_payout():
    ctx = dict(CTX, work_withdrawn={ALICE})
    r = indexer.classify("Balances", "Transfer", {"from": CTX["work"], "to": ALICE, "amount": 4}, PROTO, ctx)
    assert r[0][2] == "Work bond returned"
    r = indexer.classify("Balances", "Transfer", {"from": CTX["work"], "to": BOB, "amount": 4}, PROTO, ctx)
    assert r[0][2] == "Pool payout"


@pytest.fixture
def database(tmp_path):
    path = str(tmp_path / "x.db")
    con = db.connect(path)
    U = common.UNIT
    db.set_meta(con, "genesis_ts", 1_795_000_000)
    for n in (1, 2):
        indexer.store_block(con, {"n": n, "hash": f"0x{n:064x}", "ts": 1_795_000_000 + 12 * n, "author": None, "n_extrinsics": 1,
                                  "events": [{"idx": 0, "extrinsic": None, "module": "Balances", "name": "Transfer",
                                              "attributes": {"from": BY["Subnet pot"], "to": ALICE, "amount": 25 * U}},
                                             {"idx": 1, "extrinsic": None, "module": "Consensus", "name": "LaunchRewardLocked",
                                              "attributes": {"who": ALICE, "amount": 75 * U}}]}, PROTO, CTX)
    snap = {"accounts": {ALICE: (50 * U, 0), BOB: (3 * U, 0), BY["Launch vault"]: (150 * U, 0), BY["Development fund"]: (20 * U, 0),
                         CTX["stake"]: (10 * U, 0)},
            "stake": {ALICE: 10 * U}, "unstaking": {}, "bond": {}, "unbonding": {}, "vault_locked": {ALICE: 150 * U},
            "vault_claimed": {}, "neurons": {ALICE: 0, BOB: 1}, "tiers": {}, "issued": 233 * U,
            "bootstrap_until": 648_000, "operator": BOB}
    indexer.store_snapshot(con, 2, snap, PROTO, {})
    db.set_meta(con, "heads", {"best": 3, "finalized": 2, "at": 0})
    db.set_meta(con, "next_block", 3)
    con.commit()
    api.DB_PATH = path
    return path


def test_snapshot_counts_held_ict_with_owner(database):
    c = api.con()
    res = api.accounts(c, "holders", 0, 100)
    top = res["rows"][0]
    assert top["addr"] == ALICE and top["role"] == "validator"
    assert int(top["total"]) == (50 + 10 + 150) * common.UNIT   # free + stake + vault
    assert res["rows"][1]["label"] == "Launch operator"
    proto = api.accounts(c, "protocol", 0, 100)["rows"]
    assert {r["label"] for r in proto} >= {"Launch vault", "Development fund"}
    s = api.stats(c)
    assert s["vault"] == str(150 * common.UNIT) and s["validators"] == 1 and s["miners"] == 1
    end = 1 + -(-(common.LAUNCH_ENDS_AT - 1_795_000_000) // 12)      # first block on or after 1 Jan 2027
    assert s["launch"]["in_launch"] and s["launch"]["until_block"] == end and s["launch"]["days"] == 43


def test_account_and_events(database):
    c = api.con()
    a = api.account(c, ALICE)
    assert a["rank"] == 1 and a["vault_schedule"]["claimable"] == "0" and a["vault_schedule"]["growing"]
    end = 1 + -(-(common.LAUNCH_ENDS_AT - 1_795_000_000) // 12)
    assert a["vault_schedule"]["releases"][0]["at"] == 1_795_000_000 + (end + 2 * M - 1) * 12
    ev = api.account_events(c, ALICE, "reward", 0, 10)
    assert ev["count"] == 4 and ev["rows"][0]["block"] == 2
    assert api.account(c, "5CiPPseXPECbkjWCa6MnjNokrgYjMqmKndv2rSnekmSK2DjL")["known"] is False
    assert api.search(c, "#2") == {"type": "block", "id": "2"}
    assert api.search(c, ALICE)["type"] == "account"
    assert "25.000000000" in api.to_csv(ev["rows"], ["block", "amount"])


def test_http_server(database):
    from http.server import ThreadingHTTPServer
    srv = ThreadingHTTPServer(("127.0.0.1", 0), api.Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{srv.server_address[1]}"
    try:
        acc = json.load(urllib.request.urlopen(f"{base}/api/accounts?limit=5"))
        assert acc["rows"][0]["addr"] == ALICE
        blk = json.load(urllib.request.urlopen(f"{base}/api/block/1"))
        assert len(blk["events"]) == 2
        csv_text = urllib.request.urlopen(f"{base}/api/account/{ALICE}/events?format=csv").read().decode()
        assert csv_text.startswith("block,ts,kind")
    finally:
        srv.shutdown()


def test_launch_end_uses_end_date(tmp_path):
    path = str(tmp_path / "e.db")
    con = db.connect(path)
    g = common.LAUNCH_ENDS_AT - 43 * 86_400          # genesis 43 days before the end date
    db.set_meta(con, "genesis_ts", g)
    end = api.launch_end(con, 648_000, 1_000)
    assert end == 1 + 43 * common.DAY                 # the end date comes before block 648,000
    assert api.launch_end(con, 648_000, 700_000) == 648_000   # past BootstrapUntil: unchanged
    assert api.launch_end(con, 300_000, 1_000) == 300_000     # ended earlier: the chain's block wins


def test_mining_summary(tmp_path):
    """/api/mining: what miners were paid in the last day and week, by declared model."""
    from substrateinterface import Keypair
    path = str(tmp_path / "m.db")
    con = db.connect(path)
    U = common.UNIT
    db.set_meta(con, "genesis_ts", 1_795_000_000)
    m1, m2, m3 = (Keypair.create_from_uri(f"//Miner{i}").ss58_address for i in (1, 2, 3))
    last = 2 * common.DAY                       # two days of blocks; rewards on four of them
    paid = {(10, m1): 40, (common.DAY + 5, m1): 30, (common.DAY + 5, m2): 10, (last, m3): 200}
    for (n, who), amt in paid.items():
        quarter = amt * U // 4
        indexer.store_block(con, {"n": n, "hash": f"0x{n:064x}", "ts": None, "author": None, "n_extrinsics": 0,
                                  "events": [{"idx": 0, "extrinsic": None, "module": "Balances", "name": "Transfer",
                                              "attributes": {"from": BY["Subnet pot"], "to": who, "amount": quarter}},
                                             {"idx": 1, "extrinsic": None, "module": "Consensus", "name": "LaunchRewardLocked",
                                              "attributes": {"who": who, "amount": amt * U - quarter}}]}, PROTO, CTX)
    indexer.store_block(con, {"n": 1, "hash": "0x" + "0" * 63 + "1", "ts": None, "author": None, "n_extrinsics": 0,
                              "events": []}, PROTO, CTX)
    models = {"0": {"name": "Qwen3.5-2B", "g_ppm": 150_000, "status": "Open", "mem_mb": 3000},
              "1": {"name": "Qwen3.5-9B", "g_ppm": 1_000_000, "status": "Proposed", "mem_mb": 8000}}
    snap = {"accounts": {m1: (1, 0), m2: (1, 0), m3: (1, 0)}, "stake": {}, "unstaking": {}, "bond": {}, "unbonding": {},
            "vault_locked": {}, "vault_claimed": {}, "neurons": {m1: 1, m2: 2, m3: 3}, "tiers": {m3: 1},
            "issued": 0, "bootstrap_until": 648_000, "operator": None, "models": models}
    indexer.store_snapshot(con, last, snap, PROTO, {})
    db.set_meta(con, "heads", {"best": last, "finalized": last, "at": 0})
    db.set_meta(con, "next_block", last + 1)
    con.commit()
    api.DB_PATH = path
    r = api.mining(api.con())
    assert r["models"] == models and r["registered"] == {"0": 2, "1": 1} and r["miners_registered"] == 3
    day, week = r["windows"]["1d"], r["windows"]["7d"]
    assert day["from"] == common.DAY + 1 and day["complete"] and day["miners_paid"] == 3
    assert day["paid_total"] == str(240 * U) and day["paid_locked"] == str(240 * U - (30 + 10 + 200) * U // 4)
    assert day["by_model"]["0"] == {"miners": 2, "paid": str(40 * U), "mean": str(20 * U),
                                    "median": str(30 * U), "p90": str(30 * U)}
    assert day["by_model"]["1"]["median"] == str(200 * U)
    assert not week["complete"] and week["days"] == 2.0 and week["by_model"]["0"]["paid"] == str(80 * U)


def test_snapshot_reads_model_list():
    class V:
        def __init__(self, v): self.value = v

    def q(module, item, params=None):
        if item == "Models":
            return [(V(0), V({"name": "0x" + b"Qwen3.5-2B".hex(), "g_ppm": 150_000, "status": {"Open": None},
                              "tolerance_ppm": 1, "weights_hash": "0x00", "mem_mb": 3000, "engine": "0x"}))]
        raise KeyError(item)
    assert indexer.Chain.models(q) == {"0": {"name": "Qwen3.5-2B", "g_ppm": 150_000, "status": "Open", "mem_mb": 3000}}

    def old(module, item, params=None):
        if item == "Models":
            raise KeyError(item)
        return [(V(1), V({"model": "Qwen3.5-9B", "weight_ppm": 1_000_000, "open": False}))]
    assert indexer.Chain.models(old)["1"] == {"name": "Qwen3.5-9B", "g_ppm": 1_000_000, "status": "Closed", "mem_mb": 0}
