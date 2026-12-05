//! Wallet side: keys from a BIP-39 mnemonic, and transaction signing.
//!
//! Recovery contract (changing any of this changes every address):
//!
//! ```text
//! bip39_seed = BIP-39 seed of the 24-word English mnemonic, empty passphrase (64 bytes)
//! key_seed(i) = SHAKE256-256("incentium/pq/v1/seed" || VERSION || scheme || bip39_seed || i as u32 LE)
//! ```
//!
//! The wallet uses the first `i = 0, 1, 2, ...` whose account passes [`crate::is_valid_account`]
//! (about 40 % of keys do). So one mnemonic gives one ML-DSA-65 account and one, different,
//! Falcon-512 account. Store the scheme together with the mnemonic.

use crate::{account_id, falcon, is_valid_account, mldsa, Authorization, RawBytes, Scheme, VERSION};
use alloc::{string::String, vec::Vec};
use sha3::{
    digest::{ExtendableOutput, Update, XofReader},
    Shake256,
};
use zeroize::Zeroizing;

pub const SEED_DOMAIN: &[u8] = b"incentium/pq/v1/seed";
/// Keys tried before giving up. The chance that 256 keys in a row are all rejected is far below
/// 2^-128.
pub const MAX_KEY_INDEX: u32 = 256;

/// A post-quantum key pair and its account.
pub struct Keypair {
    scheme: Scheme,
    seed: Zeroizing<[u8; 32]>,
    public_key: Vec<u8>,
    account: [u8; 32],
    index: u32,
}

impl core::fmt::Debug for Keypair {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.debug_struct("Keypair")
            .field("scheme", &self.scheme)
            .field("account", &self.account)
            .field("index", &self.index)
            .finish()
    }
}

/// A new random 24-word English mnemonic (256 bits from the operating system's RNG).
pub fn generate_mnemonic() -> Result<String, &'static str> {
    let mut entropy = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(entropy.as_mut()).map_err(|_| "operating system RNG unavailable")?;
    let mnemonic = bip39::Mnemonic::from_entropy(entropy.as_ref()).map_err(|_| "bad entropy")?;
    Ok(mnemonic.to_string())
}

/// `key_seed(i)` of the recovery contract.
pub fn key_seed(scheme: Scheme, bip39_seed: &[u8; 64], index: u32) -> Zeroizing<[u8; 32]> {
    let mut hash = Shake256::default();
    hash.update(SEED_DOMAIN);
    hash.update(&[VERSION, scheme.id()]);
    hash.update(bip39_seed);
    hash.update(&index.to_le_bytes());
    let mut seed = Zeroizing::new([0u8; 32]);
    hash.finalize_xof().read(seed.as_mut());
    seed
}

fn public_key_from_seed(scheme: Scheme, seed: &[u8; 32]) -> Vec<u8> {
    match scheme {
        Scheme::MlDsa65 => mldsa::public_key_from_seed(seed).to_vec(),
        Scheme::Falcon512 => falcon::public_key_from_seed(seed).to_vec(),
    }
}

