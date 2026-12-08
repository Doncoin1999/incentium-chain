//! On-chain governance and the development fund (spec Section 10, whitepaper Sections 5.1 and 10).
//!
//! - The development fund is `pallet-treasury` on the fund account that `ict-emission` already
//!   pays 10 % of issuance into. Nothing leaves it without a vote; unspent funds are not burned.
//! - Bounties with child bounties pay programmes (marketing, exchange listing) through a curator.
//! - OpenGov: `referenda` + `conviction-voting`, four tracks (Root, Treasurer, Small spender,
//!   Emergency). The Emergency track can do one thing only: authorize a runtime upgrade (a
//!   bug fix), with a high bar and short periods. The code itself is then supplied by anyone
//!   with `system.apply_authorized_upgrade`; the chain accepts only the authorized hash, with
//!   the same spec name and a higher spec version.
//!   Turnout is measured against ICT that can vote: protocol accounts (launch vault, fund,
//!   subnet pot, stake and work accounts) are left out, so launch-period rewards cannot vote
//!   until they are released.
//! - `launch`: at the end of the launch period the runtime removes the sudo key and creates the
//!   two disclosed bounties with their curator. Nobody has to act.

use alloc::borrow::Cow;
use polkadot_sdk::*;

use frame_support::{
    parameter_types,
    traits::{
        fungible::Inspect, tokens::Fortitude, tokens::Preservation, EitherOf, EqualPrivilegeOnly,
        Get, LinearStoragePrice,
    },
    PalletId,
};
use frame_system::{EnsureRoot, EnsureRootWithSuccess, EnsureSigned};
use pallet_referenda::{Curve, Track, TrackInfo};
use sp_runtime::{str_array as s, traits::AccountIdConversion, Perbill, Permill};

use super::{
    AccountId, Balance, Balances, BlockNumber, Bounties, ChildBounties, OriginCaller, Preimage,
    Referenda, Runtime, RuntimeCall, RuntimeEvent, RuntimeHoldReason, RuntimeOrigin, Scheduler,
    System, Treasury, DAYS, HOURS, UNIT,
};
use crate::configs::{
    FundPalletId, LaunchPalletId, PotPalletId, RegistryPalletId, RuntimeBlockWeights,
    StakePalletId, WorkPalletId,
};

// ---------------------------------------------------------------- custom origins

/// Origins that the treasury tracks dispatch with; each carries a spending limit.
#[frame_support::pallet]
pub mod pallet_custom_origins {
    use polkadot_sdk::frame_support::pallet_prelude::*;

    #[pallet::config]
    pub trait Config: polkadot_sdk::frame_system::Config {}

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[derive(
        PartialEq, Eq, Clone, MaxEncodedLen, Encode, Decode, DecodeWithMemTracking, TypeInfo, Debug,
    )]
    #[pallet::origin]
    pub enum Origin {
        /// Spends of any size from the fund (7-day vote).
        Treasurer,
        /// Spends of up to 1,000 ICT (3-day vote).
        SmallSpender,
        /// Authorizes a runtime upgrade only (bug fixes; hours, not weeks).
        Emergency,
        /// Changes protocol parameters from a fixed list only (runtime 12).
        Parameters,
        /// Changes protected parameters only (SN0's floor): 75 % approval and a 30-day
        /// time-lock (runtime 16).
        Protected,
    }
}

impl pallet_custom_origins::Config for Runtime {}

pub use pallet_custom_origins::Origin as CustomOrigin;

pub const MAX_BALANCE: Balance = Balance::MAX;
pub const SMALL_SPEND: Balance = 1_000 * UNIT;

/// Treasurer → unlimited, SmallSpender → 1,000 ICT. Emergency spends nothing.
pub struct Spender;
impl<O: Into<Result<CustomOrigin, O>> + From<CustomOrigin>> frame_support::traits::EnsureOrigin<O>
    for Spender
{
    type Success = Balance;
    fn try_origin(o: O) -> Result<Balance, O> {
        o.into().and_then(|o| match o {
            CustomOrigin::Treasurer => Ok(MAX_BALANCE),
            CustomOrigin::SmallSpender => Ok(SMALL_SPEND),
            other => Err(O::from(other)),
        })
    }
    #[cfg(feature = "runtime-benchmarks")]
    fn try_successful_origin() -> Result<O, ()> {
        Ok(O::from(CustomOrigin::Treasurer))
    }
}

