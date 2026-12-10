//! ICT runtime (devnet). Aura block production, Grandpa finality, ICT balances and
//! the Incentium pallets: emission, subnet registry, weights, work-verify and consensus.
#![cfg_attr(not(feature = "std"), no_std)]
#![recursion_limit = "256"]

#[cfg(feature = "std")]
include!(concat!(env!("OUT_DIR"), "/wasm_binary.rs"));

#[cfg(feature = "runtime-benchmarks")]
#[macro_use]
mod benchmarks;
pub mod apis;
pub mod block_production;
pub mod configs;
pub mod genesis_config_presets;
pub mod governance;
pub mod subnet_api;
pub mod weights;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod pq_tests;
#[cfg(test)]
mod tests_npos;

extern crate alloc;
use alloc::vec::Vec;
use polkadot_sdk::*;

use sp_runtime::{
    generic, impl_opaque_keys,
    traits::{BlakeTwo256, IdentifyAccount, Verify},
    MultiAddress, MultiSignature,
};
use sp_version::RuntimeVersion;

pub use frame_system::Call as SystemCall;
pub use pallet_balances::Call as BalancesCall;
pub use pallet_timestamp::Call as TimestampCall;
#[cfg(any(feature = "std", test))]
pub use sp_runtime::BuildStorage;

pub mod opaque {
    use super::*;
    use sp_runtime::traits::Hash as HashT;

    pub use sp_runtime::OpaqueExtrinsic as UncheckedExtrinsic;
    pub type Header = generic::Header<BlockNumber, BlakeTwo256>;
    pub type Block = generic::Block<Header, UncheckedExtrinsic>;
    pub type BlockId = generic::BlockId<Block>;
    pub type Hash = <BlakeTwo256 as HashT>::Output;
}

impl_opaque_keys! {
    pub struct SessionKeys {
        pub aura: Aura,
        pub grandpa: Grandpa,
    }
}

#[sp_version::runtime_version]
pub const VERSION: RuntimeVersion = RuntimeVersion {
    spec_name: alloc::borrow::Cow::Borrowed("incentium"),
    impl_name: alloc::borrow::Cow::Borrowed("incentium-reference"),
    authoring_version: 1,
    // 9: pallet-revive (EVM). 10: subnet registration, issuance sharing, subnet control.
    // 11: Emergency track (authorize a runtime upgrade by hash).
    // 16: launch period ends on 1 January 2027; SN0's floor is a protected parameter; the
    //     fund and the endpoints take their shares from SN0's part only.
    // 17: swap retire keys (`swap.retire`, one-way); SN1 no longer needs the swap attestation.
    //     Mainnet runtime 17 (from 8/9): everything above, the EVM with chain ID 428428 and the
    //     SwapTermsToV2 migration.
    // 18: no swap order size limit.
    // 19: no code change: built with `--features metadata-hash`, so CheckMetadataHash works again
    //     (17 and 18 were built without it and wallets with the check on, such as Talisman and
    //     Ledger, got "Unknown Transaction Validity").
    // 20: post-quantum accounts (pallet-pq-accounts, docs/PQ-ACCOUNTS.md): transaction-extension
    //     pipeline version 1 with AuthorizePq first, switched off until `pqAccounts.setEnabled`;
    //     existing accounts can lock themselves to a post-quantum key (RejectPqLocked added to
    //     version 0, zero bytes).
    // 21: each subnet earns issuance by the ICT in its pool, up to a cap.
    // 22: no miner bans; existing bans lifted (LiftMinerBans).
    spec_version: 22,
    impl_version: 1,
    apis: apis::RUNTIME_API_VERSIONS,
    // 2: the transaction extensions changed (EthSetOrigin added).
    // 3: spec 10 changed registry.register_subnet and call index 3 (now try_unlock).
    // 4: spec 20 added the RejectPqLocked extension (zero bytes) to version 0.
    transaction_version: 4,
    system_version: 1,
};

