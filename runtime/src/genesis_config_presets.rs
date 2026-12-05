//! Genesis presets for the devnet.
//! - `development`: one authority (Alice), sudo Alice.
//! - `local_testnet`: three authorities (Alice, Bob, Charlie) for the closed devnet.
//! - `bootstrap`: mainnet template with a 90-day disclosed bootstrap period run by one
//!   operator; keys are replaced before launch.
//!
//! SN0 is created by the registry genesis; Phase 2 starts disabled.

use crate::{
    block_production::{ELECTED_SLOTS, MIN_NOMINATOR_BOND, MIN_VALIDATOR_BOND},
    AccountId, BalancesConfig, BlockProducersConfig, EmissionConfig, LaunchConfig, PqAccountsConfig,
    RegistryConfig, RuntimeGenesisConfig, SessionConfig, SessionKeys, StakingConfig, SudoConfig, DAYS, UNIT,
};
use alloc::{vec, vec::Vec};
use frame_support::build_struct_json_patch;
use polkadot_sdk::*;
use serde_json::Value;
use sp_consensus_aura::sr25519::AuthorityId as AuraId;
use sp_consensus_grandpa::AuthorityId as GrandpaId;
use sp_genesis_builder::{self, PresetId};
use sp_keyring::{Ed25519Keyring, Sr25519Keyring};

/// Devnet accounts start with 100,000 ICT each (devnet only; test coins).
const DEVNET_ENDOWMENT: u128 = 100_000 * UNIT;

fn devnet_genesis(
    authorities: Vec<(AuraId, GrandpaId)>,
    endowed: Vec<AccountId>,
    root: AccountId,
) -> Value {
    build_struct_json_patch!(RuntimeGenesisConfig {
        balances: BalancesConfig {
            balances: endowed
                .iter()
                .cloned()
                .map(|k| (k, DEVNET_ENDOWMENT))
                .collect::<Vec<_>>(),
        },
        // Aura and GRANDPA get their authorities from the session keys (runtime 12).
        session: SessionConfig {
            keys: session_keys(&authorities)
        },
        block_producers: BlockProducersConfig {
            genesis_validators: authorities.iter().map(|x| validator_id(&x.0)).collect::<Vec<_>>()
        },
        staking: StakingConfig {
            validator_count: ELECTED_SLOTS,
            minimum_validator_count: 1,
            min_validator_bond: MIN_VALIDATOR_BOND,
            min_nominator_bond: MIN_NOMINATOR_BOND,
        },
        sudo: SudoConfig { key: Some(root) },
        registry: RegistryConfig {
            phase2_enabled: false
        },
        // Devnets accept post-quantum transactions from block 0 (testnet and mainnet switch
        // them on with `pqAccounts.setEnabled`).
        pq_accounts: PqAccountsConfig {
            enabled: true
        },
    })
}

/// Preset id of the mainnet bootstrap template.
pub const BOOTSTRAP_PRESET: &str = "bootstrap";
/// Disclosed bootstrap period: 90 days.
pub const BOOTSTRAP_BLOCKS: u32 = 90 * DAYS;
/// Genesis allocation to the operator for transaction fees and initial validator stake,
/// counted against the 21M cap. This and the bootstrap issuance are disclosed in the whitepaper.
pub const BOOTSTRAP_ALLOCATION: u128 = 100 * UNIT;
/// What genesis issues: the allocation plus two existential deposits, one the treasury creates
/// the fund account with and one pallet-revive creates its own account with. All count against
/// the cap. (Chains that started before the EVM got the revive account from the fund instead;
/// see `CreateReviveAccount`.)
pub const BOOTSTRAP_PRE_ISSUED: u128 = BOOTSTRAP_ALLOCATION + 2 * crate::EXISTENTIAL_DEPOSIT;