parameter_types! {
    pub const MaxBalance: Balance = MAX_BALANCE;
}

/// The Emergency track's origin.
pub struct EnsureEmergency;
impl<O: Into<Result<CustomOrigin, O>> + From<CustomOrigin>> frame_support::traits::EnsureOrigin<O>
    for EnsureEmergency
{
    type Success = ();
    fn try_origin(o: O) -> Result<(), O> {
        o.into().and_then(|o| match o {
            CustomOrigin::Emergency => Ok(()),
            other => Err(O::from(other)),
        })
    }
    #[cfg(feature = "runtime-benchmarks")]
    fn try_successful_origin() -> Result<O, ()> {
        Ok(O::from(CustomOrigin::Emergency))
    }
}

/// The Parameters track's origin.
pub struct EnsureParameters;
impl<O: Into<Result<CustomOrigin, O>> + From<CustomOrigin>> frame_support::traits::EnsureOrigin<O>
    for EnsureParameters
{
    type Success = ();
    fn try_origin(o: O) -> Result<(), O> {
        o.into().and_then(|o| match o {
            CustomOrigin::Parameters => Ok(()),
            other => Err(O::from(other)),
        })
    }
    #[cfg(feature = "runtime-benchmarks")]
    fn try_successful_origin() -> Result<O, ()> {
        Ok(O::from(CustomOrigin::Parameters))
    }
}

/// The Protected track's origin: protected parameters only (SN0's floor), decided with 75 %
/// approval and carried out 30 days after approval at the earliest.
pub struct EnsureProtected;
impl<O: Into<Result<CustomOrigin, O>> + From<CustomOrigin>> frame_support::traits::EnsureOrigin<O>
    for EnsureProtected
{
    type Success = ();
    fn try_origin(o: O) -> Result<(), O> {
        o.into().and_then(|o| match o {
            CustomOrigin::Protected => Ok(()),
            other => Err(O::from(other)),
        })
    }
    #[cfg(feature = "runtime-benchmarks")]
    fn try_successful_origin() -> Result<O, ()> {
        Ok(O::from(CustomOrigin::Protected))
    }
}

/// The calls the Parameters track may make, each within the bounds its own pallet enforces:
/// emission shares (fund, block producers, endpoints), the endpoint register's deposit, minimum
/// score and operator cap, subnet spacing and count, SN0's model list (G, tolerance, status, pinned hash), the block producers' count and staking
/// minimums, Alpha's required return (start prices) and bonus share for new subnets, and each
/// subnet's issuance cap and full stake.
/// Everything else (runtime upgrades, the subnet emergency brake, the swap attestation, ending
/// the genesis keys' reserve) stays on the Root track.
pub struct ParameterCalls;
impl frame_support::traits::Contains<RuntimeCall> for ParameterCalls {
    fn contains(c: &RuntimeCall) -> bool {
        use pallet_ict_emission::Call as Em;
        use pallet_staking::Call as St;
        use pallet_subnet_pools::Call as Pools;
        use pallet_subnet_registry::Call as Reg;
        matches!(
            c,
            RuntimeCall::Emission(
                Em::set_fund_share { .. } | Em::set_validator_share { .. } | Em::set_endpoint_share { .. }
            )
                | RuntimeCall::Endpoints(pallet_endpoints::Call::set_params { .. })
                | RuntimeCall::Registry(
                    Reg::set_min_spacing { .. } | Reg::set_max_subnets { .. } | Reg::set_model { .. }
                )
                | RuntimeCall::Staking(
                    St::set_validator_count { .. }
                        | St::increase_validator_count { .. }
                        | St::scale_validator_count { .. }
                        | St::set_staking_configs { .. }
                )
                | RuntimeCall::SubnetPools(
                    Pools::set_required_return { .. } | Pools::set_next_bonus_ppm { .. }
                )
                | RuntimeCall::Consensus(pallet_ict_consensus::Call::set_subnet_claim_params { .. })
        )
    }
}

/// Root (sudo in the launch period, the Root track after it) or a treasury track.
pub type TreasurySpender = EitherOf<EnsureRootWithSuccess<AccountId, MaxBalance>, Spender>;

