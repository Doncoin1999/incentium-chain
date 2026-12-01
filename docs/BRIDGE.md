# ICT bridge to Base: mainnet runbook ("open with caps")

Decided 1 Dec 2026 (option B): bridge ICT to Base with Hyperlane, with low caps, a pause, a guardian
and honest labelling, then an ICT/USDC Uniswap v3 pool on Base. No full audit before opening; a short
independent review of the configuration instead. The full audit follows later.

Status: testnet rehearsal of the pool done 1 Dec 2026 (bridge, pool, swap on Base Sepolia).
Testnet rehearsal of the security setup: `scripts/bridge/bridge_v2_rehearsal.sh`.

## Design

```
Incentium (chain 428428)                                   Base (chain 8453)
HypNative router: locks ICT  ── message ──►  Mailbox ──►  HypERC20 router: mints ICT (ERC-20)
   ▲                                                         │
   └── releases ICT ◄── Mailbox ◄── message ── burns ICT ◄──┘
```

Each router has its own security module (ISM), an aggregation where **all three** modules must accept:

| Module | On Base (minting side) | On Incentium (releasing side) |
| --- | --- | --- |
| Signatures | `messageIdMultisigIsm`, **2 of 3 Incentium validators** run by three independent operators | `messageIdMultisigIsm`, **Hyperlane's own validator set for Base** (3 of 5: Abacus Works, Zee Prime, Substance Labs, Luganodes, Enigma) |
| Cap | `rateLimitedIsm`, rolling 24 h, e.g. 10,000 ICT | `rateLimitedIsm`, same cap |
| Pause | `pausableIsm`, owner = guardian key | `pausableIsm`, owner = guardian key |

Why Hyperlane's validators for Base → Incentium: a validator must rebuild the full message tree of its
origin chain. Base's mailbox carries millions of messages since 2023; Hyperlane's validators already
sign them. Our three validators only watch Incentium, whose mailbox is new.

### What can go wrong, and how much

- **Two of our three validators compromised or colluding:** they can mint ICT on Base without a lock.
  The cap limits it to one cap per 24 h; the guardian pauses within a minute (below).
- **Hyperlane's Base validators compromised (3 of 5):** they can release locked ICT on Incentium.
  Same cap and guardian.
- **The guardian** watches one invariant: synthetic ICT on Base ≤ ICT locked on Incentium. Every honest
  transfer keeps it; any forged mint or release breaks it. Then it pauses both sides.
  Worst case before the pause: about one daily cap, and the pool's USDC can be drained by at most that.
- **Owner keys** (router owner, cap owner) can upgrade the routers or change caps. They must be
  multisigs (below), never a hot key.
- **Relayer down:** transfers wait; nothing is lost. Anyone can relay a pending message.
- **Hyperlane contracts themselves** are audited by Hyperlane; our part is the configuration.

## Before mainnet

1. **eth-rpc in archive mode on evm.incentium.org.** The validators index the Incentium mailbox from its
   deployment block. The current `--eth-pruning 10000` drops logs after about 17 hours; a validator that
   joins later could never sync. Run the bridge's eth-rpc against an archive node (server C) without
   pruning, or a second eth-rpc instance just for the bridge agents.
2. **Keys, all separate:**
   - deployer: throwaway, funded only for the deployment;
   - router and cap owner on Base: a **Safe** 2-of-3 (app.safe.global);
   - router and cap owner on Incentium: a 2-of-3 multisig (options: Safe deployed to Incentium EVM, or the
     native multisig account mapped with `revive.map_account`). Tested in the rehearsal before use;
   - guardian: hot key on the guardian server, owns only the two Pausable ISMs;
   - relayer: hot key with a little ICT and ETH for gas;
   - three validator keys, each made by its operator (`validator-setup.sh init`).
3. **Three validator operators**, different people, providers and accounts. Each: 1 vCPU / 2 GB VPS,
   a public-read S3 bucket (AWS), and about 1 ICT for the one-time announcement.
