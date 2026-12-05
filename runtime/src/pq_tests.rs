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

/// The ordinary extensions exactly as a wallet fills them in (immortal era, no tip, no
/// metadata-hash check).
fn tx_extension(nonce: Nonce) -> TxExtensionCore {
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

/// What the wallet signs: `(1, call) ++ explicit(TxExtensionCore) ++ implicit(TxExtensionCore)`.
/// `implicit` is passed in so that tests can sign for another chain or runtime.
fn implication(call: &RuntimeCall, ext: &TxExtensionCore, implicit: impl Encode) -> Vec<u8> {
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
            Preamble::General(ExtensionVariant::V0((
                pallet_pq_accounts::RejectPqLocked::new(),
                tx_extension(0),
            ))),
        )
        .into();
        assert!(Executive::apply_extrinsic(uxt).is_err());
    });
}

#[test]
fn metadata_v14_v15_describe_version_zero_only() {
    // v14/v15 metadata (and the metadata hash) describe version 0 only: the ordinary extensions
    // plus RejectPqLocked (zero bytes). AuthorizePq and version 1 only appear in v16.
    ext().execute_with(metadata_checks);
}

fn metadata_checks() {
    for v in [14u32, 15] {
        let md = Runtime::metadata_at_version(v).unwrap();
        let s = md.encode();
        assert!(!contains(&s, b"AuthorizePostQuantum"), "v{v}");
        assert!(contains(&s, b"CheckMetadataHash"), "v{v}");
        assert!(contains(&s, b"RejectPqLocked"), "v{v}");
    }
    // v16 lists every extension version; it is only served if the SDK marks it supported.
    if let Some(v16) = Runtime::metadata_at_version(16) {
        assert!(contains(&v16.encode(), b"AuthorizePostQuantum"));
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

// ------------------------------------------------------------------ locking an existing account

/// An ordinary signed (format 4) extrinsic, signed with an sr25519 dev key like Talisman does.
fn signed_xt(who: K, call: RuntimeCall, nonce: Nonce) -> UncheckedExtrinsic {
    let ext: TxExtension = (pallet_pq_accounts::RejectPqLocked::new(), tx_extension(nonce));
    let payload = SignedPayload::new(call.clone(), ext.clone()).unwrap();
    let signature = payload.using_encoded(|p| who.sign(p));
    sp_runtime::generic::UncheckedExtrinsic::new_signed(
        call,
        who.to_account_id().into(),
        sp_runtime::MultiSignature::Sr25519(signature),
        ext,
    )
    .into()
}

fn pq_locked_extrinsic(kp: &Keypair, who: &AccountId, call: RuntimeCall, nonce: Nonce) -> UncheckedExtrinsic {
    let ext = tx_extension(nonce);
    let account: [u8; 32] = who.clone().into();
    let auth = kp.sign_for(&account, &implication(&call, &ext, ext.implicit().unwrap())).unwrap();
    let pipeline = PqPipeline::new((pallet_pq_accounts::AuthorizePq::for_locked(auth, account), ext));
    sp_runtime::generic::UncheckedExtrinsic::from_parts(call, Preamble::General(ExtensionVariant::Other(pipeline)))
        .into()
}

#[test]
fn an_existing_account_locks_itself_and_keeps_its_address() {
    ext().execute_with(|| {
        let alice = K::Alice.to_account_id();
        let kp = Keypair::from_mnemonic(Scheme::MlDsa65, PHRASE).unwrap();
        // 1. Alice signs the lock with her ordinary key, as in Talisman.
        let proof = kp.sign_lock(&alice.clone().into(), &PqAccounts::genesis_hash()).unwrap();
        let lock = RuntimeCall::PqAccounts(pallet_pq_accounts::Call::lock_to_pq_key { proof });
        let nonce = System::account_nonce(&alice);
        assert_ok!(Executive::apply_extrinsic(roundtrip(signed_xt(K::Alice, lock, nonce))).unwrap());
        assert!(pallet_pq_accounts::LockedTo::<Runtime>::contains_key(&alice));
        let balance = Balances::free_balance(&alice);
        // 2. Her ordinary key is refused from now on, before any fee.
        let nonce = System::account_nonce(&alice);
        assert_eq!(
            Executive::apply_extrinsic(signed_xt(K::Alice, transfer(K::Bob, UNIT), nonce)).unwrap_err(),
            TransactionValidityError::Invalid(InvalidTransaction::Custom(pallet_pq_accounts::PQ_LOCKED))
        );
        assert_eq!(Balances::free_balance(&alice), balance);
        // 3. The post-quantum key acts for the same address.
        let bob_before = Balances::free_balance(K::Bob.to_account_id());
        let uxt = roundtrip(pq_locked_extrinsic(&kp, &alice, transfer(K::Bob, 3 * UNIT), nonce));
        assert_ok!(Executive::validate_transaction(TransactionSource::External, uxt.clone(), System::parent_hash()));
        assert_ok!(Executive::apply_extrinsic(uxt).unwrap());
        assert_eq!(Balances::free_balance(K::Bob.to_account_id()), bob_before + 3 * UNIT);
        // 4. Other accounts still sign as before.
        let bob_nonce = System::account_nonce(K::Bob.to_account_id());
        assert_ok!(Executive::apply_extrinsic(signed_xt(K::Bob, transfer(K::Charlie, UNIT), bob_nonce)).unwrap());
    });
}

/// polkadot.js (Talisman, SubWallet, polkadot.js Apps, the explorer and swap pages) refuses to
/// load metadata that contains a fixed array longer than 2,048 elements. The runtime-20 rehearsal
/// caught this for the ML-DSA signature; keep every metadata version within the limit.
#[test]
fn metadata_has_no_array_longer_than_polkadot_js_accepts() {
    ext().execute_with(metadata_arrays_check);
}

fn metadata_arrays_check() {
    use frame_support::__private::metadata::{RuntimeMetadata, RuntimeMetadataPrefixed};
    use scale_info::TypeDef;
    for v in [14u32, 15, 16] {
        let Some(opaque) = Runtime::metadata_at_version(v) else { continue };
        let prefixed = RuntimeMetadataPrefixed::decode(&mut &opaque[..]).unwrap();
        let types = match prefixed.1 {
            RuntimeMetadata::V14(m) => m.types,
            RuntimeMetadata::V15(m) => m.types,
            RuntimeMetadata::V16(m) => m.types,
            _ => panic!("unexpected metadata version"),
        };
        for t in types.types.iter() {
            if let TypeDef::Array(a) = &t.ty.type_def {
                assert!(a.len <= 2048, "v{v}: array of {} in {:?}", a.len, t.ty.path);
            }
        }
    }
}

/// Writes the metadata (v14, v15) and a sample post-quantum extrinsic to $PQ_DUMP_DIR, for
/// checking with polkadot.js outside the runtime. Does nothing without the variable.
#[test]
fn dump_for_polkadot_js() {
    let Ok(dir) = std::env::var("PQ_DUMP_DIR") else { return };
    ext().execute_with(|| {
        for v in [14u32, 15] {
            let md = Runtime::metadata_at_version(v).unwrap();
            std::fs::write(format!("{dir}/metadata-v{v}.hex"), format!("0x{}", hex_encode(&md[..]))).unwrap();
        }
        let kp = Keypair::from_mnemonic(Scheme::MlDsa65, PHRASE).unwrap();
        fund(&kp);
        let xt = pq_extrinsic(&kp, transfer(K::Bob, UNIT), 0).encode();
        std::fs::write(format!("{dir}/pq-xt.hex"), format!("0x{}", hex_encode(&xt))).unwrap();
        let alice = K::Alice.to_account_id();
        let proof = kp.sign_lock(&alice.clone().into(), &PqAccounts::genesis_hash()).unwrap();
        let lock = RuntimeCall::PqAccounts(pallet_pq_accounts::Call::lock_to_pq_key { proof });
        std::fs::write(format!("{dir}/lock-call.hex"), format!("0x{}", hex_encode(&lock.encode()))).unwrap();
        let signed = signed_xt(K::Alice, transfer(K::Bob, UNIT), 0).encode();
        std::fs::write(format!("{dir}/signed-xt.hex"), format!("0x{}", hex_encode(&signed))).unwrap();
    });
}

fn hex_encode(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
