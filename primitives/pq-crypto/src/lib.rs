//! # Incentium post-quantum account authorization (phase 1)
//!
//! A *post-quantum account* is an ordinary 32-byte Incentium account whose transactions can only
//! be authorized by a post-quantum signature. Two fixed-key schemes are supported:
//!
//! | Scheme     | Public key | Signature | Standard                         |
//! |------------|-----------:|----------:|----------------------------------|
//! | ML-DSA-65  | 1,952 B    | 3,309 B   | NIST FIPS 204 (pure mode)        |
//! | Falcon-512 | 897 B      | 666 B     | Original Falcon (pre FN-DSA)     |
//!
//! The account is derived from the public key, so no on-chain registration is needed:
//!
//! ```text
//! commitment = SHAKE256-512( "incentium/pq/v1/key"     || VERSION || scheme || public_key )
//! account    = BLAKE2b-256 ( "incentium/pq/v1/account" || VERSION || scheme || commitment )
//! ```
//!
//! Wallets only use keys whose account is **not** a valid Ed25519 or Sr25519 (Ristretto) public
//! key and does not look like a pallet-revive Ethereum fallback account (last 12 bytes `0xEE`).
//! So no classical key, today or with a quantum computer, can sign for the account directly.
//!
//! A transaction is authorized by the `AuthorizePq` transaction extension (pallet
//! `pallet-pq-accounts`), which verifies the signature over
//!
//! ```text
//! M = "incentium/pq/v1/transaction" || VERSION || scheme || account || implication
//! ```
//!
//! where `implication` is the SCALE encoding the runtime builds for the first extension of the
//! pipeline: extension version, call, and the explicit and implicit data of every following
//! extension (nonce, era, tip, genesis hash, spec and transaction versions, ...).
//!
//! - ML-DSA-65 signs `M` in pure mode with context `"incentium/pq/v1/tx"`.
//! - Falcon-512 signs the 64-byte digest
//!   `SHAKE256-512("incentium/pq/v1/falcon-message" || VERSION || scheme || SCALE(context) ||
//!   public_key || M)` with the original Falcon hash identifier.
//!
//! The runtime streams `M` into the hash: a large call is never copied a second time.
//!
//! Ported from Subtensor `primitives/hashed` (release-487, Apache-2.0). All domain strings are
//! Incentium's own, so a Bittensor signature can never be replayed here or the other way round.
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use blake2::{digest::consts::U32, Blake2b, Digest};
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen, Output};
use curve25519_dalek::{edwards::CompressedEdwardsY, ristretto::CompressedRistretto};
use scale_info::TypeInfo;
use sha3::{
    digest::{ExtendableOutput, Update, XofReader},
    Shake256,
};

pub mod falcon;
pub mod mldsa;
#[cfg(feature = "signing")]
pub mod tx;
#[cfg(feature = "signing")]
pub mod wallet;

#[cfg(test)]
mod tests;

/// Protocol version. A change of any domain, encoding or rule needs a new version.
pub const VERSION: u8 = 1;
pub const KEY_DOMAIN: &[u8] = b"incentium/pq/v1/key";
pub const ACCOUNT_DOMAIN: &[u8] = b"incentium/pq/v1/account";
pub const TRANSACTION_DOMAIN: &[u8] = b"incentium/pq/v1/transaction";
/// FIPS 204 context string for transactions (18 bytes).
pub const TRANSACTION_CONTEXT: &[u8] = b"incentium/pq/v1/tx";
const _: () = assert!(TRANSACTION_CONTEXT.len() == 18);
/// Proof that the owner of an existing account holds a post-quantum key (`lock_to_pq_key`).
pub const LOCK_DOMAIN: &[u8] = b"incentium/pq/v1/lock";
/// FIPS 204 context string for lock proofs (20 bytes).
pub const LOCK_CONTEXT: &[u8] = b"incentium/pq/v1/lock";
/// Upper bound on the signed implication. The runtime's block length (5 MiB) is stricter.
pub const MAX_PAYLOAD_LEN: usize = 16 * 1024 * 1024;
/// Suffix of a pallet-revive fallback account (an Ethereum address followed by 12 × `0xEE`).
pub const ETH_FALLBACK_SUFFIX: [u8; 12] = [0xEE; 12];

