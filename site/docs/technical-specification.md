# Incentium Technical Specification v0.4

Dec 8, 2026 · **Eyesee Tee**

## 1. Scope and conventions

Incentium (incentium.org) is the name of the network; its native coin is ICT. This specification turns the Incentium whitepaper (v0.2) into rules precise enough to build and test. It is the output of step 1 of the build plan and the input to step 2 (the chain). It defines each on-chain module's state, calls and rules, and records what the economic simulation says about the proposed parameters.

- **Status:** Draft. Parameters marked *proposed* may change after further simulation; parameters marked *protected* can only be changed by a 75% supermajority and a 30-day time-lock. SN0's floor (Section 6) is enforced this way on the Protected track (runtime 16); the other protected parameters are runtime constants that only a runtime upgrade can change.
- **Units:** ICT and Alpha amounts are fixed-point integers with 9 decimals (1 ICT = 10⁹ base units). All percentages are stored as parts per million. Addresses use the standard Substrate SS58 format (prefix 42), so they start with 5.
- **Time:** Blocks are 12 seconds; 1 day = 7,200 blocks; an epoch is 360 blocks (72 minutes).
- **Rounding:** Every division rounds down; the remainder stays with the protocol and is burned at the end of the epoch, so issuance never exceeds the schedule.
- **Code:** The simulation that backs Section 2 is in the `incentium-sim` package (Python, with unit tests). Its results are reproducible with `python3 run_all.py --seeds 8`.

## 2. Simulation findings

The simulation confirms the issuance schedule and the cap, but shows that three whitepaper rules need to change: Alpha injection must be price-aware, “net ICT locked” needs a different definition, and the fee weight must be set against the fee rate. The model runs 12 subnets for 2 years in daily steps, averaged over 8 random seeds (attack tests over 4 seeds).

### 2.1 Issuance schedule

The schedule behaves as specified: 10,506,000 ICT are issued by the end of year 4, when the block reward halves to 0.5 ICT, and 19,690,500 ICT by year 16. Supply never exceeds 21,000,000 (unit-tested over 60 years).

### 2.2 Alpha injection: a fixed schedule dilutes stakers

Injecting a fixed 7,200 Alpha per day into each pool outpaces the buyback. Stakers end up with 32% less ICT value than they put in. A price-aware rule — inject Alpha only up to what that day's buyback absorbs at the current price, and leave the rest of the schedule unminted — reverses this.

| Injection rule | Staker value after 2 years (ICT out per ICT in) | Alpha burned (share of minted) | Allocation vs quality (rank correlation) |
| --- | --- | --- | --- |
| Fixed 7,200 Alpha/day | 0.68 | 4.4% | 0.67 |
| Price-aware (paired) | 1.46 | 24.9% | 0.98 |

Metric used: market value, Phase 2.

### 2.3 Which “locked ICT” metric to use

“Net ICT staked” (inflows minus outflows) turns negative in every subnet once stakers take profits, so all subnets fall to the same floor and the allocation becomes an equal split. It cannot be used. The pool's ICT reserve resists pumping but follows quality poorly; market value follows quality well but rewards a pump with 1.6 ICT of extra issuance per ICT pumped. Their geometric mean sits in between.

| Metric (Phase 2, price-aware injection) | Allocation vs quality (rank correlation) | Extra issuance from a 20,000 ICT pump held 30 days |
| --- | --- | --- |
| Pool ICT reserve | 0.42 | −3,576 ICT |
| Net ICT staked | 0.63 (degenerate: equal split) | not tested |
| Market value (price × supply) | 0.98 | 31,889 ICT |
| Geometric mean of reserve and market value | 0.88 | 13,827 ICT |

A 100,000 ICT pump loses money under every metric, because the round trip costs more than the extra issuance. A 20,000 ICT pump still paid off for an attacker controlling half the subnet's issuance under every metric except the pool reserve (+7,521 ICT with the geometric mean, +17,203 ICT with market value), partly because momentum-chasing stakers in the model buy into the pump.

### 2.4 Wash trading: the fee rate matters, not the metric

When every trade pays the same fee rate, burned fees are proportional to volume, so a fee-based metric and a volume-based metric gave the same results. What protects the network is the fee rate relative to the metric's weight. With colluding miners and validators (attacker captures 50% of the subnet's issuance), one year of wash trading gives:

| Daily wash volume | Profit at 0.1% fee | Profit at 0.5% fee |
| --- | --- | --- |
| 5,000 ICT | +17,046 ICT | +2,844 ICT |
| 20,000 ICT | +47,172 ICT | −8,399 ICT |
| 100,000 ICT | +31,023 ICT | −225,102 ICT |

A subnet owner acting alone (7.5% capture) loses money in every case.

### 2.5 Concentration

With the 18% cap, the largest subnet's share stayed at or below 17.1% and the Herfindahl index around 0.10 in every Phase 2 and Phase 3 run.

### 2.6 Recommended changes to the whitepaper

1. **Alpha injection:** replace the fixed schedule with price-aware injection (Section 7).
2. **Phase 2 allocation metric:** use the geometric mean of the pool's ICT reserve and Alpha market value, both as 30-day averages. Drop “net ICT staked”. *(Superseded 8 Dec 2026: L is the ICT in the pool as a moving average, each subnet claims up to a cap and SN0 keeps the rest; Sections 6 and 8. The 18 % cap in Section 2.5 belongs to the earlier relative design.)*
3. **Phase 3 fee metric:** count fees only on each account's net daily flow, so a same-day round trip counts as zero; keep the fee at 0.5% and lower the fee weight from 0.2 to 0.1 until organic volume is known.

### 2.7 Limitations

- New stake arrives as an outside stream (20,000 ICT/day at a 20% yield, scaled 0.2–2× by actual yield); real demand may differ a lot.
- Stakers partly chase 7-day price momentum, which makes short pumps look cheaper than they may be.
- Organic trading volume in the model is low, which overstates what wash trading can achieve.
- In Phase 3, user revenue is modelled as proportional to subnet quality, so the near-perfect quality tracking there (0.98–0.99) is partly built in.
- The ICT price itself is not modelled.

## 3. Module `ict-emission`

Issues ICT every block and splits it between the development fund and subnets; the halving is triggered by the amount issued.

**State**

| Item | Type | Meaning |
| --- | --- | --- |
| `TotalIssued` | u128 | ICT issued since genesis |
| `Halvings` | u8 | Halvings so far (k) |
| `TotalBurned` | u128 | ICT burned since genesis |
| `FundAccount` | AccountId | Development fund, controlled by governance |

**Rules (every block, in `on_initialize`)**

1. Reward r = R₀ / 2^k, with R₀ = 1 ICT (*protected*).
2. Next threshold T = 21,000,000 × (1 − 2^−(k+1)). If `TotalIssued` + r would pass T, issue only up to T and increment k; the rest of the block uses the new reward.
3. 10% of r goes to `FundAccount` (*proposed*); 90% goes to the subnet pot for `utility-metrics` to allocate. From runtime 12, `ValidatorShare` (20,000 ppm = 2%) of r goes to the block producers' reward pot instead of the fund, so the fund gets 8% and the subnet pot is unchanged (Section 17). With the `endpoints` pallet, `EndpointShare` (50,000 ppm = 5%, *decided* 27 Nov 2026) of r goes to the endpoint reward pot as well, so the fund gets 3% plus whatever that pot does not pay out (Section 19.2). From runtime 16 (decided 29 Nov 2026) all three shares are taken from SN0's part of issuance only: with `SubnetsShare` s (the share of issuance that SN1 and later receive this epoch, set by `ict-consensus` when an epoch is settled), the fund, block producers and endpoints receive `FundShare` × (1 − s), `ValidatorShare` × (1 − s) and `EndpointShare` × (1 − s) of r, and the rest goes to the subnet pot. Before the SN1 unlock s = 0, so nothing changes until then.
4. In Phase 1 the subnet pot goes entirely to SN0.

**Invariants**

- `TotalIssued` ≤ 21,000,000 ICT at all times (*protected*).
- No call can mint ICT outside this module.

**Calls:** none for users. Governance can change the fund share and the fund account; `set_fund_share` and `set_validator_share` are also open to the Parameters track.

## 4. Module `subnet-registry`

Sells subnet slots by Dutch auction once registration has unlocked, registers miner and validator keys, and closes subnets. Rules decided 25 Nov 2026 (subnet registration specification); runtime 10, on the testnet since 25 Nov 2026 and planned on mainnet with runtime 17 (before 1 January 2027, or by referendum after).

**State**

| Item | Type | Meaning |
| --- | --- | --- |
| `Subnets` | map netuid → SubnetInfo | Owner, created block, price paid |
| `Metadata` | map netuid → SubnetMetadata | Name (≤ 64 bytes), description (≤ 512 bytes), hash of the incentive code |
| `Phase2Enabled` | bool | Registration has unlocked; never locks again |
| `AuctionStart`, `Sales`, `LastSalePrice` | BlockNumber, u32, u128 | Current auction and price basis |
| `MaxSubnets` | u16 | 8 until governance raises it; SN0 does not count |
| `MinSpacing` | u32 | 60 days from a sale to the next auction; governance may lower it to 30 |
| `MinerHistory`, `MinerDay` | 30 daily averages, running tally | Active SN0 miners for the unlock criterion |
| `SwapAttested` | contract, report hash | Governance's confirmation of the official Base swap contract: no owner, no pause key. The hash may point to a review report, or be zero. Informational from runtime 17 |
| `Neurons` | map (netuid, uid) → hotkey | Registered miners and validators |

**Unlock.** Registration unlocks by itself in the first daily check (every 7,200 blocks) where all of these hold; anyone may also call `try_unlock`:

1. Day 180 after genesis (block 1,296,000; mainnet: 17 May 2027).
2. At least 300 active SN0 miners as a 30-day average. An active miner is one paid in an epoch: not penalised by a failed spot check and not banned.
3. Sudo removed and at least 3 approved referenda.
4. The Alpha module is installed (`alpha_installed`, true from the runtime that contains `subnet-pools`), so every subnet sold gets its Alpha and pool (Section 7).

Until runtime 17 `attest_swap` was a fifth criterion; it was dropped on 29 Nov 2026 because the swap is only a market until ICT is listed. `SwapAttested` and `attest_swap` remain and are still shown in `unlock_status`, but no longer gate the unlock.

**Auction price.** The slot on sale is priced start × 0.75^(blocks since start / 7,200), smoothly per block, never below its floor. SN1 starts at 50,000 ICT; every later slot at 4 × the previous sale price. Floors by sale number: 1st 1,000 ICT, 2nd–4th 500, 5th–8th 300, 9th and later 200. The first buyer at the current price wins.

**Payment.** Not refunded, not even on deregistration: 50 % burned, and 50 % held in the subnet's pool account as `reserved_ict` until the pool opens, when the part the pool can match becomes its ICT reserve and the rest goes to the treasury (Section 7).

**Pace.** One slot at a time. After a sale the next auction starts `MinSpacing` later, and only while fewer than `MaxSubnets` exist. A full cap does not push anyone out: the auction waits until a slot frees up or the cap rises, and a waiting auction then starts at once.

**Removal.** No subnet is voted out for being weak. A subnet can leave in only two ways, and nothing is refunded in either:

1. **Dead** (`remove_dead_subnet`, anyone): past its 180-day immunity, and no epoch in the last 30 days paid at least 3 distinct miners.
2. **Emergency brake** (`deregister_subnet`, Incentium governance on the Root track: 75 % approval, one week before it takes effect): against abuse; works during the immunity too.

Stake on a removed subnet moves to the unbonding queue.

**Cap ladder.** The cap doubles by itself, 8 → 16 → 32 → 64 → 128 → 256, at the daily check when all of these hold: every slot has been taken for 90 days; at least 75 % of the subnets paid at least 10 miners per epoch on average over 30 days; 180 days since the last raise (by the ladder or by governance); and not before day 775 (1 January 2029 on mainnet). Governance can also raise the cap at any time, up to 256. Settlement is spread over the epoch (Section 6), so 256 subnets need no further code.

**Calls**

| Call | Who | Effect |
| --- | --- | --- |
| `register_subnet(max_price, name, description, code_hash)` | Anyone, while an auction runs | Pays the current price, creates the subnet and publishes its metadata; fails if the price exceeds `max_price` |
| `try_unlock()` | Anyone | Unlocks now if every criterion holds |
| `deregister_subnet(netuid)` | Governance | Emergency brake; nothing is refunded |
| `remove_dead_subnet(netuid)` | Anyone | Removes a dead subnet (above); nothing is refunded |
| `attest_swap(contract, audit_hash)` | Governance, once | Records the official Base swap contract (no longer an unlock criterion from runtime 17) |
| `set_min_spacing(blocks)`, `set_max_subnets(max)` | Governance | Pace and cap, within bounds |
| `register_neuron(netuid, hotkey)` | Anyone | Burns the subnet's registration fee and assigns a uid |
| `transfer_ownership`, `set_multisig`, `set_dao`, `set_params`, `set_metadata` | Subnet controller | Subnet control, above |
| `propose`, `vote`, `close_proposal` | Subnet stakers (close: anyone) | Subnet DAO votes |
| `report_failed_work(netuid, epoch, uid, evidence)` | Subnet validators | Penalties in subnets |

