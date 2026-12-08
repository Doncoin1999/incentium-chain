//! # Incentium consensus pallet (spec Section 6, SN0 devnet version)
//!
//! - Validators stake ICT on their SN0 hotkey (unstaking waits `UnbondingEpochs`).
//! - At the first block of epoch E the pallet takes the weights committed in epoch E-2
//!   (revealed during E-1), drops banned validators and penalised miners, runs
//!   Yuma-lite (sqrt stake, 10 % cap, kappa 0.5, clipping) and pays out the subnet pot:
//!   `MinerSharePpm` to miners by incentive (pools via work-verify), the rest to
//!   validators by dividends. With no usable weights the pot carries over.
//! - Once subnet registration has unlocked (subnet registration specification, 25 Nov 2026):
//!   - validators of SN1 and later stake on their own subnet (`stake_subnet`);
//!   - each epoch the pot is shared between SN0 and the other subnets (decided 8 Dec 2026).
//!     Each subnet claims `SubnetCapPpm` of all issuance (6.25 %) times its stake as a share
//!     of `SubnetFullStake` (100,000 ICT), at most 1; its stake is the ICT in its pool as a
//!     moving average (`StakeAvg`, mean age 15 days). If the claims add up to more than what
//!     SN0's floor leaves (50 %), every claim is scaled down by the same factor. SN0 gets the
//!     rest and never less than `Sn0FloorPpm` of all issuance (50 %, a protected parameter:
//!     only the Protected track changes it). Cap and full stake are on the Parameters track. The development fund's, block
//!     producers' and endpoints' shares come out of SN0's part only (`SubnetsShare`, read by
//!     `ict-emission`), so the other subnets' part is not reduced;
//!   - SN1 and later pay 50 % to miners, 38 % to validators and 12 % to the owner;
//!   - SN0 has no owner and splits 50 : 38 between miners and validators
//!     (`Sn0MinerSharePpm`). Before the unlock SN0 keeps `MinerSharePpm`.
//! - Closing a subnet releases its stake into the normal unbonding queue.
//! - Subnets sold once the Alpha module is installed have an Alpha pool (`AlphaHooks::active`,
//!   decided 26 Nov 2026) and use it instead of ICT staking (subnets sold before keep ICT stake): a subnet's share follows the ICT in its pool, a
//!   validator's weight follows the Alpha staked on it, validators are paid through the pool
//!   (their take, the rest as ICT dividends to their stakers), and each settled epoch issues
//!   the subnet's Alpha and pays the bonus. SN0 is unchanged.
//! - Settlement is spread out: the epoch's first block shares the pot and settles SN0, and
//!   each following block settles one further subnet, so 256 subnets fit in one epoch.
//! - The on-chain computation is replaced by off-chain Yuma with a zk proof later.
#![cfg_attr(not(feature = "std"), no_std)]

pub use pallet::*;
pub mod weights;
pub use weights::WeightInfo;
#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

/// The Alpha module, as consensus sees it (implemented by the runtime over subnet pools).
pub trait AlphaHooks<AccountId> {
    /// True if `netuid` has an Alpha pool (subnets sold once the Alpha module is installed).
    /// Subnets registered before keep ICT staking.
    fn active(netuid: u16) -> bool;
    /// ICT that counts as the subnet's stake: its pool's ICT.
    fn stake_ict(netuid: u16) -> u128;
    /// Alpha staked on `hotkey` (validator weight).
    fn alpha_stake(netuid: u16, hotkey: &AccountId) -> u128;
    /// All Alpha staked in the subnet.
    fn total_alpha(netuid: u16) -> u128;
    /// Alpha `who` holds in the subnet, on all hotkeys (votes).
    fn staker_alpha(netuid: u16, who: &AccountId) -> u128;
    /// One settled epoch of `blocks` blocks: issue Alpha, pay the bonus by these ICT payments.
    fn on_epoch(
        netuid: u16,
        blocks: u32,
        miners: &[(AccountId, u128)],
        validators: &[(AccountId, u128)],
    );
    /// Pay validator `hotkey` `amount` ICT from `source`: its take, the rest to its stakers.
    fn pay_validator(netuid: u16, source: &AccountId, hotkey: &AccountId, amount: u128) -> bool;
    /// The subnet was closed.
    fn subnet_removed(netuid: u16);
}

impl<AccountId> AlphaHooks<AccountId> for () {
    fn active(_: u16) -> bool {
        false
    }
    fn stake_ict(_: u16) -> u128 {
        0
    }
    fn alpha_stake(_: u16, _: &AccountId) -> u128 {
        0
    }
    fn total_alpha(_: u16) -> u128 {
        0
    }
    fn staker_alpha(_: u16, _: &AccountId) -> u128 {
        0
    }
    fn on_epoch(_: u16, _: u32, _: &[(AccountId, u128)], _: &[(AccountId, u128)]) {}
    fn pay_validator(_: u16, _: &AccountId, _: &AccountId, _: u128) -> bool {
        false
    }
    fn subnet_removed(_: u16) {}
}

#[polkadot_sdk::frame_support::pallet]
pub mod pallet {
    use crate::AlphaHooks;
    use crate::WeightInfo;
    use ict_economics::{mul_div, yuma::yuma_lite, PPM};
    use pallet_subnet_registry::{NetUid, NeuronCount, NeuronUid, Neurons, Subnets, SN0};
    use pallet_weights::Epoch;
    use polkadot_sdk::frame_support::{
        pallet_prelude::*,
        traits::{
            fungible::{Inspect, Mutate},
            tokens::{Fortitude, Preservation},
        },
        PalletId,
    };
    use polkadot_sdk::frame_system::pallet_prelude::*;
    use polkadot_sdk::sp_runtime::traits::{AccountIdConversion, SaturatedConversion};
    extern crate alloc;
    use alloc::vec::Vec;

