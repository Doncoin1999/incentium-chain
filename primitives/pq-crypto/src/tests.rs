#![allow(clippy::unwrap_used)]
use super::*;
use alloc::vec::Vec;
use codec::{Decode, Encode};

fn hex_array<const N: usize>(value: &serde_json::Value) -> [u8; N] {
    hex::decode(value.as_str().unwrap()).unwrap().try_into().unwrap()
}

/// NIST ACVP ML-DSA-65 subset shipped with fips204 0.4.6 (same fixture as Subtensor).
#[test]
#[allow(deprecated)]
fn nist_mldsa65_keygen_siggen_sigver_vectors() {
    use fips204::{ml_dsa_65, traits::{KeyGen, SerDes}};
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/nist-mldsa65.json")).unwrap();
    for group in vectors["keygen"].as_array().unwrap() {
        for test in group["tests"].as_array().unwrap() {
            let (public, secret) = ml_dsa_65::KG::keygen_from_seed(&hex_array(&test["seed"]));
            assert_eq!(public.into_bytes(), hex_array::<1952>(&test["pk"]));
            assert_eq!(secret.into_bytes(), hex_array::<4032>(&test["sk"]));
        }
    }
    for group in vectors["siggen"].as_array().unwrap() {
        for test in group["tests"].as_array().unwrap() {
            let secret = ml_dsa_65::PrivateKey::try_from_bytes(hex_array(&test["sk"])).unwrap();
            let message = hex::decode(test["message"].as_str().unwrap()).unwrap();
            let rnd = if group["deterministic"] == true { [0; 32] } else { hex_array(&test["rnd"]) };
            let signature = ml_dsa_65::_internal_sign(&secret, &message, &[], rnd).unwrap();
            assert_eq!(signature, hex_array::<3309>(&test["signature"]));
        }
    }
    let (mut cases, mut positive) = (0, 0);
    for group in vectors["sigver"].as_array().unwrap() {
        let public = ml_dsa_65::PublicKey::try_from_bytes(hex_array(&group["pk"])).unwrap();
        for test in group["tests"].as_array().unwrap() {
            let message = hex::decode(test["message"].as_str().unwrap()).unwrap();
            let expected = test["testPassed"].as_bool().unwrap();
            let got = ml_dsa_65::_internal_verify(&public, &message, &hex_array(&test["signature"]), &[]);
            assert_eq!(got, expected, "NIST case {}", test["tcId"]);
            cases += 1;
            positive += usize::from(expected);
        }
    }
    assert_eq!(cases, 15);
    assert!(positive > 0 && positive < cases);
}

/// Original Falcon-512 known-answer vector (as pinned by Subtensor).
#[test]
fn falcon512_known_answer_vector() {
    use fn_dsa_vrfy::{VerifyingKey, VerifyingKeyStandard, DOMAIN_NONE, HASH_ID_ORIGINAL_FALCON};
    let public = hex::decode(FALCON_512_KAT.0).unwrap();
    let message = hex::decode(FALCON_512_KAT.1).unwrap();
    let mut signature = hex::decode(FALCON_512_KAT.2).unwrap();
    assert_eq!(public.len(), falcon::PUBLIC_KEY_LEN);
    assert_eq!(signature.len(), falcon::SIGNATURE_LEN);
    let key = VerifyingKeyStandard::decode(&public).unwrap();
    assert!(key.verify(&signature, &DOMAIN_NONE, &HASH_ID_ORIGINAL_FALCON, &message));
    signature[50] ^= 1;
    assert!(!key.verify(&signature, &DOMAIN_NONE, &HASH_ID_ORIGINAL_FALCON, &message));
}

#[test]
fn classical_keys_and_eth_fallback_accounts_are_rejected() {
    // The Ed25519 base point and the Ristretto identity are valid points.
    let mut base = [0x66u8; 32];
    base[0] = 0x58;
    assert!(!is_valid_account(&base));
    assert!(!is_valid_account(&[0u8; 32]));
    // An Ethereum fallback account: any H160 followed by 12 × 0xEE.
    let mut eth = [0u8; 32];
    eth[..20].copy_from_slice(&[0x12; 20]);
    eth[20..].copy_from_slice(&ETH_FALLBACK_SUFFIX);
    assert!(!is_valid_account(&eth));
    // About 40 % of random 32-byte strings are valid post-quantum accounts.
    let valid = (0u32..2000)
        .filter(|i| is_valid_account(&blake2_256(&[b"sample", &i.to_le_bytes()])))
        .count();
    assert!((500..1100).contains(&valid), "{valid}");
}

