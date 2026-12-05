//! Weights for `pallet-pq-accounts`.
//!
//! PLACEHOLDERS, deliberately about 4× above native measurements (5 Dec 2026, x86-64, 1 core):
//! ML-DSA-65 verification 156 µs, Falcon-512 47 µs, plus about 2 ns per signed byte of SHAKE256.
//! Wasm execution is slower than native, hence the margin. Replace with the output of
//! `scripts/run-benchmarks.sh` (pallet `pallet_pq_accounts`) on the reference server before
//! switching the feature on for mainnet.
use polkadot_sdk::frame_support::weights::{constants::RocksDbWeight, Weight};

pub trait WeightInfo {
    /// Authorize with ML-DSA-65; `n` = encoded call length in bytes.
    fn authorize_mldsa65(n: u32) -> Weight;
    /// Authorize with Falcon-512; `n` = encoded call length in bytes.
    fn authorize_falcon512(n: u32) -> Weight;
    fn set_enabled() -> Weight;
    /// Worst case (ML-DSA-65 lock proof): verify, one read, one write.
    fn lock_to_pq_key() -> Weight;
    fn rotate_pq_key() -> Weight;
}

/// Reads: `Enabled`. Writes: the `Authorized` event.
fn authorize(base_ps: u64, n: u32) -> Weight {
    Weight::from_parts(base_ps, 1_500)
        .saturating_add(Weight::from_parts(10_000, 0).saturating_mul(n as u64))
        .saturating_add(RocksDbWeight::get().reads(1))
}

impl WeightInfo for () {
    fn authorize_mldsa65(n: u32) -> Weight {
        authorize(650_000_000, n)
    }
    fn authorize_falcon512(n: u32) -> Weight {
        authorize(250_000_000, n)
    }
    fn set_enabled() -> Weight {
        Weight::from_parts(15_000_000, 1_500).saturating_add(RocksDbWeight::get().reads_writes(1, 1))
    }
    fn lock_to_pq_key() -> Weight {
        Weight::from_parts(650_000_000, 3_000).saturating_add(RocksDbWeight::get().reads_writes(3, 1))
    }
    fn rotate_pq_key() -> Weight {
        Weight::from_parts(650_000_000, 3_000).saturating_add(RocksDbWeight::get().reads_writes(2, 1))
    }
}
