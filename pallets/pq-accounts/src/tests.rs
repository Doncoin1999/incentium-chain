#![allow(clippy::unwrap_used)]
use crate::{mock::*, AuthorizePq, Enabled, Error, Event, PQ_DISABLED};
use codec::Encode;
use incentium_pq_crypto::{wallet::Keypair, Scheme};
use polkadot_sdk::frame_support::{
    assert_noop, assert_ok, dispatch::GetDispatchInfo, pallet_prelude::TransactionSource,
};
use polkadot_sdk::frame_system::{self, CheckNonce, RawOrigin};
use polkadot_sdk::pallet_balances;
use polkadot_sdk::sp_runtime::{
    traits::{DispatchTransaction, TransactionExtension},
    transaction_validity::{InvalidTransaction, TransactionValidityError},
    AccountId32, DispatchError,
};

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";
const VERSION: u8 = 1;
const ICT: u128 = 1_000_000_000;

type Pipeline = (AuthorizePq<Test>, CheckNonce<Test>);

fn bob() -> AccountId32 {
    AccountId32::new([2u8; 32])
}

fn transfer(amount: u128) -> RuntimeCall {
    RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive { dest: bob(), value: amount })
}

/// What a wallet signs for this pipeline: extension version, call, then the explicit and the
/// implicit data of the extensions after `AuthorizePq`.
fn implication(call: &RuntimeCall, nonce: u32) -> Vec<u8> {
    let rest = CheckNonce::<Test>::from(nonce);
    let mut v = (VERSION, call).encode();
    v.extend((rest.clone(),).encode());
    v.extend((rest.implicit().unwrap(),).encode());
    v
}

fn pq_tx(kp: &Keypair, call: &RuntimeCall, nonce: u32) -> Pipeline {
    let auth = kp.sign(&implication(call, nonce)).unwrap();
    (AuthorizePq::new(auth), CheckNonce::from(nonce))
}

fn funded(scheme: Scheme) -> (Keypair, AccountId32) {
    let kp = Keypair::from_mnemonic(scheme, PHRASE).unwrap();
    let who = AccountId32::new(kp.account());
    assert_ok!(Balances::force_set_balance(RawOrigin::Root.into(), who.clone(), 100 * ICT));
    (kp, who)
}

fn run(ext: Pipeline, call: RuntimeCall) -> Result<(), TransactionValidityError> {
    let info = call.get_dispatch_info();
    let len = call.encoded_size() + ext.encoded_size();
    ext.dispatch_transaction(None.into(), call, &info, len, VERSION).map(|r| {
        r.unwrap();
    })
}

#[test]
fn switched_off_by_default() {
    new_test_ext().execute_with(|| {
        let (kp, _) = funded(Scheme::MlDsa65);
        let call = transfer(ICT);
        let err = run(pq_tx(&kp, &call, 0), call).unwrap_err();
        assert_eq!(err, InvalidTransaction::Custom(PQ_DISABLED).into());
        assert_eq!(Balances::free_balance(bob()), 0);
    });
}

#[test]
fn both_schemes_authorize_a_transfer() {
    for scheme in [Scheme::MlDsa65, Scheme::Falcon512] {
        new_test_ext().execute_with(|| {
            Enabled::<Test>::put(true);
            let (kp, who) = funded(scheme);
            let call = transfer(5 * ICT);
            assert_ok!(run(pq_tx(&kp, &call, 0), call));
            assert_eq!(Balances::free_balance(bob()), 5 * ICT);
            assert_eq!(Balances::free_balance(&who), 95 * ICT);
            assert_eq!(frame_system::Pallet::<Test>::account_nonce(&who), 1);
            System::assert_has_event(Event::Authorized { who: who.clone(), scheme }.into());
            // The next transaction uses the next nonce.
            let call = transfer(ICT);
            assert_ok!(run(pq_tx(&kp, &call, 1), call));
            assert_eq!(Balances::free_balance(bob()), 6 * ICT);
        });
    }
}

#[test]
fn replay_and_tampering_are_rejected() {
    new_test_ext().execute_with(|| {
        Enabled::<Test>::put(true);
        let (kp, _) = funded(Scheme::MlDsa65);
        let call = transfer(ICT);
        let tx = pq_tx(&kp, &call, 0);
        assert_ok!(run(tx.clone(), call.clone()));
        // The same transaction again: stale nonce.
        assert_eq!(run(tx.clone(), call.clone()).unwrap_err(), InvalidTransaction::Stale.into());
        // The signature over nonce 0 does not authorize nonce 1.
        let forged = (tx.0.clone(), CheckNonce::<Test>::from(1));
        assert_eq!(run(forged, call.clone()).unwrap_err(), InvalidTransaction::BadProof.into());
        // Nor a different call.
        let tx1 = pq_tx(&kp, &call, 1);
        let other = transfer(50 * ICT);
        assert_eq!(run(tx1, other).unwrap_err(), InvalidTransaction::BadProof.into());
        assert_eq!(Balances::free_balance(bob()), ICT);
    });
}

#[test]
fn an_already_authorized_origin_is_refused() {
    new_test_ext().execute_with(|| {
        Enabled::<Test>::put(true);
        let (kp, _) = funded(Scheme::Falcon512);
        let call = transfer(ICT);
        let tx = pq_tx(&kp, &call, 0);
        let info = call.get_dispatch_info();
        let res = tx.validate_only(
            RawOrigin::Signed(bob()).into(),
            &call,
            &info,
            100,
            TransactionSource::External,
            VERSION,
        );
        assert_eq!(res.unwrap_err(), InvalidTransaction::BadSigner.into());
    });
}

#[test]
fn weight_covers_verification() {
    new_test_ext().execute_with(|| {
        let (kp, _) = funded(Scheme::MlDsa65);
        let call = transfer(ICT);
        let tx = pq_tx(&kp, &call, 0);
        let w = tx.weight(&call);
        assert!(w.ref_time() >= 650_000_000, "{w:?}");
        let (kf, _) = funded(Scheme::Falcon512);
        let tf = pq_tx(&kf, &call, 0);
        assert!(tf.weight(&call).ref_time() < w.ref_time());
    });
}

#[test]
fn only_root_switches_and_events_are_emitted() {
    new_test_ext().execute_with(|| {
        assert_noop!(
            crate::Pallet::<Test>::set_enabled(RawOrigin::Signed(bob()).into(), true),
            DispatchError::BadOrigin
        );
        assert_ok!(crate::Pallet::<Test>::set_enabled(RawOrigin::Root.into(), true));
        assert!(Enabled::<Test>::get());
        System::assert_last_event(Event::EnabledSet { enabled: true }.into());
        assert_noop!(
            crate::Pallet::<Test>::set_enabled(RawOrigin::Root.into(), true),
            Error::<Test>::Unchanged
        );
        assert_ok!(crate::Pallet::<Test>::set_enabled(RawOrigin::Root.into(), false));
        assert!(!Enabled::<Test>::get());
    });
}

#[test]
fn benchmark_vectors_are_valid() {
    use codec::Decode;
    use incentium_pq_crypto::{Authorization, RawBytes};
    for hex in [crate::bench_vectors::BENCH_MLDSA65, crate::bench_vectors::BENCH_FALCON512] {
        let bytes: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        let auth = Authorization::decode(&mut &bytes[..]).unwrap();
        assert!(auth.verify(&RawBytes(crate::bench_vectors::BENCH_IMPLICATION)).is_some());
    }
}
