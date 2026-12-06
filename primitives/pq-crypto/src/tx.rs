//! Assembling post-quantum transactions: the bytes a wallet submits to `author_submitExtrinsic`.
//!
//! Shared by the command-line wallet (`tools/pq-wallet`) and the browser wallet
//! (`tools/pq-wasm`), so both send exactly what the runtime's end-to-end test accepts.
use crate::{wallet::Keypair, Authorization};
use alloc::vec::Vec;
use codec::{Compact, Encode};

/// Transaction-extension version of the post-quantum pipeline (`PqTxExtension`).
pub const PQ_EXTENSION_VERSION: u8 = 1;
/// Pallet indices and call indices the wallets build calls for.
pub const BALANCES_PALLET: u8 = 4;
pub const TRANSFER_ALLOW_DEATH: u8 = 0;
pub const TRANSFER_KEEP_ALIVE: u8 = 3;
pub const TRANSFER_ALL: u8 = 4;
pub const PQ_PALLET: u8 = 47;
pub const LOCK_TO_PQ_KEY: u8 = 1;
pub const ROTATE_PQ_KEY: u8 = 2;
/// Mortality of the transactions the wallets build, in blocks.
pub const ERA_PERIOD: u64 = 64;

/// sp_runtime `Era::mortal(period, current)` encoding.
pub fn mortal_era(period: u64, current: u64) -> [u8; 2] {
    let period = period.checked_next_power_of_two().unwrap_or(1 << 16).clamp(4, 1 << 16);
    let phase = current % period;
    let quantize_factor = (period >> 12).max(1);
    let quantized_phase = phase / quantize_factor * quantize_factor;
    let encoded = (period.trailing_zeros() - 1).clamp(1, 15) as u16
        | ((quantized_phase / quantize_factor) << 4) as u16;
    encoded.to_le_bytes()
}

/// First block of the mortal era that `mortal_era(period, current)` encodes.
pub fn era_birth(period: u64, current: u64) -> u64 {
    let period = period.checked_next_power_of_two().unwrap_or(1 << 16).clamp(4, 1 << 16);
    let phase = current % period;
    let quantize_factor = (period >> 12).max(1);
    let quantized_phase = phase / quantize_factor * quantize_factor;
    (current.max(quantized_phase) - quantized_phase) / period * period + quantized_phase
}

/// What the chain needs to know to build a transaction: read it from the node just before.
#[derive(Clone, Copy, Debug)]
pub struct ChainState {
    pub spec_version: u32,
    pub transaction_version: u32,
    pub genesis: [u8; 32],
    /// The block the mortal era starts from (normally the best block).
    pub number: u64,
    /// Hash of block `era_birth(ERA_PERIOD, number)`.
    pub birth_hash: [u8; 32],
}

/// The post-quantum extrinsic for `call`: general format 5, transaction-extension version 1.
/// `locked`: act for this existing account, locked to `kp` (`None` for the key's own account).
pub fn build_extrinsic(
    kp: &Keypair,
    call: &[u8],
    nonce: u32,
    tip: u128,
    chain: &ChainState,
    locked: Option<[u8; 32]>,
) -> Result<Vec<u8>, &'static str> {
    // Explicit data of the version-0 extensions, in runtime order: CheckNonZeroSender,
    // CheckSpecVersion, CheckTxVersion, CheckGenesis (all empty), CheckEra, CheckNonce,
    // CheckWeight (empty), ChargeTransactionPayment (tip), CheckMetadataHash (mode 0 = off),
    // EthSetOrigin, WeightReclaim (empty).
    let mut explicit = Vec::new();
    explicit.extend(mortal_era(ERA_PERIOD, chain.number));
    Compact(nonce).encode_to(&mut explicit);
    Compact(tip).encode_to(&mut explicit);
    explicit.push(0);
    // Implicit data: spec version, transaction version, genesis hash, era birth block hash,
    // and the metadata hash (None, since the check is off).
    let mut implicit = Vec::new();
    chain.spec_version.encode_to(&mut implicit);
    chain.transaction_version.encode_to(&mut implicit);
    implicit.extend(chain.genesis);
    implicit.extend(chain.birth_hash);
    implicit.push(0);

    // What AuthorizePq verifies: extension version, call, then the other extensions' explicit
    // and implicit data.
    let mut implication = alloc::vec![PQ_EXTENSION_VERSION];
    implication.extend(call);
    implication.extend(&explicit);
    implication.extend(&implicit);
    let authorization = match locked {
        None => kp.sign(&implication)?,
        Some(account) => kp.sign_for(&account, &implication)?,
    };

    // 0x45 (format 5, general), extension version, AuthorizePq, the other extensions'
    // explicit data, the call; with the SCALE length prefix in front.
    let mut body = alloc::vec![0x45, PQ_EXTENSION_VERSION];
    // AuthorizePq: the authorization, then the locked account (None for a fixed account).
    authorization.encode_to(&mut body);
    locked.encode_to(&mut body);
    body.extend(&explicit);
    body.extend(call);
    let mut xt = Compact(body.len() as u32).encode();
    xt.extend(body);
    Ok(xt)
}

/// `balances.transfer_keep_alive` (or `transfer_allow_death`) to `dest`, `amount` base units.
pub fn transfer_call(dest: &[u8; 32], amount: u128, keep_alive: bool) -> Vec<u8> {
    let index = if keep_alive { TRANSFER_KEEP_ALIVE } else { TRANSFER_ALLOW_DEATH };
    let mut call = alloc::vec![BALANCES_PALLET, index, 0]; // MultiAddress::Id
    call.extend(dest);
    Compact(amount).encode_to(&mut call);
    call
}

/// `balances.transfer_all(dest, keep_alive)`.
pub fn transfer_all_call(dest: &[u8; 32], keep_alive: bool) -> Vec<u8> {
    let mut call = alloc::vec![BALANCES_PALLET, TRANSFER_ALL, 0];
    call.extend(dest);
    call.push(keep_alive as u8);
    call
}

/// `pqAccounts.lockToPqKey(proof)` for `account` on the chain with genesis hash `genesis`.
/// The account's ordinary key signs and submits this call.
pub fn lock_call(kp: &Keypair, account: &[u8; 32], genesis: &[u8; 32]) -> Result<Vec<u8>, &'static str> {
    let proof = kp.sign_lock(account, genesis)?;
    Ok(call_with(PQ_PALLET, LOCK_TO_PQ_KEY, &proof))
}

/// `pqAccounts.rotatePqKey(proof)`: `new_key` proves control of `account`; the current
/// post-quantum key of the locked account submits this call.
pub fn rotate_call(new_key: &Keypair, account: &[u8; 32], genesis: &[u8; 32]) -> Result<Vec<u8>, &'static str> {
    let proof = new_key.sign_lock(account, genesis)?;
    Ok(call_with(PQ_PALLET, ROTATE_PQ_KEY, &proof))
}

fn call_with(pallet: u8, index: u8, proof: &Authorization) -> Vec<u8> {
    let mut call = alloc::vec![pallet, index];
    proof.encode_to(&mut call);
    call
}