// ---------------------------------------------------------------- scheduler, preimage, multisig

parameter_types! {
    pub MaximumSchedulerWeight: frame_support::weights::Weight =
        Perbill::from_percent(80) * RuntimeBlockWeights::get().max_block;
    pub const PreimageBaseDeposit: Balance = UNIT;
    pub const PreimageByteDeposit: Balance = UNIT / 1_000;
    pub const PreimageHoldReason: RuntimeHoldReason =
        RuntimeHoldReason::Preimage(pallet_preimage::HoldReason::Preimage);
    pub const MultisigDepositBase: Balance = UNIT;
    pub const MultisigDepositFactor: Balance = UNIT / 100;
}

impl pallet_scheduler::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type RuntimeOrigin = RuntimeOrigin;
    type PalletsOrigin = OriginCaller;
    type RuntimeCall = RuntimeCall;
    type MaximumWeight = MaximumSchedulerWeight;
    type ScheduleOrigin = EnsureRoot<AccountId>;
    type OriginPrivilegeCmp = EqualPrivilegeOnly;
    type MaxScheduledPerBlock = frame_support::traits::ConstU32<50>;
    type WeightInfo = pallet_scheduler::weights::SubstrateWeight<Runtime>;
    type Preimages = Preimage;
    type BlockNumberProvider = System;
}

impl pallet_preimage::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type WeightInfo = pallet_preimage::weights::SubstrateWeight<Runtime>;
    type Currency = Balances;
    type ManagerOrigin = EnsureRoot<AccountId>;
    type Consideration = frame_support::traits::fungible::HoldConsideration<
        AccountId,
        Balances,
        PreimageHoldReason,
        LinearStoragePrice<PreimageBaseDeposit, PreimageByteDeposit, Balance>,
    >;
}

impl pallet_multisig::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type RuntimeCall = RuntimeCall;
    type Currency = Balances;
    type DepositBase = MultisigDepositBase;
    type DepositFactor = MultisigDepositFactor;
    type MaxSignatories = frame_support::traits::ConstU32<20>;
    type WeightInfo = pallet_multisig::weights::SubstrateWeight<Runtime>;
    type BlockNumberProvider = System;
}

// ---------------------------------------------------------------- treasury and bounties

parameter_types! {
    /// Approved spends and bounties are paid once a day.
    pub const SpendPeriod: BlockNumber = DAYS;
    /// Unspent funds stay in the fund (whitepaper: no burn).
    pub const NoBurn: Permill = Permill::zero();
    pub const PayoutPeriod: BlockNumber = 30 * DAYS;
    pub FundAccountId: AccountId = FundPalletId::get().into_account_truncating();

    pub const BountyDepositBase: Balance = UNIT;
    /// An award can be claimed 3 days after it is made; governance can stop it meanwhile.
    pub const BountyDepositPayoutDelay: BlockNumber = 3 * DAYS;
    /// A curator must show activity at least every 90 days.
    pub const BountyUpdatePeriod: BlockNumber = 90 * DAYS;
    pub const CuratorDepositMultiplier: Permill = Permill::from_percent(50);
    pub CuratorDepositMin: Option<Balance> = Some(UNIT);
    pub CuratorDepositMax: Option<Balance> = Some(100 * UNIT);
    pub const BountyValueMinimum: Balance = 10 * UNIT;
    pub const DataDepositPerByte: Balance = UNIT / 100;
    pub const MaximumReasonLength: u32 = 1_024;
    pub const ChildBountyValueMinimum: Balance = UNIT;
}

impl pallet_treasury::Config for Runtime {
    type Currency = Balances;
    type RejectOrigin = EnsureRoot<AccountId>;
    type RuntimeEvent = RuntimeEvent;
    type SpendPeriod = SpendPeriod;
    type Burn = NoBurn;
    /// Same PalletId as the fund account `ict-emission` pays into.
    type PalletId = FundPalletId;
    type BurnDestination = ();
    type WeightInfo = pallet_treasury::weights::SubstrateWeight<Runtime>;
    type SpendFunds = Bounties;
    type MaxApprovals = frame_support::traits::ConstU32<100>;
    type SpendOrigin = TreasurySpender;
    type AssetKind = ();
    type Beneficiary = AccountId;
    type BeneficiaryLookup = sp_runtime::traits::IdentityLookup<AccountId>;
    type Paymaster = frame_support::traits::tokens::pay::PayFromAccount<Balances, FundAccountId>;
    type BalanceConverter = frame_support::traits::tokens::UnityAssetBalanceConversion;
    type PayoutPeriod = PayoutPeriod;
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = ();
    type BlockNumberProvider = System;
}