    /// SN1 and later: miners 50 %, validators 38 %, owner 12 % of the subnet's slice.
    pub const SUBNET_MINER_PPM: u128 = 500_000;
    pub const SUBNET_OWNER_PPM: u128 = 120_000;
    /// A subnet's claim before scaling: 6.25 % of all issuance at full stake (decided
    /// 8 Dec 2026; 50 % shared by the first 8 slots). Parameters track.
    pub const DEFAULT_SUBNET_CAP_PPM: u32 = 62_500;
    /// Stake (ICT in the pool, moving average) at which a subnet claims its full cap.
    pub const DEFAULT_SUBNET_FULL_STAKE: u128 = 100_000 * ict_economics::UNIT;
    /// Mean age of the stake average: 15 days, like a 30-day simple average. New stake
    /// counts 63 % after 15 days, 86 % after 30 and 95 % after 45.
    pub const STAKE_AVG_DAYS: u64 = 15;
    /// Bounds the Parameters track may set: cap up to 50 %, full stake at least 1,000 ICT.
    pub const MAX_SUBNET_CAP_PPM: u32 = 500_000;
    pub const MIN_SUBNET_FULL_STAKE: u128 = 1_000 * ict_economics::UNIT;
    /// Upper bound of subnets queued for settlement (the registry's cap limit).
    pub const MAX_PENDING: u32 = pallet_subnet_registry::MAX_SUBNETS_LIMIT as u32;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config: polkadot_sdk::frame_system::Config + pallet_work_verify::Config {
        #[allow(deprecated)]
        type RuntimeEvent: From<Event<Self>>
            + IsType<<Self as polkadot_sdk::frame_system::Config>::RuntimeEvent>;
        /// Weights of this pallet's calls (benchmarked in the runtime).
        type WeightInfo: WeightInfo;
        type StakeCurrency: Mutate<Self::AccountId, Balance = u128>;
        /// Alpha pools for SN1 and later (`()` before the Alpha module is installed).
        type Alpha: AlphaHooks<Self::AccountId>;
        #[pallet::constant]
        type StakePalletId: Get<PalletId>;
        /// Account where `ict-emission` mints subnet issuance.
        #[pallet::constant]
        type SubnetPot: Get<Self::AccountId>;
        /// SN0 miner share of each payout before subnet registration unlocks, in ppm
        /// (Phase 1: 60 / 90 of issuance = 666,667).
        #[pallet::constant]
        type MinerSharePpm: Get<u32>;
        /// SN0 miner share after the unlock, in ppm (50 / 88 = 568,182; the rest to validators).
        #[pallet::constant]
        type Sn0MinerSharePpm: Get<u32>;
        /// Share of SN0's part of issuance that `ict-emission` mints to the development fund,
        /// the block producers and the RPC/archive nodes (the fund share, in ppm). These come
        /// out of SN0's part only; the other subnets' part is not reduced (decided 29 Nov 2026).
        type Sn0DeductionPpm: Get<u32>;
        /// Origin allowed to change SN0's floor: the Protected track (75 % approval and a
        /// 30-day time-lock).
        type ProtectedOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        #[pallet::constant]
        type KappaPpm: Get<u32>;
        #[pallet::constant]
        type MaxValidatorPpm: Get<u32>;
        #[pallet::constant]
        type MinValidatorStake: Get<u128>;
        #[pallet::constant]
        type StakeUnbondingEpochs: Get<Epoch>;
        /// Vault for locked launch-period rewards (must differ from `StakePalletId`).
        #[pallet::constant]
        type LaunchPalletId: Get<PalletId>;
        /// Launch-period rewards: blocks fully locked after the period ends (2 months).
        #[pallet::constant]
        type LaunchCliff: Get<u64>;
        /// Blocks between unlock steps (2 months).
        #[pallet::constant]
        type LaunchStep: Get<u64>;
        /// Share released per step, in ppm (10 %).
        #[pallet::constant]
        type LaunchStepPpm: Get<u32>;
        /// Share of each launch-period reward paid out at once, in ppm (25 %); the rest is
        /// locked in the launch vault.
        #[pallet::constant]
        type LaunchImmediatePpm: Get<u32>;
    }

    #[pallet::storage]
    pub type Stake<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, u128, ValueQuery>;

    #[pallet::storage]
    pub type TotalStake<T> = StorageValue<_, u128, ValueQuery>;

    #[pallet::storage]
    pub type Unstaking<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, (u128, Epoch), OptionQuery>;

    /// Stake on SN1 and later subnets: (netuid, validator hotkey) -> ICT.
    #[pallet::storage]
    pub type SubnetStake<T: Config> =
        StorageDoubleMap<_, Twox64Concat, NetUid, Blake2_128Concat, T::AccountId, u128, ValueQuery>;

    /// Stake of the validators whose weights counted in each subnet's last settled epoch:
    /// the base for the 50 % (lost payout) and 2/3 (slash) quorums of failed-work reports.
    #[pallet::storage]
    pub type LastActiveStake<T> = StorageMap<_, Twox64Concat, NetUid, u128, ValueQuery>;

    /// Subnets still to settle for an epoch: SN0 settles in the epoch's first block, then one
    /// further subnet per block, so a full set of 256 subnets fits easily in one epoch.
    #[pallet::storage]
    pub type PendingSettle<T> = StorageValue<
        _,
        (Epoch, BoundedVec<(NetUid, u128), ConstU32<{ MAX_PENDING }>>),
        OptionQuery,
    >;

    /// Total stake per subnet (SN1 and later); the pot is shared by it.
    #[pallet::storage]
    pub type SubnetTotalStake<T> = StorageMap<_, Twox64Concat, NetUid, u128, ValueQuery>;

