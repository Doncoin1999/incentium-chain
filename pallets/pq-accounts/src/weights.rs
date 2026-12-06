//! Weights for `pallet-pq-accounts`.
//!
//! Measured 6 Dec 2026 with frame-omni-bencher (steps 50, repeat 20) in the wasm runtime on
//! server A (8 cores, AMD EPYC-Rome), the mainnet hardware: `upgrade-spec20-pq.sh bench`.
//! Signature verification in wasm: ML-DSA-65 about 1.72 ms, Falcon-512 about 0.88 ms, plus about
//! 7 ns per signed byte of SHAKE256. Re-measure when the crypto code or the hardware changes.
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
fn authorize(base_ps: u64, per_byte_ps: u64, n: u32) -> Weight {
    Weight::from_parts(base_ps, 1_500)
        .saturating_add(Weight::from_parts(per_byte_ps, 0).saturating_mul(n as u64))
        .saturating_add(RocksDbWeight::get().reads(1))
}

impl WeightInfo for () {
    fn authorize_mldsa65(n: u32) -> Weight {
        authorize(1_716_421_636, 6_793, n)
    }
    fn authorize_falcon512(n: u32) -> Weight {
        authorize(876_445_260, 7_144, n)
    }
    fn set_enabled() -> Weight {
        Weight::from_parts(12_384_000, 1_500).saturating_add(RocksDbWeight::get().reads_writes(1, 1))
    }
    fn lock_to_pq_key() -> Weight {
        Weight::from_parts(487_506_000, 3_000).saturating_add(RocksDbWeight::get().reads_writes(3, 1))
    }
    fn rotate_pq_key() -> Weight {
        Weight::from_parts(488_818_000, 3_000).saturating_add(RocksDbWeight::get().reads_writes(2, 1))
    }
}