impl pallet_bounties::Config for Runtime {
    type BountyDepositBase = BountyDepositBase;
    type BountyDepositPayoutDelay = BountyDepositPayoutDelay;
    type BountyUpdatePeriod = BountyUpdatePeriod;
    type CuratorDepositMultiplier = CuratorDepositMultiplier;
    type CuratorDepositMax = CuratorDepositMax;
    type CuratorDepositMin = CuratorDepositMin;
    type BountyValueMinimum = BountyValueMinimum;
    type DataDepositPerByte = DataDepositPerByte;
    type RuntimeEvent = RuntimeEvent;
    type MaximumReasonLength = MaximumReasonLength;
    type WeightInfo = pallet_bounties::weights::SubstrateWeight<Runtime>;
    type ChildBountyManager = ChildBounties;
    type OnSlash = Treasury;
    type TransferAllAssets = pallet_bounties::TransferFungible<AccountId, Balances>;
}

impl pallet_child_bounties::Config for Runtime {
    type MaxActiveChildBountyCount = frame_support::traits::ConstU32<100>;
    type ChildBountyValueMinimum = ChildBountyValueMinimum;
    type RuntimeEvent = RuntimeEvent;
    type WeightInfo = pallet_child_bounties::weights::SubstrateWeight<Runtime>;
}

// ---------------------------------------------------------------- OpenGov

/// ICT that can vote: total issuance minus what protocol accounts hold (launch vault, fund,
/// subnet pot, validator stake, pool bonds, subnet deposits).
pub struct VotableIssuance;
impl Get<Balance> for VotableIssuance {
    fn get() -> Balance {
        let held = |id: PalletId| -> Balance {
            let a: AccountId = id.into_account_truncating();
            <Balances as Inspect<AccountId>>::reducible_balance(
                &a,
                Preservation::Expendable,
                Fortitude::Force,
            )
        };
        let protocol = [
            LaunchPalletId::get(),
            FundPalletId::get(),
            PotPalletId::get(),
            StakePalletId::get(),
            WorkPalletId::get(),
            RegistryPalletId::get(),
        ]
        .into_iter()
        .map(held)
        .fold(0u128, |a, b| a.saturating_add(b));
        <Balances as Inspect<AccountId>>::total_issuance().saturating_sub(protocol)
    }
}

parameter_types! {
    pub const VoteLockingPeriod: BlockNumber = 7 * DAYS;
    pub const SubmissionDeposit: Balance = UNIT;
    pub const UndecidingTimeout: BlockNumber = 14 * DAYS;
}

impl pallet_conviction_voting::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type WeightInfo = pallet_conviction_voting::weights::SubstrateWeight<Runtime>;
    type Currency = Balances;
    type Polls = Referenda;
    type MaxTurnout = VotableIssuance;
    type MaxVotes = frame_support::traits::ConstU32<512>;
    type VoteLockingPeriod = VoteLockingPeriod;
    type BlockNumberProvider = System;
    type VotingHooks = ();
}

pub const TRACK_ROOT: u16 = 0;
pub const TRACK_TREASURER: u16 = 1;
pub const TRACK_SMALL_SPENDER: u16 = 2;
pub const TRACK_EMERGENCY: u16 = 3;
pub const TRACK_PARAMETERS: u16 = 4;
pub const TRACK_PROTECTED: u16 = 5;

const fn pct(x: u32) -> Perbill {
    Perbill::from_percent(x)
}

/// Approval (share of conviction-weighted votes that are aye) and support (share of votable
/// ICT that voted aye) both fall linearly from `ceil` to `floor` over the decision period.
const fn linear(floor: u32, ceil: u32) -> Curve {
    Curve::LinearDecreasing {
        length: pct(100),
        floor: pct(floor),
        ceil: pct(ceil),
    }
}