    /// Last weight epoch that was settled.
    #[pallet::storage]
    pub type LastSettled<T> = StorageValue<_, Epoch, OptionQuery>;

    #[pallet::type_value]
    pub fn DefaultSn0Floor() -> u32 {
        500_000
    }

    /// Smallest share of all issuance that SN0 keeps, in ppm (50 %). A protected parameter:
    /// only the Protected track can change it (decided 29 Nov 2026).
    #[pallet::storage]
    pub type Sn0FloorPpm<T> = StorageValue<_, u32, ValueQuery, DefaultSn0Floor>;

    #[pallet::type_value]
    pub fn DefaultSubnetCap() -> u32 {
        DEFAULT_SUBNET_CAP_PPM
    }

    /// Each subnet's claim at full stake, in ppm of all issuance (6.25 %). Parameters track.
    #[pallet::storage]
    pub type SubnetCapPpm<T> = StorageValue<_, u32, ValueQuery, DefaultSubnetCap>;

    #[pallet::type_value]
    pub fn DefaultSubnetFullStake() -> u128 {
        DEFAULT_SUBNET_FULL_STAKE
    }

    /// Stake at which a subnet claims its full cap (100,000 ICT). Parameters track.
    #[pallet::storage]
    pub type SubnetFullStake<T> = StorageValue<_, u128, ValueQuery, DefaultSubnetFullStake>;

    /// Each subnet's stake (the ICT in its pool) as a moving average, updated when an epoch
    /// is settled. A new subnet starts at 0 and grows into its stake.
    #[pallet::storage]
    pub type StakeAvg<T> = StorageMap<_, Twox64Concat, NetUid, u128, ValueQuery>;

    /// Share of all issuance that goes to SN1 and later in the current epoch, in ppm. Set when
    /// an epoch is settled, for the next one; `ict-emission` reads it to take the fund's,
    /// block producers' and endpoints' shares from SN0's part only.
    #[pallet::storage]
    pub type SubnetsShare<T> = StorageValue<_, u32, ValueQuery>;

    /// Rewards earned in the launch period, held in the launch vault per account.
    #[pallet::storage]
    pub type LaunchLocked<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, u128, ValueQuery>;

    /// Launch-period rewards already released to each account.
    #[pallet::storage]
    pub type LaunchClaimed<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, u128, ValueQuery>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// SN0's floor was changed on the Protected track.
        Sn0FloorSet {
            ppm: u32,
        },
        /// The subnets' cap and full stake were changed on the Parameters track.
        SubnetClaimParamsSet {
            cap_ppm: u32,
            full_stake: u128,
        },
        Staked {
            who: T::AccountId,
            amount: u128,
        },
        UnstakeRequested {
            who: T::AccountId,
            amount: u128,
            available_at: Epoch,
        },
        Withdrawn {
            who: T::AccountId,
            amount: u128,
        },
        /// An epoch was settled: `paid` ICT to `miners` miners and `validators` validators.
        EpochSettled {
            epoch: Epoch,
            paid: u128,
            miners: u32,
            validators: u32,
        },
        /// No usable weights; the pot carries over.
        EpochSkipped {
            epoch: Epoch,
        },
        /// A subnet (SN1 and later) was settled.
        SubnetEpochSettled {
            netuid: NetUid,
            epoch: Epoch,
            paid: u128,
            miners: u32,
            validators: u32,
            owner: u128,
        },
        /// A subnet had no usable weights; its slice stays in the pot.
        SubnetEpochSkipped {
            netuid: NetUid,
            epoch: Epoch,
        },
        /// Stake on a subnet (SN1 and later).
        SubnetStaked {
            netuid: NetUid,
            who: T::AccountId,
            amount: u128,
        },
        /// A closed subnet's stake moved to the unbonding queue.
        SubnetStakeReleased {
            netuid: NetUid,
            stakers: u32,
            amount: u128,
        },
        /// Launch-period reward locked in the vault for `who`.
        LaunchRewardLocked {
            who: T::AccountId,
            amount: u128,
        },
        /// Unlocked launch-period rewards released to `who`.
        LaunchRewardClaimed {
            who: T::AccountId,
            amount: u128,
        },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// SN1 and later are staked by buying Alpha in the subnet's pool.
        UseAlphaPools,
        NotSn0Neuron,
        BelowMinimumStake,
        InsufficientStake,
        NothingToWithdraw,
        NotYetUnbonded,
        /// Nothing is unlocked yet for this account.
        NothingUnlocked,
        /// The caller is not a neuron of that subnet.
        NotSubnetNeuron,
        /// A share above 100 %.
        ShareTooHigh,
        /// Use `stake` / `unstake` for SN0.
        UseSn0Calls,
        /// Cap above 50 % or full stake below 1,000 ICT.
        ClaimParamsOutOfBounds,
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        fn on_initialize(n: BlockNumberFor<T>) -> Weight {
            let n: u64 = n.saturated_into();
            let len = <T as pallet_weights::Config>::EpochLength::get() as u64;
            if len == 0 {
                return T::DbWeight::get().reads(1);
            }
            let epoch = n / len;
            if !n.is_multiple_of(len) || epoch < 2 {
                // Between epoch starts: settle the next queued subnet, if any.
                return match Self::settle_next() {
                    Some(neurons) => <T as Config>::WeightInfo::settle(neurons, neurons),
                    None => T::DbWeight::get().reads(1),
                };
            }
            // Anything still queued from the last epoch settles now (only possible with
            // more subnets than blocks in an epoch).
            let mut neurons = 0u32;
            while let Some(k) = Self::settle_next() {
                neurons = neurons.saturating_add(k);
            }
            neurons = neurons.saturating_add(NeuronCount::<T>::get(SN0) as u32);
            Self::begin_settle(epoch - 2);
            // Every validator is a neuron, so n bounds both the rows and the payouts.
            <T as Config>::WeightInfo::settle(neurons, neurons).saturating_add(
                // Per subnet: its stake, its average and claim (read and write), its slice.
                T::DbWeight::get().reads_writes(
                    2 + 4 * pallet_subnet_registry::SubnetCount::<T>::get() as u64,
                    2 + pallet_subnet_registry::SubnetCount::<T>::get() as u64,
                ),
            )
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Stake ICT on the caller's SN0 validator hotkey.
        #[pallet::call_index(0)]
        #[pallet::weight(<T as Config>::WeightInfo::stake())]
        pub fn stake(origin: OriginFor<T>, amount: u128) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(
                NeuronUid::<T>::contains_key(SN0, &who),
                Error::<T>::NotSn0Neuron
            );
            let new = Stake::<T>::get(&who) + amount;
            // The minimum is waived during the disclosed bootstrap period, when the
            // operator's validators start from the small genesis allocation.
            ensure!(
                new >= T::MinValidatorStake::get()
                    || pallet_subnet_registry::Pallet::<T>::in_bootstrap(),
                Error::<T>::BelowMinimumStake
            );
            T::StakeCurrency::transfer(&who, &Self::account_id(), amount, Preservation::Preserve)?;
            Stake::<T>::insert(&who, new);
            TotalStake::<T>::mutate(|t| *t += amount);
            Self::deposit_event(Event::Staked { who, amount });
            Ok(())
        }

