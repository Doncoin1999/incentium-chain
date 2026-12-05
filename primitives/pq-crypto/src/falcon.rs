//! Falcon-512, original padded signature format (`fn-dsa` 0.3.0, pinned).
//!
//! This is the original Falcon submission, not the final FN-DSA standard. A future FN-DSA
//! format needs a new scheme identifier.
//!
//! The signed digest is
//! `SHAKE256-512(MESSAGE_DOMAIN || VERSION || scheme || SCALE(context) || public_key || M)`,
//! signed with `HASH_ID_ORIGINAL_FALCON` and no domain. The SCALE length prefix of the context
//! separates it unambiguously from the public key and the message.

use crate::{HashOutput, Scheme, MESSAGE_BUDGET, VERSION};
use codec::Encode;
use fn_dsa_vrfy::{VerifyingKey, VerifyingKeyStandard, DOMAIN_NONE, HASH_ID_ORIGINAL_FALCON};
use sha3::{digest::Update, Shake256};

pub const PUBLIC_KEY_LEN: usize = 897;
pub const SIGNATURE_LEN: usize = 666;
/// First byte of an encoded Falcon-512 public key (logn = 9).
pub const PUBLIC_KEY_HEADER: u8 = 0x09;
pub const MESSAGE_DOMAIN: &[u8] = b"incentium/pq/v1/falcon-message";
pub const KEYGEN_DOMAIN: &[u8] = b"incentium/pq/v1/falcon-keygen";
pub const SIGNING_DOMAIN: &[u8] = b"incentium/pq/v1/falcon-signing";

/// Start the digest; the caller then writes the message `M`.
fn digest_start(public_key: &[u8; PUBLIC_KEY_LEN], context: &[u8]) -> HashOutput {
    let mut hash = Shake256::default();
    hash.update(MESSAGE_DOMAIN);
    hash.update(&[VERSION, Scheme::Falcon512.id()]);
    let mut out = HashOutput::new(hash, MESSAGE_BUDGET);
    out.absorb(&context.encode());
    out.absorb(public_key);
    out
}

fn verify_digest(public_key: &[u8; PUBLIC_KEY_LEN], digest: &[u8; 64], signature: &[u8; SIGNATURE_LEN]) -> bool {
    if public_key[0] != PUBLIC_KEY_HEADER {
        return false;
    }
    let Some(key) = VerifyingKeyStandard::decode(public_key) else {
        return false;
    };
    key.verify(signature, &DOMAIN_NONE, &HASH_ID_ORIGINAL_FALCON, digest)
}

/// Verify `signature` over the message that `write` produces, under `context` (≤ 255 bytes).
pub(crate) fn verify_streamed(
    public_key: &[u8; PUBLIC_KEY_LEN],
    signature: &[u8; SIGNATURE_LEN],
    context: &[u8],
    write: impl FnOnce(&mut HashOutput),
) -> bool {
    if context.len() > 255
        || public_key[0] != PUBLIC_KEY_HEADER
        || VerifyingKeyStandard::decode(public_key).is_none()
    {
        return false;
    }
    let mut out = digest_start(public_key, context);
    write(&mut out);
    let Some(digest) = out.finish() else {
        return false;
    };
    verify_digest(public_key, &digest, signature)
}

/// Verify a complete message under `context` (tests and tools).
pub fn verify_message(
    public_key: &[u8; PUBLIC_KEY_LEN],
    message: &[u8],
    context: &[u8],
    signature: &[u8; SIGNATURE_LEN],
) -> bool {
    use codec::Output;
    if context.len() > 255 {
        return false;
    }
    let mut out = digest_start(public_key, context);
    out.write(message);
    let Some(digest) = out.finish() else {
        return false;
    };
    verify_digest(public_key, &digest, signature)
}

#[cfg(feature = "signing")]
mod signing {
    use super::*;
    use alloc::vec;
    use codec::Output;
    use fn_dsa_comm::{sign_key_size, CryptoRng, RngCore, RngError};
    use fn_dsa_kgen::{KeyPairGenerator, KeyPairGeneratorStandard};
    use fn_dsa_sign::{SigningKey, SigningKeyStandard};
    use sha3::digest::{ExtendableOutput, XofReader};
    use zeroize::Zeroizing;

    /// Domain-separated SHAKE256 stream used as the RNG of key generation and signing. Its
    /// exact construction is a wallet recovery contract: the same seed must always give the
    /// same key.
    struct Stream(sha3::Shake256Reader);
    impl Stream {
        fn new(domain: &[u8], seed: &[u8; 32], binding: &[u8]) -> Self {
            let mut hash = Shake256::default();
            hash.update(domain);
            hash.update(&[VERSION, Scheme::Falcon512.id()]);
            hash.update(seed);
            hash.update(binding);
            Self(hash.finalize_xof())
        }
    }
    impl CryptoRng for Stream {}
    impl RngCore for Stream {
        fn next_u32(&mut self) -> u32 {
            let mut b = [0; 4];
            self.fill_bytes(&mut b);
            u32::from_le_bytes(b)
        }
        fn next_u64(&mut self) -> u64 {
            let mut b = [0; 8];
            self.fill_bytes(&mut b);
            u64::from_le_bytes(b)
        }
        fn fill_bytes(&mut self, dest: &mut [u8]) {
            self.0.read(dest);
        }
        fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), RngError> {
            self.fill_bytes(dest);
            Ok(())
        }
    }

    fn keypair(seed: &[u8; 32]) -> ([u8; PUBLIC_KEY_LEN], Zeroizing<alloc::vec::Vec<u8>>) {
        let mut public = [0u8; PUBLIC_KEY_LEN];
        let mut private = Zeroizing::new(vec![0u8; sign_key_size(9)]);
        let mut rng = Stream::new(KEYGEN_DOMAIN, seed, &[]);
        KeyPairGeneratorStandard::default().keygen(9, &mut rng, &mut private, &mut public);
        (public, private)
    }

    /// The Falcon-512 public key for a 32-byte seed (deterministic).
    pub fn public_key_from_seed(seed: &[u8; 32]) -> [u8; PUBLIC_KEY_LEN] {
        keypair(seed).0
    }

    /// Sign a complete message under `context`. `randomness` is fresh CSPRNG output; the seed
    /// and digest are mixed in as well, so a repeated or weak `randomness` cannot leak the key.
    pub fn sign_message(
        seed: &[u8; 32],
        message: &[u8],
        context: &[u8],
        randomness: &[u8; 32],
    ) -> Result<[u8; SIGNATURE_LEN], &'static str> {
        if context.len() > 255 {
            return Err("Falcon context too long");
        }
        let (public, private) = keypair(seed);
        let mut out = digest_start(&public, context);
        out.write(message);
        let digest = out.finish().ok_or("Falcon message too long")?;
        let mut key =
            SigningKeyStandard::decode(&private).ok_or("Invalid derived Falcon private key")?;
        let binding = crate::shake256_64(&[seed, &digest, &public]);
        let mut rng = Stream::new(SIGNING_DOMAIN, randomness, &binding);
        let mut signature = [0u8; SIGNATURE_LEN];
        key.sign(&mut rng, &DOMAIN_NONE, &HASH_ID_ORIGINAL_FALCON, &digest, &mut signature);
        // Catch a signing fault before a wallet submits an unusable transaction.
        if !verify_digest(&public, &digest, &signature) {
            return Err("Falcon signature self-check failed");
        }
        Ok(signature)
    }
}

#[cfg(feature = "signing")]
pub use signing::{public_key_from_seed, sign_message};