#[test]
fn authorization_encoding_is_fixed() {
    let a = Authorization::MlDsa65 { public_key: [1; 1952], signature: MlDsaSignature([2; 3309]) };
    let e = a.encode();
    assert_eq!(e.len(), 5262);
    assert_eq!(e[0], 1);
    assert_eq!(Authorization::decode(&mut &e[..]).unwrap(), a);
    let b = Authorization::Falcon512 { public_key: [9; 897], signature: [3; 666] };
    let e = b.encode();
    assert_eq!(e.len(), 1564);
    assert_eq!(e[0], 2);
    assert_eq!(Authorization::decode(&mut &e[..]).unwrap(), b);
    // Unknown scheme tags and truncated data fail.
    assert!(Authorization::decode(&mut &[0u8][..]).is_err());
    assert!(Authorization::decode(&mut &[3u8][..]).is_err());
    assert!(Authorization::decode(&mut &e[..e.len() - 1]).is_err());
    // A malformed key never verifies (and does not panic).
    assert_eq!(a.verify(&RawBytes(b"x")), None);
    assert_eq!(b.verify(&RawBytes(b"x")), None);
}

/// polkadot.js refuses metadata with a fixed array longer than 2,048: every type reachable from
/// `Authorization` must stay within that, while the encoding stays the raw bytes.
#[test]
fn type_info_has_no_array_longer_than_polkadot_js_accepts() {
    use scale_info::{MetaType, PortableRegistry, Registry, TypeDef};
    let mut registry = Registry::new();
    registry.register_type(&MetaType::new::<Authorization>());
    let portable: PortableRegistry = registry.into();
    let mut arrays = 0;
    for t in portable.types.iter() {
        if let TypeDef::Array(a) = &t.ty.type_def {
            arrays += 1;
            assert!(a.len as usize <= MAX_METADATA_ARRAY, "array of {} in {:?}", a.len, t.ty.path);
        }
    }
    assert!(arrays >= 4);
    // The signature still encodes as exactly its 3,309 raw bytes.
    let sig = MlDsaSignature([7; 3309]);
    assert_eq!(sig.encode(), vec![7u8; 3309]);
    assert_eq!(MlDsaSignature::decode(&mut &[7u8; 3309][..]).unwrap(), sig);
}

#[test]
fn account_derivation_is_domain_separated() {
    let pk = [7u8; 64];
    assert_ne!(account_id(Scheme::MlDsa65, &pk), account_id(Scheme::Falcon512, &pk));
    let mut expected = ACCOUNT_DOMAIN.to_vec();
    expected.extend_from_slice(&[VERSION, 1]);
    expected.extend_from_slice(&commitment(Scheme::MlDsa65, &pk));
    assert_eq!(account_id(Scheme::MlDsa65, &pk), blake2_256(&[&expected]));
}

#[cfg(feature = "signing")]
mod signing {
    use super::*;
    use crate::wallet::Keypair;

    const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

    fn implication() -> Vec<u8> {
        // Any bytes: the runtime passes (extension version, call, extension data).
        let mut v = alloc::vec![1u8];
        v.extend_from_slice(&[4, 3, 0, 1, 2, 3]);
        v.extend((0u32..300).map(|i| i as u8));
        v
    }