/// 12-second blocks (spec Section 1). The slot duration cannot change after launch.
pub const MILLI_SECS_PER_BLOCK: u64 = 12_000;
pub const SLOT_DURATION: u64 = MILLI_SECS_PER_BLOCK;

pub const MINUTES: BlockNumber = 60_000 / (MILLI_SECS_PER_BLOCK as BlockNumber);
pub const HOURS: BlockNumber = MINUTES * 60;
pub const DAYS: BlockNumber = HOURS * 24;
/// 360 blocks = 72 minutes. The `fast-epochs` feature (devnet and CI only) uses 10 blocks.
#[cfg(not(feature = "fast-epochs"))]
pub const EPOCH_LENGTH: BlockNumber = 360;
#[cfg(feature = "fast-epochs")]
pub const EPOCH_LENGTH: BlockNumber = 10;

/// 1 ICT = 10^9 base units.
pub const UNIT: Balance = ict_economics::UNIT;
pub const MILLI_UNIT: Balance = UNIT / 1_000;
pub const EXISTENTIAL_DEPOSIT: Balance = MILLI_UNIT;

pub type Signature = MultiSignature;
pub type AccountId = <<Signature as Verify>::Signer as IdentifyAccount>::AccountId;
pub type Balance = u128;
pub type Nonce = u32;
pub type Hash = sp_core::H256;
pub type BlockNumber = u32;
pub type Address = MultiAddress<AccountId, ()>;
pub type Header = generic::Header<BlockNumber, BlakeTwo256>;
pub type Block = generic::Block<Header, UncheckedExtrinsic>;
pub type SignedBlock = generic::SignedBlock<Block>;
pub type BlockId = generic::BlockId<Block>;

/// The ordinary extensions, shared by version 0 (after `RejectPqLocked`) and version 1 (after
/// `AuthorizePq`).
pub type TxExtensionCore = (
    frame_system::CheckNonZeroSender<Runtime>,
    frame_system::CheckSpecVersion<Runtime>,
    frame_system::CheckTxVersion<Runtime>,
    frame_system::CheckGenesis<Runtime>,
    frame_system::CheckEra<Runtime>,
    frame_system::CheckNonce<Runtime>,
    frame_system::CheckWeight<Runtime>,
    pallet_transaction_payment::ChargeTransactionPayment<Runtime>,
    frame_metadata_hash_extension::CheckMetadataHash<Runtime>,
    // EVM (pallet-revive): turns the origin of an Ethereum transaction into an EVM origin.
    // Must come after every extension that relies on a signed origin. It encodes to zero
    // bytes, so ordinary Substrate transactions are unaffected apart from the metadata.
    pallet_revive::evm::tx_extension::SetOrigin<Runtime>,
    frame_system::WeightReclaim<Runtime>,
);

/// Version 0, used by every signed (format 4) transaction and by Ethereum transactions:
/// `RejectPqLocked` refuses ordinary signatures for accounts locked to a post-quantum key
/// (runtime 20). It encodes to zero bytes, so the signed bytes are unchanged; it does appear in
/// the metadata.
pub type TxExtension = (pallet_pq_accounts::RejectPqLocked<Runtime>, TxExtensionCore);

/// The extensions the runtime applies to an Ethereum transaction (signed in MetaMask and
/// submitted through the `eth-rpc` server). Must list the same extensions as `TxExtension`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct EthExtraImpl;

impl pallet_revive::evm::runtime::EthExtra for EthExtraImpl {
    type Config = Runtime;
    type ExtensionV0 = TxExtension;
    /// Version 1: post-quantum transactions (general extrinsics, format 5). See `PqTxExtension`.
    type ExtensionOtherVersions = PqPipeline;