const TRACKS: [Track<u16, Balance, BlockNumber>; 6] = [
    Track {
        id: TRACK_ROOT,
        info: TrackInfo {
            name: s("root"),
            max_deciding: 1,
            decision_deposit: 100 * UNIT,
            prepare_period: DAYS,
            decision_period: 7 * DAYS,
            confirm_period: DAYS,
            // Runtime upgrades take effect a week after approval at the earliest.
            min_enactment_period: 7 * DAYS,
            min_approval: linear(75, 100),
            min_support: linear(5, 50),
        },
    },
    Track {
        id: TRACK_TREASURER,
        info: TrackInfo {
            name: s("treasurer"),
            max_deciding: 10,
            decision_deposit: 10 * UNIT,
            prepare_period: DAYS,
            decision_period: 7 * DAYS,
            confirm_period: DAYS,
            min_enactment_period: DAYS,
            min_approval: linear(50, 100),
            min_support: linear(2, 25),
        },
    },
    Track {
        id: TRACK_SMALL_SPENDER,
        info: TrackInfo {
            name: s("small_spender"),
            max_deciding: 20,
            decision_deposit: UNIT,
            prepare_period: 4 * HOURS,
            decision_period: 3 * DAYS,
            confirm_period: 6 * HOURS,
            min_enactment_period: DAYS,
            min_approval: linear(50, 100),
            min_support: linear(1, 10),
        },
    },
    Track {
        id: TRACK_EMERGENCY,
        info: TrackInfo {
            name: s("emergency"),
            // One fix at a time, with a deposit that keeps the track for real emergencies.
            max_deciding: 1,
            decision_deposit: 1_000 * UNIT,
            prepare_period: HOURS,
            decision_period: 2 * DAYS,
            confirm_period: 3 * HOURS,
            min_enactment_period: HOURS,
            // A high bar for a short vote: approval 100 % falling to 90 %, support 50 % to 20 %.
            min_approval: linear(90, 100),
            min_support: linear(20, 50),
        },
    },
    // Protocol parameters from a fixed list (ParameterCalls): faster and lighter than Root,
    // stricter than spending.
    Track {
        id: TRACK_PARAMETERS,
        info: TrackInfo {
            name: s("parameters"),
            max_deciding: 5,
            decision_deposit: 50 * UNIT,
            prepare_period: DAYS,
            decision_period: 7 * DAYS,
            confirm_period: DAYS,
            min_enactment_period: DAYS,
            min_approval: linear(60, 100),
            min_support: linear(3, 30),
        },
    },
    // Protected parameters (SN0's floor of 50 % of issuance, decided 29 Nov 2026): at least
    // 75 % approval and a 30-day time-lock between approval and effect.
    Track {
        id: TRACK_PROTECTED,
        info: TrackInfo {
            name: s("protected"),
            max_deciding: 1,
            decision_deposit: 100 * UNIT,
            prepare_period: DAYS,
            decision_period: 7 * DAYS,
            confirm_period: DAYS,
            min_enactment_period: 30 * DAYS,
            min_approval: linear(75, 100),
            min_support: linear(5, 50),
        },
    },
];

pub struct TracksInfo;
impl pallet_referenda::TracksInfo<Balance, BlockNumber> for TracksInfo {
    type Id = u16;
    type RuntimeOrigin = <RuntimeOrigin as frame_support::traits::OriginTrait>::PalletsOrigin;

    fn tracks() -> impl Iterator<Item = Cow<'static, Track<Self::Id, Balance, BlockNumber>>> {
        TRACKS.iter().map(Cow::Borrowed)
    }

    fn track_for(id: &Self::RuntimeOrigin) -> Result<Self::Id, ()> {
        if let Ok(frame_system::RawOrigin::Root) = frame_system::RawOrigin::try_from(id.clone()) {
            return Ok(TRACK_ROOT);
        }
        match CustomOrigin::try_from(id.clone()) {
            Ok(CustomOrigin::Treasurer) => Ok(TRACK_TREASURER),
            Ok(CustomOrigin::SmallSpender) => Ok(TRACK_SMALL_SPENDER),
            Ok(CustomOrigin::Emergency) => Ok(TRACK_EMERGENCY),
            Ok(CustomOrigin::Parameters) => Ok(TRACK_PARAMETERS),
            Ok(CustomOrigin::Protected) => Ok(TRACK_PROTECTED),
            Err(_) => Err(()),
        }
    }
}