/// The post-quantum signature scheme of an account. The byte value is part of the account
/// derivation and of every signed message.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen,
)]
pub enum Scheme {
    /// NIST FIPS 204 ML-DSA-65, pure mode.
    #[codec(index = 1)]
    MlDsa65,
    /// Original Falcon-512 (padded signature format).
    #[codec(index = 2)]
    Falcon512,
}

impl Scheme {
    pub const fn id(self) -> u8 {
        match self {
            Scheme::MlDsa65 => 1,
            Scheme::Falcon512 => 2,
        }
    }
    pub const fn public_key_len(self) -> usize {
        match self {
            Scheme::MlDsa65 => mldsa::PUBLIC_KEY_LEN,
            Scheme::Falcon512 => falcon::PUBLIC_KEY_LEN,
        }
    }
    pub const fn signature_len(self) -> usize {
        match self {
            Scheme::MlDsa65 => mldsa::SIGNATURE_LEN,
            Scheme::Falcon512 => falcon::SIGNATURE_LEN,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Scheme::MlDsa65 => "ML-DSA-65",
            Scheme::Falcon512 => "Falcon-512",
        }
    }
}

/// An ML-DSA-65 signature (3,309 bytes), encoded as the raw bytes.
///
/// Its type information describes it as two byte arrays (2,048 + 1,261 bytes) with exactly the
/// same encoding, because polkadot.js (and so Talisman, SubWallet and polkadot.js Apps) refuses to
/// load metadata that contains a fixed array longer than 2,048 elements.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MlDsaSignature(pub [u8; mldsa::SIGNATURE_LEN]);

/// Longest fixed array polkadot.js accepts in metadata.
pub const MAX_METADATA_ARRAY: usize = 2048;
const MLDSA_SIG_HEAD: usize = MAX_METADATA_ARRAY;
const MLDSA_SIG_TAIL: usize = mldsa::SIGNATURE_LEN - MLDSA_SIG_HEAD;

impl Encode for MlDsaSignature {
    fn size_hint(&self) -> usize {
        mldsa::SIGNATURE_LEN
    }
    fn encode_to<T: Output + ?Sized>(&self, dest: &mut T) {
        dest.write(&self.0);
    }
}

impl Decode for MlDsaSignature {
    fn decode<I: codec::Input>(input: &mut I) -> Result<Self, codec::Error> {
        let mut bytes = [0u8; mldsa::SIGNATURE_LEN];
        input.read(&mut bytes)?;
        Ok(Self(bytes))
    }
}

impl DecodeWithMemTracking for MlDsaSignature {}

impl core::fmt::Debug for MlDsaSignature {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "MlDsaSignature({:02x}{:02x}{:02x}{:02x}..)", self.0[0], self.0[1], self.0[2], self.0[3])
    }
}

impl MaxEncodedLen for MlDsaSignature {
    fn max_encoded_len() -> usize {
        mldsa::SIGNATURE_LEN
    }
}

impl TypeInfo for MlDsaSignature {
    type Identity = Self;
    fn type_info() -> scale_info::Type {
        scale_info::Type::builder()
            .path(scale_info::Path::new("MlDsaSignature", module_path!()))
            .docs(&["ML-DSA-65 signature, 3,309 bytes: `head` followed by `tail`."])
            .composite(
                scale_info::build::Fields::named()
                    .field(|f| f.ty::<[u8; MLDSA_SIG_HEAD]>().name("head").type_name("[u8; 2048]"))
                    .field(|f| f.ty::<[u8; MLDSA_SIG_TAIL]>().name("tail").type_name("[u8; 1261]")),
            )
    }
}

impl From<[u8; mldsa::SIGNATURE_LEN]> for MlDsaSignature {
    fn from(bytes: [u8; mldsa::SIGNATURE_LEN]) -> Self {
        Self(bytes)
    }
}