impl Keypair {
    /// The account's key pair from a mnemonic (24 words; 12 are accepted but not recommended).
    pub fn from_mnemonic(scheme: Scheme, phrase: &str) -> Result<Self, &'static str> {
        let mnemonic = bip39::Mnemonic::parse_in_normalized(bip39::Language::English, phrase.trim())
            .map_err(|_| "invalid mnemonic (check the words and their order)")?;
        let bip39_seed = Zeroizing::new(mnemonic.to_seed(""));
        Self::from_bip39_seed(scheme, &bip39_seed)
    }

    pub fn from_bip39_seed(scheme: Scheme, bip39_seed: &[u8; 64]) -> Result<Self, &'static str> {
        for index in 0..MAX_KEY_INDEX {
            let seed = key_seed(scheme, bip39_seed, index);
            let public_key = public_key_from_seed(scheme, &seed);
            let account = account_id(scheme, &public_key);
            if is_valid_account(&account) {
                return Ok(Self { scheme, seed, public_key, account, index });
            }
        }
        Err("no valid post-quantum account found for this mnemonic")
    }

    pub fn scheme(&self) -> Scheme {
        self.scheme
    }
    pub fn account(&self) -> [u8; 32] {
        self.account
    }
    pub fn public_key(&self) -> &[u8] {
        &self.public_key
    }
    /// The key index the recovery search stopped at (for diagnostics).
    pub fn index(&self) -> u32 {
        self.index
    }

    /// Sign the encoded implication of a transaction and return the extension data.
    /// Uses fresh OS randomness and verifies the result before returning it.
    pub fn sign(&self, implication: &[u8]) -> Result<Authorization, &'static str> {
        let mut randomness = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(randomness.as_mut()).map_err(|_| "operating system RNG unavailable")?;
        self.sign_with_randomness(implication, &randomness)
    }

    /// As [`Self::sign`], with caller-supplied randomness (all zeros = deterministic; tests).
    pub fn sign_with_randomness(
        &self,
        implication: &[u8],
        randomness: &[u8; 32],
    ) -> Result<Authorization, &'static str> {
        let auth = self.sign_for_with_randomness(&self.account, implication, randomness)?;
        if auth.verify(&RawBytes(implication)) != Some(self.account) {
            return Err("signature self-check failed");
        }
        Ok(auth)
    }

    /// Sign a transaction for a **locked** account `account` (an existing account locked to this
    /// key with `lock_to_pq_key`).
    pub fn sign_for(&self, account: &[u8; 32], implication: &[u8]) -> Result<Authorization, &'static str> {
        let mut randomness = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(randomness.as_mut()).map_err(|_| "operating system RNG unavailable")?;
        self.sign_for_with_randomness(account, implication, &randomness)
    }

    /// The lock proof for `lock_to_pq_key`: this key agrees to control `account` on the chain
    /// with genesis hash `genesis`.
    pub fn sign_lock(&self, account: &[u8; 32], genesis: &[u8; 32]) -> Result<Authorization, &'static str> {
        let mut randomness = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(randomness.as_mut()).map_err(|_| "operating system RNG unavailable")?;
        let mut message = alloc::vec::Vec::new();
        crate::write_lock_message(&mut message, self.scheme, account, genesis);
        let auth = self.sign_raw(&message, crate::LOCK_CONTEXT, &randomness)?;
        if !auth.verify_lock(account, genesis) {
            return Err("lock proof self-check failed");
        }
        Ok(auth)
    }

    fn sign_for_with_randomness(
        &self,
        account: &[u8; 32],
        implication: &[u8],
        randomness: &[u8; 32],
    ) -> Result<Authorization, &'static str> {
        let message = crate::message(self.scheme, account, &RawBytes(implication));
        let auth = self.sign_raw(&message, crate::TRANSACTION_CONTEXT, randomness)?;
        if !auth.verify_for(account, &RawBytes(implication)) {
            return Err("signature self-check failed");
        }
        Ok(auth)
    }

    fn sign_raw(
        &self,
        message: &[u8],
        context: &[u8],
        randomness: &[u8; 32],
    ) -> Result<Authorization, &'static str> {
        let authorization = match self.scheme {
            Scheme::MlDsa65 => {
                let signature = mldsa::sign_message(&self.seed, message, context, randomness)?;
                Authorization::MlDsa65 {
                    public_key: self.public_key.as_slice().try_into().map_err(|_| "key length")?,
                    signature: signature.into(),
                }
            }
            Scheme::Falcon512 => {
                let signature = falcon::sign_message(&self.seed, message, context, randomness)?;
                Authorization::Falcon512 {
                    public_key: self.public_key.as_slice().try_into().map_err(|_| "key length")?,
                    signature,
                }
            }
        };
        Ok(authorization)
    }
}