**Subnet control (SN1 and later).** Control only moves forward:

1. **One key** (at registration): the owner signs.
2. **Multisig** (`set_multisig(signatories, threshold)`, 2–20 signatories, threshold ≥ 2): the owner becomes the multisig account, derived as in `pallet-multisig`, and acts through it.
3. **Subnet DAO** (`set_dao`): the owner becomes the subnet's DAO account, which receives the 12 % owner share. Any staker of the subnet may `propose` one action at a time: change settings, change metadata, or spend from the DAO account. Votes run 5 days (shorter than the 7-day unbonding) and are weighed by each voter's stake when the vote closes. `close_proposal` (anyone) carries the action out at once if aye stake exceeds nay stake and is at least 1/3 of the subnet's stake.

A subnet can be sold or handed to another single key (`transfer_ownership`) while one key or a multisig controls it; the new owner starts again as one key. A DAO subnet stays with its stakers.

The controller (owner key, multisig, or the DAO by vote) sets the subnet's settings within the protocol's bounds, and its metadata (`set_metadata`, e.g. a new incentive-code hash for a new release):

| Setting | Default | Bounds |
| --- | --- | --- |
| `neuron_fee` (burned per neuron registration) | 1 ICT | 1–1,000 ICT |
| `max_neurons` | 256 | 16–256, and not below the neurons already registered |
| `penalties` | off | on / off |
| `max_failures` | 3 | 1–10 |
| `failure_window` (epochs) | 600 (30 days) | 20–1,800 (1–90 days) |

**Penalties in subnets.** With penalties on, a validator of the subnet reports a miner's failed work with `report_failed_work(netuid, epoch, uid, evidence)`. When reporters holding at least half of the subnet's active stake (the stake of validators whose weights counted in the last settled epoch) agree, the miner gets no incentive for that epoch; `max_failures` penalties inside `failure_window` ban the hotkey from the subnet. The subnet decides what counts as failed work; the protocol fixes the quorum and the consequences. There is no bond to slash yet (open point; slashing will need 2/3 of active stake). SN0 keeps its own spot checks and bonds (Section 5), and a hotkey banned there is paid in no subnet.