impl pallet_referenda::Config for Runtime {
    type RuntimeCall = RuntimeCall;
    type RuntimeEvent = RuntimeEvent;
    type WeightInfo = pallet_referenda::weights::SubstrateWeight<Runtime>;
    type Scheduler = Scheduler;
    type Currency = Balances;
    type SubmitOrigin = frame_support::traits::AsEnsureOriginWithArg<EnsureSigned<AccountId>>;
    type CancelOrigin = EnsureRoot<AccountId>;
    type KillOrigin = EnsureRoot<AccountId>;
    type Slash = Treasury;
    type Votes = pallet_conviction_voting::VotesOf<Runtime>;
    type Tally = pallet_conviction_voting::TallyOf<Runtime>;
    type SubmissionDeposit = SubmissionDeposit;
    type MaxQueued = frame_support::traits::ConstU32<100>;
    type UndecidingTimeout = UndecidingTimeout;
    type AlarmInterval = frame_support::traits::ConstU32<1>;
    type Tracks = TracksInfo;
    type Preimages = Preimage;
    type BlockNumberProvider = System;
}

// ---------------------------------------------------------------- subnet unlock signals

/// Governance facts the subnet registry checks before SN1 unlocks: the sudo key is gone and
/// enough referenda have been approved.
pub struct GovernanceSignals;
impl pallet_subnet_registry::UnlockSignals for GovernanceSignals {
    fn sudo_removed() -> bool {
        pallet_sudo::Key::<Runtime>::get().is_none()
    }
    fn approved_referenda(at_least: u32) -> u32 {
        // Bounded scan; stops as soon as `at_least` approvals are found.
        let mut n = 0u32;
        for info in pallet_referenda::ReferendumInfoFor::<Runtime>::iter_values().take(1_024) {
            if matches!(info, pallet_referenda::ReferendumInfo::Approved(..)) {
                n += 1;
                if n >= at_least {
                    break;
                }
            }
        }
        n
    }
    fn alpha_installed() -> bool {
        // the subnet pools pallet is part of this runtime
        true
    }
}

// ---------------------------------------------------------------- end of the launch period

/// At the end of the launch period: create the disclosed bounties with their curator and
/// remove the sudo key. Runs once, by itself, in the block where the period ends.
#[frame_support::pallet]
pub mod pallet_launch {
    use alloc::vec::Vec;
    use polkadot_sdk::frame_support::pallet_prelude::*;
    use polkadot_sdk::frame_system::{pallet_prelude::*, RawOrigin};
    use polkadot_sdk::sp_runtime::traits::{SaturatedConversion, StaticLookup};
    use polkadot_sdk::{pallet_bounties, pallet_sudo, pallet_timestamp, pallet_treasury};

    type BalanceOf<T> = pallet_treasury::BalanceOf<T>;

    #[pallet::config]
    pub trait Config:
        polkadot_sdk::frame_system::Config
        + pallet_bounties::Config
        + pallet_sudo::Config
        + pallet_subnet_registry::Config
        + pallet_timestamp::Config<Moment = u64>
    {
        #[allow(deprecated)]
        type RuntimeEvent: From<Event<Self>>
            + IsType<<Self as polkadot_sdk::frame_system::Config>::RuntimeEvent>;
        /// The launch period ends in the first block whose parent has a timestamp at or after
        /// this time (Unix milliseconds), even if its block count has not run out. 0 = no date.
        /// It can only shorten the period, never extend it.
        #[pallet::constant]
        type LaunchEndsAt: Get<u64>;
    }

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    pub type Description = BoundedVec<u8, ConstU32<256>>;

    /// Curator and bounties to create at the end of the launch period. Set at genesis
    /// (disclosed) and changeable only by Root before it runs.
    #[pallet::storage]
    pub type Curator<T: Config> = StorageValue<_, T::AccountId, OptionQuery>;

    #[pallet::storage]
    pub type PlannedBounties<T: Config> =
        StorageValue<_, BoundedVec<(Description, BalanceOf<T>), ConstU32<4>>, ValueQuery>;

    /// Set once the end-of-launch steps have run.
    #[pallet::storage]
    pub type Done<T> = StorageValue<_, bool, ValueQuery>;