    fn get_eth_extension(nonce: Nonce, tip: Balance) -> Self::ExtensionV0 {
        (pallet_pq_accounts::RejectPqLocked::<Runtime>::new(), (
            frame_system::CheckNonZeroSender::<Runtime>::new(),
            frame_system::CheckSpecVersion::<Runtime>::new(),
            frame_system::CheckTxVersion::<Runtime>::new(),
            frame_system::CheckGenesis::<Runtime>::new(),
            frame_system::CheckMortality::from(generic::Era::Immortal),
            frame_system::CheckNonce::<Runtime>::from(nonce),
            frame_system::CheckWeight::<Runtime>::new(),
            pallet_transaction_payment::ChargeTransactionPayment::<Runtime>::from(tip),
            frame_metadata_hash_extension::CheckMetadataHash::<Runtime>::new(false),
            pallet_revive::evm::tx_extension::SetOrigin::<Runtime>::new_from_eth_transaction(),
            frame_system::WeightReclaim::<Runtime>::new(),
        ))
    }
}

/// Transaction-extension version 1: a post-quantum signature (`AuthorizePq`) followed by the
/// ordinary extensions (`TxExtensionCore`, without `RejectPqLocked`). `AuthorizePq` verifies the
/// signature over the call and all the data of the extensions after it, then sets the origin to
/// `Signed(account)` (a fixed post-quantum account, or an existing account locked to the key), so
/// nonce, era, fees and weight work as for any other account. Only general (format 5) extrinsics
/// can use version 1; signed (format 4) extrinsics always use version 0.
pub type PqTxExtension = (pallet_pq_accounts::AuthorizePq<Runtime>, TxExtensionCore);
pub const PQ_EXTENSION_VERSION: u8 = 1;
pub type PqPipeline = sp_runtime::traits::PipelineAtVers<PQ_EXTENSION_VERSION, PqTxExtension>;

/// Accepts both ordinary Substrate extrinsics and Ethereum transactions (`eth_transact`).
pub type UncheckedExtrinsic =
    pallet_revive::evm::runtime::UncheckedExtrinsic<Address, Signature, EthExtraImpl>;
pub type SignedPayload = generic::SignedPayload<RuntimeCall, TxExtension>;

/// One-off for chains already running (testnet, mainnet): pallet-revive needs its own account
/// to exist. On a new chain its genesis build mints the existential deposit (counted in
/// `BOOTSTRAP_PRE_ISSUED`). Here the deposit is moved from the development fund instead of
/// minted, so total issuance, `TotalIssued` and the 21M cap are unaffected.
pub struct CreateReviveAccount;
impl frame_support::traits::OnRuntimeUpgrade for CreateReviveAccount {
    fn on_runtime_upgrade() -> frame_support::weights::Weight {
        use frame_support::traits::{fungible::Mutate, tokens::Preservation};
        let db = <Runtime as frame_system::Config>::DbWeight::get();
        let revive = pallet_revive::Pallet::<Runtime>::account_id();
        if frame_system::Pallet::<Runtime>::account_exists(&revive) {
            return db.reads(1);
        }
        let fund = pallet_treasury::Pallet::<Runtime>::account_id();
        // If the fund cannot pay, the upgrade still succeeds; send 0.001 ICT to the revive
        // account by hand before using the EVM (docs/EVM.md).
        let _ = <Balances as Mutate<AccountId>>::transfer(
            &fund,
            &revive,
            EXISTENTIAL_DEPOSIT,
            Preservation::Preserve,
        );
        db.reads_writes(3, 3)
    }
}

#[allow(unused_parens)]
/// Runtime 12: open block production (docs/OPEN-BLOCK-PRODUCTION.md). Mainnet runtime 17 also: the
/// EVM's fund account (CreateReviveAccount) and the swap's reservation terms from runtime 9.
/// Runtime 22 also: LiftMinerBans.
type Migrations = (
    CreateReviveAccount,
    block_production::InitBlockProduction,
    SwapTermsToV2,
    LiftMinerBans,
);

/// Runtime 22: miners are no longer banned (decided 10 Dec 2026). Every existing work-verify ban
/// is lifted, so the hotkeys earn again from the first epoch their work passes. Clearing an
/// empty map does nothing, so running it again is harmless.
pub struct LiftMinerBans;
impl frame_support::traits::OnRuntimeUpgrade for LiftMinerBans {
    fn on_runtime_upgrade() -> frame_support::weights::Weight {
        let db = <Runtime as frame_system::Config>::DbWeight::get();
        let r = pallet_work_verify::Banned::<Runtime>::clear(u32::MAX, None);
        db.reads_writes(r.loops as u64 + 1, r.unique as u64)
    }
}

