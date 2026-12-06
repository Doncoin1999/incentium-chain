#![allow(clippy::unwrap_used)]
use crate::{
    mock::*, AuthorizePq, Enabled, Error, Event, LockedTo, RejectPqLocked, PQ_DISABLED, PQ_LOCKED,
    PQ_NOT_LOCKED,
};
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
        assert!(w.ref_time() >= 1_700_000_000, "{w:?}");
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

// ------------------------------------------------------------------ locking existing accounts

/// The ordinary pipeline in miniature: the lock check, then the nonce.
type Classical = (RejectPqLocked<Test>, CheckNonce<Test>);

fn alice() -> AccountId32 {
    AccountId32::new([1u8; 32])
}

/// An ordinary (classical) transaction from `who`: the signature check already produced the origin.
fn run_classical(who: &AccountId32, call: RuntimeCall) -> Result<(), TransactionValidityError> {
    let nonce = frame_system::Pallet::<Test>::account_nonce(who);
    let ext: Classical = (RejectPqLocked::new(), CheckNonce::from(nonce));
    let info = call.get_dispatch_info();
    ext.dispatch_transaction(RawOrigin::Signed(who.clone()).into(), call, &info, 100, 0)
        .map(|r| {
            r.unwrap();
        })
}

/// A post-quantum transaction for the locked account `who`.
fn run_locked(kp: &Keypair, who: &AccountId32, call: RuntimeCall) -> Result<(), TransactionValidityError> {
    let nonce = frame_system::Pallet::<Test>::account_nonce(who);
    let account: [u8; 32] = who.clone().into();
    let auth = kp.sign_for(&account, &implication(&call, nonce)).unwrap();
    run((AuthorizePq::for_locked(auth, account), CheckNonce::from(nonce)), call)
}

fn genesis() -> [u8; 32] {
    crate::Pallet::<Test>::genesis_hash()
}

fn lock(kp: &Keypair, who: &AccountId32) -> polkadot_sdk::sp_runtime::DispatchResult {
    let proof = kp.sign_lock(&who.clone().into(), &genesis()).unwrap();
    crate::Pallet::<Test>::lock_to_pq_key(RawOrigin::Signed(who.clone()).into(), proof)
}

fn setup_alice() {
    Enabled::<Test>::put(true);
    assert_ok!(Balances::force_set_balance(RawOrigin::Root.into(), alice(), 100 * ICT));
}

#[test]
fn locking_keeps_the_account_and_shuts_out_ordinary_signatures() {
    for scheme in [Scheme::MlDsa65, Scheme::Falcon512] {
        new_test_ext().execute_with(|| {
            setup_alice();
            let kp = Keypair::from_mnemonic(scheme, PHRASE).unwrap();
            // Before the lock an ordinary signature works.
            assert_ok!(run_classical(&alice(), transfer(ICT)));
            assert_ok!(lock(&kp, &alice()));
            System::assert_has_event(Event::Locked { who: alice(), scheme }.into());
            assert_eq!(LockedTo::<Test>::get(alice()).unwrap().scheme, scheme);
            // Now it is refused, at validation, before any fee.
            let before = Balances::free_balance(alice());
            assert_eq!(
                run_classical(&alice(), transfer(ICT)).unwrap_err(),
                InvalidTransaction::Custom(PQ_LOCKED).into()
            );
            assert_eq!(Balances::free_balance(alice()), before);
            // The post-quantum key acts for the same address.
            assert_ok!(run_locked(&kp, &alice(), transfer(2 * ICT)));
            assert_eq!(Balances::free_balance(bob()), 3 * ICT);
            System::assert_has_event(Event::Authorized { who: alice(), scheme }.into());
        });
    }
}

