//! ML-DSA-65 (NIST FIPS 204), pure mode with the transaction context string.
//!
//! The runtime does not build the signed message in memory: it computes the FIPS 204 message
//! representative `mu = SHAKE256(tr || 0 || len(ctx) || ctx || M, 64)` while the message is
//! encoded, then calls the vendored verifier's `verify_mu`. `tr = SHAKE256(public_key, 64)`.
//! The result is identical to ordinary pure-mode verification (see the tests).

use crate::{HashOutput, MESSAGE_BUDGET};
use fips204::{ml_dsa_65, traits::SerDes};
use sha3::{digest::Update, Shake256};

pub const PUBLIC_KEY_LEN: usize = 1952;
pub const SIGNATURE_LEN: usize = 3309;
pub const SECRET_KEY_LEN: usize = 4032;

/// Verify `signature` over the message that `write` produces, under `context` (≤ 255 bytes).
pub(crate) fn verify_streamed(
    public_key: &[u8; PUBLIC_KEY_LEN],
    signature: &[u8; SIGNATURE_LEN],
    context: &[u8],
    write: impl FnOnce(&mut HashOutput),
) -> bool {
    if context.len() > 255 {
        return false;
    }
    // Parse the key before hashing a possibly large message.
    let Ok(key) = ml_dsa_65::PublicKey::try_from_bytes(*public_key) else {
        return false;
    };
    let tr = crate::shake256_64(&[public_key]);
    let mut hash = Shake256::default();
    hash.update(&tr);
    // Pure mode (0) and the exact context length.
    hash.update(&[0, context.len() as u8]);
    hash.update(context);
    let mut out = HashOutput::new(hash, MESSAGE_BUDGET);
    write(&mut out);
    let Some(mu) = out.finish() else {
        return false;
    };
    key.verify_mu(&mu, signature)
}

/// Ordinary pure-mode verification of a complete message (tests and tools).
pub fn verify_message(
    public_key: &[u8; PUBLIC_KEY_LEN],
    message: &[u8],
    context: &[u8],
    signature: &[u8; SIGNATURE_LEN],
) -> bool {
    use fips204::traits::Verifier;
    if context.len() > 255 {
        return false;
    }
    let Ok(key) = ml_dsa_65::PublicKey::try_from_bytes(*public_key) else {
        return false;
    };
    key.verify(message, signature, context)
}

#[cfg(feature = "signing")]
mod signing {
    use super::*;
    use fips204::traits::{KeyGen, Signer};

    /// The FIPS 204 key pair for a 32-byte seed (`ML-DSA.KeyGen_internal(xi)`).
    pub fn public_key_from_seed(seed: &[u8; 32]) -> [u8; PUBLIC_KEY_LEN] {
        let (public_key, _secret_key) = ml_dsa_65::KG::keygen_from_seed(seed);
        public_key.into_bytes()
    }

    /// Sign a complete message in pure mode. `randomness` is fresh CSPRNG output ("hedged"
    /// signing); all zeros gives deterministic signing.
    pub fn sign_message(
        seed: &[u8; 32],
        message: &[u8],
        context: &[u8],
        randomness: &[u8; 32],
    ) -> Result<[u8; SIGNATURE_LEN], &'static str> {
        if message.len() > MESSAGE_BUDGET || context.len() > 255 {
            return Err("ML-DSA message or context too long");
        }
        let (_public_key, secret_key) = ml_dsa_65::KG::keygen_from_seed(seed);
        secret_key.try_sign_with_seed(randomness, message, context)
    }
}

#[cfg(feature = "signing")]
pub use signing::{public_key_from_seed, sign_message};