/// The explicit data of the `AuthorizePq` transaction extension: the signer's public key and the
/// signature. The account is derived from the public key and is not sent.
///
/// Encoded size: 1 + 1,952 + 3,309 = 5,262 bytes (ML-DSA-65) or 1 + 897 + 666 = 1,564 bytes
/// (Falcon-512).
#[derive(Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen)]
pub enum Authorization {
    #[codec(index = 1)]
    MlDsa65 {
        public_key: [u8; mldsa::PUBLIC_KEY_LEN],
        signature: MlDsaSignature,
    },
    #[codec(index = 2)]
    Falcon512 {
        public_key: [u8; falcon::PUBLIC_KEY_LEN],
        signature: [u8; falcon::SIGNATURE_LEN],
    },
}

impl core::fmt::Debug for Authorization {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.debug_struct("Authorization")
            .field("scheme", &self.scheme())
            .field("account", &self.account())
            .finish()
    }
}

impl Authorization {
    pub fn scheme(&self) -> Scheme {
        match self {
            Authorization::MlDsa65 { .. } => Scheme::MlDsa65,
            Authorization::Falcon512 { .. } => Scheme::Falcon512,
        }
    }

    pub fn public_key(&self) -> &[u8] {
        match self {
            Authorization::MlDsa65 { public_key, .. } => public_key,
            Authorization::Falcon512 { public_key, .. } => public_key,
        }
    }

    /// The account this public key controls (whether or not it is a valid account).
    pub fn account(&self) -> [u8; 32] {
        account_id(self.scheme(), self.public_key())
    }

    /// The key commitment stored for a locked account.
    pub fn commitment(&self) -> [u8; 64] {
        commitment(self.scheme(), self.public_key())
    }

    /// Verify a transaction for a **fixed** post-quantum account, the account derived from the
    /// public key. Returns the authorized account, or `None` if the account is not a valid
    /// post-quantum account, the public key is malformed, the implication is too large or the
    /// signature is wrong.
    pub fn verify(&self, implication: &impl Encode) -> Option<[u8; 32]> {
        let account = self.account();
        if !is_valid_account(&account) {
            return None;
        }
        self.verify_for(&account, implication).then_some(account)
    }

    /// Verify a transaction signed for `account` with this key, without the fixed-account rule.
    /// Used for **locked** accounts: the caller must first check that the account is locked to
    /// exactly this key (scheme and commitment).
    pub fn verify_for(&self, account: &[u8; 32], implication: &impl Encode) -> bool {
        let scheme = self.scheme();
        self.verify_streamed(TRANSACTION_CONTEXT, |out| write_message(out, scheme, account, implication))
    }

    /// Verify a lock proof: the holder of this key agrees to control `account` on the chain
    /// with genesis hash `genesis`.
    pub fn verify_lock(&self, account: &[u8; 32], genesis: &[u8; 32]) -> bool {
        let scheme = self.scheme();
        self.verify_streamed(LOCK_CONTEXT, |out| write_lock_message(out, scheme, account, genesis))
    }

    fn verify_streamed(&self, context: &[u8], write: impl FnOnce(&mut HashOutput)) -> bool {
        match self {
            Authorization::MlDsa65 { public_key, signature } => {
                mldsa::verify_streamed(public_key, &signature.0, context, write)
            }
            Authorization::Falcon512 { public_key, signature } => {
                falcon::verify_streamed(public_key, signature, context, write)
            }
        }
    }
}

/// The lock message: `LOCK_DOMAIN || VERSION || scheme || account || genesis`.
pub fn write_lock_message<O: Output + ?Sized>(
    out: &mut O,
    scheme: Scheme,
    account: &[u8; 32],
    genesis: &[u8; 32],
) {
    out.write(LOCK_DOMAIN);
    out.write(&[VERSION, scheme.id()]);
    out.write(account);
    out.write(genesis);
}

/// `SHAKE256-512(KEY_DOMAIN || VERSION || scheme || public_key)`.
pub fn commitment(scheme: Scheme, public_key: &[u8]) -> [u8; 64] {
    shake256_64(&[KEY_DOMAIN, &[VERSION, scheme.id()], public_key])
}

