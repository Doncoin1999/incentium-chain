# Post-quantum accounts (runtime 20)

Incentium accounts can now be controlled by a **post-quantum signature**: ML-DSA-65 (NIST FIPS 204)
or Falcon-512. Ordinary sr25519/ed25519/ECDSA accounts, wallets (Talisman, SubWallet, Ledger,
polkadot.js, MetaMask) and transactions keep working. Switching is each owner's own choice, in one
of two ways:

- **New post-quantum account:** create one and send your ICT to it (new address).
- **Lock an existing account:** one ordinary transaction (`pqAccounts.lockToPqKey`) ties the
  account to a post-quantum key. The address, balance, stake, neuron registrations, subnets and
  launch-vault claims stay; from then on ordinary signatures are refused for it.

**Status (5 Dec 2026):** code complete, tested in Rust (NIST and Falcon vectors, pallet, runtime
end to end, wallet tool against the runtime). Not yet on any chain. Order: testnet upgrade and
switch-on, a period of use, then mainnet upgrade with the switch off, then switch-on by
referendum (or sudo while the launch period lasts).

Branches: `pq-testnet` (= `testnet-spec18` + this work) and `pq-mainnet` (= mainnet runtime 19,
`bridge-mainnet-beta`, + this work). Both are spec 20. Commands: `scripts/upgrade-spec20-pq.sh`.
User guide: [PQ-WALLET-GUIDE.md](PQ-WALLET-GUIDE.md).