    #[pallet::genesis_config]
    #[derive(polkadot_sdk::frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        pub curator: Option<T::AccountId>,
        /// (description, amount in base units)
        pub bounties: Vec<(Vec<u8>, BalanceOf<T>)>,
    }

    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            if let Some(c) = &self.curator {
                Curator::<T>::put(c.clone());
            }
            let b: Vec<(Description, BalanceOf<T>)> = self
                .bounties
                .iter()
                .map(|(d, v)| (Description::truncate_from(d.clone()), *v))
                .collect();
            PlannedBounties::<T>::put(BoundedVec::truncate_from(b));
        }
    }

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// The fixed end date was reached: the launch period ends in this block.
        LaunchEndDateReached {
            block: u32,
        },
        /// The launch period ended: bounties created, sudo removed.
        LaunchEnded {
            bounties: u32,
            sudo_removed: bool,
        },
        /// A planned bounty could not be created (the reason is in the error).
        BountyFailed {
            index: u32,
            error: DispatchError,
        },
        PlanChanged,
    }

    #[pallet::error]
    pub enum Error<T> {
        AlreadyDone,
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        fn on_initialize(n: BlockNumberFor<T>) -> Weight {
            let mut until = pallet_subnet_registry::BootstrapUntil::<T>::get();
            let n: u32 = n.saturated_into();
            if until == 0 || Done::<T>::get() {
                return T::DbWeight::get().reads(2);
            }
            if n < until {
                // The end date (decided 29 Nov 2026: 1 January 2027) ends the period early.
                // `Now` still holds the parent block's time here, so the period ends at most
                // one block after the date.
                let ends_at = T::LaunchEndsAt::get();
                let now = pallet_timestamp::Now::<T>::get();
                if ends_at == 0 || now < ends_at {
                    return T::DbWeight::get().reads(3);
                }
                pallet_subnet_registry::BootstrapUntil::<T>::put(n);
                until = n;
                Self::deposit_event(Event::LaunchEndDateReached { block: n });
            }
            debug_assert!(n >= until);
            Self::end_launch();
            // A handful of bounty calls and one sudo call; well within a block.
            Weight::from_parts(500_000_000, 100_000)
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Change the curator or the planned bounties before the launch period ends (Root).
        #[pallet::call_index(0)]
        #[pallet::weight(T::DbWeight::get().writes(2))]
        pub fn set_plan(
            origin: OriginFor<T>,
            curator: T::AccountId,
            bounties: Vec<(Vec<u8>, BalanceOf<T>)>,
        ) -> DispatchResult {
            ensure_root(origin)?;
            ensure!(!Done::<T>::get(), Error::<T>::AlreadyDone);
            Curator::<T>::put(curator);
            let b: Vec<(Description, BalanceOf<T>)> = bounties
                .into_iter()
                .map(|(d, v)| (Description::truncate_from(d), v))
                .collect();
            PlannedBounties::<T>::put(BoundedVec::truncate_from(b));
            Self::deposit_event(Event::PlanChanged);
            Ok(())
        }
    }

    impl<T: Config> Pallet<T> {
        pub fn end_launch() {
            Done::<T>::put(true);
            let mut created = 0u32;
            if let Some(curator) = Curator::<T>::get() {
                let fund = pallet_treasury::Pallet::<T>::account_id();
                for (i, (desc, value)) in PlannedBounties::<T>::get().into_iter().enumerate() {
                    let id = pallet_bounties::BountyCount::<T>::get();
                    let r = pallet_bounties::Pallet::<T>::propose_bounty(
                        RawOrigin::Signed(fund.clone()).into(),
                        value,
                        desc.into_inner(),
                    )
                    .and_then(|_| {
                        pallet_bounties::Pallet::<T>::approve_bounty_with_curator(
                            RawOrigin::Root.into(),
                            id,
                            <T as polkadot_sdk::frame_system::Config>::Lookup::unlookup(
                                curator.clone(),
                            ),
                            Zero::zero(),
                        )
                    });
                    match r {
                        Ok(()) => created += 1,
                        Err(error) => Self::deposit_event(Event::BountyFailed {
                            index: i as u32,
                            error,
                        }),
                    }
                }
            }
            let mut sudo_removed = false;
            if let Some(key) = pallet_sudo::Key::<T>::get() {
                sudo_removed =
                    pallet_sudo::Pallet::<T>::remove_key(RawOrigin::Signed(key).into()).is_ok();
            }
            Self::deposit_event(Event::LaunchEnded {
                bounties: created,
                sudo_removed,
            });
        }
    }
}