    #[test]
    fn streamed_and_plain_verification_agree() {
        for scheme in [Scheme::MlDsa65, Scheme::Falcon512] {
            let kp = Keypair::from_mnemonic(scheme, PHRASE).unwrap();
            let imp = implication();
            let auth = kp.sign_with_randomness(&imp, &[5; 32]).unwrap();
            assert_eq!(auth.verify(&RawBytes(&imp)), Some(kp.account()));
            let msg = message(scheme, &kp.account(), &RawBytes(&imp));
            let ok = match &auth {
                Authorization::MlDsa65 { public_key, signature } => {
                    mldsa::verify_message(public_key, &msg, TRANSACTION_CONTEXT, &signature.0)
                }
                Authorization::Falcon512 { public_key, signature } => {
                    falcon::verify_message(public_key, &msg, TRANSACTION_CONTEXT, signature)
                }
            };
            assert!(ok, "{scheme:?}");
            // Another context does not verify.
            let other = match &auth {
                Authorization::MlDsa65 { public_key, signature } => {
                    mldsa::verify_message(public_key, &msg, b"bittensor/ms/v2/tx", &signature.0)
                }
                Authorization::Falcon512 { public_key, signature } => {
                    falcon::verify_message(public_key, &msg, b"other", signature)
                }
            };
            assert!(!other, "{scheme:?}");
        }
    }

    #[test]
    fn every_byte_is_authenticated() {
        for scheme in [Scheme::MlDsa65, Scheme::Falcon512] {
            let kp = Keypair::from_mnemonic(scheme, PHRASE).unwrap();
            let imp = implication();
            let auth = kp.sign_with_randomness(&imp, &[0; 32]).unwrap();
            // Any change to the implication fails.
            for i in [0, 1, 5, imp.len() / 2, imp.len() - 1] {
                let mut bad = imp.clone();
                bad[i] ^= 0x01;
                assert_eq!(auth.verify(&RawBytes(&bad)), None, "{scheme:?} byte {i}");
            }
            let mut longer = imp.clone();
            longer.push(0);
            assert_eq!(auth.verify(&RawBytes(&longer)), None);
            // Any change to the encoded authorization (key or signature) fails.
            let enc = auth.encode();
            for i in [1, 2, enc.len() / 3, enc.len() / 2, enc.len() - 2, enc.len() - 1] {
                let mut bad = enc.clone();
                bad[i] ^= 0x01;
                if let Ok(bad) = Authorization::decode(&mut &bad[..]) {
                    assert_eq!(bad.verify(&RawBytes(&imp)), None, "{scheme:?} byte {i}");
                }
            }
        }
    }

    #[test]
    fn wallet_recovery_is_deterministic_and_valid() {
        let a = Keypair::from_mnemonic(Scheme::MlDsa65, PHRASE).unwrap();
        let b = Keypair::from_mnemonic(Scheme::MlDsa65, &format!("  {PHRASE} ")).unwrap();
        assert_eq!(a.account(), b.account());
        assert_eq!(a.public_key(), b.public_key());
        let f = Keypair::from_mnemonic(Scheme::Falcon512, PHRASE).unwrap();
        assert_ne!(a.account(), f.account());
        for kp in [&a, &f] {
            assert!(is_valid_account(&kp.account()));
            assert_eq!(account_id(kp.scheme(), kp.public_key()), kp.account());
        }
        assert!(Keypair::from_mnemonic(Scheme::MlDsa65, "abandon abandon").is_err());
        // Pinned recovery vectors: if these change, every existing wallet address changes.
        assert_eq!(hex::encode(a.account()), PINNED_MLDSA_ACCOUNT);
        assert_eq!(hex::encode(f.account()), PINNED_FALCON_ACCOUNT);
    }

    #[test]
    fn hedged_signatures_differ_but_all_verify() {
        let kp = Keypair::from_mnemonic(Scheme::MlDsa65, PHRASE).unwrap();
        let imp = implication();
        let s1 = kp.sign(&imp).unwrap();
        let s2 = kp.sign(&imp).unwrap();
        assert_ne!(s1, s2);
        assert!(s1.verify(&RawBytes(&imp)).is_some() && s2.verify(&RawBytes(&imp)).is_some());
    }

    #[test]
    fn oversized_message_fails_closed_without_allocation() {
        struct Huge;
        impl Encode for Huge {
            fn encode_to<T: codec::Output + ?Sized>(&self, dest: &mut T) {
                let chunk = [0u8; 1 << 16];
                for _ in 0..(MAX_PAYLOAD_LEN / chunk.len() + 2) {
                    dest.write(&chunk);
                }
            }
        }
        for scheme in [Scheme::MlDsa65, Scheme::Falcon512] {
            let kp = Keypair::from_mnemonic(scheme, PHRASE).unwrap();
            let auth = kp.sign(b"small").unwrap();
            assert_eq!(auth.verify(&Huge), None);
        }
    }

