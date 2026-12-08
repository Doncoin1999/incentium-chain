"""Give miner registration in the launch period its own key, so the always-on registration
service never holds the sudo key.

In the launch period `Registry.register_neuron` accepts only `Registry.BootstrapOperator`, which
genesis set to the operator account, the same account that holds sudo. The invite service
(register_service.py --invites) signs a registration for every invite code, so it must run online
with the key that is allowed to register. This script makes a separate registrar key and builds
the one sudo call that points `BootstrapOperator` at it:

    sudo.sudo(system.set_storage([(Registry.BootstrapOperator, <registrar account>)]))

What the registrar key can do: register SN0 neurons for free and end the launch period early
(`end_bootstrap`), nothing else. It holds no ICT beyond fees. Sudo stays with the operator and
off the service's server. Undo: run this again with --account <operator address>.

  # 1. make the key (on the server that will run the service)
  python scripts/set_registrar.py keygen ~/incentium-mainnet/secrets/registrar.json
  # 2. the call, for polkadot.js (Developer > Extrinsics > Decode) signed by the sudo account
  python scripts/set_registrar.py call --url wss://rpc.incentium.org --account 5...registrar
  #    or submit it here with the sudo key (on server A)
  python scripts/set_registrar.py call --url ws://127.0.0.1:9944 --account 5... \\
      --submit --sudo ~/incentium-mainnet/secrets/operator.json
  # 3. check
  python scripts/set_registrar.py show --url wss://rpc.incentium.org
"""
from __future__ import annotations

import argparse
import json
import os
import sys


def keygen(path: str) -> str:
    from substrateinterface import Keypair

    path = os.path.expanduser(path)
    if os.path.exists(path):
        return json.load(open(path))["ss58Address"]
    os.makedirs(os.path.dirname(path), exist_ok=True)
    phrase = Keypair.generate_mnemonic()
    kp = Keypair.create_from_mnemonic(phrase, ss58_format=42)
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as f:
        json.dump({"secretPhrase": phrase, "ss58Address": kp.ss58_address}, f)
    return kp.ss58_address


def set_storage_item(s, account: str) -> tuple[str, str]:
    """(storage key, SCALE value) that sets Registry.BootstrapOperator to `account`."""
    from substrateinterface.utils.ss58 import ss58_decode

    key = s.create_storage_key("Registry", "BootstrapOperator").to_hex()
    return key, "0x" + ss58_decode(account)


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    k = sub.add_parser("keygen")
    k.add_argument("path")
    c = sub.add_parser("call")
    c.add_argument("--url", required=True)
    c.add_argument("--account", required=True, help="the registrar address (or the operator, to undo)")
    c.add_argument("--submit", action="store_true", help="sign and send with --sudo instead of printing")
    c.add_argument("--sudo", default="~/incentium-mainnet/secrets/operator.json")
    s_ = sub.add_parser("show")
    s_.add_argument("--url", required=True)
    a = ap.parse_args()
    if a.cmd == "keygen":
        print(keygen(a.path))
        return

    from substrateinterface import Keypair, SubstrateInterface

    s = SubstrateInterface(url=a.url)
    now = s.query("Registry", "BootstrapOperator").value
    until = s.query("Registry", "BootstrapUntil").value or 0
    block = s.get_block_number(None)
    if a.cmd == "show":
        print(json.dumps({"bootstrap_operator": now, "bootstrap_until": until, "block": block,
                          "launch_period": block < until}, indent=1))
        return
    if block >= until:
        sys.exit("the launch period is over: registration is open to everyone, nothing to change")
    key, value = set_storage_item(s, a.account)
    inner = s.compose_call("System", "set_storage", {"items": [[key, value]]})
    call = s.compose_call("Sudo", "sudo", {"call": inner})
    print(f"BootstrapOperator now: {now}\nnew:                   {a.account}")
    if not a.submit:
        print(f"\nsudo call data (polkadot.js: Developer > Extrinsics > Decode, sign with the sudo account):\n{call.data}")
        return
    kp = Keypair.create_from_mnemonic(json.load(open(os.path.expanduser(a.sudo)))["secretPhrase"])
    r = s.submit_extrinsic(s.create_signed_extrinsic(call=call, keypair=kp), wait_for_inclusion=True)
    if not r.is_success:
        sys.exit(f"failed: {r.error_message}")
    after = s.query("Registry", "BootstrapOperator").value
    print(f"done in block {s.get_block_number(r.block_hash)}; BootstrapOperator is now {after}")
    from substrateinterface.utils.ss58 import ss58_decode

    if ss58_decode(after) != ss58_decode(a.account):
        sys.exit("WARNING: the stored value is not the requested account; check before going on")


if __name__ == "__main__":
    main()