4. **Cap size.** Start at 10,000 ICT per 24 h each way; lower is safer. Raise later with `warp apply`
   (cap owner multisig signs).
5. **Short configuration review** by someone independent: this file, the deploy YAML, `warp read` output
   of the deployed route, owners, validator set, cap, pause, guardian and relayer whitelist.

## Mainnet steps

1. **Hyperlane core on Incentium mainnet** (server A, CLI 45.2.0):
   `~/.hyperlane/chains/incentium/metadata.yaml` with chainId/domainId 428428, rpc https://evm.incentium.org,
   `blocks: {confirmations: 1, estimateBlockTime: 6, reorgPeriod: 2}`; `hyperlane core init`
   (default ISM: `messageIdMultisigIsm` with Hyperlane's Base validators, threshold 3), `hyperlane core deploy
   --chain incentium`. Transfer core ownership to the Incentium multisig.
2. **Agent config** for incentium + base (as in `agent_config()` of the rehearsal script, `index.from` well before
   `Mailbox.deployedBlock()`, e.g. 20,000 blocks: on the testnet message 2 sat one block before it), published at https://incentium.org/bridge/agent-config.json.
3. **Validators:** each operator runs `validator-setup.sh init`, sends the address; we fund each with
   1 ICT; each runs `s3` and `start`. Check all three announced:
   `cast call <ValidatorAnnounce> "getAnnouncedStorageLocations(address[])(string[][])" "[v1,v2,v3]"`.
4. **Warp route** `ICT/base-incentium`: YAML as in the rehearsal (`deploy()`), with mainnet addresses,
   cap and owners = multisigs, Pausable owner = guardian. `hyperlane warp deploy`. Then `hyperlane warp
   read` and check every module against this file.
5. **Relayer** (Rust agent, Docker, server A): `--relayChains incentium,base`, whitelist = the two
   routers only, `--gasPaymentEnforcement '[{"type":"none"}]'`, `--allowLocalCheckpointSyncers false`.
6. **Guardian** on its own small server or its own user: `bridge_guardian.py` as a systemd service,
   with a healthchecks.io check (alert when it stops or fails).
7. **Test with small amounts:** 1 ICT each way, pause and unpause, then 100 ICT.
8. **Pool:** Uniswap v3 ICT/USDC on Base, fee tier and starting liquidity as decided
   (`base_pool_rehearsal.sh` shows the calls). Publish the pool link on /trade-evm/.
9. **Docs** (below) go live the same day.

## Honest labelling (proposed text)

Whitepaper / spec, bridge section:

> **Bridge to Base (Hyperlane).** ICT can be moved to Base as an ERC-20 token through a Hyperlane warp
> route. Status: **open with caps; full security audit pending.** Messages from Incentium need signatures
> from 2 of 3 independent validators; messages from Base use Hyperlane's validator set for Base. Each
> direction is capped at 10,000 ICT per 24 hours, and a guardian pauses the bridge automatically if the
> ICT on Base ever exceeds the ICT locked on Incentium. The contracts are Hyperlane's standard, audited
> contracts; the Incentium configuration has had a short independent review, not a full audit. Use small
> amounts. Router owners are 2-of-3 multisigs; the guardian can only pause.

/trade-evm/ and the bridge page: the same status line, the cap, the validator operators by name or
pseudonym, the router and pool addresses, and the risk in one sentence: *"If the bridge were attacked,
losses are limited by the daily cap, and ICT on Base could lose its backing."*

## Still to decide

- The three validator operators.
- Cap: 10,000 ICT per 24 h each way, or lower.
- Pool fee tier: 1 % (recommended for a new token) or 0.3 %.
- Starting liquidity: how much ICT and USDC, from whom, and how it is disclosed (the fund needs a
  referendum; founder liquidity must be stated as such).