    #[test]
    fn locked_account_signatures_and_lock_proofs_are_bound_and_separated() {
        let x = [0x11u8; 32]; // an existing (sr25519) account, locked to the key
        let y = [0x22u8; 32];
        let genesis = [0x33u8; 32];
        for scheme in [Scheme::MlDsa65, Scheme::Falcon512] {
            let kp = Keypair::from_mnemonic(scheme, PHRASE).unwrap();
            let imp = implication();
            // A transaction signed for X verifies for X only.
            let tx = kp.sign_for(&x, &imp).unwrap();
            assert!(tx.verify_for(&x, &RawBytes(&imp)));
            assert!(!tx.verify_for(&y, &RawBytes(&imp)));
            assert_eq!(tx.verify(&RawBytes(&imp)), None, "not valid for the key's own fixed account");
            assert_eq!(tx.commitment(), commitment(scheme, kp.public_key()));
            // A lock proof is bound to the account and the chain.
            let lock = kp.sign_lock(&x, &genesis).unwrap();
            assert!(lock.verify_lock(&x, &genesis));
            assert!(!lock.verify_lock(&y, &genesis));
            assert!(!lock.verify_lock(&x, &[0x34; 32]));
            // Lock proofs and transaction signatures never stand in for each other.
            let mut fake_imp = Vec::new();
            fake_imp.extend_from_slice(&genesis);
            assert!(!lock.verify_for(&x, &RawBytes(&fake_imp)));
            assert!(!tx.verify_lock(&x, &genesis));
            // A fixed-account transaction signature is not a lock proof either.
            let fixed = kp.sign(&imp).unwrap();
            assert!(!fixed.verify_lock(&kp.account(), &genesis));
        }
    }

    #[test]
    fn generated_mnemonics_work() {
        let phrase = crate::wallet::generate_mnemonic().unwrap();
        assert_eq!(phrase.split_whitespace().count(), 24);
        let kp = Keypair::from_mnemonic(Scheme::Falcon512, &phrase).unwrap();
        assert!(is_valid_account(&kp.account()));
    }
}

#[cfg(feature = "signing")]
const PINNED_MLDSA_ACCOUNT: &str = "78802b8d886d3b36abcf7f92cb16b32af0f262fcfae357ba98e6a3022f3f47c8";
#[cfg(feature = "signing")]
const PINNED_FALCON_ACCOUNT: &str = "2cfce1f3e136778a07397977a5793b0b22839356e8d3b3e5b480ef565e8b0868";