/// Mainnet runtime 9 kept reservation deposits for a deposit arbiter (`DepositState` with
/// `Disputable(until)` and `PaidToMaker`); swap version 2 has no arbiter. Each stored term is
/// read in the old form and rewritten:
/// - `Held` (reservation still open) stays `Held`; version 2 settles it as usual.
/// - `Disputable(_)` (expired, deposit still held for the arbiter) is released in full to the
///   payer and becomes `Returned`: with no arbiter, nobody else has a claim on it.
/// - `Returned` stays `Returned`; `PaidToMaker` (already paid out) becomes `Returned`, which only
///   marks it as settled.
/// The old `DepositArbiter` value is removed. Runs once: it sets the swap's storage version to 2
/// and does nothing when the version is already 2.
pub struct SwapTermsToV2;
pub mod swap_v1 {
    use super::*;
    use codec::{Decode, Encode};

    #[derive(Encode, Decode, Clone, PartialEq, Eq, Debug)]
    pub enum OldDepositState {
        Held,
        Disputable(u64),
        Returned,
        PaidToMaker,
    }

    #[derive(Encode, Decode, Clone, PartialEq, Eq, Debug)]
    pub struct OldTerms {
        pub depositor: AccountId,
        pub deposit: u128,
        pub deposit_state: OldDepositState,
        pub downtime_at_start: u64,
    }
}

impl frame_support::traits::OnRuntimeUpgrade for SwapTermsToV2 {
    fn on_runtime_upgrade() -> frame_support::weights::Weight {
        use frame_support::traits::{
            fungible::MutateHold, tokens::Precision, GetStorageVersion, StorageVersion,
        };
        use pallet_ict_swap::{DepositState, ReservationTerms};
        let db = <Runtime as frame_system::Config>::DbWeight::get();
        if Swap::on_chain_storage_version() >= 2 {
            return db.reads(1);
        }
        let mut n = 0u64;
        pallet_ict_swap::Terms::<Runtime>::translate::<swap_v1::OldTerms, _>(|_, _, old| {
            n += 1;
            let deposit_state = match old.deposit_state {
                swap_v1::OldDepositState::Held => DepositState::Held,
                swap_v1::OldDepositState::Disputable(_) => {
                    let _ = <Balances as MutateHold<AccountId>>::release(
                        &pallet_ict_swap::HoldReason::Swap.into(),
                        &old.depositor,
                        old.deposit,
                        Precision::BestEffort,
                    );
                    DepositState::Returned
                }
                swap_v1::OldDepositState::Returned | swap_v1::OldDepositState::PaidToMaker => {
                    DepositState::Returned
                }
            };
            Some(ReservationTerms {
                depositor: old.depositor,
                deposit: old.deposit,
                deposit_state,
                downtime_at_start: old.downtime_at_start,
            })
        });
        frame_support::storage::unhashed::kill(&frame_support::storage::storage_prefix(
            b"Swap",
            b"DepositArbiter",
        ));
        StorageVersion::new(2).put::<Swap>();
        db.reads_writes(2 + 2 * n, 2 + 3 * n)
    }
}

pub type Executive = frame_executive::Executive<
    Runtime,
    Block,
    frame_system::ChainContext<Runtime>,
    Runtime,
    AllPalletsWithSystem,
    Migrations,
>;