#[test]
fn a_lock_needs_a_valid_proof_for_this_account_and_chain() {
    new_test_ext().execute_with(|| {
        setup_alice();
        let kp = Keypair::from_mnemonic(Scheme::MlDsa65, PHRASE).unwrap();
        let origin = || RawOrigin::Signed(alice()).into();
        // A proof for another account, or another chain, is refused.
        let other = kp.sign_lock(&[9u8; 32], &genesis()).unwrap();
        assert_noop!(crate::Pallet::<Test>::lock_to_pq_key(origin(), other), Error::<Test>::BadProof);
        let other_chain = kp.sign_lock(&alice().into(), &[7u8; 32]).unwrap();
        assert_noop!(crate::Pallet::<Test>::lock_to_pq_key(origin(), other_chain), Error::<Test>::BadProof);
        // A transaction signature is not a lock proof.
        let tx_sig = kp.sign(b"anything").unwrap();
        assert_noop!(crate::Pallet::<Test>::lock_to_pq_key(origin(), tx_sig), Error::<Test>::BadProof);
        // Switched off: no locking.
        Enabled::<Test>::put(false);
        let proof = kp.sign_lock(&alice().into(), &genesis()).unwrap();
        assert_noop!(crate::Pallet::<Test>::lock_to_pq_key(origin(), proof.clone()), Error::<Test>::Disabled);
        Enabled::<Test>::put(true);
        assert_ok!(crate::Pallet::<Test>::lock_to_pq_key(origin(), proof.clone()));
        assert_noop!(crate::Pallet::<Test>::lock_to_pq_key(origin(), proof), Error::<Test>::AlreadyLocked);
    });
}

#[test]
fn only_the_locked_key_acts_for_a_locked_account() {
    new_test_ext().execute_with(|| {
        setup_alice();
        let kp = Keypair::from_mnemonic(Scheme::MlDsa65, PHRASE).unwrap();
        let falcon = Keypair::from_mnemonic(Scheme::Falcon512, PHRASE).unwrap();
        // Not locked yet: the locked route is refused.
        assert_eq!(
            run_locked(&kp, &alice(), transfer(ICT)).unwrap_err(),
            InvalidTransaction::Custom(PQ_NOT_LOCKED).into()
        );
        assert_ok!(lock(&kp, &alice()));
        // Another key, valid as such, is refused.
        assert_eq!(
            run_locked(&falcon, &alice(), transfer(ICT)).unwrap_err(),
            InvalidTransaction::BadProof.into()
        );
        // A signature made for the key's own fixed account does not act for Alice.
        let nonce = frame_system::Pallet::<Test>::account_nonce(&alice());
        let call = transfer(ICT);
        let fixed = kp.sign(&implication(&call, nonce)).unwrap();
        let tx = (AuthorizePq::<Test>::for_locked(fixed, alice().into()), CheckNonce::from(nonce));
        assert_eq!(run(tx, call).unwrap_err(), InvalidTransaction::BadProof.into());
    });
}

#[test]
fn a_locked_account_rotates_to_a_new_post_quantum_key_only() {
    new_test_ext().execute_with(|| {
        setup_alice();
        let old = Keypair::from_mnemonic(Scheme::MlDsa65, PHRASE).unwrap();
        let new = Keypair::from_mnemonic(Scheme::Falcon512, PHRASE).unwrap();
        assert_ok!(lock(&old, &alice()));
        let proof = new.sign_lock(&alice().into(), &genesis()).unwrap();
        let rotate = RuntimeCall::PqAccounts(crate::Call::rotate_pq_key { proof });
        // The old classical key cannot rotate.
        assert_eq!(
            run_classical(&alice(), rotate.clone()).unwrap_err(),
            InvalidTransaction::Custom(PQ_LOCKED).into()
        );
        // The current post-quantum key can.
        assert_ok!(run_locked(&old, &alice(), rotate));
        System::assert_has_event(Event::KeyRotated { who: alice(), scheme: Scheme::Falcon512 }.into());
        assert_eq!(run_locked(&old, &alice(), transfer(ICT)).unwrap_err(), InvalidTransaction::BadProof.into());
        assert_ok!(run_locked(&new, &alice(), transfer(ICT)));
        // Rotating to the same key is refused; an unlocked account cannot rotate.
        let same = new.sign_lock(&alice().into(), &genesis()).unwrap();
        assert_noop!(
            crate::Pallet::<Test>::rotate_pq_key(RawOrigin::Signed(alice()).into(), same),
            Error::<Test>::SameKey
        );
        let p = new.sign_lock(&bob().into(), &genesis()).unwrap();
        assert_noop!(
            crate::Pallet::<Test>::rotate_pq_key(RawOrigin::Signed(bob()).into(), p),
            Error::<Test>::NotLocked
        );
    });
}

#[test]
fn ordinary_accounts_are_untouched_by_the_lock_check() {
    new_test_ext().execute_with(|| {
        setup_alice();
        assert_ok!(Balances::force_set_balance(RawOrigin::Root.into(), bob(), 10 * ICT));
        let kp = Keypair::from_mnemonic(Scheme::MlDsa65, PHRASE).unwrap();
        assert_ok!(lock(&kp, &alice()));
        let call = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive { dest: alice(), value: ICT });
        assert_ok!(run_classical(&bob(), call));
    });
}
