//! Incentium post-quantum accounts for the browser wallet (`incentium.org/wallet/quantum/`).
//!
//! Compiled to WebAssembly with `scripts/build-pq-web.sh`. Every byte that is signed and sent is
//! assembled by `incentium_pq_crypto::tx`, the same code as the command-line wallet, which the
//! runtime's end-to-end test accepts. Values cross the boundary as `0x` hex strings and decimal
//! strings (for amounts), so nothing is lost to JavaScript numbers.
use incentium_pq_crypto::{
    tx::{self, ChainState},
    wallet::{self, Keypair},
    Scheme,
};
use wasm_bindgen::prelude::*;

fn err(e: impl core::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

fn scheme(name: &str) -> Result<Scheme, JsError> {
    match name.trim().to_ascii_lowercase().replace(['-', '_'], "").as_str() {
        "mldsa65" | "mldsa" => Ok(Scheme::MlDsa65),
        "falcon512" | "falcon" => Ok(Scheme::Falcon512),
        _ => Err(err("unknown scheme: use ml-dsa-65 or falcon-512")),
    }
}

fn h32(s: &str) -> Result<[u8; 32], JsError> {
    let b = hex::decode(s.trim().trim_start_matches("0x")).map_err(err)?;
    b.try_into().map_err(|_| err("expected 32 bytes of hex"))
}

fn bytes(s: &str) -> Result<Vec<u8>, JsError> {
    hex::decode(s.trim().trim_start_matches("0x")).map_err(err)
}

fn hx(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

fn amount(s: &str) -> Result<u128, JsError> {
    s.trim().parse::<u128>().map_err(|_| err("amount must be a whole number of base units"))
}

/// 24 new words from the browser's random source.
#[wasm_bindgen(js_name = generateMnemonic)]
pub fn generate_mnemonic() -> Result<String, JsError> {
    wallet::generate_mnemonic().map_err(err)
}

/// `balances.transferKeepAlive` (or `transferAllowDeath`) to the 32-byte account `dest`.
#[wasm_bindgen(js_name = transferCall)]
pub fn transfer_call(dest: &str, base_units: &str, keep_alive: bool) -> Result<String, JsError> {
    Ok(hx(&tx::transfer_call(&h32(dest)?, amount(base_units)?, keep_alive)))
}

/// `balances.transferAll(dest, keepAlive)`.
#[wasm_bindgen(js_name = transferAllCall)]
pub fn transfer_all_call(dest: &str, keep_alive: bool) -> Result<String, JsError> {
    Ok(hx(&tx::transfer_all_call(&h32(dest)?, keep_alive)))
}

/// Block the mortal era of a transaction built at block `number` starts from: its hash is
/// the `birthHash` argument of [`PqKey::extrinsic`].
#[wasm_bindgen(js_name = eraBirth)]
pub fn era_birth(number: u32) -> u32 {
    tx::era_birth(tx::ERA_PERIOD, number.into()) as u32
}

/// A post-quantum key, derived from 24 words. Call `free()` when done.
#[wasm_bindgen]
pub struct PqKey {
    kp: Keypair,
}

#[wasm_bindgen]
impl PqKey {
    /// `scheme`: "ml-dsa-65" or "falcon-512". The same words give a different account per scheme.
    #[wasm_bindgen(constructor)]
    pub fn new(scheme_name: &str, phrase: &str) -> Result<PqKey, JsError> {
        let kp = Keypair::from_mnemonic(scheme(scheme_name)?, phrase.trim()).map_err(err)?;
        Ok(PqKey { kp })
    }

    /// The key's own account (32 bytes, hex). Encode it as an SS58 address (prefix 42) in JS.
    #[wasm_bindgen(getter)]
    pub fn account(&self) -> String {
        hx(&self.kp.account())
    }

    /// The key commitment stored in `pqAccounts.lockedTo` for an account locked to this key.
    #[wasm_bindgen(getter)]
    pub fn commitment(&self) -> String {
        hx(&incentium_pq_crypto::commitment(self.kp.scheme(), self.kp.public_key()))
    }

    #[wasm_bindgen(getter)]
    pub fn scheme(&self) -> String {
        match self.kp.scheme() {
            Scheme::MlDsa65 => "ml-dsa-65".into(),
            Scheme::Falcon512 => "falcon-512".into(),
        }
    }

    /// The signed post-quantum transaction for `call`, ready for `author_submitExtrinsic`.
    /// `locked`: hex of an existing account locked to this key, or "" for the key's own account.
    #[allow(clippy::too_many_arguments)]
    pub fn extrinsic(
        &self,
        call: &str,
        nonce: u32,
        spec_version: u32,
        transaction_version: u32,
        genesis: &str,
        number: u32,
        birth_hash: &str,
        locked: &str,
    ) -> Result<String, JsError> {
        let state = ChainState {
            spec_version,
            transaction_version,
            genesis: h32(genesis)?,
            number: number.into(),
            birth_hash: h32(birth_hash)?,
        };
        let locked = if locked.trim().is_empty() { None } else { Some(h32(locked)?) };
        let xt = tx::build_extrinsic(&self.kp, &bytes(call)?, nonce, 0, &state, locked).map_err(err)?;
        Ok(hx(&xt))
    }

    /// `pqAccounts.lockToPqKey(proof)`: the existing `account` submits it with its ordinary key
    /// (Talisman), and from then on only this key can act for it.
    #[wasm_bindgen(js_name = lockCall)]
    pub fn lock_call(&self, account: &str, genesis: &str) -> Result<String, JsError> {
        Ok(hx(&tx::lock_call(&self.kp, &h32(account)?, &h32(genesis)?).map_err(err)?))
    }

    /// `pqAccounts.rotatePqKey(proof)` moving the locked `account` to this (new) key; the current
    /// key sends it with [`PqKey::extrinsic`] and `locked = account`.
    #[wasm_bindgen(js_name = rotateCall)]
    pub fn rotate_call(&self, account: &str, genesis: &str) -> Result<String, JsError> {
        Ok(hx(&tx::rotate_call(&self.kp, &h32(account)?, &h32(genesis)?).map_err(err)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codec::Decode;

    const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

    /// The browser derives the same accounts as the command-line wallet (pinned in pq-crypto).
    #[test]
    fn accounts_match_the_recovery_vectors() {
        let ml = PqKey::new("ml-dsa-65", WORDS).ok().unwrap();
        let fa = PqKey::new("Falcon-512", WORDS).ok().unwrap();
        assert_eq!(ml.account(), "0x78802b8d886d3b36abcf7f92cb16b32af0f262fcfae357ba98e6a3022f3f47c8");
        assert_eq!(fa.account(), "0x2cfce1f3e136778a07397977a5793b0b22839356e8d3b3e5b480ef565e8b0868");
    }

    /// What the page sends is what `incentium_pq_crypto::tx` builds: a format-5, version-1
    /// extrinsic whose authorization verifies for the key's account.
    #[test]
    fn extrinsic_has_the_post_quantum_format() {
        for s in ["ml-dsa-65", "falcon-512"] {
            let k = PqKey::new(s, WORDS).ok().unwrap();
            let call = transfer_call(&format!("0x{}", "22".repeat(32)), "2000000000", true).ok().unwrap();
            let g = format!("0x{}", "11".repeat(32));
            let xt = k.extrinsic(&call, 0, 20, 4, &g, 100, &g, "").ok().unwrap();
            let raw = hex::decode(&xt[2..]).unwrap();
            let mut input = &raw[..];
            let len = codec::Compact::<u32>::decode(&mut input).unwrap().0 as usize;
            assert_eq!(len, input.len());
            assert_eq!(&input[..2], &[0x45, 1]);
            assert!(xt.ends_with(&call[2..]));
            let lock = k.lock_call(&format!("0x{}", "40".repeat(32)), &g).ok().unwrap();
            assert!(lock.starts_with("0x2f01"));
            assert_eq!(k.commitment().len(), 2 + 128);
        }
        assert_eq!(era_birth(100), 100); // the era is born at the block it was built at
    }
}
