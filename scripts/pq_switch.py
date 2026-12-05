#!/usr/bin/env python3
"""Switch post-quantum transactions on or off (runtime 20, pallet PqAccounts).

During the launch period the sudo key can do it directly:

    python3 scripts/pq_switch.py --url ws://127.0.0.1:9960 \
        --key-file ~/incentium-testnet/secrets/operator.json on

After the launch period only a root-track referendum can. Then this script prints the call to
put in the referendum's preimage instead of sending anything:

    python3 scripts/pq_switch.py --url wss://rpc.incentium.org --referendum on

`status` only reads the switch:

    python3 scripts/pq_switch.py --url wss://rpc.incentium.org status

Needs: pip install substrate-interface
"""
import argparse
import getpass
import hashlib
import json
import os
import sys

from substrateinterface import Keypair, SubstrateInterface


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("action", choices=["on", "off", "status"])
    ap.add_argument("--url", required=True, help="node RPC, e.g. ws://127.0.0.1:9960")
    ap.add_argument("--key", help="sudo secret (phrase or //Alice); omit both to be asked")
    ap.add_argument("--key-file", help="sudo key: phrase or JSON with secretPhrase")
    ap.add_argument("--referendum", action="store_true",
                    help="print the call (hex) for a root-track referendum instead of using sudo")
    ap.add_argument("--yes", action="store_true", help="do not ask for confirmation")
    a = ap.parse_args()

    s = SubstrateInterface(url=a.url)
    v = s.rpc_request("state_getRuntimeVersion", [])["result"]
    chain = s.rpc_request("system_chain", [])["result"]
    if s.get_metadata_module("PqAccounts") is None:
        sys.exit(f"{chain} runs runtime {v['specVersion']}, which has no PqAccounts pallet (needs runtime 20).")
    enabled = bool(s.query("PqAccounts", "Enabled").value)
    print(f"Chain:   {chain}, runtime {v['specVersion']}")
    print(f"Now:     post-quantum transactions are {'ON' if enabled else 'OFF'}")
    if a.action == "status":
        return
    want = a.action == "on"
    if want == enabled:
        print("Nothing to do.")
        return

    call = s.compose_call("PqAccounts", "set_enabled", {"enabled": want})
    if a.referendum:
        print("Root-track referendum call (note this preimage, then submit the referendum on the Root track):")
        print(f"  call data: {call.data.to_hex()}")
        data = bytes(call.data.data)
        print(f"  call hash: 0x{hashlib.blake2b(data, digest_size=32).hexdigest()}  ({len(data)} bytes)")
        return

    if a.key_file:
        text = open(os.path.expanduser(a.key_file)).read().strip()
        suri = json.loads(text)["secretPhrase"] if text.startswith("{") else text
    else:
        suri = a.key or getpass.getpass("Sudo account secret phrase or URI (not shown): ")
    kp = Keypair.create_from_uri(suri.strip())
    sudo_key = s.query("Sudo", "Key").value
    if sudo_key is None:
        sys.exit("This chain has no sudo key any more: use --referendum.")
    if kp.ss58_address != sudo_key:
        sys.exit(f"That key ({kp.ss58_address}) is not the sudo key ({sudo_key}). Nothing sent.")
    if not a.yes and input(f"Switch post-quantum transactions {a.action.upper()} on {chain}? Type 'yes': ").strip() != "yes":
        sys.exit("Cancelled. Nothing sent.")
    xt = s.create_signed_extrinsic(call=s.compose_call("Sudo", "sudo", {"call": call}), keypair=kp)
    r = s.submit_extrinsic(xt, wait_for_inclusion=True)
    if not r.is_success:
        sys.exit(f"Extrinsic failed: {r.error_message}")
    events = [(e.value["module_id"], e.value["event_id"], e.value["attributes"]) for e in r.triggered_events]
    sudid = [attrs for mod, ev, attrs in events if mod == "Sudo" and ev == "Sudid"]
    if sudid and "Err" in str(sudid[0]):
        sys.exit(f"Sudo call failed: {sudid[0]}")
    now = bool(s.query("PqAccounts", "Enabled").value)
    print(f"Done:    post-quantum transactions are {'ON' if now else 'OFF'} (block {r.block_hash})")
    sys.exit(0 if now == want else 1)


if __name__ == "__main__":
    main()