Contents: [design](#design) · [what changed](#what-changed) · [the protocol](#the-protocol) ·
[security](#security-properties) · [fees and limits](#fees-and-limits) ·
[compatibility](#compatibility) · [rollout](#rollout) · [not covered](#not-covered-by-phase-1)

## Design

Ported from Subtensor (Bittensor) release-487, Apache-2.0, then simplified for Incentium:

| | Subtensor release-487 | Incentium runtime 20 |
| --- | --- | --- |
| Schemes | ML-DSA-65, Falcon-512, Falcon-1024 | ML-DSA-65, Falcon-512 |
| Account modes | fixed and rotating (registered) | fixed only (no registration, no deposit) |
| Where the proof goes | inside `MultiAddress::Raw` of a signed (v4) extrinsic, custom extrinsic type | its own transaction-extension **version 1**, general (v5) extrinsics, standard SDK types |
| Crypto code | `primitives/hashed`, vendored `fips204` | `primitives/pq-crypto` (rewritten, Incentium domains), same vendored `fips204` |
| Switch | sudo `HashedAccountsEnabled` | `pqAccounts.setEnabled` (Root) |
| Existing accounts | protected composite registrations | `lockToPqKey` / `rotatePqKey` + `RejectPqLocked` in version 0 |

Why a new extension version instead of Subtensor's wire trick: polkadot-sdk 2610 supports
versioned transaction-extension pipelines (`PipelineAtVers`), and Incentium's extrinsic type is
pallet-revive's, not Frontier's. A second pipeline keeps version-0 transactions, the v14/v15
metadata and the metadata hash byte-for-byte unchanged, and needs no custom extrinsic type.

## What changed

| Path | Change |
| --- | --- |
| `vendor/fips204` | Subtensor's vendored FIPS 204 (bounded verification, `verify_mu`), unchanged; see `INCENTIUM.md` |
| `primitives/pq-crypto` | Account derivation, the off-curve rule, the signed message, streamed ML-DSA/Falcon verification; `signing` feature: wallet keys from a mnemonic and signing |
| `pallets/pq-accounts` | `AuthorizePq` and `RejectPqLocked` transaction extensions, `Enabled` switch (`set_enabled`, Root), `LockedTo`, `lock_to_pq_key`, `rotate_pq_key`, events, weights, benchmarks |
| `runtime/src/lib.rs` | `TxExtension = (RejectPqLocked, TxExtensionCore)`; `PqTxExtension = (AuthorizePq, TxExtensionCore)`, `PqPipeline = PipelineAtVers<1, _>` as `ExtensionOtherVersions`; pallet index 47; spec 20, transaction version 4 |
| `runtime/src/configs.rs` | `pallet_pq_accounts::Config` (AdminOrigin = Root) |
| `runtime/src/genesis_config_presets.rs` | devnets start with post-quantum transactions on |
| `runtime/src/pq_tests.rs` | end-to-end: encode, decode, validate and apply real post-quantum transactions |
| `tools/pq-wallet` | `incentium-pq-wallet` command-line wallet |
| `explorer/indexer/indexer.py` | counts raw extrinsics when a block holds a general (v5) extrinsic substrate-interface cannot decode |
| `scripts/upgrade-spec20-pq.sh`, `scripts/pq_switch.py` | build, rehearse, upgrade, switch on/off |

## The protocol

All constants are in `primitives/pq-crypto/src/lib.rs`. Protocol version 1.

**Schemes.** `1` = ML-DSA-65 (public key 1,952 B, signature 3,309 B, pure mode). `2` = Falcon-512
in the original padded format (public key 897 B, signature 666 B), `fn-dsa` 0.3.0 pinned.

**Account.**

```text
commitment = SHAKE256-512("incentium/pq/v1/key"     || 0x01 || scheme || public_key)
account    = BLAKE2b-256 ("incentium/pq/v1/account" || 0x01 || scheme || commitment)
```

A key is only used if its account is **not** a valid Ed25519 point, **not** a valid Ristretto
(sr25519) point and does **not** end in twelve `0xEE` bytes (a pallet-revive Ethereum fallback
account). About 40 % of keys pass; wallets try key indices 0, 1, 2, … until one does. So no
classical key, today or with a quantum computer, can sign for the account: not with `MultiSignature`,
and not through `eth_transact`.

**Wallet keys** (recovery contract):

```text
bip39_seed  = BIP-39 seed of the 24-word English mnemonic, empty passphrase
key_seed(i) = SHAKE256-256("incentium/pq/v1/seed" || 0x01 || scheme || bip39_seed || u32_le(i))
```

ML-DSA-65: `KeyGen_internal(key_seed)`. Falcon-512: key generation driven by
`SHAKE256("incentium/pq/v1/falcon-keygen" || 0x01 || 0x02 || key_seed)`. The same mnemonic gives a
different account per scheme. Pinned test vectors (`abandon … art`): ML-DSA-65
`0x78802b8d…3f47c8`, Falcon-512 `0x2cfce1f3…8b0868`.

**Transaction.** A general extrinsic (format 5, first byte `0x45`) with extension version `1`:

```text
compact(len) || 0x45 || 0x01 || AuthorizePq || explicit(version-0 extensions) || call
AuthorizePq = scheme (1 B) || public_key || signature || Option<account>   (5,263 B or 1,565 B
              for a fixed account; +32 B for a locked account)
```

`AuthorizePq` verifies the signature over

```text
M = "incentium/pq/v1/transaction" || 0x01 || scheme || account || implication
implication = 0x01 || call || explicit(version-0 extensions) || implicit(version-0 extensions)
```

The implication is exactly what the SDK's extension pipeline hands to its first extension: the
extension version, the call, then nonce, era, tip and metadata-hash mode (explicit) and spec version,
transaction version, genesis hash, era birth hash and metadata hash (implicit).

- ML-DSA-65 signs `M` in pure mode with context `"incentium/pq/v1/tx"`.
- Falcon-512 signs `SHAKE256-512("incentium/pq/v1/falcon-message" || 0x01 || 0x02 ||
  SCALE(context) || public_key || M)`.

The runtime streams `M` into the hash (`HashOutput`, 16 MiB ceiling) and, for ML-DSA, verifies the
FIPS 204 message representative with `verify_mu`; the tests check this equals plain verification.
On success the origin becomes `Signed(account)` and the ordinary extensions (nonce, era, weight,
fees, `EthSetOrigin`, weight reclaim) run as for any account. The `PqAccounts.Authorized` event
records the account and scheme.

## Locking an existing account

```text
lock proof  = signature with the new key over
              "incentium/pq/v1/lock" || 0x01 || scheme || account || genesis_hash
              (ML-DSA context "incentium/pq/v1/lock"; Falcon digest with that context)
lockToPqKey(proof)    sent by the account itself, with its ordinary key
  -> LockedTo[account] = (scheme, commitment(public_key)); event Locked
rotatePqKey(proof')   sent by the account with its CURRENT post-quantum key
  -> LockedTo[account] = new key; event KeyRotated
```

- The proof shows the caller holds the post-quantum key, so nobody can lock an account to a wrong
  key. It is bound to the account and to this chain (genesis hash).
- `RejectPqLocked` is the first extension of version 0 (zero bytes). For a signed origin whose
  account is in `LockedTo` it returns `InvalidTransaction::Custom(211)` at validation, so a refused
  transaction pays no fee and never reaches a block. Ethereum transactions use version 0 too, so an
  `eth_transact` that maps to a locked account is refused as well.
- `AuthorizePq` with `locked_account: Some(account)` checks `LockedTo[account]` (scheme and
  commitment), then the signature over `M` with that account; `Custom(212)` if not locked. Version
  1 does not contain `RejectPqLocked`.
- There is no unlock with the ordinary key. Lost post-quantum words mean a lost account.
- Locking requires the switch to be on. Fee: an ordinary transaction fee, no deposit.
- Limits: a lock protects direct signatures. A **multisig** account's members still act for it
  through `as_multi` (lock the members instead), and **sudo** (`sudo_as`) can act for any account
  until the launch period ends.
- Miners and validators: the neuron software signs with ordinary keys. Do not lock an account a
  running neuron signs with until the neuron supports post-quantum signing; lock the account that
  holds the ICT and stake.

## Security properties

- **Authorization is post-quantum** for the account: only the ML-DSA/Falcon signature can produce
  `Signed(account)`, and the off-curve rule shuts the classical routes.
- **Everything is signed:** call, nonce, era, tip, chain (genesis hash), spec and transaction
  versions. A signature cannot be replayed on another chain, another runtime version, or Bittensor
  (different domains).
- **Replay:** the nonce, as for every account. Wallets use a 64-block mortal era.
- **What stays classical:** block production and finality (Aura sr25519, GRANDPA ed25519 session
  keys), libp2p node keys, EVM accounts used through MetaMask, the Base bridge and everything on Base,
  and every ordinary account that has not moved. The 32-byte account identifier and BLAKE2/SHAKE
  hashes keep about 128-bit security against quantum search.
- **Code review:** the vendored verifier and Falcon backend are the code Subtensor ships; the
  Incentium protocol layer is new. An independent review is planned before mainnet switch-on.

## Fees and limits

Weights (`pallets/pq-accounts/src/weights.rs`) were measured on 6 Dec 2026 in the wasm runtime on
server A (8 cores, AMD EPYC-Rome) with `upgrade-spec20-pq.sh bench`: verification costs about
1.72 ms (ML-DSA-65) or 0.88 ms (Falcon-512) plus about 7 ns per signed byte; locking or rotating
about 0.49 ms. A transfer then costs about 0.025 ICT (ML-DSA-65) or 0.017 ICT (Falcon-512) against
0.008 ICT for an ordinary transfer. The testnet's runtime 20 still has the earlier placeholder
weights (ML-DSA-65 0.65 ms, Falcon-512 0.25 ms), so its fees are lower (0.014 and 0.010 ICT).

Sizes: an ML-DSA-65 transfer is about 5.3 KB, a Falcon-512 transfer about 1.6 KB (ordinary: about
150 B). Blocks hold 3.75 MiB of normal transactions, so roughly 700 ML-DSA transfers per block.

## Compatibility

| Who | Effect |
| --- | --- |
| Talisman, SubWallet, polkadot.js, Ledger | signed bytes unchanged; metadata lists one new zero-byte extension (`RejectPqLocked`) and the transaction version is 4. The rehearsal checks a Talisman/Ledger-style transaction (metadata hash on) on a fork |
| substrate-interface scripts | ordinary transactions unchanged (the rehearsal sends one); it cannot decode v5 extrinsics, so the explorer indexer counts them raw |
| MetaMask / eth-rpc | none expected; check on the testnet that eth-rpc indexes blocks with v5 extrinsics |
| polkadot.js (Apps, Talisman, SubWallet, our web pages) | loads the metadata and decodes ordinary transactions and the `lockToPqKey` call (tested with @polkadot/types). The ML-DSA signature is described as two arrays (2,048 + 1,261 bytes) because polkadot.js refuses arrays longer than 2,048; the rehearsal of 5 Dec 2026 caught this. polkadot.js cannot decode the post-quantum (format 5, version 1) extrinsics themselves, so a polkadot.js block explorer may fail on a block that contains one |
| Explorer | shows the transfer and `PqAccounts.Authorized` events; the extrinsic itself shows only in the count |
| Exchanges, bridge | none until they choose to support post-quantum accounts |

## Rollout

1. `NET=testnet bash scripts/upgrade-spec20-pq.sh build` and `rehearse` on the testnet server.
2. `upgrade`, `enable`, `smoke` on the testnet. Use it for some weeks; check eth-rpc and the explorer.
3. Benchmarks on server A; measured weights in `pq-mainnet` (done 6 Dec 2026).
4. Mainnet: `build`, `rehearse` (fork of mainnet), `upgrade` on server A. The switch stays **off**.
5. Switch on with a root-track referendum (`python3 scripts/pq_switch.py --referendum on`), or
   with sudo while the launch period lasts.

## Not covered by phase 1

Post-quantum signing in the neuron software, a web page for creating and locking accounts,
post-quantum validator session keys (Subtensor has
only experimental branches), post-quantum EVM accounts, multisig "safe" derivations, message
signing (sign-in with a post-quantum account), browser-extension support, and a policy for old
accounts that never move.
