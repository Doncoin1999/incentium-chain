"""Show or change the bounties the runtime creates when the launch period ends (pallet launch).

At the end of the launch period (1 January 2027 00:00 UTC on mainnet) the runtime proposes and
approves each planned bounty from the fund, with the curator (a 2-of-3 multisig). Until then
Root (sudo) can change the plan with `launch.set_plan(curator, bounties)`; afterwards it is fixed.

  python scripts/launch_plan.py --url ws://127.0.0.1:9946 show
  python scripts/launch_plan.py --url ws://127.0.0.1:9946 add-onboarding \
      --sudo ~/incentium-mainnet/secrets/operator.json            (asks before sending)

`add-onboarding` (decided 8 Dec 2026) puts "Miner onboarding: registration fees (whitepaper 5.1)",
1,200 ICT, first in the plan and keeps the other bounties and the curator as they are. The
curator pays it out in parts to the registration service's account, which pays the network fee for
the first 1,000 new miners after the launch period (scripts/register_service.py --sponsor-cap).
"""
from __future__ import annotations

import argparse
import json
import os
import sys

UNIT = 10**9
ONBOARDING = ("Miner onboarding: registration fees (whitepaper 5.1)", 1_200 * UNIT)


def plan(s):
    bounties = [(str(d), int(v)) for d, v in (s.query("Launch", "PlannedBounties").value or [])]
    return s.query("Launch", "Curator").value, bounties


def show(s):
    curator, bounties = plan(s)
    fund = "5EYCAe5hKNwfLdpcWpRqPdDJPyknPxmPQVAe3tk47Ban17nZ"  # PalletId ict/fund
    print(f"launch period over: {s.query('Launch', 'Done').value}")
    print(f"curator: {curator}")
    for d, v in bounties:
        print(f"  {v / UNIT:>10,.0f} ICT  {d}")
    print(f"  {sum(v for _, v in bounties) / UNIT:>10,.0f} ICT  in all; the fund holds "
          f"{s.query('System', 'Account', [fund]).value['data']['free'] / UNIT:,.0f} ICT now")


def main():
    from substrateinterface import Keypair, SubstrateInterface

    ap = argparse.ArgumentParser()
    ap.add_argument("--url", required=True)
    ap.add_argument("cmd", choices=["show", "add-onboarding"])
    ap.add_argument("--sudo", default="~/incentium-mainnet/secrets/operator.json")
    a = ap.parse_args()
    s = SubstrateInterface(url=a.url)
    show(s)
    if a.cmd == "show":
        return
    if s.query("Launch", "Done").value:
        sys.exit("the launch period is over: the plan can no longer change")
    curator, bounties = plan(s)
    if not curator:
        sys.exit("no curator set: nothing to keep")
    if any(d == ONBOARDING[0] for d, _ in bounties):
        sys.exit("the onboarding bounty is already in the plan")
    new = [ONBOARDING] + bounties
    print("\nnew plan (same curator):")
    for d, v in new:
        print(f"  {v / UNIT:>10,.0f} ICT  {d}")
    inner = s.compose_call("Launch", "set_plan", {"curator": curator, "bounties": [[d, v] for d, v in new]})
    call = s.compose_call("Sudo", "sudo", {"call": inner})
    if input("\nSend sudo(launch.set_plan) with this plan? Type 'yes': ").strip() != "yes":
        sys.exit("nothing sent")
    kp = Keypair.create_from_mnemonic(json.load(open(os.path.expanduser(a.sudo)))["secretPhrase"])
    r = s.submit_extrinsic(s.create_signed_extrinsic(call=call, keypair=kp), wait_for_inclusion=True)
    if not r.is_success:
        sys.exit(f"failed: {r.error_message}")
    print(f"done in block {s.get_block_number(r.block_hash)}\n")
    show(s)


if __name__ == "__main__":
    main()