/// Mainnet bootstrap template. The dev keys are placeholders: `scripts/make_bootstrap_spec.py`
/// replaces them with the operator's own keys before launch.
fn bootstrap_genesis(authorities: Vec<(AuraId, GrandpaId)>, operator: AccountId) -> Value {
    build_struct_json_patch!(RuntimeGenesisConfig {
        balances: BalancesConfig {
            balances: vec![(operator.clone(), BOOTSTRAP_ALLOCATION)]
        },
        // Aura and GRANDPA get their authorities from the session keys (runtime 12).
        session: SessionConfig {
            keys: session_keys(&authorities)
        },
        block_producers: BlockProducersConfig {
            genesis_validators: authorities.iter().map(|x| validator_id(&x.0)).collect::<Vec<_>>()
        },
        staking: StakingConfig {
            validator_count: ELECTED_SLOTS,
            minimum_validator_count: 1,
            min_validator_bond: MIN_VALIDATOR_BOND,
            min_nominator_bond: MIN_NOMINATOR_BOND,
        },
        sudo: SudoConfig {
            key: Some(operator.clone())
        },
        registry: RegistryConfig {
            phase2_enabled: false,
            bootstrap_blocks: BOOTSTRAP_BLOCKS,
            bootstrap_operator: Some(operator.clone()),
        },
        emission: EmissionConfig {
            pre_issued: BOOTSTRAP_PRE_ISSUED
        },
        // Disclosed in whitepaper 5.1: created by the runtime when the launch period ends.
        // The curator (a 2-of-3 multisig) is set by scripts/make_bootstrap_spec.py.
        launch: LaunchConfig {
            curator: Some(operator.clone()),
            bounties: launch_bounties(),
        },
    })
}

/// The two fund bounties disclosed in whitepaper section 5.1.
pub fn launch_bounties() -> Vec<(Vec<u8>, u128)> {
    vec![
        (b"Marketing (whitepaper 5.1)".to_vec(), MARKETING_BOUNTY),
        (
            b"Exchange listing (whitepaper 5.1)".to_vec(),
            LISTING_BOUNTY,
        ),
    ]
}

pub const MARKETING_BOUNTY: u128 = 25_000 * UNIT;
pub const LISTING_BOUNTY: u128 = 50_000 * UNIT;

pub fn bootstrap_template_genesis() -> Value {
    bootstrap_genesis(
        vec![
            keys(Sr25519Keyring::Alice, Ed25519Keyring::Alice),
            keys(Sr25519Keyring::Bob, Ed25519Keyring::Bob),
            keys(Sr25519Keyring::Charlie, Ed25519Keyring::Charlie),
        ],
        Sr25519Keyring::Alice.to_account_id(),
    )
}

/// A genesis authority's validator id: the account whose bytes are its Aura key.
pub fn validator_id(aura: &AuraId) -> AccountId {
    let bytes: &[u8] = aura.as_ref();
    let raw: [u8; 32] = bytes.try_into().expect("sr25519 keys are 32 bytes");
    AccountId::new(raw)
}

fn session_keys(authorities: &[(AuraId, GrandpaId)]) -> Vec<(AccountId, AccountId, SessionKeys)> {
    authorities
        .iter()
        .map(|(a, g)| {
            let who = validator_id(a);
            (who.clone(), who, SessionKeys { aura: a.clone(), grandpa: g.clone() })
        })
        .collect()
}

fn keys(k: Sr25519Keyring, e: Ed25519Keyring) -> (AuraId, GrandpaId) {
    (k.public().into(), e.public().into())
}

fn dev_accounts() -> Vec<AccountId> {
    Sr25519Keyring::iter()
        .filter(|v| v != &Sr25519Keyring::One && v != &Sr25519Keyring::Two)
        .map(|v| v.to_account_id())
        .collect()
}

pub fn development_config_genesis() -> Value {
    devnet_genesis(
        vec![keys(Sr25519Keyring::Alice, Ed25519Keyring::Alice)],
        dev_accounts(),
        Sr25519Keyring::Alice.to_account_id(),
    )
}

pub fn local_config_genesis() -> Value {
    devnet_genesis(
        vec![
            keys(Sr25519Keyring::Alice, Ed25519Keyring::Alice),
            keys(Sr25519Keyring::Bob, Ed25519Keyring::Bob),
            keys(Sr25519Keyring::Charlie, Ed25519Keyring::Charlie),
        ],
        dev_accounts(),
        Sr25519Keyring::Alice.to_account_id(),
    )
}

pub fn get_preset(id: &PresetId) -> Option<Vec<u8>> {
    let patch = match id.as_ref() {
        sp_genesis_builder::DEV_RUNTIME_PRESET => development_config_genesis(),
        sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET => local_config_genesis(),
        BOOTSTRAP_PRESET => bootstrap_template_genesis(),
        _ => return None,
    };
    Some(
        serde_json::to_string(&patch)
            .expect("serialization to json works")
            .into_bytes(),
    )
}

pub fn preset_names() -> Vec<PresetId> {
    vec![
        PresetId::from(sp_genesis_builder::DEV_RUNTIME_PRESET),
        PresetId::from(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET),
        PresetId::from(BOOTSTRAP_PRESET),
    ]
}
