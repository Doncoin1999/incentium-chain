"""Manage the SN0 validator hotkey that install-operator.sh created on this server.

The hotkey signs its own stake, so these steps run here, with the key file the installer wrote.
Your main wallet (stash, coldkey) is never needed on the server.

  PY=~/incentium-operator/venv/bin/python
  $PY ~/incentium-operator/src/scripts/sn0_hotkey.py mainnet status
  $PY ~/incentium-operator/src/scripts/sn0_hotkey.py mainnet stake 1000      # stake 1,000 ICT
  $PY ~/incentium-operator/src/scripts/sn0_hotkey.py mainnet unstake 200     # start unbonding 200 ICT
  $PY ~/incentium-operator/src/scripts/sn0_hotkey.py mainnet withdraw        # take back what has unbonded
  $PY ~/incentium-operator/src/scripts/sn0_hotkey.py mainnet claim           # release unlocked launch rewards
  $PY ~/incentium-operator/src/scripts/sn0_hotkey.py mainnet send 50 5Gx...  # send free ICT to your wallet

Options: --key-file (default ~/incentium-operator/sn0-hotkey-<net>.json) and --url (default
ws://127.0.0.1:9944, the node the installer set up). Every call that moves ICT asks before it signs;
add --yes to skip the question.
"""
import argparse
import json
import os
import sys
from decimal import Decimal, InvalidOperation

UNIT = 10**9
SS58_FORMAT = 42


def ict(v) -> str:
    return f"{Decimal(int(v or 0)) / UNIT:,.4f} ICT"


def to_planck(text: str) -> int:
    try:
        v = Decimal(text)
    except InvalidOperation:
        sys.exit(f"not an amount: {text}")
    if v <= 0:
        sys.exit("the amount must be more than 0")
    return int(v * UNIT)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("net", choices=["mainnet", "testnet"])
    ap.add_argument("cmd", choices=["status", "stake", "unstake", "withdraw", "claim", "send"])
    ap.add_argument("amount", nargs="?")
    ap.add_argument("to", nargs="?")
    ap.add_argument("--key-file")
    ap.add_argument("--url", default="ws://127.0.0.1:9944")
    ap.add_argument("--yes", action="store_true")
    a = ap.parse_args()

    from substrateinterface import Keypair, SubstrateInterface

    path = os.path.expanduser(a.key_file or f"~/incentium-operator/sn0-hotkey-{a.net}.json")
    if not os.path.exists(path):
        sys.exit(f"no hotkey at {path}: run install-operator.sh {a.net} --sn0-validator first")
    kp = Keypair.create_from_mnemonic(json.load(open(path))["secretPhrase"], ss58_format=SS58_FORMAT)
    s = SubstrateInterface(url=a.url, ss58_format=SS58_FORMAT)
    me = kp.ss58_address

    def show():
        acct = s.query("System", "Account", [me]).value["data"]
        uid = s.query("Registry", "NeuronUid", [0, me]).value
        print(f"hotkey     {me}")
        print(f"SN0 uid    {uid if uid is not None else 'not registered yet'}")
        print(f"free       {ict(acct['free'])}")
        print(f"staked     {ict(s.query('Consensus', 'Stake', [me]).value)}")
        locked = s.query("Consensus", "LaunchLocked", [me]).value or 0
        if locked:
            claimed = s.query("Consensus", "LaunchClaimed", [me]).value or 0
            print(f"launch vault {ict(locked)} locked, {ict(claimed)} claimed so far")

    def submit(fn, params, what):
        print(what)
        if not a.yes and input("Sign and send? [y/N] ").strip().lower() not in ("y", "yes"):
            sys.exit("cancelled")
        call = s.compose_call(call_module=fn[0], call_function=fn[1], call_params=params)
        r = s.submit_extrinsic(s.create_signed_extrinsic(call=call, keypair=kp), wait_for_inclusion=True)
        if not r.is_success:
            sys.exit(f"failed: {r.error_message}")
        print(f"done in block {r.block_hash}")

    if a.cmd == "status":
        show()
        return
    if a.cmd in ("stake", "unstake"):
        if not a.amount:
            sys.exit(f"how much? e.g. {a.cmd} 1000")
        n = to_planck(a.amount)
        verb = "Stake" if a.cmd == "stake" else "Unstake (free after the unbonding period)"
        submit(("Consensus", a.cmd), {"amount": n}, f"{verb} {ict(n)} on SN0 hotkey {me}")
    elif a.cmd == "withdraw":
        submit(("Consensus", "withdraw_unstaked"), {}, f"Withdraw unbonded stake to {me}")
    elif a.cmd == "claim":
        submit(("Consensus", "claim_launch_rewards"), {}, f"Release unlocked launch rewards to {me}")
    elif a.cmd == "send":
        if not a.amount or not a.to:
            sys.exit("usage: send <ICT> <address>")
        n = to_planck(a.amount)
        submit(("Balances", "transfer_keep_alive"), {"dest": a.to, "value": n}, f"Send {ict(n)} from {me} to {a.to}")
    show()


if __name__ == "__main__":
    main()
