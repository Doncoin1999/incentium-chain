//! Post-quantum accounts through the real runtime: a wallet-built general extrinsic (format 5,
//! extension version 1) is encoded, decoded, validated and applied by `Executive`.
#![allow(clippy::unwrap_used)]

use crate::*;
use codec::{Decode, Encode};
use frame_support::assert_ok;
use incentium_pq_crypto::{wallet::Keypair, Scheme};
use sp_keyring::Sr25519Keyring as K;
use sp_runtime::{
    generic::{Era, Preamble},
    traits::{ExtensionVariant, TransactionExtension},
    transaction_validity::{InvalidTransaction, TransactionSource, TransactionValidityError},
};

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

/// The version-0 extensions exactly as a wallet fills them in (immortal era, no tip, no
/// metadata-hash check).
fn tx_extension(nonce: Nonce) -> TxExtension {
    (
        frame_system::CheckNonZeroSender::<Runtime>::new(),
        frame_system::CheckSpecVersion::<Runtime>::new(),
        frame_system::CheckTxVersion::<Runtime>::new(),
        frame_system::CheckGenesis::<Runtime>::new(),
        frame_system::CheckEra::<Runtime>::from(Era::Immortal),
        frame_system::CheckNonce::<Runtime>::from(nonce),
        frame_system::CheckWeight::<Runtime>::new(),
        pallet_transaction_payment::ChargeTransactionPayment::<Runtime>::from(0),
        frame_metadata_hash_extension::CheckMetadataHash::<Runtime>::new(false),
        pallet_revive::evm::tx_extension::SetOrigin::<Runtime>::default(),
        frame_system::WeightReclaim::<Runtime>::new(),
    )
}

/// What the wallet signs: `(1, call) ++ explicit(TxExtension) ++ implicit(TxExtension)`.
/// `implicit` is passed in so that tests can sign for another chain or runtime.
fn implication(call: &RuntimeCall, ext: &TxExtension, implicit: impl Encode) -> Vec<u8> {
    let mut v = (PQ_EXTENSION_VERSION, call).encode();
    v.extend(ext.encode());
    v.extend(implicit.encode());
    v
}

fn pq_extrinsic(kp: &Keypair, call: RuntimeCall, nonce: Nonce) -> UncheckedExtrinsic {
    let ext = tx_extension(nonce);
    let auth = kp.sign(&implication(&call, &ext, ext.implicit().unwrap())).unwrap();
    let pipeline = PqPipeline::new((pallet_pq_accounts::AuthorizePq::new(auth), ext));
    sp_runtime::generic::UncheckedExtrinsic::from_parts(
        call,
        Preamble::General(ExtensionVariant::Other(pipeline)),
    )
    .into()
}

fn transfer(to: K, value: Balance) -> RuntimeCall {
    RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
        dest: to.to_account_id().into(),
        value,
    })
}

/// Development preset (post-quantum switched on) with block 1 initialized.
fn ext() -> sp_io::TestExternalities {
    let mut ext = crate::tests::ext_from_preset("development");
    ext.execute_with(|| {
        System::initialize(&1, &Default::default(), &Default::default());
    });
    ext
}

fn fund(kp: &Keypair) -> AccountId {
    let who = AccountId::from(kp.account());
    assert_ok!(Balances::force_set_balance(RuntimeOrigin::root(), who.clone().into(), 100 * UNIT));
    who
}

/// Wallets submit the encoded bytes; the node decodes them with the runtime's type.
fn roundtrip(uxt: UncheckedExtrinsic) -> UncheckedExtrinsic {
    let bytes = uxt.encode();
    UncheckedExtrinsic::decode(&mut &bytes[..]).unwrap()
}