const FALCON_512_KAT: (&str, &str, &str) = (
    concat!(
        "091164798255c8c721e8aa5a4ae3ab9ad824d9f98a81724d26517cd6d2354ceb51b30a006d40ab3bb8a43f4b50b74000",
        "d9b098d0a903291c9eb172b994e1e7afac4d2c952944715e086a1980047d3822c75187d74fa2184a6a1f9fe30eac998b",
        "00aa8689be52925d69672ddd4b17918f827c156d9458a0b05f1c9ac007e56c86f5e84ab846df2b8449e8a99154be3024",
        "74e747dc868052f7e146b03eb00e09f39dc28bc4810793245a6ab04dc6974957ace9a0b8ec994a9a19994b3a14bc5c61",
        "2b884fe028069d65f776da0eb6a28504b7836e964600b9c3ef730562ddc87be93b9186aadab807f615557ac4911fcb00",
        "301612e690845109e456e70a99bfbdf8da07625f9fea908339d85ca995766835c4d99ffa8708adaa936c319fc7cfc648",
        "2e940f452e2bdf8c8ca147178e587139cde26b562c4e71b425bae6c7abb20f134cee7e8cd5019589dddb6caaf025d2a4",
        "cf28859b52fb20aa44782b86cf4a2f716c1d2963509c29ba3d65a18eaa6b29baa93f2b8f0dd063722f284fa969da0a4c",
        "dfc98c0abfe60c8e938429da80496fb49dc43f6a40646eac71f6b98f5de2960e4a02bba6d13db9fb445b59ddbef0fbb9",
        "e09e08ad3917b4a78f9869a625a705c77f1bce6ad973d09e590d42b09503fa9220f17820a0fea7053e798a02d0047ebb",
        "b866cbd65c68c78b1721de87acd566dda80e3c5ed7b108e79e6620afd2f1589302b63e62aae2c826ac7332f0acfab756",
        "c688d8926d58f4242517c98e917d62aadd57ae51fa3c70d1d19bbeb03f6857c1bb0aeed7674b5bea84fa67150a1fd214",
        "66cb9a5a13acb1329130d25ff778f6619619eca65e794d8b3518979688c8b219d4496d867a53fde4659125a3a194c714",
        "b5f5b80684cebc95a8a3059e08ab2d04fc3b10cb938f1e53021ea40d0a1e229bdf08a105b59ea6c32308260644abe756",
        "720a71fee11c280b0ca02a947ca22295dd17e4652dc6587e374bd05b9538f06433209aa21bca958bcec2fe9f75682190",
        "a17660da7207ec2fd42ed8240842dccd0551c7207d1ce851ac49f07689e2ae7de379b4133497482cf7846df70e586b71",
        "0f44bb7f263c19151af89ad1ad6152d6478c6d3f65fed4d0ad1823b74491e0b56a00644ec178363c13a509208f4f8c83",
        "e4d5eebf7e3cbb193018b257798c82f86dab852e4900aa41091d72f10101cec640281fe3b1618402893d9607aeba2044",
        "ed42a843b88d32e680fc5b849ae193d4a00cc524993d561b8e112441c933225005",
    ),
    "dbd71151d7a9b83b0b6e2556ac824225",
    concat!(
        "39d33b744e2ceadc9c9deb583e2d091f65e623e6dfeafbb27b287137d08ace8fae59e59b76568913b72f6a8fce049c15",
        "4bc6a5494ffe4a5b6d8d75fdec7395e47bded536b270314dd4073d72a536ed7f9e96fa48f04c427b3ad34396078df9cf",
        "3271fce47194ccefa1071a7ef24098372aad45a6e2929c830f8aa3256869134778290ac8e5a56583a1348cc5a5997a93",
        "7583a6d02408ce8ad695bcf6a48cb97b943c088d10ec1886312a0e39df86883429fbebe62eb49ca2956143ce53063dc4",
        "7129d33c2ab5dbdb5df0f1514606e71beafce39a5b0aaa437e2c2efeac7b71be4bfafdeedc3752876a6b8eeba5d4c65e",
        "24ceeb5b978855d79cd30c61adfe6cf31c8bff9b56a631cd635a83af5a8c3a294990b1ef79d4c64f9f004f0c429fb9f3",
        "551b79aef1b4a4d41b54a7c92332ccfac30e894f99ead77a98ce93ae0d2def8c65508a7c957c6b4dae61a5284b4ce8e2",
        "b65b4c7d9e4a5f7aef0492b78ed76a33d20c32db58902276b51b3cd56bb07534a88d4025515aaad33f45548fecea106b",
        "5bea66b4a0fbb08c13abe08adef96a04d68f729bbd0d3539623829791d47a0b873b9bee6dc78475d069cee90e6fd63ee",
        "3cecdc473bd1323735fde745ad754171eb30d614daee543fbfbb59bb89a05908173d0f7a48ab6f8872b30a2f996ba6eb",
        "556f950d749d5269f0b3356ae4b44daf8e3667594e41b794cb481d11cc8be2ca06b90e9094cb1c03448164ddd71e0b94",
        "8a6f5015211e46bb12a1216412e33ed8c690c637bd33581c6a0cd593c12f79c2a320dd71e203c3184ca08fcfcb0d52e9",
        "6b4d9adec31d2f153a1b76d834ce00b9cc9437d91e74382bc7bd0e609aadbd9775d0eb15af5575c461a55ba52ed12523",
        "649f9ff922a37923c99f49cea601c9496f9c0e7e33e77085a7fcd839f789a00000000000000000000000",
    ),
);