parameter_types! {
    /// End of the launch period: 1 January 2027 00:00 UTC (decided 29 Nov 2026; it was 90 days
    /// after genesis). From then on Incentium is open to everyone on the same terms.
    pub const LaunchEndsAt: u64 = 1_798_761_600_000;
}

impl pallet_launch::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type LaunchEndsAt = LaunchEndsAt;
}

// ---------------------------------------------------------------- emergency upgrades

/// The Emergency track's one power: authorize a runtime upgrade by its code hash. Anyone then
/// supplies the code with `system.apply_authorized_upgrade`, which checks the hash, the spec
/// name and that the spec version goes up.
#[frame_support::pallet]
pub mod pallet_emergency {
    use polkadot_sdk::frame_support::pallet_prelude::*;
    use polkadot_sdk::frame_system::pallet_prelude::*;

    #[pallet::config]
    pub trait Config: polkadot_sdk::frame_system::Config {
        #[allow(deprecated)]
        type RuntimeEvent: From<Event<Self>>
            + IsType<<Self as polkadot_sdk::frame_system::Config>::RuntimeEvent>;
        type EmergencyOrigin: EnsureOrigin<Self::RuntimeOrigin>;
    }

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// An emergency referendum authorized the runtime with this code hash.
        UpgradeAuthorized { code_hash: T::Hash },
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        #[pallet::call_index(0)]
        #[pallet::weight(T::DbWeight::get().writes(1))]
        pub fn authorize_upgrade(origin: OriginFor<T>, code_hash: T::Hash) -> DispatchResult {
            T::EmergencyOrigin::ensure_origin(origin)?;
            polkadot_sdk::frame_system::Pallet::<T>::do_authorize_upgrade(code_hash, true);
            Self::deposit_event(Event::UpgradeAuthorized { code_hash });
            Ok(())
        }
    }
}

impl pallet_emergency::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type EmergencyOrigin = EnsureEmergency;
}

// ---------------------------------------------------------------- parameters track

/// The Parameters track dispatches a call from `ParameterCalls` with Root, and nothing else.
#[polkadot_sdk::frame_support::pallet]
pub mod pallet_parameters {
    use alloc::boxed::Box;
    use polkadot_sdk::frame_support::{
        dispatch::{GetDispatchInfo, PostDispatchInfo},
        pallet_prelude::*,
        traits::Contains,
    };
    use polkadot_sdk::frame_system::pallet_prelude::*;
    use polkadot_sdk::sp_runtime::traits::Dispatchable;

    #[pallet::config]
    pub trait Config: polkadot_sdk::frame_system::Config {
        #[allow(deprecated)]
        type RuntimeEvent: From<Event<Self>>
            + IsType<<Self as polkadot_sdk::frame_system::Config>::RuntimeEvent>;
        type RuntimeCall: Parameter
            + Dispatchable<RuntimeOrigin = Self::RuntimeOrigin, PostInfo = PostDispatchInfo>
            + GetDispatchInfo;
        type ParametersOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        type Allowed: Contains<<Self as Config>::RuntimeCall>;
    }

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// A parameter change decided on the Parameters track was carried out.
        ParameterSet { result: DispatchResult },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// This call is not a parameter the Parameters track may change.
        NotAParameter,
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        #[pallet::call_index(0)]
        #[pallet::weight({
            let di = call.get_dispatch_info();
            (T::DbWeight::get().reads(1).saturating_add(di.call_weight), di.class)
        })]
        pub fn set(origin: OriginFor<T>, call: Box<<T as Config>::RuntimeCall>) -> DispatchResult {
            T::ParametersOrigin::ensure_origin(origin)?;
            ensure!(T::Allowed::contains(&call), Error::<T>::NotAParameter);
            let result = call
                .dispatch(polkadot_sdk::frame_system::RawOrigin::Root.into())
                .map(|_| ())
                .map_err(|e| e.error);
            Self::deposit_event(Event::ParameterSet { result });
            result
        }
    }
}

impl pallet_parameters::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type RuntimeCall = RuntimeCall;
    type ParametersOrigin = EnsureParameters;
    type Allowed = ParameterCalls;
}
