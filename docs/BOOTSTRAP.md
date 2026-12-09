# Mainnet launch period (18 November 2026 – 1 January 2027)

The weeks from genesis (18 November 2026) until 1 January 2027 00:00 UTC are a launch period designed
to get the network running quickly: the participation rules meant for a mature, open network
(registration fees, minimum validator stake, per-key work cap) start when it ends. It was first set
at 90 days (648,000 blocks) and was shortened on 29 November 2026 (runtime 16, `LaunchEndsAt`). The
launch operator builds up the first nodes, validators and miners; since 8 December 2026 new miners
join with single-use invite codes signed by a registrar key. A quarter of each launch-period reward
is paid at once; the other three quarters are locked in an on-chain vault and released from 2 to 20
months after the period ends (about 2 March 2027 to about 23 August 2028). In the code the period is
called "bootstrap".

| Rule | Value | Where |
| --- | --- | --- |
| Length | Until 1 January 2027 00:00 UTC; `BootstrapUntil` (648,000 blocks, set at genesis) is the latest possible end and is moved to the actual end block | `Launch` pallet (`LaunchEndsAt`), `Registry.BootstrapUntil` |
| Who registers neurons | Only the bootstrap operator (since 8 Dec 2026 the registrar key, with invite codes), without fee | `Registry.register_neuron` |
| Validator minimum stake | Waived | `Consensus.stake` |
| Genesis allocation | 100 ICT to the operator (fees and first stake), counted in the 21M cap | `Emission.TotalIssued` at genesis |
| End | Automatic in the first block on or after 1 January 2027 00:00 UTC; the operator or governance can end it earlier, never extend it. In the same block the sudo key is removed and three bounties are created (miner onboarding 1,200 ICT, marketing 25,000 ICT, exchange listing up to 50,000 ICT) | `Launch` pallet, `Registry.end_bootstrap` |
| Reward lock | 25 % of each launch-period reward is paid at once; 75 % goes to the launch vault: fully locked for 2 months after the end, then 10 % every 2 months (100 % 20 months after the end); claim with `Consensus.claim_launch_rewards` | `Consensus.LaunchImmediatePpm`, `Consensus.LaunchLocked` |

After the end anyone can register as miner or validator, with the normal fee and minimum stake; the
registration service pays the fee for the first 1,000 miners (docs/INVITES.md).

## Launch steps

1. Generate keys offline (`incentium-node key generate`): one operator account, and an Aura
   (sr25519) and Grandpa (ed25519) key for each of the three nodes.
2. Write `keys.json` with the public addresses and run
   `python3 scripts/make_bootstrap_spec.py keys.json --node ./target/release/incentium-node`.
3. On each node: `incentium-node key insert --chain incentium-mainnet-raw.json --scheme sr25519 --key-type aura ...`
   and the same for `gran` with ed25519; then start with `--chain incentium-mainnet-raw.json --validator`.
4. From the operator account: register your validator and miner hotkeys in SN0
   (`Registry.register_neuron`), send each hotkey a little ICT for fees, stake the validators
   (`Consensus.stake`), publish miner endpoints (`Registry.set_endpoint`), and start the
   reference miners and validators from `neuron/`.
5. Publish the operator address and all hotkey addresses, so anyone can follow what the
   bootstrap period pays out.