        #[pallet::call_index(1)]
        #[pallet::weight(<T as Config>::WeightInfo::unstake())]
        pub fn unstake(origin: OriginFor<T>, amount: u128) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let cur = Stake::<T>::get(&who);
            ensure!(cur >= amount, Error::<T>::InsufficientStake);
            Stake::<T>::insert(&who, cur - amount);
            TotalStake::<T>::mutate(|t| *t -= amount);
            let at = Self::queue_unbonding(&who, amount);
            Self::deposit_event(Event::UnstakeRequested {
                who,
                amount,
                available_at: at,
            });
            Ok(())
        }

        #[pallet::call_index(2)]
        #[pallet::weight(<T as Config>::WeightInfo::withdraw_unstaked())]
        pub fn withdraw_unstaked(origin: OriginFor<T>) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let (amount, at) = Unstaking::<T>::get(&who).ok_or(Error::<T>::NothingToWithdraw)?;
            ensure!(
                pallet_weights::Pallet::<T>::current_epoch() >= at,
                Error::<T>::NotYetUnbonded
            );
            Unstaking::<T>::remove(&who);
            T::StakeCurrency::transfer(
                &Self::account_id(),
                &who,
                amount,
                Preservation::Expendable,
            )?;
            Self::deposit_event(Event::Withdrawn { who, amount });
            Ok(())
        }

        /// Release the unlocked part of the caller's locked launch-period rewards:
        /// fully locked for `LaunchCliff` blocks after the launch period, then
        /// `LaunchStepPpm` at the end of the cliff and every `LaunchStep` blocks after it.
        #[pallet::call_index(3)]
        #[pallet::weight(<T as Config>::WeightInfo::claim_launch_rewards())]
        pub fn claim_launch_rewards(origin: OriginFor<T>) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let amount = Self::launch_claimable(&who);
            ensure!(amount > 0, Error::<T>::NothingUnlocked);
            T::StakeCurrency::transfer(
                &Self::launch_vault(),
                &who,
                amount,
                Preservation::Expendable,
            )?;
            LaunchClaimed::<T>::mutate(&who, |c| *c += amount);
            Self::deposit_event(Event::LaunchRewardClaimed { who, amount });
            Ok(())
        }

        /// Stake ICT on the caller's validator hotkey in subnet `netuid` (SN1 and later).
        #[pallet::call_index(4)]
        #[pallet::weight(<T as Config>::WeightInfo::stake())]
        pub fn stake_subnet(origin: OriginFor<T>, netuid: NetUid, amount: u128) -> DispatchResult {
            ensure!(!T::Alpha::active(netuid), Error::<T>::UseAlphaPools);
            let who = ensure_signed(origin)?;
            ensure!(netuid != SN0, Error::<T>::UseSn0Calls);
            ensure!(
                NeuronUid::<T>::contains_key(netuid, &who),
                Error::<T>::NotSubnetNeuron
            );
            let new = SubnetStake::<T>::get(netuid, &who) + amount;
            ensure!(
                new >= T::MinValidatorStake::get(),
                Error::<T>::BelowMinimumStake
            );
            T::StakeCurrency::transfer(&who, &Self::account_id(), amount, Preservation::Preserve)?;
            SubnetStake::<T>::insert(netuid, &who, new);
            SubnetTotalStake::<T>::mutate(netuid, |t| *t += amount);
            Self::deposit_event(Event::SubnetStaked {
                netuid,
                who,
                amount,
            });
            Ok(())
        }

        /// Start unbonding stake from subnet `netuid` (SN1 and later).
        #[pallet::call_index(5)]
        #[pallet::weight(<T as Config>::WeightInfo::unstake())]
        pub fn unstake_subnet(
            origin: OriginFor<T>,
            netuid: NetUid,
            amount: u128,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(netuid != SN0, Error::<T>::UseSn0Calls);
            let cur = SubnetStake::<T>::get(netuid, &who);
            ensure!(cur >= amount, Error::<T>::InsufficientStake);
            if cur == amount {
                SubnetStake::<T>::remove(netuid, &who);
            } else {
                SubnetStake::<T>::insert(netuid, &who, cur - amount);
            }
            SubnetTotalStake::<T>::mutate(netuid, |t| *t = t.saturating_sub(amount));
            let at = Self::queue_unbonding(&who, amount);
            Self::deposit_event(Event::UnstakeRequested {
                who,
                amount,
                available_at: at,
            });
            Ok(())
        }

        /// Set SN0's floor: the smallest share of all issuance SN0 keeps (Protected track only).
        #[pallet::call_index(6)]
        #[pallet::weight(T::DbWeight::get().writes(1))]
        pub fn set_sn0_floor(origin: OriginFor<T>, ppm: u32) -> DispatchResult {
            T::ProtectedOrigin::ensure_origin(origin)?;
            ensure!(ppm as u128 <= PPM, Error::<T>::ShareTooHigh);
            Sn0FloorPpm::<T>::put(ppm);
            Self::deposit_event(Event::Sn0FloorSet { ppm });
            Ok(())
        }

        /// Set each subnet's cap (ppm of all issuance) and the stake at which it is reached
        /// (Parameters track). SN0's floor still bounds what the subnets get together.
        #[pallet::call_index(7)]
        #[pallet::weight(T::DbWeight::get().writes(2))]
        pub fn set_subnet_claim_params(
            origin: OriginFor<T>,
            cap_ppm: u32,
            full_stake: u128,
        ) -> DispatchResult {
            ensure_root(origin)?;
            ensure!(
                cap_ppm <= MAX_SUBNET_CAP_PPM && full_stake >= MIN_SUBNET_FULL_STAKE,
                Error::<T>::ClaimParamsOutOfBounds
            );
            SubnetCapPpm::<T>::put(cap_ppm);
            SubnetFullStake::<T>::put(full_stake);
            Self::deposit_event(Event::SubnetClaimParamsSet {
                cap_ppm,
                full_stake,
            });
            Ok(())
        }
    }

    impl<T: Config> Pallet<T> {
        pub fn account_id() -> T::AccountId {
            T::StakePalletId::get().into_account_truncating()
        }

        /// Vault holding locked launch-period rewards.
        pub fn launch_vault() -> T::AccountId {
            T::LaunchPalletId::get().into_account_truncating()
        }

        /// ICT that `who` can claim from the launch vault right now.
        pub fn launch_claimable(who: &T::AccountId) -> u128 {
            if pallet_subnet_registry::Pallet::<T>::in_bootstrap() {
                return 0;
            }
            let end = pallet_subnet_registry::BootstrapUntil::<T>::get() as u64;
            let now: u64 = polkadot_sdk::frame_system::Pallet::<T>::block_number().saturated_into();
            let ppm = ict_economics::registry::launch_unlocked_ppm(
                now.saturating_sub(end),
                T::LaunchCliff::get(),
                T::LaunchStep::get(),
                T::LaunchStepPpm::get() as u128,
            );
            mul_div(LaunchLocked::<T>::get(who), ppm, PPM)
                .saturating_sub(LaunchClaimed::<T>::get(who))
        }

        /// Pay a reward. Work done in the launch period: `LaunchImmediatePpm` of it is paid at
        /// once and the rest goes into the launch vault. Otherwise all of it is paid at once.
        /// Payments to miners go through work-verify, so pools are credited.
        fn pay(
            from: &T::AccountId,
            to: &T::AccountId,
            amount: u128,
            launch: bool,
            miner: bool,
        ) -> bool {
            let now = if launch {
                mul_div(amount, T::LaunchImmediatePpm::get() as u128, PPM)
            } else {
                amount
            };
            let locked = amount - now;
            if locked > 0 {
                if T::StakeCurrency::transfer(
                    from,
                    &Self::launch_vault(),
                    locked,
                    Preservation::Expendable,
                )
                .is_err()
                {
                    return false;
                }
                LaunchLocked::<T>::mutate(to, |l| *l += locked);
                Self::deposit_event(Event::LaunchRewardLocked {
                    who: to.clone(),
                    amount: locked,
                });
            }
            if now == 0 {
                true
            } else if miner {
                pallet_work_verify::Pallet::<T>::credit(from, to, now).is_ok()
            } else {
                T::StakeCurrency::transfer(from, to, now, Preservation::Expendable).is_ok()
            }
        }

        /// Add `amount` to `who`'s unbonding queue; returns the epoch it becomes available.
        fn queue_unbonding(who: &T::AccountId, amount: u128) -> Epoch {
            let at = pallet_weights::Pallet::<T>::current_epoch() + T::StakeUnbondingEpochs::get();
            Unstaking::<T>::mutate(who, |u| {
                let prev = u.map(|x| x.0).unwrap_or(0);
                *u = Some((prev + amount, at));
            });
            at
        }

        fn stake_on(netuid: NetUid, who: &T::AccountId) -> u128 {
            if netuid == SN0 {
                Stake::<T>::get(who)
            } else if T::Alpha::active(netuid) {
                T::Alpha::alpha_stake(netuid, who)
            } else {
                SubnetStake::<T>::get(netuid, who)
            }
        }

        /// True once subnet registration has unlocked and the other subnets are paid.
        fn subnets_paid() -> bool {
            pallet_subnet_registry::UnlockedAt::<T>::get().is_some()
                && pallet_subnet_registry::Phase2Enabled::<T>::get()
        }

        /// The ICT that counts as a subnet's stake now: its pool's ICT (the held auction ICT
        /// while the pool is closed), or its ICT stake for subnets without an Alpha pool.
        fn stake_now(netuid: NetUid) -> u128 {
            if T::Alpha::active(netuid) {
                T::Alpha::stake_ict(netuid)
            } else {
                SubnetTotalStake::<T>::get(netuid)
            }
        }

        /// Epochs in the stake average's mean age (15 days of epochs, at least 1).
        fn avg_epochs() -> u128 {
            let len = (<T as pallet_weights::Config>::EpochLength::get() as u64).max(1);
            ((STAKE_AVG_DAYS * ict_economics::BLOCKS_PER_DAY) / len).max(1) as u128
        }

        /// Move every subnet's stake average one epoch towards its stake now, and drop the
        /// averages of subnets that no longer exist. Called once per settled epoch.
        pub fn update_stake_averages() {
            let n = Self::avg_epochs();
            let gone: Vec<NetUid> = StakeAvg::<T>::iter_keys()
                .filter(|k| *k == SN0 || !Subnets::<T>::contains_key(k))
                .collect();
            for k in gone {
                StakeAvg::<T>::remove(k);
            }
            for netuid in Subnets::<T>::iter_keys().filter(|k| *k != SN0) {
                let now = Self::stake_now(netuid);
                let avg = StakeAvg::<T>::get(netuid);
                let next = if now >= avg {
                    avg + (now - avg) / n
                } else {
                    avg - (avg - now).div_ceil(n)
                };
                if next == 0 {
                    StakeAvg::<T>::remove(netuid);
                } else {
                    StakeAvg::<T>::insert(netuid, next);
                }
            }
        }

        /// Each paid subnet's share of all issuance, in ppm (decided 8 Dec 2026):
        /// claim = cap x min(average stake / full stake, 1); if the claims add up to more than
        /// `PPM - Sn0FloorPpm`, all are scaled down by the same factor. Subnets that claim
        /// nothing are left out. Empty before the unlock.
        pub fn subnet_shares() -> Vec<(NetUid, u128)> {
            if !Self::subnets_paid() {
                return Vec::new();
            }
            let cap = SubnetCapPpm::<T>::get() as u128;
            let full = SubnetFullStake::<T>::get().max(1);
            let mut claims: Vec<(NetUid, u128)> = Subnets::<T>::iter_keys()
                .filter(|k| *k != SN0)
                .map(|k| (k, mul_div(cap, StakeAvg::<T>::get(k).min(full), full)))
                .filter(|(_, c)| *c > 0)
                .collect();
            claims.sort_by_key(|(k, _)| *k);
            let total: u128 = claims.iter().map(|(_, c)| *c).sum();
            let room = PPM.saturating_sub((Sn0FloorPpm::<T>::get() as u128).min(PPM));
            if total <= room {
                return claims;
            }
            claims
                .into_iter()
                .map(|(k, c)| (k, mul_div(c, room, total)))
                .collect()
        }

        /// Share of all issuance that SN1 and later subnets get together now, in ppm: the sum
        /// of their shares, never more than `PPM - Sn0FloorPpm`.
        pub fn others_share_ppm() -> u128 {
            Self::subnet_shares().iter().map(|(_, s)| *s).sum()
        }

        /// The other subnets' share of the pot when they get `share` of all issuance and
        /// `minted` was the share in force while the pot filled: SN0's deductions were minted
        /// elsewhere, so the pot holds `1 - d (1 - minted)` of issuance.
        pub fn others_pot_ppm(share: u128, minted: u128) -> u128 {
            let d = (T::Sn0DeductionPpm::get() as u128).min(PPM);
            let pot = PPM - mul_div(d, PPM - minted.min(PPM), PPM);
            if pot == 0 {
                return 0;
            }
            mul_div(share.min(PPM), PPM, pot).min(PPM)
        }

        /// How the pot is shared this epoch: each subnet's share of issuance (`subnet_shares`),
        /// taken from the pot as minted (`SubnetsShare`), and SN0 the rest. If no subnet
        /// claims anything, SN0 gets the whole pot.
        pub fn allocation(pot: u128) -> Vec<(NetUid, u128)> {
            let minted = SubnetsShare::<T>::get() as u128;
            let mut out = alloc::vec![(SN0, pot)];
            let mut given = 0u128;
            for (netuid, share) in Self::subnet_shares() {
                // A subnet with a share settles even when its slice rounds to nothing (its
                // weights are used and, with an Alpha pool, its Alpha is issued).
                let slice = mul_div(pot, Self::others_pot_ppm(share, minted), PPM).min(pot - given);
                given += slice;
                out.push((netuid, slice));
            }
            out[0].1 = pot - given;
            out
        }

        /// Settle weight epoch `we` for every subnet at once (tests and tools; the chain
        /// spreads the work with `begin_settle` and `settle_next`).
        pub fn settle(we: Epoch) {
            Self::begin_settle(we);
            while Self::settle_next().is_some() {}
        }

        /// Share the pot for epoch `we`, settle SN0 now and queue the other subnets.
        pub fn begin_settle(we: Epoch) {
            let pot_acct = T::SubnetPot::get();
            let pot = T::StakeCurrency::reducible_balance(
                &pot_acct,
                Preservation::Expendable,
                Fortitude::Polite,
            );
            LastSettled::<T>::put(we);
            let unlocked = pallet_subnet_registry::Phase2Enabled::<T>::get();
            if Self::subnets_paid() {
                Self::update_stake_averages();
            }
            let plan = Self::allocation(pot);
            let mut planned = alloc::collections::BTreeSet::new();
            let mut queue: Vec<(NetUid, u128)> = Vec::new();
            for (netuid, slice) in plan {
                planned.insert(netuid);
                if netuid == SN0 {
                    let miner_ppm = if unlocked {
                        T::Sn0MinerSharePpm::get()
                    } else {
                        T::MinerSharePpm::get()
                    };
                    Self::settle_subnet(SN0, we, slice, miner_ppm as u128, None);
                } else {
                    queue.push((netuid, slice));
                }
            }
            // Subnets without a slice still drop their revealed weights.
            for netuid in Subnets::<T>::iter_keys() {
                if !planned.contains(&netuid) {
                    pallet_weights::Pallet::<T>::prune(netuid, we);
                }
            }
            if !queue.is_empty() {
                PendingSettle::<T>::put((we, BoundedVec::truncate_from(queue)));
            }
            // The subnets' share of issuance for the next epoch.
            SubnetsShare::<T>::put(Self::others_share_ppm() as u32);
        }

        /// Settle the next queued subnet. Returns its neuron count, or `None` if none waits.
        pub fn settle_next() -> Option<u32> {
            let (we, mut queue) = PendingSettle::<T>::get()?;
            if queue.is_empty() {
                PendingSettle::<T>::kill();
                return None;
            }
            let (netuid, slice) = queue.remove(0);
            if queue.is_empty() {
                PendingSettle::<T>::kill();
            } else {
                PendingSettle::<T>::put((we, queue));
            }
            let neurons = NeuronCount::<T>::get(netuid) as u32;
            let owner = Subnets::<T>::get(netuid).and_then(|i| i.owner);
            Self::settle_subnet(
                netuid,
                we,
                slice,
                SUBNET_MINER_PPM,
                owner.map(|o| (o, SUBNET_OWNER_PPM)),
            );
            Some(neurons)
        }

        /// Settle one subnet's `slice` of the pot: `owner_ppm` of it to the owner, `miner_ppm`
        /// to miners by incentive, the rest to validators by dividends. With no usable weights
        /// the slice stays in the pot.
        fn settle_subnet(
            netuid: NetUid,
            we: Epoch,
            slice: u128,
            miner_ppm: u128,
            owner: Option<(T::AccountId, u128)>,
        ) {
            let rows = pallet_weights::Pallet::<T>::revealed(netuid, we);
            let n = NeuronCount::<T>::get(netuid) as usize;
            let mut validators: Vec<T::AccountId> = Vec::new();
            let mut stakes: Vec<u128> = Vec::new();
            let mut matrix: Vec<Vec<u128>> = Vec::new();
            // A new Alpha subnet has no Alpha yet, so no validator would count and nobody would
            // ever be paid the bonus that creates the first Alpha. Until some Alpha is staked
            // in the subnet, every validator that revealed weights counts equally.
            let alpha_bootstrap =
                netuid != SN0 && T::Alpha::active(netuid) && T::Alpha::total_alpha(netuid) == 0;
            for (v, row) in rows {
                let st = if alpha_bootstrap {
                    1
                } else {
                    Self::stake_on(netuid, &v)
                };
                if st == 0 || pallet_work_verify::Pallet::<T>::is_banned(&v) {
                    continue;
                }
                let mut r = alloc::vec![0u128; n];
                for (uid, w) in row {
                    let u = uid as usize;
                    // SN0: spot checks in work-verify. Later subnets: their own validators'
                    // failed-work reports, if the subnet turned penalties on.
                    let penalized = if netuid == SN0 {
                        pallet_work_verify::Pallet::<T>::is_penalized(we, uid)
                    } else {
                        pallet_subnet_registry::Pallet::<T>::is_work_penalized(netuid, we, uid)
                    };
                    if u < n && !penalized {
                        r[u] = w as u128;
                    }
                }
                validators.push(v);
                stakes.push(st);
                matrix.push(r);
            }
            pallet_weights::Pallet::<T>::prune(netuid, we);
            LastActiveStake::<T>::insert(
                netuid,
                stakes.iter().fold(0u128, |a, b| a.saturating_add(*b)),
            );

            let out = yuma_lite(
                &stakes,
                &matrix,
                n,
                T::KappaPpm::get() as u128,
                T::MaxValidatorPpm::get() as u128,
            );
            let pot_acct = T::SubnetPot::get();
            let alpha = netuid != SN0 && T::Alpha::active(netuid);
            let epoch_blocks = <T as pallet_weights::Config>::EpochLength::get() as u32;
            if slice == 0 || out.incentive.iter().all(|x| *x == 0) {
                if alpha {
                    // Alpha is issued every epoch; with nobody paid its bonus goes to the stock
                    T::Alpha::on_epoch(netuid, epoch_blocks, &[], &[]);
                }
                if netuid == SN0 {
                    pallet_subnet_registry::Pallet::<T>::note_sn0_epoch(0);
                    Self::deposit_event(Event::EpochSkipped { epoch: we });
                } else {
                    pallet_subnet_registry::Pallet::<T>::note_subnet_epoch(netuid, 0);
                    Self::deposit_event(Event::SubnetEpochSkipped { netuid, epoch: we });
                }
                return;
            }
            // Work from an SN0 epoch that started in the launch period is paid into the vault.
            let len = <T as pallet_weights::Config>::EpochLength::get() as u64;
            let launch = netuid == SN0
                && we.saturating_mul(len)
                    < pallet_subnet_registry::BootstrapUntil::<T>::get() as u64;
            let mut paid = 0u128;
            let mut to_owner = 0u128;
            if let Some((o, ppm)) = &owner {
                let amt = mul_div(slice, *ppm, PPM);
                if amt > 0
                    && T::StakeCurrency::transfer(&pot_acct, o, amt, Preservation::Expendable)
                        .is_ok()
                {
                    to_owner = amt;
                    paid += amt;
                }
            }
            let to_miners = mul_div(slice, miner_ppm, PPM);
            let owner_part = owner
                .as_ref()
                .map(|(_, p)| mul_div(slice, *p, PPM))
                .unwrap_or(0);
            let to_validators = slice.saturating_sub(to_miners).saturating_sub(owner_part);
            let mut miners = 0u32;
            let mut miners_paid: Vec<(T::AccountId, u128)> = Vec::new();
            let mut validators_paid: Vec<(T::AccountId, u128)> = Vec::new();
            for (uid, inc) in out.incentive.iter().enumerate() {
                if *inc == 0 {
                    continue;
                }
                if let Some(hk) = Neurons::<T>::get(netuid, uid as u16) {
                    if pallet_work_verify::Pallet::<T>::is_banned(&hk)
                        || pallet_subnet_registry::Pallet::<T>::is_banned_from(netuid, &hk)
                    {
                        continue;
                    }
                    // A uid that was taken over during the epoch: the weights were for the
                    // neuron that left, so nobody is paid for it.
                    let reg = pallet_subnet_registry::ReplacedAt::<T>::get(netuid, uid as u16);
                    if reg as u64 > we.saturating_mul(len) {
                        continue;
                    }
                    let amt = mul_div(to_miners, *inc, PPM);
                    if Self::pay(&pot_acct, &hk, amt, launch, netuid == SN0) {
                        pallet_subnet_registry::Pallet::<T>::note_neuron_paid(
                            netuid, uid as u16, amt,
                        );
                        paid += amt;
                        miners += 1;
                        if alpha {
                            miners_paid.push((hk, amt));
                        }
                    }
                }
            }
            let mut vals = 0u32;
            for (i, d) in out.dividends.iter().enumerate() {
                let amt = mul_div(to_validators, *d, PPM);
                if amt == 0 {
                    continue;
                }
                let ok = if alpha {
                    // the validator's take, the rest as ICT dividends to its Alpha stakers
                    T::Alpha::pay_validator(netuid, &pot_acct, &validators[i], amt)
                } else {
                    Self::pay(&pot_acct, &validators[i], amt, launch, false)
                };
                if ok {
                    if let Some(vuid) = NeuronUid::<T>::get(netuid, &validators[i]) {
                        pallet_subnet_registry::Pallet::<T>::note_neuron_paid(netuid, vuid, amt);
                    }
                    paid += amt;
                    vals += 1;
                    if alpha {
                        validators_paid.push((validators[i].clone(), amt));
                    }
                }
            }
            if alpha {
                T::Alpha::on_epoch(netuid, epoch_blocks, &miners_paid, &validators_paid);
            }
            if netuid == SN0 {
                // Counts towards the SN1 unlock criterion (300 active miners, 30-day average).
                pallet_subnet_registry::Pallet::<T>::note_sn0_epoch(miners);
                Self::deposit_event(Event::EpochSettled {
                    epoch: we,
                    paid,
                    miners,
                    validators: vals,
                });
            } else {
                pallet_subnet_registry::Pallet::<T>::note_subnet_epoch(netuid, miners);
                Self::deposit_event(Event::SubnetEpochSettled {
                    netuid,
                    epoch: we,
                    paid,
                    miners,
                    validators: vals,
                    owner: to_owner,
                });
            }
        }
    }

    impl<T: Config> pallet_subnet_registry::SubnetStakeInfo<T::AccountId> for Pallet<T> {
        fn stake_of(netuid: u16, who: &T::AccountId) -> u128 {
            if netuid != SN0 && T::Alpha::active(netuid) {
                T::Alpha::staker_alpha(netuid, who)
            } else {
                Self::stake_on(netuid, who)
            }
        }
        fn validator_stake(netuid: u16, who: &T::AccountId) -> u128 {
            Self::stake_on(netuid, who)
        }
        #[cfg(feature = "runtime-benchmarks")]
        fn set_sn0_stake(who: &T::AccountId, amount: u128) {
            Stake::<T>::insert(who, amount);
        }
        fn total(netuid: u16) -> u128 {
            if netuid == SN0 {
                TotalStake::<T>::get()
            } else if T::Alpha::active(netuid) {
                T::Alpha::total_alpha(netuid)
            } else {
                SubnetTotalStake::<T>::get(netuid)
            }
        }
        fn active(netuid: u16) -> u128 {
            let a = LastActiveStake::<T>::get(netuid);
            if a > 0 {
                a
            } else {
                <Self as pallet_subnet_registry::SubnetStakeInfo<T::AccountId>>::total(netuid)
            }
        }
    }

    impl<T: Config> pallet_subnet_registry::OnSubnetRemoved for Pallet<T> {
        /// A closed subnet's stake moves to the unbonding queue of each staker.
        fn subnet_removed(netuid: u16) {
            if netuid == SN0 {
                return;
            }
            let mut stakers = 0u32;
            let mut amount = 0u128;
            for (who, st) in SubnetStake::<T>::drain_prefix(netuid) {
                Self::queue_unbonding(&who, st);
                stakers += 1;
                amount += st;
            }
            SubnetTotalStake::<T>::remove(netuid);
            LastActiveStake::<T>::remove(netuid);
            T::Alpha::subnet_removed(netuid);
            Self::deposit_event(Event::SubnetStakeReleased {
                netuid,
                stakers,
                amount,
            });
        }
    }

    impl<T: Config> pallet_work_verify::StakeOracle<T::AccountId> for Pallet<T> {
        fn stake_of(who: &T::AccountId) -> u128 {
            Stake::<T>::get(who)
        }
        fn total_stake() -> u128 {
            TotalStake::<T>::get()
        }
        fn active_stake() -> u128 {
            let a = LastActiveStake::<T>::get(SN0);
            if a > 0 {
                a
            } else {
                TotalStake::<T>::get()
            }
        }
        #[cfg(feature = "runtime-benchmarks")]
        fn set_stake(who: &T::AccountId, amount: u128) {
            let old = Stake::<T>::get(who);
            Stake::<T>::insert(who, amount);
            TotalStake::<T>::mutate(|t| *t = t.saturating_sub(old).saturating_add(amount));
        }
    }
}