**Runtime API and subnet page.** `SubnetRegistryApi` answers `unlock_status`, `auction`, `price_at(block)` and `subnets` (with each subnet's current share of issuance), so any client reads the same figures the chain uses. incentium.org/subnets shows them live: progress on the four unlock criteria, the auction price now and in 1, 3 and 7 days, and every subnet.

**Alpha (decided 25 Nov 2026):** every subnet except SN0 gets an Alpha token with ICT's tokenomics (7,200 a day from its own first day, halving, 21 million); half of each day's Alpha is a bonus 50/38/12 on top of ICT (owner's part vested 6 months), half goes to the pool's stock, sold to buyers at most one day's issuance per day; staking on a subnet is buying its Alpha, so the pool holds the stakers' ICT; the pool starts at sale price ÷ 1,000,000; issuance never buys Alpha (Section 7).

**Open points:** simulate the Alpha rules together with the Phase 3 metrics; an optional miner bond per subnet that penalties can slash (2/3 of active stake), with a call for miners to leave a subnet.

## 5. Module `work-verify` (SN0)

Credits SN0 miners for verified work units, slashes failed spot checks and pays pool sub-workers on-chain.

**Work units:** W = T × Q × A × G per miner per epoch, where T is accepted tokens from all verified tasks, whatever their source (output tokens count in full; input and embedding tokens at a lower factor, to be set on testnet), Q the quality factor (0–1), A availability (0–1; for real-time work it may include latency) and G the value factor of the model the miner ran (see the open model list below). Tasks are assigned at random in proportion to each miner's measured capacity (see Task sources below), so throughput counts within a model and equal capacity earns equal W. The reference validator today gives every miner the same number of tasks per epoch (8 tasks of at most 32 tokens) and must be changed. A key's credited W per epoch is capped at 2% of the SN0 total (*proposed*).

**Open model list (decided 27 Nov 2026; replaces the fixed tiers).** SN0 has no single model. A list on chain (`Models` in the subnet registry, replacing the tier table with the same ids) holds the approved models, and each miner chooses one that its machine can run. A better model earns more per verified token, so miners who offer the network more AI capacity get more ICT. The protocol is model-neutral: any open-weight model whose licence allows the use can be listed; Qwen3.5 is only the starting point. There is no reward without verified work: a miner that runs no model earns nothing, and a holder who wants a share without running anything stakes ICT with a validator.

Each entry holds: an id, the model's name, the hash of its weight file, the inference engine and version, the memory it needs with its context (two slots of 4,096 tokens), its value factor G, the spot-check tolerance, and a status (`Proposed`, `Open`, `Retiring`, `Closed`).

**Starting list (proposed; G to be calibrated on testnet)**

| Model, 4-bit | Download | Memory with context | Smallest machine (25 % rule) | Quality index | G | Status |
| --- | --- | --- | --- | --- | --- | --- |
| Qwen3.5-0.8B | ~0.5 GB | ~1 GB | 4 GB | 9 | 0.05 | Proposed |
| Qwen3.5-2B | ~1.3 GB | ~1.8 GB | 8 GB | 16 | 0.10 | Open (the only model in the launch period) |
| Qwen3.5-4B | ~2.7 GB | ~3.3 GB | 16 GB | 27 | 0.20 | Proposed |
| Qwen3.5-9B | ~5.5 GB | ~6.7 GB | 32 GB, or an 8 GB graphics card | 32 | 1.0 | Proposed |
| Qwen3.5-27B | ~16 GB | | A 24 GB graphics card or a data-center GPU | | about 3 | Later |

Quality index: Artificial Analysis Intelligence Index for the reasoning variants (March 2026). All are Apache 2.0. Dense models are preferred, since their outputs vary less between machines than mixture-of-experts models; a mixture-of-experts model gets a wider tolerance.

**Value factor G.** A miner's work units become W × G for the model it ran. G starts from the model's quality and its measured cost per token (hardware, power and what the machine could earn elsewhere), so a larger, better model pays somewhat more per unit of cost. The Parameters track sets G when a model opens and recalibrates it every quarter, at most ±25 % per step (*proposed*). Throughput still counts: tasks are assigned in proportion to measured capacity, so within one model a faster machine earns more, and two machines with equal capacity earn the same.

**Choosing a model.** The miner software lists the open models whose memory need fits within a quarter of the system or Apple unified memory, or entirely in a separate NVIDIA graphics card that the miner uses alone (*decided 25 Nov 2026*), and suggests the one with the highest G. Without a card, models above 4B are too slow on a processor for the validators' deadlines and are not offered. The miner declares its model on chain; a change takes effect from the next epoch. The Mac and Windows node and the Linux installer (`setup_miner choose`, Vulkan build of llama.cpp on NVIDIA) apply the same rule.

**Adding a model.** Anyone can propose a model with a deposit: name, weight-file hash, engine version, memory need, proposed G and tolerance. It opens when both hold: at least three validators with SN0 validator stake have declared on chain that they hold it (`declare_validator_models`), and a Parameters-track referendum has approved its G and tolerance and pinned its hash (`set_model`). The deposit (100 ICT, *proposed*) is returned when the model opens or the proposer withdraws it before then (`withdraw_model`), and burned if governance closes it without opening it. A newer size or version of a model family the software already runs therefore needs no new software: miners download it, check its hash and switch. A new generation with a new architecture, such as a small open Qwen4 model once released, first needs a software release with an inference engine that supports it; that release's hash is approved in the same proposal (whitepaper, Section 10, Updating models and software).

**Retiring a model.** A model being replaced goes to `Retiring` for a transition window (*proposed*: 14 days), in which both it and its successor are paid; the miner software suggests the switch and downloads the new file by itself. A model with fewer than three declaring validators gets no new tasks until it has three again.

**Launch period.** During the launch period (until 1 January 2027) only Qwen3.5-2B is open, which runs on ordinary CPU servers and keeps launch costs low. Qwen3.5-4B and 9B open by Parameters-track votes, after a testnet run on mixed Intel, AMD and Apple processors, so the change is tested before outside miners join.

**Declared model and verification.** Validators spot-check each miner against the model it declared. A miner that declares 9B but runs 4B fails the check, because the two models' top-k logits differ, and is reported and slashed as described under Spot checks below. Tasks for a model are assigned and checked only by validators that hold it.

**Spot checks**

1. Each epoch, validators pick 1–5% of requests at random, seeded by the drand beacon so miners cannot predict which.
2. The validator scores the miner's output with the reference model in one forward pass over prompt and output (prefill) and compares the top-k logits at every position; a check passes if the distance is within the model's tolerance. Prefill is many times cheaper than generation, so checking 5% of tasks needs well under 1% of the model's capacity. The reference validator still regenerates answers and must be changed; vLLM returns prompt log-probabilities directly, and the method for llama.cpp is still to be settled.
3. When reporters with at least half of the active validator stake (stake whose weights counted in the last settled epoch) report the same failed check, the miner's W for the epoch is zeroed. When they hold at least 2/3, 10% of the miner's bond (or, for a pool, the pool's bond) is also slashed. Three penalties in 30 days ban the key. *Thresholds decided 25 Nov 2026 (previously 1/3 for both).*
4. Slashed ICT: 50% burned, 50% to the insurance fund.

**Validator model declarations.** Each validator declares on chain which models it checks and must hold the pinned file for each (`ValidatorModels` in the subnet registry; the reference validator declares its model when it starts). A model other than the launch model gets no tasks while fewer than three validators declare it; the launch model (Qwen3.5-2B) is exempt, so the network keeps running with fewer validators in the launch period. Later, a piece of work can be sent to two miners of the same model, and the validator checks only when their answers disagree.

**Task sources (proposed).** Validators fill miners' capacity from three sources in fixed priority:

1. Paid jobs from the gateway (Section 13).
2. An open public-goods queue, for example structuring and translating public texts, synthetic training data for small models and embeddings of public archives; results are published openly.
3. Hidden control tasks with known answers, indistinguishable from the others.

**Assignment.** All three sources count in W in the same way. Tasks are assigned by the protocol, not chosen by a gateway or a miner: each piece goes to a miner drawn at random among the eligible miners of its model, weighted by measured capacity, with the draw seeded by the drand beacon so anyone can check it. Real-time jobs may be limited to miners within a latency bound, with the draw random inside that set. The public-goods queue fills whatever capacity paid jobs leave, so W reflects capacity made available rather than demand a miner happened to receive. Equal capacity, quality and availability therefore give equal ICT; within one epoch the draw causes small differences that even out within days. Tasks for open tiers carry no sensitive data.

**Pools**

| Item | Rule |
| --- | --- |
| Registration | A pool registers one SN0 key and posts a bond (proposed: 5,000 ICT) |
| Sub-workers | Sign each work item with their own key; the pool forwards the signed receipt with the result |
| Verification | A failed spot check is traced to the sub-worker through its receipt; the pool's bond covers the slash, and the pool may pass it on |
| Payout | Each epoch, `work-verify` pays the pool's ICT to sub-workers pro rata to verified W, minus the pool's declared fee (max 5%) |
| Transparency | Receipts are published to the data-availability layer; anyone can recompute the payout |

**Calls:** `register_pool(fee, bond)`, `set_pool_fee(fee)` (takes effect after 7 days), `submit_work_root(epoch, merkle_root)` (pool or miner), `report_spot_check(epoch, uid, result, proof)` (validator).

## 6. Modules `weights` and `consensus`

Validators commit their weights in encrypted form; the weights open by time-lock, and Yuma Consensus is computed off-chain and verified on-chain by proof.

**Commit-reveal (`weights`)**

1. A validator submits `commit_weights(netuid, ciphertext)`: its weight vector encrypted to the drand round that falls 1 epoch later.
2. When that round is published, anyone can decrypt; the chain accepts the decrypted vector through `reveal_weights` only if it matches the commitment.
3. A validator that does not reveal within 1 epoch gets zero dividends for that epoch.
4. One commit per validator per epoch; a later commit in the same epoch replaces the earlier one.

**Validator weight in consensus**

Effective stake = min(√(stake), 10% of the subnet's total effective stake) × audit factor. The audit factor starts at 1.0, drops by 0.1 for each failed audit (floor 0.3) and recovers by 0.02 per clean epoch.

**Off-chain Yuma with proof (`consensus`)**

| Step | Where | What |
| --- | --- | --- |
| 1 | Off-chain prover | Reads revealed weights and effective stakes for the epoch; computes consensus, clipping, bonds and incentives |
| 2 | Off-chain prover | Produces a zkVM proof (SP1 or RISC Zero) that the output follows the published Yuma program |
| 3 | Chain | `submit_epoch_result(netuid, epoch, result_root, proof)` verifies the proof and stores per-uid incentives and dividends |
| 4 | Chain | Pays out; if no valid proof arrives within 2 epochs, falls back to the last valid result and pays 50% |

Anyone may run a prover; the first valid proof earns a small fee from the epoch's issuance (proposed: 0.1%).

**Audits:** Each epoch a drand-seeded draw picks validators whose published evaluations (prompts, outputs, scores on IPFS or Celestia) are re-scored by other validators. A score deviation beyond the subnet's tolerance counts as a failed audit.

**Sharing issuance between subnets (decided 25 Nov 2026, floor and deductions 29 Nov 2026; runtime 10, on the testnet since 25 Nov 2026; runtime 16 for the floor and deductions)**

SN1 and later receive their share of all issuance undiminished. The development fund's 10 % (including the block producers' 2 % and the endpoints' up to 5 %) is taken from SN0's part only (Section 3); the rest goes to the subnet pot, which consensus shares out every epoch.

| | Before the SN1 unlock | After the SN1 unlock |
| --- | --- | --- |
| SN0's part of issuance | 100 % | At least `Sn0FloorPpm` of all issuance (500,000 ppm = 50 %, *protected*), the fund's, block producers' and endpoints' shares included |
| SN1 and later | 0 % | Each subnet claims up to 6.25 % of all issuance by the ICT in its pool (full at 100,000 ICT, as a moving average); together at most the rest (50 % of issuance), scaled down alike when they claim more; a subnet without stake gets nothing (runtime 21, decided 8 Dec 2026) |
| SN0 split | Miners 66.7 %, validators 33.3 % of SN0's slice (60 % / 30 % of issuance) | Miners 50 / 88, validators 38 / 88 of SN0's slice after the fund's 10 % of SN0's part; SN0 has no owner |
| SN1 and later split | – | Miners 50 %, validators 38 %, owner 12 % of the subnet's slice |

**Each subnet's share of issuance (runtime 21, decided 8 Dec 2026).** A subnet earns issuance by the ICT bound in it, up to a cap per subnet, and SN0 keeps everything the subnets do not claim. This replaces the 180-day ramp of runtime 16, under which a lone SN1 would have received half of all issuance whatever its stake.

1. **Stake.** A subnet's stake is the ICT side of its Alpha pool (the held auction ICT while the pool is closed; the ICT stake for a subnet without a pool). `StakeAvg` follows it as an exponential moving average updated at every settlement, with a mean age of 15 days (`STAKE_AVG_DAYS`; 15 × 7,200 / 360 = 300 epochs): new stake counts 63 % after 15 days, 86 % after 30 and 95 % after 45, and stake taken out leaves just as slowly. A new subnet starts at 0.
2. **Claim.** claimᵢ = `SubnetCapPpm` × min(`StakeAvg`ᵢ / `SubnetFullStake`, 1), with `SubnetCapPpm` = 62,500 ppm (6.25 % of all issuance, 450 ICT a day before the first halving) and `SubnetFullStake` = 100,000 ICT. Both are on the Parameters track (`set_subnet_claim_params`; cap at most 50 %, full stake at least 1,000 ICT). The cap does not change when the subnet cap ladder raises the number of slots.
3. **Scaling.** With R = 1 − `Sn0FloorPpm` (50 %): if Σ claims ≤ R, each subnet gets its claim; otherwise each gets claimᵢ × R / Σ claims, so all are scaled down alike.
4. **SN0** gets the rest: 1 − Σ shares, never less than `Sn0FloorPpm`.

Examples (7,200 ICT a day): SN1 alone with 50,000 ICT in its pool claims 3.125 % (225 ICT a day) and SN0 keeps 96.875 %; eight subnets at full stake get 6.25 % each and SN0 50 %; sixteen subnets, ten at full stake and six at half, claim 81.25 %, scaled to 3.85 % (277 ICT a day) for a full one and 1.92 % for a half one.

**How the pot is shared.** Let d be the fund share (`Sn0DeductionPpm`, 10 %), m the subnets' share of issuance in force while the pot filled (`SubnetsShare`) and sᵢ subnet i's share now. The pot holds 1 − d (1 − m) of issuance, so subnet i gets sᵢ / (1 − d (1 − m)) of it and SN0 the rest. At the end of each settlement `SubnetsShare` is set to Σ sᵢ for the next epoch. Example at the floor: of 7,200 ICT a day, SN1 and later get 3,600; SN0's part is 3,600, of which 360 go to the fund, block producers and endpoints (108 to the fund, 72 to block producers and up to 180 to endpoints) and 3,240 to SN0's miners and validators.

**SN0's floor is a protected parameter (decided 29 Nov 2026).** `Sn0FloorPpm` is stored in `ict-consensus` (default 500,000) and changed only by `set_sn0_floor(ppm)` from the Protected track (Section 11): approval at least 75 %, falling from 100 % over a 7-day vote, and at least 30 days between approval and effect. Root, sudo and the Parameters track cannot call it. A runtime upgrade can still change any rule, including this one, which is why upgrades themselves need a Root-track referendum.

**Bootstrap of a new subnet (runtime 12).** Until any Alpha is staked in a subnet (`AlphaHooks::total_alpha_stake` = 0), every validator of that subnet counts with equal weight in consensus, so the subnet pays from its first epoch. From the first staked Alpha, a validator's weight follows the Alpha staked with it. SN0 is unaffected.

Settlement is spread over the epoch: the epoch's first block shares the pot and settles SN0, and each following block settles one further subnet (an epoch has 360 blocks, so 256 subnets fit). Validators of SN1 and later stake on their own subnet (`stake_subnet`, `unstake_subnet`; same minimum and unbonding as SN0). From the Alpha upgrade, staking on these subnets means buying Alpha in their pool, and the ICT in the pool is their stake (Section 7). Closing a subnet moves its stake to the unbonding queue. A subnet with no usable weights in an epoch is not paid; its slice stays in the pot. Spot checks (`work-verify`) penalise SN0 miners only; other subnets verify work with their own incentive mechanism. The 50 % floor for SN0 has no end date; it changes only through the Protected track (above).

## 7. Modules `alpha-assets`, `amm` and `dividends`

*Rules decided 25 and 26 Nov 2026. Built as one pallet, `subnet-pools` (Alpha, pool and dividends), connected to `subnet-registry` and `ict-consensus`; runtime 12 on the testnet since 26 Nov 2026. Simulated in `sim/alpha_valuation.py` and `sim/alpha_decided.py` (results in `sim/VALUATION.md`, `sim/DECIDED.md`).* Each subnet other than SN0 has one Alpha asset with ICT's tokenomics and one pool in which staking and trading are the same thing. Alpha pays its holders ICT; neither issuance nor revenue buys Alpha back.

**Alpha asset (`alpha-assets`)**

- Issuance exactly like ICT, per subnet: 0 at the block the subnet is registered (`opened`), then 7,200 Alpha per day (300 per epoch of 360 blocks), halving on ICT's curve counted from `opened`, maximum 21,000,000 (*protected per subnet once created*).
- Daily split `BonusPpm`, fixed per subnet at registration (500,000 for subnets registered under the current rule; a Root referendum may set it between 250,000 and 750,000 for subnets registered later).
- **Bonus.** At each settlement, the epoch's bonus is minted and split like its ICT: 50% to miners by incentive, 38% to validators by dividends, 12% to the owner (DAO account for a DAO subnet). Miners' and validators' Alpha is credited as stake on their own hotkey; the owner's part vests linearly over 180 days. An epoch that pays no ICT sends its bonus to the stock.
- **Stock.** The rest of each epoch's issuance is minted to the pool's waiting stock `W`, outside the reserves, and released to the pool's Alpha reserve as below.
- Alpha is held as stake on a (coldkey, hotkey, netuid) position and can be moved between hotkeys of the same subnet and transferred to another coldkey.

**Dividends (`dividends`)**

- Each validator hotkey sets `take` in 0–180,000 ppm (default 180,000). Lowering takes effect at once; raising is rate-limited to once per 30 days.
- At each settlement the validators' 38% of the subnet's ICT is paid per validator by its consensus dividends; of each validator's amount, `take` goes to the validator and the rest to all Alpha staked on that hotkey, pro rata, in ICT. Alpha in the pool or in `W` receives nothing.
- Phase 3: settled user revenue for the subnet is split 50/38/12 the same way and its validators' part paid by the same rule (Section 8).

**Pool (`amm`)**

- Pool account derived from the netuid (`PalletId` + netuid); no private key; no call moves funds out except a swap. Changing the rules takes a runtime upgrade.
- **Closed period.** For `OpenAfter` = 72,000 blocks (10 days) after `opened`: no swaps; `W` collects; bonus Alpha is credited but cannot be unstaked; the treasury half of the sale price is held in the pool account as `reserved_ict` and counts as the subnet's stake for the issuance share.
- **Opening.** At block `opened + OpenAfter`, compute p₀ on chain (`ict_economics::alpha::start_price`): the present value of the ICT an Alpha is expected to pay, from the opening day over 20 years in monthly steps, each month's ICT divided over all Alpha issued to the subnet by the middle of that month (fully diluted):

  p₀ = Σ over months m = 0..239 of  h · E · 30 · 2^(−halvings by then) / S(10 + 30m + 15) · (1 + r/12)^(−m)

  with h = 0.38 × (1 − 0.18), E = the ICT a day a fully staked subnet other than SN0 receives now (all issuance × min(`SubnetCapPpm`, (1 − `Sn0FloorPpm`) / number of such subnets); runtime 21), S(d) = Alpha issued by day d, r = `RequiredReturn` (200,000 ppm; Parameters track). With 10 subnets this gives about 0.054 ICT per Alpha. Then ICT reserve x = min(`reserved_ict`, 36,000 Alpha × p₀, waiting stock × p₀), Alpha reserve y = x / p₀ moved from `W`; `reserved_ict − x` goes to the treasury. A pool with no issued Alpha yet stays closed.
- Constant product x · y = k on real reserves only; price = x / y ICT per Alpha. No virtual reserves.
- **Staking is buying.** `stake(netuid, hotkey, ict_in, min_alpha_out)` swaps ICT for Alpha and credits it as stake on `hotkey`; `unstake(netuid, hotkey, alpha_in, min_ict_out)` sells it back. A swap that would return less than its minimum fails; there are no partial fills.
- **Stock release.** Each block after opening, release from `W` to the Alpha reserve up to the block's share of daily issuance plus at most the same again from what was held back, unless the price is below 80% of its 30-day average (`HoldBackPpm` = 200,000), in which case nothing is released that block. The 30-day average is the mean of one price sample a day over the last 30 days.
- Fee 0.5% on every swap, in the input asset; half burned, half left in the pool.
- **Removed subnet:** issuance stops; `W` is burned; the owner's unvested Alpha is burned; `unstake` keeps working.

**What changes in runtime 10.** When the module is installed (by referendum, before registration unlocks), ICT staking on subnets other than SN0 is replaced; there is no such stake before the unlock, so nothing is migrated:

| Runtime 10 uses | From the Alpha upgrade |
| --- | --- |
| `SubnetStake` for the issuance share between subnets | real ICT reserve of the subnet's pool (`reserved_ict` while closed) |
| ICT staked with a validator, for weights, active stake, penalty and slashing thresholds | Alpha staked with the validator's hotkey on that subnet |
| Stake at close, for subnet DAO votes | Alpha staked at close |
| `stake_subnet` / `unstake_subnet` | `amm.stake` / `amm.unstake` |
| Validators' 38% paid to the validator | paid through `dividends` to the validator (take) and its stakers |

SN0 has no Alpha and keeps ICT staking.

**Runtime API for clients (`SubnetPoolsApi`).** incentium.org/pools reads only this API. All amounts are base units (9 decimals); prices are ICT base units per whole Alpha.

| Call | Returns |
| --- | --- |
| `pools()` | `Vec<PoolSummary>` in netuid order: `netuid: u16`, `name: Vec<u8>`, `open: bool` (false while closed or once removed), `price: u128`, `ict_reserve: u128`, `alpha_reserve: u128`, `alpha_issued: u128`, `alpha_staked: u128`, `bonus_today: u128`, `bonus_minted: u128`, `stock: u128` (waiting stock `W`), `released_today: u128`, `fee_ppm: u32` |
| `quote_stake(netuid: u16, ict_in: u128)` | `Option<u128>`: Alpha out after fee, or none if the pool is not open |
| `quote_unstake(netuid: u16, alpha_in: u128)` | `Option<u128>`: ICT out after fee, or none if the pool is not open |

The page fills `min_alpha_out` / `min_ict_out` from the quote and a slippage limit the user chooses (default 1%). The field names `stock` and `released_today` keep the positions of the earlier `stock` and `sold_today`, so the page's decoder is unchanged.

**Invariants:** k never decreases during a swap; Alpha issued per subnet follows the schedule exactly and never exceeds 21,000,000; nothing enters the pool's reserves that has not been issued; the pool's ICT reserve never goes negative; no call moves funds out of the pool except a swap; dividends paid per settlement equal the validators' share less takes.


## 8. Modules `utility-metrics`, `payments` and `phase-control`

`utility-metrics` decides each subnet's share of issuance in Phase 3 from on-chain data only, with the same structure as Phase 2 (Section 6: each subnet claims up to `SubnetCapPpm` by its own scores, the claims together at most 1 − `Sn0FloorPpm`, SN0 the rest; rewritten 8 Dec 2026); `payments` pays user revenue out 50/38/12 like issuance; `phase-control` switches phases on.

**Metrics, updated once per epoch as 30-day exponential moving averages (90-day for L once the marketplace opens, Section 10)**

| Symbol | Definition | Used in |
| --- | --- | --- |
| L | The ICT in the subnet's pool, as the moving average `StakeAvg` of Phase 2 (mean age 15 days) | Phases 2 and 3 |
| R | User revenue routed to the subnet through `payments`, in ICT | Phase 3 |
| F | Burned fees, counted only on each account's net daily flow per subnet | Phase 3 |

**Allocation (rewritten 8 Dec 2026)**

```latex
\begin{aligned} U_s &= 0.45\,\min\!\left(\frac{\bar L_s}{L_{full}}, 1\right) + 0.45\,\min\!\left(\frac{\bar R_s}{R_{full}}, 1\right) \\ &\quad + 0.10\,\min\!\left(\frac{\bar F_s}{F_{full}}, 1\right) \\ \text{claim}_s &= \text{SubnetCapPpm} \times U_s \end{aligned}
```

If Σ claims ≤ 1 − `Sn0FloorPpm`, each subnet gets its claim; otherwise each gets claimₛ × (1 − `Sn0FloorPpm`) / Σ claims. SN0 gets the rest. There is no floor for new subnets (they start at 0 and grow into their claim) and no redistribution of unclaimed issuance between subnets: what the subnets do not claim stays with SN0. `L_full` = `SubnetFullStake` (100,000 ICT); `R_full` and `F_full` are *proposed* at 500 ICT and 50 ICT of 30-day average a day; all three and the weights are on the Parameters track. Phase 2 is the case with weights (1, 0, 0); when `Phase3` switches on, the weights move linearly to (0.45, 0.45, 0.10) over 180 days. The weights 0.45 / 0.45 / 0.10 are the recommendation from Section 2.6. The earlier draft (shares normalised between subnets, a 1 % floor for a subnet's first 30 days and an 18 % cap, as in `ict-economics::allocation`) is dropped: it handed the whole subnet pot to however few subnets existed. Those helper functions are not used by the runtime.

**Revenue cap (*proposed* 20 Nov 2026).** The issuance a subnet gains through R in an epoch may not exceed k × the ICT value burned from its revenue in that epoch (half of the Alpha bought with revenue, valued at the epoch's average price), with k = 0.8. Self-paid revenue then costs more than the issuance it returns, whoever pays it. The part of a claim that R cannot use under the cap is not redistributed: SN0 keeps it. Not simulated yet (Section 9). The addendum of 20 Nov 2026 also proposed replacing L with net stake inflow; that is not adopted, because Section 2.3 found that net ICT staked degenerates to an equal split.

**Payments (`payments`)**

- Gateway operators register and post a bond. Users pay in ICT (stablecoin payments are swapped to ICT by the gateway before settlement).
- For each batch of requests, the serving validator co-signs a usage receipt; the gateway settles receipts per epoch with `settle(netuid, receipts_root, amount)`.
- Settled revenue is paid out in the next settlement 50/38/12 like issuance, the validators' part through `dividends` (Section 7). Neither revenue nor issuance buys Alpha.
- Receipts are published to the data-availability layer; a fraudulent receipt slashes the gateway bond.

**SN0 payments (Phase 1, *proposed*).** SN0 has no Alpha token, so payments for SN0 work settle into an epoch pot: 70% goes to miners pro rata to their W for the epoch, exactly like issuance; 10% to validators pro rata to their consensus weight; 20% buys ICT and burns it. Who served a paid job does not change what anyone is paid. Paying for fake jobs therefore spreads the payment over all miners, burns 20% and returns to the payer only its own capacity share. Users may pay in ICT, at a discount, or in USDC, which the gateway converts through the ICT⇄USDC atomic swap or another venue before settlement.

**Phase control (`phase-control`)**

| Switch | Turns on | Requires |
| --- | --- | --- |
| `Phase2` | `register_subnet`, Alpha, AMM | `register_subnet`: the five unlock criteria of Section 4, checked on chain, no vote needed. Alpha and AMM: installed by a runtime upgrade after an audit, before the unlock (criterion 5) |
| `Phase3` | Phase 3 allocation formula, revenue paid out | Gate 2 criteria (whitepaper Section 11) and a passed referendum |

Switches can only move forward. Each switch takes effect at the start of the epoch after a 14-day enactment delay.

## 9. Open questions and next step

**Decisions needed before step 2**

- [x] Done: the changes in Sections 2.6 and 10.5 are in the whitepaper (v0.1, 14 Nov 2026).
- [x] Decided: the ICT side of the deposit is returned as it stands in the pool (Section 4).
- [x] Decided: Alpha is a transferable token traded in canonical pools through a marketplace (Section 10).
- [x] Decided: the chain is built on the Polkadot SDK solochain template.
- [x] Decided: no legal entity or chosen jurisdiction; the protocol, the marketplace front end and the reference software are open source and run by no one in particular. The development fund is an on-chain treasury governed by vote from genesis.
- [x] Decided: SN0 uses an open list of models, starting with the Qwen3.5 family; miners choose, and better models earn more per token (Section 5, 27 Nov 2026).
- [x] Decided: the network is named Incentium (incentium.org) and its coin ICT; both documents use these names.
- [x] Done: whitepaper references to a foundation are replaced with core contributors and on-chain governance.

**Simulation work still to do**

- The Phase 3 setup of Section 8 (claims by U with thresholds and the 6.25 % cap, L as pool ICT, weights 0.45 / 0.45 / 0.10, net-flow fee metric, SN0 keeping what is unclaimed) has not been simulated yet; Section 2 tested the earlier relative design and its parts separately. Simulate it, and calibrate `R_full` and `F_full`, before Phase 3 is switched on.
- Add an ICT price model and miner/validator selling pressure.
- Stress tests: a market crash (inflow drops 90%), a bank run on one subnet, and 32 subnets instead of 12.
- Calibrate the value factor G of each model against real hardware costs once testnet data exists.

Simulate the revenue cap (Section 8) with self-paid revenue at several sizes, and calibrate f, k and the pooled SN0 payment pot before Phase 3 is switched on.

**Step 2: chain build (done; mainnet live since 18 Nov 2026)**

1. Set up the repository: Polkadot SDK node, CI, reproducible builds.
2. Implement `ict-emission`, `subnet-registry` (SN0 only) and `work-verify` with unit tests that mirror the simulation's emission tests.
3. Implement `weights` with drand commit-reveal, and a first version of `consensus` that computes Yuma on-chain for SN0, to be replaced by the proof-based version.
4. Launch a closed devnet with SN0 and a reference miner, validator and pool.

**Status 19 Nov 2026 (repository `incentium-chain`, Polkadot SDK stable2610):**

| Component | Status | Tests |
| --- | --- | --- |
| `ict-economics` (issuance, AMM, buyback with price-aware injection, allocation, auction price, Yuma-lite) | Done | 27 passing; matches the simulation (10,506,000 ICT after 4 years) |
| `pallet-ict-emission` | Done | Passing |
| `pallet-subnet-registry` (SN0, automatic unlock, Dutch auction, subnet control and DAO, penalties, dead-subnet removal, cap ladder, on-chain endpoints) | Done | 28 passing |
| `pallet-weights` (hash commit-reveal per epoch) | Done | Passing, including a hash test vector shared with the Python validator |
| `pallet-work-verify` (bonds, spot-check quorum, slashing, three-strike ban, pools) | Done | Passing |
| `pallet-ict-consensus` (validator staking, Yuma-lite, epoch payout) | Done | Passing |
| Runtime (Aura, Grandpa, all Incentium pallets, devnet presets, `fast-epochs` feature) | Done | End-to-end Phase 1 test: issuance, stake, pool, commit, reveal, settlement and pool payout |
| Node (from the Polkadot SDK solochain template) | Runs mainnet | Built in CI (artifact incentium-node); mainnet on two servers with four genesis authorities |
| Reference miner and validator (Python) | Done | Passing against mock models, including a cheating miner that gets reported |
| Devnet launcher, SN0 bootstrap, runbook, CI with devnet smoke test | Done | CI not yet run |
| Governance (treasury, bounties, child bounties, multisig, referenda, conviction voting, launch-end hook) | Done | Runtime tests, including that the launch vault and the fund cannot vote |
| Mainnet scripts (keys, genesis, node, SN0, miner, watchdog, runtime upgrade) and runbook docs/MAINNET.md | Done | Used for the 18 Nov 2026 launch |

Mainnet has run since the evening of 18 November 2026, which started the launch period; it ends on 1 January 2027 (runtime 16). Not yet in the mainnet runtime: the EVM (`pallet-revive`, on the testnet since 22 Nov 2026; mainnet chain ID 428428 applied for) and the Hyperlane bridge (Section 14), the `access` module (Section 13) and the Phase 2–3 modules (`amm`, `buyback`, `alpha-assets`, `utility-metrics`, `payments`).

The status on 20 Nov 2026 and the changes that follow from the SN0 review are in Section 16.

One finding from the Rust port: price-aware injection keeps the Alpha side of a pool level, so the ICT side grows by the buyback budget and the Alpha price rises over time. This matches the simulation and is the intended effect: price-aware injection prevents dilution; it does not hold the price constant.

## 10. Alpha marketplace (simulation round 2)

An open marketplace where each subnet's own token (Alpha1 for SN1, Alpha2 for SN2, and so on) is swapped against ICT works, provided four safeguards are in place. Under them, Phase 3 allocation still follows subnet quality closely (rank correlation 0.98), and none of the tested wash-trading strategies paid off.

### 10.1 What was tested

The model from Section 2 was extended with an open market:

- **Transferable Alpha:** each AlphaN is a token that can be bought, held and sold without staking. Only staked Alpha receives the buyback distribution (from 25 Nov 2026: revenue buybacks only).
- **Traders:** speculative traders with 200,000 ICT of capital follow 7-day momentum, pull back toward the 90-day average price, and trade 1% (light) or 3% (heavy) of each pool's ICT reserve per day.
- **Cross-subnet swaps:** 30% of trader sales are routed straight into another subnet's Alpha through ICT, paying the fee twice.
- **Third-party liquidity providers (LPs):** outside LPs keep 50% of each pool's liquidity.
- **Attacks:** pumps, wash trading (same-day round trips and buy-one-day, sell-the-next) and a new liquidity-inflation attack, where an attacker parks liquidity in its own subnet's pool for 30 days.

Phase 2 results average 8 random seeds; attack results average 4 seeds and are noisy.

### 10.2 Effect of an open market on Phase 2

| Setup | Allocation vs quality (rank correlation) | Daily price volatility | Staker value (ICT out per ICT in) | Trader value |
| --- | --- | --- | --- | --- |
| Stake-only, no market | 0.88 | 1.5% | 1.46 | – |
| Market, light trading (1%/day) | 0.92 | 2.7% | 1.48 | 0.92 |
| Market, heavy trading (3%/day) | 0.50 | 6.9% | 1.46 | 1.01 |
| Heavy trading + third-party LPs | 0.71 | 6.1% | 1.44 | 0.93 |
| Heavy trading + LPs, LP liquidity excluded from L | 0.71 | 6.2% | 1.44 | 0.94 |
| Heavy trading, 90-day average instead of 30-day | 0.65 | 6.6% | 1.46 | 0.96 |

Light trading does no harm. Heavy speculation makes prices noisy, and because Phase 2 allocation is based on pool size and price, the noise reaches issuance. Deeper liquidity and a longer average both reduce this. Stakers do equally well in every setup; traders as a group lose money.

### 10.3 Phase 3 holds up

With user revenue in the formula, heavy trading barely matters. With 3% daily trading, the whitepaper weights (0.4 / 0.4 / 0.2, gross fees) gave a rank correlation of 0.93; the recommended setup (0.45 / 0.45 / 0.10, net-flow fees) gave 0.98, and 0.99 with light trading.

### 10.4 Attacks in an open market

Profit below is for an attacker controlling 50% of its subnet's issuance (owner, miners and validators colluding), in ICT.

| Attack | Unprotected | With safeguard | Safeguard |
| --- | --- | --- | --- |
| Wash trading, buy one day and sell the next, 20,000 ICT/day | +3,056 | −10,351 | Net-flow fee metric, fee weight 0.10 |
| Wash trading, same-day round trip, 20,000 ICT/day | −28,296 | −69,714 | Net-flow fee metric (the round trip counts as zero) |
| Pump 20,000 ICT, hold 30 days | +12,809 | +2,925 | 90-day average |
| Pump 20,000 ICT, hold 90 days | +22,151 | −1,525 | 90-day average |
| Park 100,000 ICT of liquidity for 30 days | +29,842 | −11,996 | LP liquidity excluded from L |

An owner acting alone (7.5% capture) lost money in almost every case; the largest exception was +4,803 ICT from a 90-day pump under the 30-day average.

### 10.5 Recommended marketplace design

1. **One canonical pool per subnet.** AlphaN trades against ICT in the protocol's own constant-product pool. The marketplace is a front end and router over these pools; a swap from AlphaN to AlphaM is routed through ICT and pays the fee on both legs.
2. **Alpha as a transferable token, with yield only for staked Alpha.** Holders can trade freely, but only Alpha that is staked receives the buyback distribution. This separates long-term stakers from traders.
3. **Third-party LPs welcome, but not counted in L.** Outside liquidity makes prices steadier and allocation more accurate, but it must not raise a subnet's share of issuance. Only protocol-owned liquidity and staked positions count.
4. **Use a 90-day average for L once the market opens.** It cuts the gain from pumps to around break-even, and with heavy trading it also tracked quality better than 30 days (0.65 vs 0.50).
5. **Keep the Phase 3 changes from Section 2.6:** net-flow fee metric and weights 0.45 / 0.45 / 0.10.

### 10.6 Not yet covered

- Trading on outside venues (other DEXs, exchanges) once Alpha is transferable. The metrics read only canonical pools, and arbitrage should keep prices aligned, but this is not simulated.
- Regulation: a marketplace front end for trading tokens may count as a crypto-asset service under MiCA, even if the pools themselves are non-custodial protocol code. This needs legal review before the marketplace opens.

## 11. Launch period (decided 14 Nov 2026, reward split updated 19 Nov 2026, end date 29 Nov 2026)

The first weeks of mainnet are a launch period in which the network can be built up quickly. Mainnet started on 18 November 2026; the period ends automatically on 1 January 2027 (decided 29 Nov 2026; it was first set at 90 days, ending at block 648,000). From then on Incentium is fully open to everyone on the same terms. The participation rules designed for a mature, open network with many independent operators — registration fees, minimum validator stake and the per-key work cap — take effect when the period ends, so they do not slow down the start. In return, only 25% of the ICT the network pays out for work done in the launch period is paid at once; the other 75% is locked and released gradually.

**What applies in the launch period**

| Item | Launch period (until 1 January 2027) | From 1 January 2027 |
| --- | --- | --- |
| Registration of miners and validators | By the launch operator's registration service (`scripts/register_service.py`), with single-use invite codes handed out in advance (decided 8 Dec 2026); no fee | Open to everyone for the fee (`NeuronFee`, 1 ICT at base; doubles after a 600-block interval with more than `REG_TARGET` = 3 registrations, falls 10 % after a quieter one; burned). The registration service pays it for the first 1,000 new miners from the Miner onboarding bounty (at most 2 ICT each, never a fourth registration in one interval); then miners pay it themselves |
| Validator minimum stake | None | 1,000 ICT |
| Genesis allocation | 100 ICT to the launch operator for transaction fees and first stake, counted in the 21M cap | – |
| Rewards | 25% paid at once; 75% locked per account in an on-chain launch vault | Paid directly |
| End | Automatic in the first block whose parent's timestamp is at or after 1 January 2027 00:00 UTC (`LaunchEndsAt` = 1,798,761,600,000 ms), at the latest at block 648,000; can be ended earlier, never extended | – |

**Lock on launch-period rewards**

For work done in an epoch that started during the launch period, 25% of each reward is paid at once and 75% goes to the launch vault, recorded per account. The locked part is released as follows, counted in blocks from the end of the launch period (1 January 2027; dates assume 12-second blocks):

| Time after the end | About | Share of the locked part unlocked |
| --- | --- | --- |
| 0–2 months | 1 Jan – 1 Mar 2027 | 0% |
| 2 months (60 days) | 2 Mar 2027 | 10% |
| Every further 2 months | +60 days | +10% |
| 20 months (600 days) | 23 Aug 2028 | 100% |

Accounts collect their unlocked share with `claim_launch_rewards`. The schedule is enforced by the runtime; nobody can release vault funds faster. The development fund's 10% share of issuance is not locked: it sits in the on-chain treasury and can only be spent by governance vote.

**Expected amounts:** the period lasts about 43 days, so about 310,000 ICT are issued in it (the exact figure depends on block times). Miners and validators earn about 279,000 ICT: about 70,000 are paid during the period and about 209,000 (1.0% of maximum supply) go into the launch vault. The other roughly 31,000 ICT go to the development fund.

**Implementation (in `incentium-chain`, tested):**

| Item | Module | Rule |
| --- | --- | --- |
| `BootstrapUntil`, `BootstrapOperator` | `subnet-registry` | Set in genesis: 648,000 blocks and the launch operator; `BootstrapUntil` is moved to the end block when the end date is reached |
| `LaunchEndsAt` | runtime, `governance` | 1 January 2027 00:00 UTC (runtime 16). In each block's `on_initialize`, if the period is still running and the parent block's timestamp has reached the date, the period ends in that block (event `LaunchEndDateReached`). It can only shorten the period |
| `register_neuron` | `subnet-registry` | Anyone registers on any subnet (decided 27 Nov 2026). The fee follows demand: it doubles after a 2-hour interval with more than 3 registrations and falls 10 % after one with fewer, never below the subnet's base fee or above 1,000 ICT. A full subnet (1,024 slots) gives the uid of the neuron with the lowest earnings score (7/8 kept per epoch, payouts added) that is past its 7-day immunity and holds no validator stake to the newcomer; nobody is paid for that uid in the epoch it changed hands. In the launch period the launch operator still registers without a fee, for the free registration service |
| `end_bootstrap` | `subnet-registry` | Ends the launch period early; it cannot be extended or restarted |
| `stake` | `ict-consensus` | No minimum stake in the launch period |
| Launch vault, `LaunchLocked`, `claim_launch_rewards` | `ict-consensus` | Pays 25% of launch-period rewards at once (LaunchImmediatePpm = 250,000) and locks 75%; 2-month lock, then 10% every 2 months |
| `pre_issued` | `ict-emission` | The 100 ICT genesis allocation counts against the 21M cap |
| `bootstrap` preset, `make_bootstrap_spec.py` | runtime, scripts | Mainnet template; the script inserts the real keys and rejects development keys |

A runtime test runs the whole period: registration and stake from the 100 ICT allocation, payouts into the vault, open registration at the end, 25% paid at once, nothing of the locked part claimable before 2 months after the end, 10% at 2 months and everything at 20 months. A second test checks that the period ends by itself in the first block after 1 January 2027, removes sudo, creates the bounties and never moves the end again.

**End of the launch period (runtime, `governance`):** in the block where the launch period ends, the runtime itself carries out three disclosed steps. Nobody has to act.

1. It removes the sudo key; from then on every change goes through on-chain governance.
2. It creates and approves three bounties from the development fund: 1,200 ICT for miner onboarding (added 8 Dec 2026 with `launch.set_plan`: the curator pays it in parts to the registration service's account, which pays the network fee for the first 1,000 new miners after the launch period, at most 2 ICT each and never a fourth registration in one 600-block fee interval; then miners register with their own ICT), 25,000 ICT for marketing (curated bounties) and up to 50,000 ICT for listing ICT on a recognised exchange. The fund held 13,053 ICT on 8 December 2026 and grows by about 650 ICT a day, so it holds about 28,700 ICT on 1 January 2027: the onboarding and marketing bounties are funded first, in January, and the listing bounty when the fund has grown enough, about 75 days later at that pace (around the end of March 2027).
3. It appoints the curator: a 2-of-3 multisig created at genesis from three separately stored keys, held at first by the launch operator. Governance can replace the curator at any time.

**Governance from genesis:**

| Item | Rule |
| --- | --- |
| Development fund | `pallet-treasury` on the fund account; spends paid once a day; unspent funds are not burned |
| Referendum tracks | Root (runtime changes and all protocol settings: 75 % approval at the end of a 7-day vote, 7 days before it takes effect), Treasurer (large spends), Small spender (up to 1,000 ICT), Parameters (runtime 12: a fixed list of calls — `set_fund_share`, `set_validator_share`, `set_endpoint_share` (with the `endpoints` pallet), `set_min_spacing`, `set_max_subnets`, `set_tier`, the staking calls `set_validator_count`, `increase_validator_count`, `scale_validator_count`, `set_staking_configs`, and `set_required_return`, `set_next_bonus_ppm` — each within its pallet's bounds; 50 ICT decision deposit, 1 day prepare, 7-day vote, 1 day confirm, 1 day before it takes effect; approval 100 % falling to 60 %, support 30 % falling to 3 %), Emergency (runtime 11, installed on the testnet by referendum as a rehearsal without sudo, then on mainnet with runtime 17: authorizes a runtime upgrade only; 1,000 ICT decision deposit, 1 h prepare, up to 2 days deciding, 3 h confirm, 1 h before it takes effect; approval 100 % falling to 90 %, support 50 % falling to 20 %; about 5 hours with broad, fast support), Protected (runtime 16: protected parameters only, today `set_sn0_floor`; 100 ICT decision deposit, 1 day prepare, 7-day vote, 1 day confirm, at least 30 days before it takes effect; approval 100 % falling to 75 %, support 50 % falling to 5 %) |
| Runtime upgrades | Decided by hash: a referendum on `authorize_upgrade(blake2_256(wasm))` (Root or Emergency track) needs no preimage. Once enacted, anyone uploads the code with `system.apply_authorized_upgrade`; the chain takes it only if the hash matches, the spec name is unchanged and the spec version is higher, and charges no fee. Tool: `scripts/governance.py` (propose-upgrade, vote, status, apply-upgrade) |
| Voting | Conviction voting; vote locking period 7 days; submission deposit 1 ICT; undecided proposals time out after 14 days |
| Turnout | Counts only ICT that can vote; the launch vault, the fund, the subnet pot and stake and work accounts are left out |
| Bounties | Child bounties under each bounty; 3-day payout delay, during which governance can stop an award; the curator must show activity every 90 days |
| Portal | governance.incentium.org, voting with Talisman or SubWallet |

## 12. Miner onboarding

A new miner should earn their first ICT within 15 minutes, without opening ports, running a node or holding ICT first. Onboarding offers three entry points that share one technical base.

### 12.1 Entry points

| Entry point | For | How it works |
| --- | --- | --- |
| Pool | Anyone, no hardware | A web page: connect a wallet and stake ICT in a pool run by a professional miner; payout is pro rata (pools in `work-verify`, Section 5). |
| Incentium Miner app | Mac or Windows PC with a GPU or Apple Silicon | Install and press Start. The app lists the open models the machine can run within a quarter of its memory and suggests the best, downloads the pinned file and checks its hash, creates a wallet with a recovery phrase, registers the miner and shows earnings. |
| One-line install | GPU servers and cloud | `install.sh` or a Docker image (`incentium-miner start`); ready-made templates on GPU rental services. |

### 12.2 Technical requirements

1. **Pull-based tasks.** The miner opens an outbound connection to validators or a relay and fetches its tasks. No inbound port is needed, so it works behind any home router. This replaces the inbound endpoint in the current reference neuron.
2. **No own node.** The miner talks to public RPC endpoints (at least two, run by different operators). An embedded light client (smoldot) can replace them later.
3. **No ICT needed to start.** On testnet a faucet funds registration. On mainnet the first registration is sponsored and repaid from the miner's first payouts.
4. **Pinned models and automatic updates.** Model hashes are stored on chain, and the app updates itself when the protocol changes.

### 12.3 Delivery order

| Step | Deliverable | Ready by |
| --- | --- | --- |
| 1 | Pull-based task protocol in the reference neuron | Testnet |
| 2 | Install script and Docker image | Testnet |
| 3 | Public RPC endpoints and testnet faucet | Testnet |
| 4 | Desktop app for Mac and Windows (Tauri, llama.cpp built in) | Day 90 of mainnet |
| 5 | Pool web page over the existing pallets | Day 90 of mainnet |
| 6 | Onboarding test with outside users (a mainnet readiness criterion) | Before mainnet |

Registration is open to anyone (decided 27 Nov 2026); in the launch period (until 1 January 2027) the launch operator's free registration service registers new miners without a fee.

## 13. Public access and stake-for-access

The public reaches the network's models through a gateway, not through individual miners. The first gateway is a free public demo run by the launch operator; once ICT circulates, larger shares of capacity are reserved for wallets that lock ICT for access.

### 13.1 Request path

A user or app calls the gateway's OpenAI-compatible API (for example `chat.incentium.org`). The protocol's draw picks a miner of the requested model (Section 5, Assignment), limited to miners within the latency bound, and the gateway returns the answer. Validators spot-check a share of gateway traffic in the same way as their own tasks. Miners see the content of requests, so the terms state that sensitive data must not be sent; trusted execution (TEE) can remove this limit later.

**Streaming, failover and batch (*proposed*).** Miners keep an outbound WebSocket open to the gateway, so answers stream token by token without inbound ports; if a miner drops mid-answer, the gateway continues on another miner. Checks run after delivery. Besides real-time chat the gateway offers a batch API: jobs that can wait up to 24 hours are split into pieces of one to two minutes and served by tier-0 PCs at a lower price. A paid tier (per million tokens) sits beside stake-for-access, the API is listed on OpenRouter, and a private tier routes confidential work only to approved operators or TEE machines.

### 13.2 Access tiers

| Tier | Requirement | Capacity |
| --- | --- | --- |
| Free | Bot check, no wallet | A few messages per day per user and IP |
| Holder | Wallet signed in (Talisman, SubWallet, Polkadot.js) and ICT locked for access | Pro rata to the account's share of all ICT locked for access |
| Developer | Larger lock, API key bound to the wallet | Higher rate limits and API access |

Sign-in uses a signed message (no transaction, no fee): the gateway checks the sr25519 signature and reads the account's locked amount from chain.

### 13.3 Module `access` (new)

- `lock_for_access(amount)` locks ICT in the caller's own account; the tokens never leave the wallet.
- `unlock(amount)` starts an unbonding period (proposed: 7 days), after which `withdraw` releases the tokens. Locked balance cannot be moved or used twice, which prevents the same ICT from granting access to many wallets.
- Storage: locked amount per account and the network total, so a gateway can compute each account's share.

### 13.4 Rules and timing

- **Gateway traffic** counts towards miner rewards like any other task, because the protocol, not the gateway, assigns it (Section 5, Assignment): a gateway operator cannot route traffic to its own miners, and payments are pooled per epoch (Section 8).
- **Abuse protection:** per-user and per-IP limits, a bot check (for example Cloudflare Turnstile) in front of the free tier, and a queue with a clear message when capacity is full.
- **Timing:** the gateway is built and tested against the devnet now. The public demo opens when Qwen3.5-9B (on GPU) is open, about day 90 after genesis (mid-February 2027), because the CPU-only 2B model is too slow for a public showcase. Holder and Developer tiers open once ICT can be traded, since almost all ICT issued before day 90 sits in the launch vault.
- **Legal:** terms of use, AI disclosure and data retention (preferably none) are set before the public opening; how stake-for-access affects the token's assessment under MiCA is part of the pre-launch legal review.

## 14. EVM compatibility and bridge to Base

ICT reaches EVM wallets and exchanges through a Hyperlane Warp Route between the Incentium chain and Base. The route opened on mainnet on 4 December 2026, earlier than the original plan (about day 90, after an external audit, by referendum), as a **Beta run by ict-swap.com**, an external provider, in the same way as the atomic swap's trading page (Section 18). It is not part of the protocol, was not decided by referendum, and uses no protocol funds. The original conditions, an external audit and independent signers, remain the next steps (14.3).

### 14.1 Design

1. **EVM on the Incentium chain.** The runtime adds `pallet-revive` (REVM backend, pallet index 30), so MetaMask and Solidity contracts work directly on the chain; Ethereum JSON-RPC comes from Parity's `eth-rpc` server beside a node. (Frontier was planned first but has no release for the SDK version the chain runs.) Each EVM address maps to a native account; ICT keeps 9 decimals natively and is shown with 18 decimals in the EVM. **Status (1 Dec 2026):** on the testnet since 22 Nov 2026 (RPC `https://evm-testnet.incentium.org`, chain ID 20261118); on mainnet since runtime 17 (30 Nov 2026), public RPC `https://evm.incentium.org`, chain ID 428428. Both IDs applied for in ethereum-lists/chains on 29 Nov 2026; the mainnet entry moves from *incubating* to *active* with the public RPC. Still to do on mainnet: `pallet-revive` benchmarks on the mainnet hardware, and an EVM block explorer.
2. **Hyperlane core** contracts are deployed on the Incentium EVM with Hyperlane's own tooling (`hyperlane core deploy`; Hyperlane domain `428428`). They are Hyperlane's standard, widely used contracts; no bridge code is written in-house. On Base the route uses Hyperlane's existing core deployment.
3. **Warp Route Incentium ↔ Base** (`hyperlane warp deploy`): native ICT is locked as collateral in a `HypNative` contract on the Incentium chain, and an equal amount of ICT is minted on Base by a `HypERC20` contract, address `0x47Ed7dC5024CD3a57EEDE3e27284b999409bDa28` (18 decimals). Moving back burns the ERC-20 and releases the locked ICT. Locked ICT always equals the ERC-20 supply, so the 21,000,000 cap is unchanged.
4. **Checks on each message.** Into Base, the interchain security module (ISM) requires all of: signatures from 2 of 3 validators, each run on its own server by the operator, with signatures published to cloud storage; a rate limit; and a pause switch. Into Incentium, 3 of 5 of Hyperlane's own validators for Base must sign (Abacus Works, Zee Prime, Substance Labs, Luganodes, Enigma), with the same rate limit and pause. A relayer run by the operator delivers the messages; no fee is charged for delivery.
5. **Pages.** `bridge.ict-swap.com` (Hyperlane's bridge interface): connect MetaMask, choose the direction and amount, confirm; the page shows progress. `ict-swap.com/bridge/` explains the route and links it with the DEX pool.

### 14.2 Security

| Measure | Today (Beta, from 4 Dec 2026) | Next step |
| --- | --- | --- |
| Rate limit | 25,000 ICT per 24 hours in each direction; a larger transfer waits and is delivered when the limit allows | Raised step by step as the route proves itself |
| Pause | Pause switch held by the owner, `0x01C65ac8CD7D32336b54dfEEFCC8b485607741Da` (ict-swap.com) | Owner moved to a multisig (Safe); a pause key for governance |
| Supply monitoring | A guardian program checks without pause that ICT on Base ≤ ICT locked on Incentium; on a breach it pauses the route and sends an alert, and it reports any change to owner, ISM, limit or pause state | Published dashboard |
| Signers | Into Base: 3 validators run by the operator on separate servers (disclosed). Into Incentium: Hyperlane's validators | Independent operators; keys in hardware security modules |
| Audit | None yet | External audit of the EVM integration and the Hyperlane configuration |
| Trust model | Multisig ISM | The ISM can be replaced without redeploying the route, towards a light client or ZK proofs |

### 14.3 Liquidity and delivery

An ICT/USDC pool on a Base DEX opened with the bridge: a concentrated-liquidity (Slipstream) pool on **Aero** (formerly Aerodrome), pool `0x99B4036E25Ecb393fd9e3b2ABe56977b0f1145A3`, seeded on 4 December 2026 by the operator with 8,000 ICT offered from 0.50 USDC per ICT and upward. The development fund was not used. Anyone can trade and anyone can add liquidity.

| Step | Deliverable | Status |
| --- | --- | --- |
| 1 | EVM (`pallet-revive`) in the runtime, address mapping and decimals | Testnet: done 22 Nov 2026. Mainnet: done 30 Nov 2026 (runtime 17), public RPC `https://evm.incentium.org` 1 Dec 2026; benchmarks on the mainnet servers still to run |
| 2 | Hyperlane core and Warp Route against Base Sepolia | Done on the testnet |
| 3 | Mainnet route with caps, bridge page and guardian | Done 4 Dec 2026, as a Beta run by ict-swap.com |
| 4 | ICT/USDC pool on a Base DEX | Done 4 Dec 2026 (Aero) |
| 5 | Owner to a multisig; external audit; independent signers with keys in HSMs | Next: owner within 30 days of opening; audit and signers before the limits are raised substantially |

## 15. Subnet categories (*proposed* 20 Nov 2026)

Six subnet categories are defined before Phase 2, each with a standard unit, a standard verification module and a standard on-chain payment contract. Categories carry no issuance share: Section 8 applies to every subnet alike. They exist so that revenue is measured the same way everywhere and new teams start from working code.

| Category | Unit metered by `payments` | Verification module | Template |
| --- | --- | --- | --- |
| 1. Compute rental | GPU-hour | Hardware attestation, uptime probes, test jobs | To be written |
| 2. AI inference (incl. verifiable and confidential) | Tokens, requests | Prefill spot checks (Section 5) | SN0 |
| 3. Data, search and storage | Queries, GB-month | Retrieval checks, storage proofs | To be written |
| 4. Model building | Delivered model or adapter | Hidden, rotated test sets | To be written |
| 5. Applied AI for a sector | Completed task | Reference answers, customer rating | To be written |
| 6. Forecasts and signals | Signal subscription | Scored against outcomes afterwards | To be written |

A seventh, open category covers anything else and uses the generic receipt format of Section 8. A subnet declares its category in `set_subnet_identity`; the category selects the metering unit its gateway receipts must use. Order: category 2 runs today as SN0; category 1 comes next because it reuses SN0 hardware; categories 3–6 open to outside teams with Phase 2.

## 16. Implementation status and required changes

On 26 November 2026 the testnet runs runtime 12 (subnet registration and issuance sharing, open block production, the Parameters track and Alpha), installed by sudo from runtime 10, and a referendum installing runtime 11's Emergency track without sudo takes effect about 4 December. A full rehearsal of Alpha with a bought SN1 runs on it now. Mainnet runs the Phase 1 core (runtime 8 with the swap) and gets runtime 17 (which includes 10–16, without the EVM) with sudo before the launch period ends on 1 January 2027 if possible, otherwise by referendum. Most changes from the SN0 review are in the reference neuron, not the runtime. The table lists, per area, what the code does today, what has to change, where, and what kind of step it is.

| Area | In the code today | Change or action | Where | Kind of step |
| --- | --- | --- | --- | --- |
| Issuance | Done; mainnet since 18 Nov 2026. Runtime 16 (built 29 Nov 2026, tested): the fund's, block producers' and endpoints' shares come out of SN0's part only (`SubnetsShare`) | Mainnet upgrade with runtime 17 | `ict-emission`, `ict-consensus` | Runtime upgrade |
| Launch period and vault | Done; runtime 16 ends the period on 1 January 2027 (`LaunchEndsAt`); 25% paid, 75% locked, released from 2 months to 20 months after the end | Mainnet upgrade with runtime 17 before 1 January 2027; otherwise sudo `end_bootstrap` on 1 January 2027 gives the same end | runtime `governance`, `subnet-registry`, `ict-consensus` | Runtime upgrade |
| SN0's floor | Runtime 16: `Sn0FloorPpm` (50 %) in `ict-consensus`, changed only by `set_sn0_floor` on the Protected track (75 %, 30-day time-lock) | Mainnet upgrade with runtime 17 | `ict-consensus`, runtime `governance` | Runtime upgrade |
| Governance | Done: treasury, bounties, multisig, referenda, conviction voting, launch-end hook; Emergency track and upgrades by hash (runtime 11); Parameters track (runtime 12); `scripts/governance.py`; incentium.org/governance with voting and deposits from one's own wallet | Finish the referendum rehearsal on the testnet; sudo in a 2-of-3 multisig until 1 January 2027; simulate turnout against the Root and Parameters thresholds | runtime `governance` | Referendum on testnet, runtime upgrade |
| Block production | Mainnet: Aura and GRANDPA with four genesis keys on two servers; a third full node serves as bootnode and rpc2. Runtime 12: `pallet-block-producers` with staking, session, offences and bags list (Section 17); on the testnet since 26 Nov 2026; incentium.org/validators reads the set from the chain | Rehearsal with outside candidates on the testnet; bond, nominate, set keys and validate from the Validators page; benchmarked weights; mainnet with runtime 12; recruit at least 7 independent producers | `pallets/block-producers`, runtime | Runtime upgrade, recruitment |
| Subnets (Phase 2) | Runtime 10 on the testnet (now inside runtime 12): automatic unlock (four criteria from runtime 17), Dutch auction, issuance sharing, staking per subnet, subnet control and DAO, penalties, dead-subnet removal, cap ladder, spread settlement, `SubnetRegistryApi`; incentium.org/subnets | Mainnet upgrade with runtime 17 (before 1 January 2027, or by referendum after); a miner bond per subnet | `subnet-registry`, `ict-consensus` | Runtime upgrade |
| Model list | Four fixed tiers on chain; tier 0 (Qwen3.5-2B) open, tiers 1–3 closed. The open model list is built (branch `feat/models`, not yet on any chain) | Replace the tiers with the open model list (Section 5, 27 Nov 2026): `Models` storage with hash, memory need, G, tolerance and status; `set_model` on the Parameters track; validator model declarations and the three-validator rule; miners declare and change their model; transition window; embedding job type | `work-verify`, `subnet-registry`, `neuron/` | Runtime upgrade, software release, governance call |
| Task source | Synthetic prompts (`SN0 task <epoch>:<uid>:<i>: <nonce>`), 8 per miner per epoch, at most 32 tokens | Public-goods queue and hidden control tasks; later paid jobs from the gateway | `neuron/validator.py` | Software release |
| Task fetching | Miner polls validators every 5 s and gets a fixed task count | Protocol assignment by capacity with a drand-seeded draw; WebSocket streaming for real-time models | `neuron/miner.py`, `tasks.py` | Software release |
| Work units | W = T × Q × A × G; T = output tokens capped at the task's limit | T by token type; G per model from quality and measured cost per token, quarterly recalibration | `neuron/scoring.py`, model list | Software release, governance |
| Spot checks | Regenerates the answer; default share 25% (devnet value); local random draw | Prefill scoring; 1–5% on mainnet; drand-seeded draw | `neuron/validator.py`, `scoring.py` | Software release |
| Slashing and pools | Done: quorum reports, 10% slash, three-strike ban, pool bonds and pro-rata payouts | None | `work-verify` | – |
| Weights | Hash commit-reveal per epoch | drand time-lock (Section 6) | `weights` | Runtime upgrade |
| Consensus | Yuma-lite computed on chain for SN0 | Proof-based Yuma when subnets outgrow on-chain computation (Section 6) | `ict-consensus` | Runtime upgrade |
| ICT⇄USDC swap | Version 1 on mainnet since 24 Nov 2026 (runtime 8; contract 0x118B45764555B57c0886D53978de4aa0D0D32e55 on Base, with a 0.1 % fee and a pause guardian held by the launch operator, free reservations). Version 2 (Section 18) on branch `feat/swap-v2`, 26 Nov 2026: no fee, no pause, no arbiter, deposits half returned and half burned, deadlines extended by downtime; 25 pallet, 21 contract and 6 keeper end-to-end tests pass; in mainnet runtime 17 (branch `mainnet-spec17`, 29 Nov 2026) with retire keys and the `SwapTermsToV2` migration; version 1 paused on Base 29 Nov 2026 | Testnet runtime with version 2 and a Base Sepolia contract, full run including failure paths; benchmarked weights; replace `ValidateUnsigned` before April 2027; audit together with Alpha; Base mainnet contract, then pause version 1; trading page reading both chains directly | `pallets/ict-swap`, `swap/` | Audit, runtime upgrade, contract deployment |
| Explorer | Live at explorer.incentium.org; swap events classified in code but not yet deployed | Deploy swap events; from Phase 2 show allocation inputs per subnet and epoch | `explorer/` | Software release |
| Alpha and Phase 3 economics | Alpha rules decided 25–26 Nov 2026 and simulated (`sim/DECIDED.md`); `subnet-pools` built to them (real reserves, opening after 10 days, hold-back, price limits, dividends and take), connected to the registry and consensus with the bootstrap rule; 23 pallet tests; in runtime 12 on the testnet, where SN1 was bought on 26 Nov 2026 and its pool opens 10 days later; incentium.org/pools stakes from one's own wallet | Finish the rehearsal (opening, staking, a crash test, dividends, take); audit; then `utility-metrics`, `payments`; add the revenue cap and the pooled SN0 payment pot; simulate the Phase 3 setup as a whole | `pallets/subnet-pools`, new pallets | Rehearsal, audit, runtime upgrade |
| Gateway and access | Not built | Gateway with streaming, failover, batch and payment receipts; `access` module (Section 13) | New service, new pallet | Build, legal review |
| Miner onboarding | Pull-based miner; node for Mac and Windows; `install-miner.sh` picks the model on Linux; the model takes at most a quarter of memory | Model picker in the app listing every open model the machine can run; test the Linux installer on an NVIDIA machine; pool web page, Docker image (Section 12) | `neuron/`, `scripts/` | Software release |
| EVM and bridge | Testnet: `pallet-revive` since 22 Nov 2026, Hyperlane test route. Mainnet: `pallet-revive` in runtime 17 since 30 Nov 2026, public EVM RPC `https://evm.incentium.org` (1 Dec 2026); chain IDs 20261118 (testnet) and 428428 (mainnet) applied for 29 Nov 2026 | Benchmark `pallet-revive` on mainnet hardware and install the weights; EVM block explorer; bridge after an audit | Runtime, contracts | Decision, then build and audit |
| Legal | No legal entity | Review of the contracting party for paid users, GDPR for the gateway, MiCA for trading and marketing, EU AI Act Article 50 | – | External advice |

None of the proposed changes touches protected parameters (maximum supply and halving, for ICT and every Alpha token). The 50% issuance-funded buyback floor was dropped on 25 Nov 2026, before any Alpha module was built.

## 17. Open block production (runtime 12)

*Decided 26 Nov 2026.* Anyone can stand as a block producer or back one with ICT, and the chain elects the set every day. Aura stays the block engine and GRANDPA gives finality; the election is nominated Proof of Stake. Block producers and subnet validators are separate roles.

| Item | Value |
| --- | --- |
| Session | 1,800 blocks (6 h) |
| Era | 4 sessions = 7,200 blocks (1 day) |
| Elected seats | 20 while the genesis keys keep their reserve seats, then 24; the Parameters or Root track may change it (at most 100) |
| Candidate minimum bond | 100 ICT |
| Nominator minimum bond | 10 ICT, up to 16 candidates each |
| Election | On chain, sequential Phragmén, up to 1,000 voters ordered by stake (bags list) |
| Unbonding | 7 eras |
| Slash deferral | 6 eras; a Root or Emergency referendum can cancel a deferred slash |
| Payout history | 84 eras |

**Pallets.** `pallet_authorship` (era points), `pallet_staking` (bonding, nominating, exposures, rewards, slashing), `pallet_session` with `historical` (the producer set and session keys; Aura and GRANDPA keys rotate through it), `pallet_offences` (GRANDPA equivocation reports), `pallet_bags_list`, and `pallet-block-producers` (this repository: the genesis keys' reserve, the offline rule and the reward pot).

**Rewards.** `ict-emission` sends `ValidatorShare` (2 % of issuance) to the reward pot instead of the fund, and transaction fees, burned before, go to the same pot. At the end of each era the pot's balance is burned and reported as the era's payout; `payout_stakers` mints it again to producers and nominators by era points, after each producer's commission. Supply is unchanged, except that rewards nobody claims within 84 eras stay burned.

**Slashing and offline.** A GRANDPA equivocation can be reported by anyone with a membership proof; the slash is at least 10 % of the offender's and its nominators' exposure, deferred 6 eras, then burned, and the offender is disabled for the rest of the era. A producer elected for an era that writes no block in it gets no reward and is removed as a candidate at the start of the next era; it can stand again with `validate`. Going offline is not slashed.

**The genesis keys' reserve.** The four genesis authorities are stored in `GenesisValidators`. While `ReserveActive`, the session manager adds them to every elected set. At each new era the pallet counts elected producers that are not genesis keys; when that count has been at least 7 in each of 30 consecutive eras, `ReserveActive` turns off for good, the seat count rises by 4, and the genesis keys leave at the next era. They may still stand as ordinary candidates. Root may end the reserve earlier, never restart it.

**Migration of a live chain.** Session storage is seeded from the current Aura and GRANDPA authorities, paired by index; staking starts empty with the minimum bonds and 20 seats. Until candidates exist the election returns nothing and the genesis keys keep producing. The genesis keys need no funds and have no exposure, so they are never slashed. On the testnet the switch ran on 26 Nov 2026 without a stop in block production or finality.

**Open.** `session.set_keys` needs an ownership proof signed by the new keys, so the Validators page and installer must create the keys and proof on the node and submit them with `bond` and `validate`; benchmarked weights; a testnet rehearsal with outside candidates.

## 18. ICT⇄USDC atomic swap, version 2

*Decided 26 Nov 2026; replaces the first mainnet deployment. Order size limits removed 30 Nov 2026.* An order on one chain is filled against a hash-locked payment on the other: Incentium's `ict-swap` pallet holds the ICT side and the `IncentiumSwap` contract on Base the USDC side. No bridge and no third party holds funds. Version 2 removes every privileged address from the Base contract. The pallet has one, added in runtime 17 (below): the retire keys, which can only close the swap for good.

The swap is a temporary market until ICT is listed on a recognised crypto exchange; its trading page is marked as an external provider (decided 29 Nov 2026).

| Item | Version 1 (mainnet since 24 Nov 2026) | Version 2 |
| --- | --- | --- |
| Fee | 0.1 % of the USDC side, to a fixed address | None |
| Pause | A pause guardian held by the launch operator | None |
| Reservations | Free; anyone could reserve fills and let them expire, blocking orders | Deposit of 2 % of the fill, at least 2 ICT or 0.5 USDC; one open reservation per recipient per order |
| Deposit on a completed trade | – | Returned in full |
| Deposit on an expired reservation | – | Half returned to its payer, half burned; no arbiter |
| Incentium halts | Reservation deadlines pass during the halt | Deadlines are extended by the chain's downtime |
| Order size | 100 ICT until day 90, 1,000 ICT until day 120, 5,000 ICT after, by block height after genesis | No limit (decided 30 Nov 2026; mainnet runtime 18 and the Base contract deployed on the same day) |

**Why half is burned.** The two chains cannot see each other, so an expiry cannot tell whether the taker never locked (blocking an order) or the maker never confirmed. Burning half makes blocking cost 1 % of the fill, and nobody, maker included, gains from a failed trade, so there is no reason to let one fail on purpose. An honest taker whose maker never confirmed also loses 1 %; the taker's own funds on the other chain are refunded as before. Every case can be classified afterwards from the two chains' public data.

**Base contract.** Constructor `(usdc, genesisTime)` only. A burned half stays in the contract for good (`burnedDeposits`); no call can move it, and it is not sent to a dead address, so a USDC blacklist of that address cannot block an expiry. A deposit refund that USDC refuses, for example to a blacklisted address, is recorded in `owed` and paid later by `claimOwed(address)`, which anyone may call; it never blocks a claim or an expiry. Removed from version 1: `withdrawFees`, `setPaused`, `returnDeposit`, `payDepositToMaker`.

**Incentium pallet.** On `expire_reservation` (unsigned, callable by anyone after the deadline) half the held deposit is released and half burned with `burn_held`, reducing total issuance; event `DepositHalfBurned`. Removed: `DepositArbiter`, `set_deposit_arbiter`, `return_deposit`, `pay_deposit_to_maker`, `DepositDisputeWindow`.

**Rollout.** A testnet runtime with the version 2 pallet and a contract on Base Sepolia; a full run including a maker who never confirms, a taker who never locks, and a node halt during an open reservation; an audit together with Alpha; then the Base mainnet contract, the pallet with mainnet runtime 12, and a last use of version 1's pause guardian to stop new orders there (claims and refunds keep working). Governance may record the contract with `attest_swap`; from runtime 17 that is no longer an unlock criterion. An external audit of the contract and pallet is still advised.

**Retire keys (runtime 17, decided 29 Nov 2026).** `retire()` (call index 12) closes the swap for good: `place_sell`, `reserve` and `lock` fail with `SwapRetired` from then on, while `claim_reservation`, `expire_reservation`, `cancel_sell`, `refund_expired`, `claim_lock` and `refund_lock` keep working, so everything already open completes or is refunded. It can be called by any account in `RetireKeys` (a runtime constant) or by Root (governance). Mainnet: the launch operator `5Ck6msNWmNV9KaBid1HfNVguhitpaeqzms4AzetL4uW1btR1` and the curator multisig `5C6GAaKeEgn7t37UxgUJmvdA15Me65Kjv6F3UnwLVVQwBSEd`, each on its own; testnet: the testnet operator. The power is one-way: it cannot reopen or pause the swap and moves no funds. It is disclosed to be used only once ICT is listed; the chain cannot check that. Only a runtime upgrade changes the list. Event `SwapRetired { by }`.

**Mainnet upgrade from version 1 (runtime 17).** Version 1 is paused on Base first (29 Nov 2026), so no new trades start. The migration `SwapTermsToV2` rewrites any reservation terms left from runtime 9's deposit arbiter: open deposits stay held, deposits waiting for the arbiter are returned in full to their payers, settled ones are marked returned, `DepositArbiter` is removed, and the pallet's storage version becomes 2. Mainnet runtime 17, installed by sudo on 30 Nov 2026, also brings the EVM (`pallet-revive`, chain ID 428428).

## 19. Network operators (*proposed* 27 Nov 2026)

Incentium has two layers of participants: miners (Section 5) and network operators. A network operator runs a full node and takes one or more of four roles. The roles stay separate on chain because their stakes, rewards and penalties differ; one installer sets up a server for any combination.

| Role | On chain | Stake | Reward | Hardware, on top of the node |
| --- | --- | --- | --- | --- |
| Block producer | `staking.validate` with session keys (Section 17) | Bond ≥ 100 ICT | 2 % of issuance and all fees, by era points | – |
| SN0 validator | Registered in SN0 with a validator permit; declares the models it checks | ≥ 1,000 ICT from 1 January 2027 | Validators' share of SN0 issuance | The declared models (2B: ~2 GB of memory; 9B: an 8 GB graphics card) |
| Public RPC | Entry in `Endpoints` (kind `Rpc`) | Deposit 100 ICT (*proposed*) | Up to 5 % of issuance, shared by availability score (weight 1) | Open port 443 with TLS; 2 cores and 4 GB of memory more for traffic |
| Archive | Entry in `Endpoints` (kind `Archive`) | Deposit 100 ICT (*proposed*) | Same share, weight 2 | Archive pruning; disk grows with the chain (about 200 GB the first year, *estimate*) |

Node baseline: Ubuntu or Debian, 4 cores, 8 GB of memory, 200 GB SSD, a public IP with port 30333 open.

### 19.1 Installer

`install-operator.sh <mainnet|testnet> [--producer <stash>] [--sn0-validator <hotkey>] [--rpc <domain>] [--archive] [--name <name>]` replaces `install-validator.sh`:

1. Builds the node from source at a commit pinned in the script (no binaries), checking the result against the release hash approved on chain once the software register exists (whitepaper, Section 10).
2. Writes one systemd service for the node, with `--validator` for a producer, `--state-pruning archive --blocks-pruning archive` for an archive node, and public RPC flags (`--rpc-external --rpc-methods safe --rpc-cors all`, behind Caddy with an automatic TLS certificate) for an RPC endpoint.
3. Waits for sync, then per role: creates session keys with an ownership proof (producer); installs the validator software and the models the operator picks, within its memory (SN0 validator); prints the calls the operator signs in its own wallet: `bond`, `session.set_keys`, `validate`, the SN0 registration, `endpoints.register`. No stash or coldkey ever touches the server.
4. Installs the watchdog (`node_watchdog.py`) with an optional Healthchecks URL.

### 19.2 Endpoint register

A new pallet, `endpoints`, holds `Endpoints: map EndpointId → { owner, kind: Rpc | Archive | Bootnode, url, region, deposit, registered_at, last_seen_ok }`.

- `register(kind, url, region)`: anyone, with the deposit (100 ICT, *proposed*) held; at most 4 entries per account.
- `update(id, url, region)` and `deregister(id)` by the owner; the deposit is released on deregistration.
- `report(day, scores)`: SN0 validators and block producers probe registered endpoints during the day and, the next day, report each endpoint's share of passed probes (0–100), once per reporter per day. The reference validator probes every RPC and archive entry every 30 minutes: a probe passes when the endpoint returns the same hash for a recent finalized block as the validator's own node, and, for an archive node, `System::Number` at a block about 100,000 blocks back (a pruned node no longer has that state). Bootnodes are not probed. An entry that scores below 50 for 7 days in a row is marked inactive and drops out of what clients use, with no slashing.
- Clients (web pages, the miner app, wallets) ship with a few seed endpoints, read the register through them, measure latency, and use the fastest healthy endpoints, falling back to others on failure. The light client (smoldot) can later replace the seeds.

**Rewards (decided 27 Nov 2026).** `ict-emission` sends `EndpointShare` (5 % of issuance, from the fund's 10 %) to the endpoint pot each block. Once a day the pallet pays the pot to active entries:

- A day's score for an entry is the stake-weighted median of the reports, and counts only when reporters holding more than half of all reporter stake (block producers and SN0 validators) reported on it.
- An entry's daily score is its share of passed probes (0–1); entries below 0.9 get nothing that day. Weight: `Rpc` 1, `Archive` 2 (an archive node also serves RPC).
- Payout per entry = pot × weight × score ÷ Σ(weight × score), capped per owner account at `MaxPerOperator` (*proposed*: 10 % of the pot). One owner may hold at most 4 entries, and a URL can be registered only once. The chain cannot see IP addresses; probes may report entries that resolve to the same server, and the reporting rules for that are open.
- Whatever is not paid out (no entries, low scores, caps) goes back to the fund, so 5 % is a ceiling.
- `set_endpoint_share`, the deposit, the caps and the 0.9 threshold are on the Parameters track.
- `set_subnet_claim_params` (each subnet's cap and full stake, Section 6) is on the Parameters track from runtime 21.

Until the pallet and the probes run on mainnet, `EndpointShare` is 0 and the fund keeps its 8 %.

### 19.3 Work items

| # | Item | Where | Depends on | Status (27 Nov 2026) |
| --- | --- | --- | --- | --- |
| 1 | `install-operator.sh` with the four roles; testnet first | `scripts/` | – | Done; tested with a testnet archive node beside a mainnet node |
| 2 | Signing on the Validators page: `bond`, `nominate`, `set_keys` with proof, `validate`, `chill`, `unbond` | `site/validators/` | Runtime 12 | Done |
| 3 | `endpoints` pallet with tests and benchmarks | `pallets/endpoints`, runtime | – | Done; benchmarks open |
| 4 | Clients read the register: shared RPC picker in the web pages, the miner app and the explorer | `site/`, `neuron/`, `explorer/` | 3 | Done (web pages, miner) |
| 5 | Open model list, validator model declarations and the three-validator rule | `subnet-registry`, `neuron/` | – | Done in code; testnet rehearsal open |
| 6 | Endpoint probes in the validator software; `report` | `neuron/` | 3 | Done in code; testnet rehearsal open. Block producers report with their stash account, which never sits on a server, so their probes need a separate reporter key (open) |
| 7 | `EndpointShare` in `ict-emission` and the daily payout in `endpoints`; switched on by a Parameters-track vote after the testnet rehearsal | `ict-emission`, `pallets/endpoints` | 3, 6 | Done in code; switched on by vote |
| 8 | Explorer that can index from any registered archive node | `explorer/` | 3, 4 | Open |

## 20. Post-quantum accounts (runtime 20, module `pq-accounts`)

Runtime 20 lets an account be controlled by a post-quantum signature: ML-DSA-65 (NIST FIPS 204, pure mode) or Falcon-512 (original padded format). It is ported from Subtensor release-487 (Apache-2.0) and simplified to fixed keys with no registration. Code: `primitives/pq-crypto`, `pallets/pq-accounts`, `tools/pq-wallet`; branches `pq-testnet` and `pq-mainnet`; repository document `docs/PQ-ACCOUNTS.md`. *Status 7 Dec 2026: switched on on the testnet; mainnet runs runtime 20 with the feature switched off until an on-chain decision. Browser wallet: [incentium.org/wallet/quantum](https://incentium.org/wallet/quantum/).*

**Schemes**

| Scheme id | Algorithm | Public key | Signature | Authorization (encoded) |
| --- | --- | --- | --- | --- |
| 1 | ML-DSA-65, pure mode, context `incentium/pq/v1/tx` | 1,952 B | 3,309 B | 5,262 B |
| 2 | Falcon-512, original format, `fn-dsa` 0.3.0 pinned | 897 B | 666 B | 1,564 B |

**Account derivation (protocol version 1)**

account = BLAKE2b-256("incentium/pq/v1/account" ‖ 1 ‖ s ‖ SHAKE256-512("incentium/pq/v1/key" ‖ 1 ‖ s ‖ pk))

A key is valid only if its account is not a valid Ed25519 point, not a valid Ristretto (sr25519) point and does not end in twelve `0xEE` bytes (a pallet-revive Ethereum fallback account). Wallets derive key i from a 24-word BIP-39 mnemonic as SHAKE256-256(`incentium/pq/v1/seed` ‖ 1 ‖ s ‖ bip39\_seed ‖ i) and use the first valid i (about 40% of keys are valid).

**Transaction format.** A general extrinsic (format 5, byte `0x45`) with transaction-extension version 1, whose pipeline is `(AuthorizePq, CheckNonZeroSender, CheckSpecVersion, CheckTxVersion, CheckGenesis, CheckEra, CheckNonce, CheckWeight, ChargeTransactionPayment, CheckMetadataHash, EthSetOrigin, WeightReclaim)`: the version-0 pipeline with `AuthorizePq` in front. Signed (format 4) extrinsics and Ethereum transactions always use version 0, which is the ordinary pipeline with RejectPqLocked (zero bytes) in front. The signed bytes of ordinary transactions are unchanged; the metadata lists the new extension and the transaction version goes from 3 to 4. Version 1 contains the ordinary extensions without RejectPqLocked; v16 metadata lists both versions.

**Rules (`AuthorizePq`)**

1. The origin must not already be authorized; post-quantum transactions must be switched on (`Enabled`), otherwise `InvalidTransaction::Custom(210)`.
2. Derive the account from the public key and check that it is valid (above).
3. Verify the signature over `M = "incentium/pq/v1/transaction" ‖ 1 ‖ s ‖ account ‖ implication`, where the implication is the extension version, the call, and the explicit and implicit data of every following extension (nonce, era, tip, metadata-hash mode; spec version, transaction version, genesis hash, era birth hash, metadata hash). Falcon signs SHAKE256-512(`incentium/pq/v1/falcon-message` ‖ 1 ‖ 2 ‖ SCALE(context) ‖ pk ‖ M). The runtime streams M into the hash, with a 16 MiB ceiling. A failure gives `BadProof`.
4. Set the origin to `Signed(account)`; nonce, era, fees and weight are handled by the following extensions as for any account. `prepare` emits `Authorized { who, scheme }`.

**Locking an existing account.** Each owner chooses: a new post-quantum account, or lock the account they already have and keep its address, balance, stake, neuron registrations, subnets and launch-vault claims.

1. `lock_to_pq_key(proof)` is sent by the account itself with its ordinary key. The proof is a signature by the new key over `incentium/pq/v1/lock` ‖ 1 ‖ s ‖ account ‖ genesis hash (its own context), so nobody can lock an account to a key they do not hold. Requires `Enabled`; fee only, no deposit. Stores `LockedTo[account] = (scheme, commitment)` and emits `Locked`.
2. `RejectPqLocked`, first in version 0, refuses any signed origin whose account is in `LockedTo` with `InvalidTransaction::Custom(211)` at validation: no fee, never in a block. Ethereum transactions that map to a locked account are refused the same way.
3. `AuthorizePq` with `locked_account = Some(a)` requires `LockedTo[a]` to match the key (scheme and commitment; `Custom(212)` if not locked) and verifies the signature over M with account a.
4. `rotate_pq_key(proof)`, signed with the current post-quantum key, moves the lock to a new key (`KeyRotated`). There is no unlock with the ordinary key.

Limits: a lock protects direct signatures; multisig members still act for a multisig account, and sudo can act for any account until the launch period ends. Accounts a running neuron signs with should not be locked until the neuron supports post-quantum signing.

**State and calls**

| Item | Meaning |
| --- | --- |
| `Enabled: bool` | Whether post-quantum transactions are accepted; genesis `false` on live chains, `true` in devnet presets |
| `set_enabled(bool)` | Root only: sudo in the launch period, a Root-track referendum afterwards. Turning it off stops new post-quantum transactions; balances are untouched |
| Events | `EnabledSet { enabled }`, `Authorized { who, scheme }` |
| Pallet index | 47 |

**Weights and fees.** Measured on 6 December 2026 in the wasm runtime on the mainnet hardware (server A, 8 cores, AMD EPYC-Rome) with frame-omni-bencher (50 steps, 20 repeats): ML-DSA-65 verification 1.72 ms, Falcon-512 0.88 ms, plus about 7 ns per signed byte and one read; locking or rotating a key about 0.49 ms. A transfer then costs about 0.025 ICT (ML-DSA-65) or 0.017 ICT (Falcon-512), against 0.0076 ICT for an ordinary transfer. These weights are in the mainnet runtime 20; the testnet's runtime 20 still carries the earlier, lower placeholder weights (fees about 0.014 and 0.010 ICT).

**Invariants**

- Only a valid post-quantum signature over the full implication yields `Signed(account)` for a post-quantum account; no classical signature route can produce it.
- A signature is bound to one chain (genesis hash), one runtime and transaction version, one nonce and one era, and cannot be replayed on Bittensor (different domains).
- Version-0 transactions behave exactly as in runtime 19.

**Not covered (phase 1):** post-quantum signing in the neuron software, post-quantum validator session keys (Aura, GRANDPA), post-quantum EVM accounts, multisig safe derivations, message signing, browser-wallet support, and a policy for accounts that never move.

**Rollout:** testnet upgrade and switch-on (`scripts/upgrade-spec20-pq.sh`), benchmarks, independent review, mainnet upgrade with the switch off, switch-on by vote (`scripts/pq_switch.py`).