/// `BLAKE2b-256(ACCOUNT_DOMAIN || VERSION || scheme || commitment)`.
pub fn account_id(scheme: Scheme, public_key: &[u8]) -> [u8; 32] {
    let commitment = commitment(scheme, public_key);
    blake2_256(&[ACCOUNT_DOMAIN, &[VERSION, scheme.id()], &commitment])
}

/// A post-quantum account must not be signable by any classical key:
/// - not a valid Ed25519 point (the permissive ZIP-215 decoder Substrate uses accepts
///   non-canonical encodings, so decompression itself must fail);
/// - not a valid Sr25519 (Ristretto) point;
/// - not a pallet-revive Ethereum fallback account (`H160 || 0xEE × 12`), which an ECDSA key
///   controls through `eth_transact`.
pub fn is_valid_account(account: &[u8; 32]) -> bool {
    CompressedEdwardsY(*account).decompress().is_none()
        && CompressedRistretto(*account).decompress().is_none()
        && account[20..] != ETH_FALLBACK_SUFFIX
}

/// Write the signed message `M` (see the crate documentation) into `out`.
pub fn write_message<O: Output + ?Sized>(
    out: &mut O,
    scheme: Scheme,
    account: &[u8; 32],
    implication: &impl Encode,
) {
    out.write(TRANSACTION_DOMAIN);
    out.write(&[VERSION, scheme.id()]);
    out.write(account);
    implication.encode_to(out);
}

/// The full signed message as bytes (wallets; the runtime streams it instead).
pub fn message(scheme: Scheme, account: &[u8; 32], implication: &impl Encode) -> alloc::vec::Vec<u8> {
    let mut out = alloc::vec::Vec::new();
    write_message(&mut out, scheme, account, implication);
    out
}

pub fn blake2_256(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Blake2b::<U32>::new();
    for part in parts {
        Digest::update(&mut hash, part);
    }
    hash.finalize().into()
}

/// SHAKE256 with an exact 64-byte output.
pub fn shake256_64(parts: &[&[u8]]) -> [u8; 64] {
    let mut hash = Shake256::default();
    for part in parts {
        hash.update(part);
    }
    let mut digest = [0u8; 64];
    hash.finalize_xof().read(&mut digest);
    digest
}

/// SCALE output that feeds a SHAKE256 hash, with a byte budget. Once the budget is exceeded the
/// output is marked exhausted and verification fails; nothing is allocated.
pub struct HashOutput {
    hash: Shake256,
    remaining: usize,
    exhausted: bool,
}

impl HashOutput {
    pub(crate) fn new(hash: Shake256, budget: usize) -> Self {
        Self { hash, remaining: budget, exhausted: false }
    }
    pub(crate) fn absorb(&mut self, bytes: &[u8]) {
        self.hash.update(bytes);
    }
    pub(crate) fn finish(self) -> Option<[u8; 64]> {
        if self.exhausted {
            return None;
        }
        let mut digest = [0u8; 64];
        self.hash.finalize_xof().read(&mut digest);
        Some(digest)
    }
}

impl Output for HashOutput {
    fn write(&mut self, bytes: &[u8]) {
        if self.exhausted {
            return;
        }
        match self.remaining.checked_sub(bytes.len()) {
            Some(remaining) => {
                self.remaining = remaining;
                self.hash.update(bytes);
            }
            None => self.exhausted = true,
        }
    }
}

/// Bytes already encoded, written without a SCALE length prefix.
pub struct RawBytes<'a>(pub &'a [u8]);

impl Encode for RawBytes<'_> {
    fn size_hint(&self) -> usize {
        self.0.len()
    }
    fn encode_to<T: Output + ?Sized>(&self, dest: &mut T) {
        dest.write(self.0);
    }
}

/// Budget for the whole message: domain, version, scheme, account and the implication.
pub(crate) const MESSAGE_BUDGET: usize =
    TRANSACTION_DOMAIN.len() + 2 + 32 + MAX_PAYLOAD_LEN;