#[test]
fn a_post_quantum_transfer_is_validated_and_applied() {
    for scheme in [Scheme::MlDsa65, Scheme::Falcon512] {
        ext().execute_with(|| {
            let kp = Keypair::from_mnemonic(scheme, PHRASE).unwrap();
            let who = fund(&kp);
            let bob_before = Balances::free_balance(K::Bob.to_account_id());
            let uxt = roundtrip(pq_extrinsic(&kp, transfer(K::Bob, 7 * UNIT), 0));

            // Wire format: general extrinsic (0x45), extension version 1, scheme tag.
            let bytes = uxt.encode();
            let mut body = &bytes[..];
            let len = codec::Compact::<u32>::decode(&mut body).unwrap();
            assert_eq!(len.0 as usize, body.len());
            assert_eq!(&body[..3], &[0x45, PQ_EXTENSION_VERSION, scheme.id()]);

            assert_ok!(Executive::validate_transaction(
                TransactionSource::External,
                uxt.clone(),
                System::parent_hash(),
            ));
            assert_ok!(Executive::apply_extrinsic(uxt).unwrap());

            assert_eq!(Balances::free_balance(K::Bob.to_account_id()), bob_before + 7 * UNIT);
            let fee = 100 * UNIT - 7 * UNIT - Balances::free_balance(&who);
            // Verification is charged on top of an ordinary transfer's fee.
            let ordinary = {
                use frame_support::dispatch::GetDispatchInfo;
                let call = transfer(K::Bob, 7 * UNIT);
                let mut info = call.get_dispatch_info();
                info.extension_weight = tx_extension(0).weight(&call);
                pallet_transaction_payment::Pallet::<Runtime>::compute_fee(150, &info, 0)
            };
            println!("{scheme:?}: fee {fee}, ordinary {ordinary}, len {}", bytes.len());
            assert!(fee > ordinary && fee < UNIT / 20, "{scheme:?} fee {fee}");
            assert_eq!(System::account_nonce(&who), 1);
            System::assert_has_event(
                pallet_pq_accounts::Event::Authorized { who: who.clone(), scheme }.into(),
            );

            // The same bytes again: stale nonce.
            let again = pq_extrinsic(&kp, transfer(K::Bob, 7 * UNIT), 0);
            assert_eq!(
                Executive::apply_extrinsic(again).unwrap_err(),
                TransactionValidityError::Invalid(InvalidTransaction::Stale)
            );
        });
    }
}

#[test]
fn switched_off_rejects_post_quantum_transactions_only() {
    ext().execute_with(|| {
        assert_ok!(PqAccounts::set_enabled(RuntimeOrigin::root(), false));
        let kp = Keypair::from_mnemonic(Scheme::MlDsa65, PHRASE).unwrap();
        fund(&kp);
        let uxt = pq_extrinsic(&kp, transfer(K::Bob, UNIT), 0);
        assert_eq!(
            Executive::apply_extrinsic(uxt).unwrap_err(),
            TransactionValidityError::Invalid(InvalidTransaction::Custom(
                pallet_pq_accounts::PQ_DISABLED
            ))
        );
    });
}

#[test]
fn a_signature_for_another_chain_or_runtime_is_rejected() {
    ext().execute_with(|| {
        let kp = Keypair::from_mnemonic(Scheme::Falcon512, PHRASE).unwrap();
        fund(&kp);
        let call = transfer(K::Bob, UNIT);
        let ext = tx_extension(0);
        let (a, spec, txv, genesis, era, b, c, d, e, f, g) = ext.implicit().unwrap();
        for wrong in [
            (a, spec + 1, txv, genesis, era, b, c, d, e, f, g),
            (a, spec, txv, sp_core::H256::repeat_byte(9), era, b, c, d, e, f, g),
        ] {
            let auth = kp.sign(&implication(&call, &ext, wrong)).unwrap();
            let pipeline =
                PqPipeline::new((pallet_pq_accounts::AuthorizePq::new(auth), ext.clone()));
            let uxt: UncheckedExtrinsic = sp_runtime::generic::UncheckedExtrinsic::from_parts(
                call.clone(),
                Preamble::General(ExtensionVariant::Other(pipeline)),
            )
            .into();
            assert_eq!(
                Executive::apply_extrinsic(uxt).unwrap_err(),
                TransactionValidityError::Invalid(InvalidTransaction::BadProof)
            );
        }
    });
}

#[test]
fn version_zero_general_transactions_have_no_origin() {
    // A general extrinsic with the ordinary (version 0) extensions has no signer and must not
    // be able to act as an account.
    ext().execute_with(|| {
        let uxt: UncheckedExtrinsic = sp_runtime::generic::UncheckedExtrinsic::from_parts(
            transfer(K::Bob, UNIT),
            Preamble::General(ExtensionVariant::V0(tx_extension(0))),
        )
        .into();
        assert!(Executive::apply_extrinsic(uxt).is_err());
    });
}

#[test]
fn ordinary_wallets_see_no_change_in_metadata_v14_v15() {
    // Version-0 extensions are what v14/v15 metadata (and the metadata hash) describe; the new
    // pipeline only appears in v16.
    ext().execute_with(metadata_checks);
}

fn metadata_checks() {
    for v in [14u32, 15] {
        let md = Runtime::metadata_at_version(v).unwrap();
        let s = md.encode();
        assert!(!contains(&s, b"AuthorizePostQuantum"), "v{v}");
        assert!(contains(&s, b"CheckMetadataHash"), "v{v}");
    }
    // v16 lists every extension version; it is only served if the SDK marks it supported.
    if let Some(v16) = Runtime::metadata_at_version(16) {
        assert!(contains(&v16.encode(), b"AuthorizePostQuantum"));
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}