#[frame_support::runtime]
mod runtime {
    #[runtime::runtime]
    #[runtime::derive(
        RuntimeCall,
        RuntimeEvent,
        RuntimeError,
        RuntimeOrigin,
        RuntimeFreezeReason,
        RuntimeHoldReason,
        RuntimeSlashReason,
        RuntimeLockId,
        RuntimeTask,
        RuntimeViewFunction
    )]
    pub struct Runtime;

    #[runtime::pallet_index(0)]
    pub type System = frame_system;
    #[runtime::pallet_index(1)]
    pub type Timestamp = pallet_timestamp;
    #[runtime::pallet_index(2)]
    pub type Aura = pallet_aura;
    #[runtime::pallet_index(3)]
    pub type Grandpa = pallet_grandpa;
    #[runtime::pallet_index(4)]
    pub type Balances = pallet_balances;
    #[runtime::pallet_index(5)]
    pub type TransactionPayment = pallet_transaction_payment;
    /// Launch period only: the runtime removes the key when the period ends (governance.rs).
    #[runtime::pallet_index(6)]
    pub type Sudo = pallet_sudo;

    #[runtime::pallet_index(10)]
    pub type Emission = pallet_ict_emission;
    #[runtime::pallet_index(11)]
    pub type Registry = pallet_subnet_registry;
    #[runtime::pallet_index(12)]
    pub type Weights = pallet_weights;
    #[runtime::pallet_index(13)]
    pub type WorkVerify = pallet_work_verify;
    #[runtime::pallet_index(14)]
    pub type Consensus = pallet_ict_consensus;
    /// ICT <-> USDC atomic swaps with Base (Incentium Swap spec v0.1).
    #[runtime::pallet_index(15)]
    pub type Swap = pallet_ict_swap;
    #[runtime::pallet_index(16)]
    pub type Endpoints = pallet_endpoints;

    // Governance and the development fund (governance.rs).
    #[runtime::pallet_index(20)]
    pub type Scheduler = pallet_scheduler;
    #[runtime::pallet_index(21)]
    pub type Preimage = pallet_preimage;
    #[runtime::pallet_index(22)]
    pub type Treasury = pallet_treasury;
    #[runtime::pallet_index(23)]
    pub type Bounties = pallet_bounties;
    #[runtime::pallet_index(24)]
    pub type ChildBounties = pallet_child_bounties;
    #[runtime::pallet_index(25)]
    pub type Multisig = pallet_multisig;
    #[runtime::pallet_index(26)]
    pub type ConvictionVoting = pallet_conviction_voting;
    #[runtime::pallet_index(27)]
    pub type Referenda = pallet_referenda;
    #[runtime::pallet_index(28)]
    pub type Origins = governance::pallet_custom_origins;
    #[runtime::pallet_index(29)]
    pub type Launch = governance::pallet_launch;

    /// EVM and smart contracts (Solidity on the REVM backend), used by the Hyperlane bridge.
    #[runtime::pallet_index(30)]
    pub type Revive = pallet_revive;

    #[runtime::pallet_index(31)]
    pub type Emergency = governance::pallet_emergency;
    /// Parameters track: protocol parameters from a fixed list (runtime 12).
    #[runtime::pallet_index(34)]
    pub type Parameters = governance::pallet_parameters;

    // Open block production (block_production.rs). BlockProducers first, so its genesis is
    // built before Session asks it for the first set.
    #[runtime::pallet_index(40)]
    pub type BlockProducers = pallet_block_producers;
    #[runtime::pallet_index(41)]
    pub type Authorship = pallet_authorship;
    #[runtime::pallet_index(42)]
    pub type Staking = pallet_staking;
    #[runtime::pallet_index(43)]
    pub type Offences = pallet_offences;
    #[runtime::pallet_index(44)]
    pub type Historical = pallet_session::historical;
    #[runtime::pallet_index(45)]
    pub type Session = pallet_session;
    #[runtime::pallet_index(46)]
    pub type VoterList = pallet_bags_list<Instance1>;

    /// Post-quantum accounts (runtime 20, docs/PQ-ACCOUNTS.md).
    #[runtime::pallet_index(47)]
    pub type PqAccounts = pallet_pq_accounts;

    /// Alpha tokens and subnet pools (spec Section 7, decided 25-26 Nov 2026), wired to the
    /// registry and consensus. A pool exists only for a subnet sold after this upgrade.
    #[runtime::pallet_index(32)]
    pub type SubnetPools = pallet_subnet_pools;
}
