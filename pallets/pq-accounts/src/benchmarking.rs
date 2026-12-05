//! Benchmarks. Verification costs the same whether or not the signature matches the message, so
//! a fixed signature is verified over an `n`-byte message: `n` = the fixture gives a valid
//! signature, any other `n` the same work and a rejection. Nothing is signed here.
use super::*;
use crate::bench_vectors::{BENCH_FALCON512, BENCH_IMPLICATION, BENCH_MLDSA65};
use alloc::vec::Vec;
use codec::Decode;
use incentium_pq_crypto::{Authorization, RawBytes};
use polkadot_sdk::frame_benchmarking::v2::*;
use polkadot_sdk::frame_system::RawOrigin;

fn decode_hex(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let nib = |c: u8| match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => panic!("bad hex"),
    };
    (0..b.len() / 2).map(|i| (nib(b[2 * i]) << 4) | nib(b[2 * i + 1])).collect()
}

fn authorization(hex: &str) -> Authorization {
    Authorization::decode(&mut &decode_hex(hex)[..]).expect("benchmark vector decodes")
}

fn message_of(n: u32) -> Vec<u8> {
    if n as usize == BENCH_IMPLICATION.len() {
        BENCH_IMPLICATION.to_vec()
    } else {
        alloc::vec![0x5a; n as usize]
    }
}

#[benchmarks]
mod benchmarks {
    use super::*;

    /// `n`: signed bytes (call plus extension data), up to the 5 MiB block length.
    #[benchmark]
    fn authorize_mldsa65(n: Linear<31, 5_242_880>) {
        let auth = authorization(BENCH_MLDSA65);
        let message = message_of(n);
        #[block]
        {
            let _ = Enabled::<T>::get();
            let _ = auth.verify(&RawBytes(&message));
        }
    }

    #[benchmark]
    fn authorize_falcon512(n: Linear<31, 5_242_880>) {
        let auth = authorization(BENCH_FALCON512);
        let message = message_of(n);
        #[block]
        {
            let _ = Enabled::<T>::get();
            let _ = auth.verify(&RawBytes(&message));
        }
    }

    /// The lock proof's verification costs the same whether or not it matches the caller.
    #[benchmark]
    fn lock_to_pq_key() {
        let auth = authorization(BENCH_MLDSA65);
        let who: T::AccountId = whitelisted_caller();
        #[block]
        {
            let _ = Enabled::<T>::get();
            let _ = LockedTo::<T>::contains_key(&who);
            let _ = auth.verify_lock(who.as_ref(), &Pallet::<T>::genesis_hash());
            LockedTo::<T>::insert(&who, LockInfo { scheme: auth.scheme(), commitment: auth.commitment() });
        }
        assert!(LockedTo::<T>::contains_key(&who));
    }

    #[benchmark]
    fn rotate_pq_key() {
        let auth = authorization(BENCH_MLDSA65);
        let falcon = authorization(BENCH_FALCON512);
        let who: T::AccountId = whitelisted_caller();
        LockedTo::<T>::insert(&who, LockInfo { scheme: falcon.scheme(), commitment: falcon.commitment() });
        #[block]
        {
            let _ = LockedTo::<T>::get(&who);
            let _ = auth.verify_lock(who.as_ref(), &Pallet::<T>::genesis_hash());
            LockedTo::<T>::insert(&who, LockInfo { scheme: auth.scheme(), commitment: auth.commitment() });
        }
    }

    #[benchmark]
    fn set_enabled() {
        Enabled::<T>::put(false);
        #[extrinsic_call]
        _(RawOrigin::Root, true);
        assert!(Enabled::<T>::get());
    }

    impl_benchmark_test_suite!(Pallet, crate::mock::new_test_ext(), crate::mock::Test);
}
