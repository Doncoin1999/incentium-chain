use crate::{mock::*, Error, LastSettled, Sn0FloorPpm, Stake, SubnetsShare};
use polkadot_sdk::frame_support::{assert_noop, assert_ok, traits::Hooks};
use polkadot_sdk::sp_core::H256;

const SALT: [u8; 32] = [1u8; 32];

fn go_to(block: u64) {
    while System::block_number() < block {
        let b = System::block_number() + 1;
        System::set_block_number(b);
        Consensus::on_initialize(b);
    }
}

/// validators 1 and 2 (uids 0, 1); miners 3 and 4 (uids 2, 3); pot funded with 90,000.
fn setup() {
    for a in 1..=4u64 {
        assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(a), 0, a));
    }
    assert_ok!(Consensus::stake(RuntimeOrigin::signed(1), 10_000));
    assert_ok!(Consensus::stake(RuntimeOrigin::signed(2), 10_000));
    assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        POT,
        90_000
    ));
}

fn commit(v: u64, uids: Vec<u16>, w: Vec<u16>) {
    let h: H256 = Weights::commit_hash(0, &uids, &w, &SALT);
    assert_ok!(Weights::commit_weights(RuntimeOrigin::signed(v), 0, h));
}

fn reveal(v: u64, uids: Vec<u16>, w: Vec<u16>) {
    assert_ok!(Weights::reveal_weights(
        RuntimeOrigin::signed(v),
        0,
        uids,
        w,
        SALT
    ));
}

#[test]
fn only_sn0_neurons_stake_with_minimum() {
    new_test_ext().execute_with(|| {
        assert_noop!(
            Consensus::stake(RuntimeOrigin::signed(5), 1_000),
            Error::<Test>::NotSn0Neuron
        );
        assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(5), 0, 5));
        assert_noop!(
            Consensus::stake(RuntimeOrigin::signed(5), 10),
            Error::<Test>::BelowMinimumStake
        );
        assert_ok!(Consensus::stake(RuntimeOrigin::signed(5), 1_000));
        assert_eq!(Stake::<Test>::get(5), 1_000);
    });
}

#[test]
fn full_epoch_cycle_pays_miners_and_validators() {
    new_test_ext().execute_with(|| {
        setup();
        // epoch 0: both validators score miner 3 at 3x miner 4
        commit(1, vec![2, 3], vec![3, 1]);
        commit(2, vec![2, 3], vec![3, 1]);
        go_to(10); // epoch 1: reveal
        reveal(1, vec![2, 3], vec![3, 1]);
        reveal(2, vec![2, 3], vec![3, 1]);
        let (m3, m4, v1) = (
            Balances::free_balance(3),
            Balances::free_balance(4),
            Balances::free_balance(1),
        );
        go_to(20); // epoch 2 starts: settle epoch 0
        assert_eq!(LastSettled::<Test>::get(), Some(0));
        // miners get 2/3 of 90,000 = 60,000 split 3:1
        assert_eq!(Balances::free_balance(3) - m3, 45_000);
        assert_eq!(Balances::free_balance(4) - m4, 15_000);
        // validators split the remaining 30,000 equally
        assert_eq!(Balances::free_balance(1) - v1, 15_000);
        assert_eq!(Balances::free_balance(POT), 0);
    });
}

#[test]
fn penalised_miner_gets_nothing_and_pot_carries_over_without_weights() {
    new_test_ext().execute_with(|| {
        setup();
        commit(1, vec![2, 3], vec![1, 1]);
        commit(2, vec![2, 3], vec![1, 1]);
        // both validators report miner uid 3 for epoch 0 -> penalised
        assert_ok!(Work::report_failed_check(
            RuntimeOrigin::signed(1),
            0,
            3,
            H256::zero()
        ));
        go_to(10);
        reveal(1, vec![2, 3], vec![1, 1]);
        reveal(2, vec![2, 3], vec![1, 1]);
        let m4 = Balances::free_balance(4);
        go_to(20);
        assert_eq!(Balances::free_balance(4), m4); // penalised: no reward
        assert_eq!(Balances::free_balance(3), 1_000_000 - 1 + 60_000);
        // epoch 1 had no weights: pot refilled is kept
        assert_ok!(Balances::force_set_balance(
            RuntimeOrigin::root(),
            POT,
            9_000
        ));
        go_to(30);
        assert_eq!(Balances::free_balance(POT), 9_000);
    });
}

#[test]
fn unstake_waits_and_reduces_total() {
    new_test_ext().execute_with(|| {
        setup();
        assert_ok!(Consensus::unstake(RuntimeOrigin::signed(1), 4_000));
        assert_eq!(crate::TotalStake::<Test>::get(), 16_000);
        assert_noop!(
            Consensus::withdraw_unstaked(RuntimeOrigin::signed(1)),
            Error::<Test>::NotYetUnbonded
        );
        go_to(30);
        assert_ok!(Consensus::withdraw_unstaked(RuntimeOrigin::signed(1)));
    });
}

#[test]
fn launch_rewards_quarter_paid_rest_locked_then_released_ten_percent_per_step() {
    new_launch_ext().execute_with(|| {
        for a in 1..=3u64 {
            assert_ok!(Registry::register_neuron(
                RuntimeOrigin::signed(OPERATOR),
                0,
                a
            ));
        }
        assert_ok!(Consensus::stake(RuntimeOrigin::signed(1), 10)); // below minimum: allowed
        assert_ok!(Balances::force_set_balance(
            RuntimeOrigin::root(),
            POT,
            90_000
        ));
        commit(1, vec![1, 2], vec![1, 1]);
        go_to(10);
        reveal(1, vec![1, 2], vec![1, 1]);
        let m2 = Balances::free_balance(2);
        go_to(20); // settle epoch 0 (launch work): 25 % paid, 75 % into the vault
        assert_eq!(Balances::free_balance(2), m2 + 7_500);
        assert_eq!(crate::LaunchLocked::<Test>::get(2), 22_500);
        assert_eq!(crate::LaunchLocked::<Test>::get(1), 22_500);
        assert_eq!(Balances::free_balance(Consensus::launch_vault()), 67_500);
        let m2 = m2 + 7_500;
        // nothing during the period or the 20-block cliff
        assert_noop!(
            Consensus::claim_launch_rewards(RuntimeOrigin::signed(2)),
            Error::<Test>::NothingUnlocked
        );
        go_to(25 + 19);
        assert_noop!(
            Consensus::claim_launch_rewards(RuntimeOrigin::signed(2)),
            Error::<Test>::NothingUnlocked
        );
        go_to(25 + 20); // end of the cliff: first 10 % of the locked part
        assert_ok!(Consensus::claim_launch_rewards(RuntimeOrigin::signed(2)));
        assert_eq!(Balances::free_balance(2), m2 + 2_250);
        go_to(25 + 39);
        assert_noop!(
            Consensus::claim_launch_rewards(RuntimeOrigin::signed(2)),
            Error::<Test>::NothingUnlocked
        );
        go_to(25 + 200); // cliff + 9 steps: everything
        assert_ok!(Consensus::claim_launch_rewards(RuntimeOrigin::signed(2)));
        assert_eq!(Balances::free_balance(2), m2 + 22_500);
        assert_noop!(
            Consensus::claim_launch_rewards(RuntimeOrigin::signed(2)),
            Error::<Test>::NothingUnlocked
        );
    });
}

// ---------------------------------------------------------------- after the SN1 unlock

use crate::{StakeAvg, SubnetCapPpm, SubnetFullStake, SubnetStake, SubnetTotalStake, Unstaking};
use pallet_subnet_registry::{Phase2Enabled, SubnetCount, SubnetInfo, Subnets, UnlockedAt};

const OWNER: u64 = 9;

fn unlock_at(block: u32) {
    Phase2Enabled::<Test>::put(true);
    UnlockedAt::<Test>::put(block);
}

/// SN`netuid` owned by OWNER, created at block 0.
fn add_subnet(netuid: u16) {
    Subnets::<Test>::insert(
        netuid,
        SubnetInfo {
            owner: Some(OWNER),
            deposit: 0,
            created: 0,
        },
    );
    SubnetCount::<Test>::mutate(|c| *c += 1);
}

fn commit_on(net: u16, v: u64, uids: Vec<u16>, w: Vec<u16>) {
    let h: H256 = Weights::commit_hash(net, &uids, &w, &SALT);
    assert_ok!(Weights::commit_weights(RuntimeOrigin::signed(v), net, h));
}

fn reveal_on(net: u16, v: u64, uids: Vec<u16>, w: Vec<u16>) {
    assert_ok!(Weights::reveal_weights(
        RuntimeOrigin::signed(v),
        net,
        uids,
        w,
        SALT
    ));
}

fn close(a: u128, b: u128) -> bool {
    a.abs_diff(b) <= 2
}

#[test]
fn before_the_unlock_sn0_gets_the_whole_pot() {
    new_test_ext().execute_with(|| {
        add_subnet(1);
        SubnetTotalStake::<Test>::insert(1, 5_000);
        assert_eq!(Consensus::others_share_ppm(), 0);
        assert_eq!(Consensus::allocation(90_000), vec![(0, 90_000)]);
    });
}

/// What `ict-emission` leaves in the pot of 1,000,000 issued when the subnets get `share` of
/// issuance: the fund's 10 % comes out of SN0's part only.
fn pot_for(share: u128) -> u128 {
    1_000_000 - 100_000 * (1_000_000 - share) / 1_000_000
}

/// Put the share in force for the epoch, as `begin_settle` does for the next one.
fn sync_share() {
    SubnetsShare::<Test>::put(Consensus::others_share_ppm() as u32);
}

/// Full stake 4,000 in these tests (the runtime uses 100,000 ICT).
fn small_full_stake() {
    SubnetFullStake::<Test>::put(4_000);
}

/// Make `netuid` claim 50 % on its own with `stake` (the old single-subnet maximum), so the
/// payout tests can check the 50/38/12 split on a known slice.
fn claim_half(netuid: u16, stake: u128) {
    SubnetCapPpm::<Test>::put(500_000);
    SubnetFullStake::<Test>::put(stake);
    StakeAvg::<Test>::insert(netuid, stake);
}

fn share_of(netuid: u16) -> u128 {
    Consensus::subnet_shares()
        .into_iter()
        .find(|(k, _)| *k == netuid)
        .map(|x| x.1)
        .unwrap_or(0)
}

#[test]
fn each_subnet_claims_its_cap_by_its_average_stake_and_sn0_keeps_the_rest() {
    new_test_ext().execute_with(|| {
        unlock_at(1);
        small_full_stake();
        add_subnet(1);
        add_subnet(2);
        add_subnet(3); // no stake: no claim, no slice
        StakeAvg::<Test>::insert(1, 4_000); // full: 6.25 %
        StakeAvg::<Test>::insert(2, 1_000); // a quarter: 1.5625 %
        StakeAvg::<Test>::insert(3, 0);
        assert_eq!(Consensus::subnet_shares(), vec![(1, 62_500), (2, 15_625)]);
        // more than the full stake claims no more than the cap
        StakeAvg::<Test>::insert(1, 40_000);
        assert_eq!(share_of(1), 62_500);
        assert_eq!(Consensus::others_share_ppm(), 78_125);

        // Paid out of the pot: the subnets get exactly their share of the 1,000,000 issued,
        // undiminished by the fund; SN0 gets the rest of the pot.
        sync_share();
        let pot = pot_for(78_125);
        let a = Consensus::allocation(pot);
        assert_eq!(a.iter().map(|(_, x)| x).sum::<u128>(), pot);
        let of = |n: u16| a.iter().find(|(k, _)| *k == n).map(|x| x.1).unwrap();
        assert!(close(of(1), 62_500), "{a:?}");
        assert!(close(of(2), 15_625), "{a:?}");
        assert!(close(of(0) + (1_000_000 - pot), 1_000_000 - 78_125));
        assert_eq!(a.len(), 3);
    });
}

#[test]
fn claims_above_what_sn0_leaves_are_scaled_down_alike() {
    new_test_ext().execute_with(|| {
        unlock_at(1);
        small_full_stake();
        // 16 slots: 10 subnets at full stake and 6 at half claim 81.25 % in all
        for n in 1..=16u16 {
            add_subnet(n);
            StakeAvg::<Test>::insert(n, if n <= 10 { 4_000 } else { 2_000 });
        }
        let shares = Consensus::subnet_shares();
        let total: u128 = shares.iter().map(|x| x.1).sum();
        // scaled down to what SN0's floor leaves, less at most a unit of rounding per subnet
        assert!(total <= 500_000 && 500_000 - total <= 16, "{total}");
        // 62,500 x 500,000 / 812,500 = 38,461 at full stake, half of it at half
        assert_eq!(share_of(1), 38_461);
        assert_eq!(share_of(11), 19_230);
        // all 16 at full stake: 3.125 % each
        for n in 11..=16u16 {
            StakeAvg::<Test>::insert(n, 4_000);
        }
        assert_eq!(share_of(16), 31_250);
        // 16 slots, but only 5 subnets with stake: each keeps its full cap
        for n in 6..=16u16 {
            StakeAvg::<Test>::remove(n);
        }
        assert_eq!(share_of(1), 62_500);
        assert_eq!(Consensus::others_share_ppm(), 312_500);
    });
}

#[test]
fn before_the_unlock_no_subnet_claims_anything() {
    new_test_ext().execute_with(|| {
        small_full_stake();
        add_subnet(1);
        StakeAvg::<Test>::insert(1, 4_000);
        assert!(Consensus::subnet_shares().is_empty());
        Phase2Enabled::<Test>::put(true); // enabled, but not yet unlocked
        assert!(Consensus::subnet_shares().is_empty());
    });
}

#[test]
fn sn0_floor_is_a_protected_parameter() {
    new_test_ext().execute_with(|| {
        assert_eq!(Sn0FloorPpm::<Test>::get(), 500_000);
        // Only the Protected origin (Root in this mock) may change it.
        assert_noop!(
            Consensus::set_sn0_floor(RuntimeOrigin::signed(5), 400_000),
            polkadot_sdk::sp_runtime::DispatchError::BadOrigin
        );
        assert_noop!(
            Consensus::set_sn0_floor(RuntimeOrigin::root(), 1_000_001),
            Error::<Test>::ShareTooHigh
        );
        assert_ok!(Consensus::set_sn0_floor(RuntimeOrigin::root(), 700_000));
        unlock_at(1);
        small_full_stake();
        for n in 1..=8u16 {
            add_subnet(n);
            StakeAvg::<Test>::insert(n, 4_000);
        }
        // eight full subnets claim 50 %, but only 30 % is left above SN0's floor
        assert!(close(Consensus::others_share_ppm(), 300_000));
    });
}

#[test]
fn cap_and_full_stake_are_parameters_within_bounds() {
    new_test_ext().execute_with(|| {
        assert_eq!(SubnetCapPpm::<Test>::get(), 62_500);
        assert_eq!(
            SubnetFullStake::<Test>::get(),
            100_000 * ict_economics::UNIT
        );
        assert_noop!(
            Consensus::set_subnet_claim_params(
                RuntimeOrigin::signed(5),
                50_000,
                200_000 * ict_economics::UNIT
            ),
            polkadot_sdk::sp_runtime::DispatchError::BadOrigin
        );
        assert_noop!(
            Consensus::set_subnet_claim_params(
                RuntimeOrigin::root(),
                500_001,
                200_000 * ict_economics::UNIT
            ),
            Error::<Test>::ClaimParamsOutOfBounds
        );
        assert_noop!(
            Consensus::set_subnet_claim_params(
                RuntimeOrigin::root(),
                50_000,
                999 * ict_economics::UNIT
            ),
            Error::<Test>::ClaimParamsOutOfBounds
        );
        assert_ok!(Consensus::set_subnet_claim_params(
            RuntimeOrigin::root(),
            50_000,
            200_000 * ict_economics::UNIT
        ));
        assert_eq!(SubnetCapPpm::<Test>::get(), 50_000);
        assert_eq!(
            SubnetFullStake::<Test>::get(),
            200_000 * ict_economics::UNIT
        );
    });
}

#[test]
fn the_stake_average_follows_the_pool_slowly_and_starts_at_zero() {
    new_test_ext().execute_with(|| {
        unlock_at(1);
        add_subnet(1);
        // mock epochs are 10 blocks: the average's mean age is 15 x 7,200 / 10 = 10,800 epochs
        let n = 10_800u128;
        SubnetTotalStake::<Test>::insert(1, 108_000_000);
        Consensus::update_stake_averages();
        assert_eq!(StakeAvg::<Test>::get(1), 108_000_000 / n);
        let mut last = StakeAvg::<Test>::get(1);
        for _ in 0..n {
            Consensus::update_stake_averages();
        }
        // after one mean age (15 days) it has reached about 63 % of the stake
        let a = StakeAvg::<Test>::get(1);
        assert!(
            a > last && a > 108_000_000 * 62 / 100 && a < 108_000_000 * 64 / 100,
            "{a}"
        );
        // stake taken out: the average falls just as slowly
        last = a;
        SubnetTotalStake::<Test>::insert(1, 0);
        Consensus::update_stake_averages();
        let b = StakeAvg::<Test>::get(1);
        assert!(b < last && last - b <= last / n + 1);
        // a subnet that is gone loses its average
        Subnets::<Test>::remove(1);
        Consensus::update_stake_averages();
        assert!(!StakeAvg::<Test>::contains_key(1));
    });
}

#[test]
fn settling_sets_the_subnets_share_for_the_next_epoch() {
    new_test_ext().execute_with(|| {
        unlock_at(1);
        add_subnet(1);
        System::set_block_number(1 + 400 * 7_200);
        // No subnet has stake: SN0 keeps everything, and the fund takes its full share.
        Consensus::begin_settle(0);
        assert_eq!(SubnetsShare::<Test>::get(), 0);
        // Stake arrives: the average, and so the share, grows from the next settlement on.
        SubnetFullStake::<Test>::put(1_000_000);
        SubnetTotalStake::<Test>::insert(1, 1_080_000_000);
        Consensus::begin_settle(1);
        assert_eq!(StakeAvg::<Test>::get(1), 100_000);
        assert_eq!(SubnetsShare::<Test>::get(), 6_250); // a tenth of the full stake
        Consensus::begin_settle(2);
        assert!(SubnetsShare::<Test>::get() > 6_250);
    });
}

#[test]
fn subnet_stake_rules() {
    new_test_ext().execute_with(|| {
        add_subnet(1);
        assert_noop!(
            Consensus::stake_subnet(RuntimeOrigin::signed(5), 0, 1_000),
            Error::<Test>::UseSn0Calls
        );
        assert_noop!(
            Consensus::stake_subnet(RuntimeOrigin::signed(5), 1, 1_000),
            Error::<Test>::NotSubnetNeuron
        );
        assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(5), 1, 5));
        assert_noop!(
            Consensus::stake_subnet(RuntimeOrigin::signed(5), 1, 10),
            Error::<Test>::BelowMinimumStake
        );
        assert_ok!(Consensus::stake_subnet(RuntimeOrigin::signed(5), 1, 1_000));
        assert_eq!(SubnetStake::<Test>::get(1, 5), 1_000);
        assert_eq!(SubnetTotalStake::<Test>::get(1), 1_000);
        // SN0 stake is separate.
        assert_eq!(Stake::<Test>::get(5), 0);
        assert_ok!(Consensus::unstake_subnet(RuntimeOrigin::signed(5), 1, 400));
        assert_eq!(SubnetTotalStake::<Test>::get(1), 600);
        assert_eq!(Unstaking::<Test>::get(5).map(|u| u.0), Some(400));
        assert_noop!(
            Consensus::unstake_subnet(RuntimeOrigin::signed(5), 1, 601),
            Error::<Test>::InsufficientStake
        );
    });
}

#[test]
fn subnet_pays_owner_12_miners_50_validators_38_percent() {
    new_test_ext().execute_with(|| {
        add_subnet(1);
        // validator 5 (uid 0), miners 6 and 7 (uids 1, 2) on SN1
        for a in 5..=7u64 {
            assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(a), 1, a));
        }
        assert_ok!(Consensus::stake_subnet(RuntimeOrigin::signed(5), 1, 10_000));
        unlock_at(0);
        // SN1 claims half of the 1,000,000 issued (555,555 ppm of a pot that was minted with
        // the fund's full 10 %).
        claim_half(1, 10_000);
        let b = 200 * 7_200u64;
        System::set_block_number(b);
        let epoch = Weights::current_epoch();
        commit_on(1, 5, vec![1, 2], vec![3, 1]);
        System::set_block_number(b + 10);
        reveal_on(1, 5, vec![1, 2], vec![3, 1]);
        assert_ok!(Balances::force_set_balance(
            RuntimeOrigin::root(),
            POT,
            900_000
        ));
        let (o, m6, m7, v5) = (
            Balances::free_balance(OWNER),
            Balances::free_balance(6),
            Balances::free_balance(7),
            Balances::free_balance(5),
        );
        Consensus::settle(epoch);
        let slice = 900_000u128 * 555_555 / 1_000_000; // 499,999
        let got = |a: u64, before: u128| Balances::free_balance(a) - before;
        assert_eq!(got(OWNER, o), slice * 120_000 / 1_000_000);
        let miners = got(6, m6) + got(7, m7);
        assert!(close(miners, slice / 2), "miners {miners}");
        assert!(close(got(6, m6), 3 * got(7, m7)));
        assert!(close(got(5, v5), slice * 380_000 / 1_000_000), "validator");
        // SN0 had no weights: its slice stays in the pot.
        assert!(close(Balances::free_balance(POT), 900_000 - slice));
    });
}

#[test]
fn sn0_splits_50_to_38_after_the_unlock() {
    new_test_ext().execute_with(|| {
        setup();
        unlock_at(1);
        commit(1, vec![2, 3], vec![3, 1]);
        commit(2, vec![2, 3], vec![3, 1]);
        go_to(10);
        reveal(1, vec![2, 3], vec![3, 1]);
        reveal(2, vec![2, 3], vec![3, 1]);
        let (m3, m4, v1, v2) = (
            Balances::free_balance(3),
            Balances::free_balance(4),
            Balances::free_balance(1),
            Balances::free_balance(2),
        );
        go_to(20);
        let miners = Balances::free_balance(3) - m3 + Balances::free_balance(4) - m4;
        let vals = Balances::free_balance(1) - v1 + Balances::free_balance(2) - v2;
        // 90,000 x 50/88 to miners, the rest to validators; nothing to an owner.
        assert!(close(miners, 51_136), "miners {miners}");
        assert!(close(vals, 38_864), "validators {vals}");
        assert!(Balances::free_balance(POT) <= 2);
    });
}

#[test]
fn closing_a_subnet_releases_its_stake() {
    new_test_ext().execute_with(|| {
        add_subnet(1);
        for a in 5..=6u64 {
            assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(a), 1, a));
            assert_ok!(Consensus::stake_subnet(RuntimeOrigin::signed(a), 1, 2_000));
        }
        System::set_block_number(pallet_subnet_registry::IMMUNITY_BLOCKS as u64);
        assert_ok!(Registry::deregister_subnet(RuntimeOrigin::root(), 1));
        assert_eq!(SubnetTotalStake::<Test>::get(1), 0);
        assert_eq!(SubnetStake::<Test>::get(1, 5), 0);
        assert_eq!(Unstaking::<Test>::get(5).map(|u| u.0), Some(2_000));
        assert_eq!(Unstaking::<Test>::get(6).map(|u| u.0), Some(2_000));
        let at = Unstaking::<Test>::get(5).unwrap().1;
        System::set_block_number(at * 10);
        let before = Balances::free_balance(5);
        assert_ok!(Consensus::withdraw_unstaked(RuntimeOrigin::signed(5)));
        assert_eq!(Balances::free_balance(5), before + 2_000);
    });
}

#[test]
fn subnet_penalties_and_bans_cut_a_miner_out() {
    new_test_ext().execute_with(|| {
        add_subnet(1);
        for a in 5..=7u64 {
            assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(a), 1, a));
        }
        assert_ok!(Consensus::stake_subnet(RuntimeOrigin::signed(5), 1, 10_000));
        unlock_at(0);
        claim_half(1, 10_000);
        let run = |b: u64| -> (u128, u128) {
            System::set_block_number(b);
            let epoch = Weights::current_epoch();
            commit_on(1, 5, vec![1, 2], vec![1, 1]);
            System::set_block_number(b + 10);
            reveal_on(1, 5, vec![1, 2], vec![1, 1]);
            assert_ok!(Balances::force_set_balance(
                RuntimeOrigin::root(),
                POT,
                900_000
            ));
            let (m6, m7) = (Balances::free_balance(6), Balances::free_balance(7));
            Consensus::settle(epoch);
            (
                Balances::free_balance(6) - m6,
                Balances::free_balance(7) - m7,
            )
        };
        let b = 200 * 7_200u64;
        // Miner 6 (uid 1) penalised for that epoch: miner 7 gets the miners' half.
        pallet_subnet_registry::WorkPenalized::<Test>::insert((1u16, b / 10, 1u16), ());
        let (g6, g7) = run(b);
        assert_eq!(g6, 0);
        assert!(close(g7, 499_999 / 2), "{g7}");
        // Miner 7 banned from SN1: no payout there, even with weight.
        pallet_subnet_registry::SubnetBanned::<Test>::insert(1u16, 7u64, ());
        let (g6, g7) = run(b + 100);
        assert_eq!(g7, 0);
        assert!(g6 > 0);
    });
}

#[test]
fn settlement_is_spread_one_subnet_per_block_after_sn0() {
    use crate::{LastActiveStake, PendingSettle};
    new_test_ext().execute_with(|| {
        add_subnet(1);
        add_subnet(2);
        // SN1: validator 5, miners 6 and 7. SN2: validator 8, miners 3 and 4.
        for (net, accts) in [(1u16, [5u64, 6, 7]), (2u16, [8u64, 3, 4])] {
            for a in accts {
                assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(a), net, a));
            }
        }
        assert_ok!(Consensus::stake_subnet(RuntimeOrigin::signed(5), 1, 10_000));
        assert_ok!(Consensus::stake_subnet(RuntimeOrigin::signed(8), 2, 30_000));
        unlock_at(0);
        // Claims of 1/6 and 1/2 of issuance, scaled down to 1/8 and 3/8: half in all, 1:3.
        SubnetCapPpm::<Test>::put(500_000);
        SubnetFullStake::<Test>::put(30_000);
        StakeAvg::<Test>::insert(1, 10_000);
        StakeAvg::<Test>::insert(2, 30_000);
        let b = 200 * 7_200u64;
        System::set_block_number(b);
        commit_on(1, 5, vec![1, 2], vec![1, 1]);
        commit_on(2, 8, vec![1, 2], vec![1, 1]);
        System::set_block_number(b + 10);
        reveal_on(1, 5, vec![1, 2], vec![1, 1]);
        reveal_on(2, 8, vec![1, 2], vec![1, 1]);
        assert_ok!(Balances::force_set_balance(
            RuntimeOrigin::root(),
            POT,
            900_000
        ));
        let owner = Balances::free_balance(OWNER);
        System::set_block_number(b + 19);
        go_to(b + 20); // epoch start: SN0 settles, SN1 and SN2 are queued
        let (_, queue) = PendingSettle::<Test>::get().unwrap();
        assert_eq!(queue.len(), 2);
        assert_eq!(Balances::free_balance(OWNER), owner);
        go_to(b + 21);
        assert_eq!(PendingSettle::<Test>::get().unwrap().1.len(), 1);
        go_to(b + 22);
        assert!(PendingSettle::<Test>::get().is_none());
        // Both owner shares paid: 12 % of 499,999, split 1:3 by stake.
        let paid = Balances::free_balance(OWNER) - owner;
        assert!(close(paid, 499_999 * 12 / 100), "{paid}");
        assert_eq!(LastActiveStake::<Test>::get(1), 10_000);
        assert_eq!(LastActiveStake::<Test>::get(2), 30_000);
        // Two paid miners per subnet: not "healthy" (needs 3), so no healthy block yet.
        assert!(pallet_subnet_registry::LastHealthy::<Test>::get(1).is_none());
        assert_eq!(pallet_subnet_registry::SubnetMinerDay::<Test>::get(1).1, 2);
    });
}

#[test]
fn a_queue_left_over_settles_at_the_next_epoch_start() {
    use crate::PendingSettle;
    new_test_ext().execute_with(|| {
        add_subnet(1);
        assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(5), 1, 5));
        assert_ok!(Consensus::stake_subnet(RuntimeOrigin::signed(5), 1, 10_000));
        unlock_at(0);
        claim_half(1, 10_000);
        System::set_block_number(200 * 7_200);
        // A queued subnet that never got its block (as with more subnets than blocks).
        PendingSettle::<Test>::put((
            1u64,
            polkadot_sdk::frame_support::BoundedVec::truncate_from(vec![(1u16, 0u128)]),
        ));
        let b = 200 * 7_200u64 + 10;
        System::set_block_number(b - 1);
        go_to(b);
        // Flushed, then the new epoch queued SN1 again.
        let (we, q) = PendingSettle::<Test>::get().unwrap();
        assert_eq!(we, b / 10 - 2);
        assert_eq!(q.len(), 1);
    });
}

// ---------------------------------------------------------------- with the Alpha module

fn alpha_on() {
    ALPHA_ON.with(|a| *a.borrow_mut() = true);
}

#[test]
fn with_alpha_the_pot_is_shared_by_the_ict_in_each_pool() {
    new_test_ext().execute_with(|| {
        alpha_on();
        unlock_at(1);
        add_subnet(1);
        add_subnet(2);
        // old ICT stake no longer counts
        SubnetTotalStake::<Test>::insert(2, 1_000_000);
        ALPHA_ICT.with(|m| {
            m.borrow_mut().insert(1, 32_400_000);
            m.borrow_mut().insert(2, 10_800_000);
        });
        // the average follows the ICT in each pool, not the old ICT stake
        SubnetFullStake::<Test>::put(1_000_000);
        for _ in 0..3 {
            Consensus::update_stake_averages();
        }
        assert!(StakeAvg::<Test>::get(1).abs_diff(3 * StakeAvg::<Test>::get(2)) <= 10);
        assert_eq!(StakeAvg::<Test>::get(2) / 1_000, 2); // about 3 x 1,000 after 3 epochs
        StakeAvg::<Test>::insert(1, 300_000);
        StakeAvg::<Test>::insert(2, 100_000);
        sync_share();
        let a = Consensus::allocation(900_000);
        let of = |n: u16| a.iter().find(|(k, _)| *k == n).map(|x| x.1).unwrap();
        assert!(close(of(1), 3 * of(2)), "{a:?}");
    });
}

#[test]
fn with_alpha_validators_weigh_by_alpha_and_are_paid_through_the_pool() {
    new_test_ext().execute_with(|| {
        alpha_on();
        add_subnet(1);
        for a in 5..=7u64 {
            assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(a), 1, a));
        }
        // no ICT stake at all: the weight is the Alpha staked on hotkey 5
        ALPHA_STAKE.with(|m| m.borrow_mut().insert((1, 5), 10_000));
        ALPHA_ICT.with(|m| m.borrow_mut().insert(1, 5_000));
        unlock_at(0);
        claim_half(1, 5_000);
        let b = 200 * 7_200u64;
        System::set_block_number(b);
        let epoch = Weights::current_epoch();
        commit_on(1, 5, vec![1, 2], vec![3, 1]);
        System::set_block_number(b + 10);
        reveal_on(1, 5, vec![1, 2], vec![3, 1]);
        assert_ok!(Balances::force_set_balance(
            RuntimeOrigin::root(),
            POT,
            900_000
        ));
        let (o, m6, v5) = (
            Balances::free_balance(OWNER),
            Balances::free_balance(6),
            Balances::free_balance(5),
        );
        Consensus::settle(epoch);
        let slice = 900_000u128 * 555_555 / 1_000_000;
        // owner 12 % and miners 50 % as before, in ICT
        assert_eq!(
            Balances::free_balance(OWNER) - o,
            slice * 120_000 / 1_000_000
        );
        assert!(Balances::free_balance(6) > m6);
        // the validator's 38 % goes through the pool, not straight to the hotkey
        assert_eq!(Balances::free_balance(5), v5);
        let paid = ALPHA_PAID.with(|p| p.borrow().clone());
        assert_eq!(paid.len(), 1);
        assert_eq!((paid[0].0, paid[0].1), (1, 5));
        assert!(close(paid[0].2, slice * 380_000 / 1_000_000));
        assert!(close(Balances::free_balance(DIVS), paid[0].2));
        // one epoch of Alpha issued, with the bonus by the same ICT payments
        let eps = ALPHA_EPOCHS.with(|e| e.borrow().clone());
        assert_eq!(eps.len(), 1);
        let (net, blocks, miners, vals) = &eps[0];
        assert_eq!(
            (*net, *blocks),
            (
                1,
                <Test as pallet_weights::Config>::EpochLength::get() as u32
            )
        );
        assert_eq!(miners.len(), 2);
        assert_eq!(vals, &vec![(5u64, paid[0].2)]);
    });
}

#[test]
fn with_alpha_an_epoch_without_weights_still_issues_alpha() {
    new_test_ext().execute_with(|| {
        alpha_on();
        add_subnet(1);
        ALPHA_ICT.with(|m| m.borrow_mut().insert(1, 5_000));
        unlock_at(0);
        claim_half(1, 5_000);
        System::set_block_number(200 * 7_200);
        let epoch = Weights::current_epoch();
        assert_ok!(Balances::force_set_balance(
            RuntimeOrigin::root(),
            POT,
            900_000
        ));
        Consensus::settle(epoch);
        let eps = ALPHA_EPOCHS.with(|e| e.borrow().clone());
        assert_eq!(eps.len(), 1);
        assert!(eps[0].2.is_empty() && eps[0].3.is_empty());
    });
}

#[test]
fn with_alpha_subnet_ict_staking_is_closed_and_stake_means_alpha() {
    new_test_ext().execute_with(|| {
        add_subnet(1);
        assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(5), 1, 5));
        alpha_on();
        assert_noop!(
            Consensus::stake_subnet(RuntimeOrigin::signed(5), 1, 1_000),
            Error::<Test>::UseAlphaPools
        );
        ALPHA_STAKE.with(|m| m.borrow_mut().insert((1, 5), 900));
        ALPHA_OWN.with(|m| {
            m.borrow_mut().insert((1, 5), 100);
            m.borrow_mut().insert((1, 8), 800);
        });
        use pallet_subnet_registry::SubnetStakeInfo;
        // votes count an account's own Alpha; reports count all Alpha on a validator
        assert_eq!(<Consensus as SubnetStakeInfo<u64>>::stake_of(1, &8), 800);
        assert_eq!(<Consensus as SubnetStakeInfo<u64>>::stake_of(1, &5), 100);
        assert_eq!(
            <Consensus as SubnetStakeInfo<u64>>::validator_stake(1, &5),
            900
        );
        assert_eq!(<Consensus as SubnetStakeInfo<u64>>::total(1), 900);
        // SN0 is unchanged
        assert_eq!(<Consensus as SubnetStakeInfo<u64>>::stake_of(0, &5), 0);
    });
}

#[test]
fn with_alpha_closing_a_subnet_tells_the_pool() {
    new_test_ext().execute_with(|| {
        alpha_on();
        add_subnet(1);
        <Consensus as pallet_subnet_registry::OnSubnetRemoved>::subnet_removed(1);
        assert_eq!(ALPHA_REMOVED.with(|r| r.borrow().clone()), vec![1]);
    });
}

#[test]
fn subnets_without_a_pool_keep_ict_staking() {
    new_test_ext().execute_with(|| {
        // ALPHA_ON off stands for "this subnet has no pool": the old rules apply
        add_subnet(1);
        assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(5), 1, 5));
        assert_ok!(Consensus::stake_subnet(RuntimeOrigin::signed(5), 1, 1_000));
        use pallet_subnet_registry::SubnetStakeInfo;
        assert_eq!(<Consensus as SubnetStakeInfo<u64>>::stake_of(1, &5), 1_000);
    });
}

#[test]
fn with_alpha_a_new_subnet_without_any_alpha_still_pays_its_first_epoch() {
    new_test_ext().execute_with(|| {
        alpha_on();
        add_subnet(1);
        for a in 5..=7u64 {
            assert_ok!(Registry::register_neuron(RuntimeOrigin::signed(a), 1, a));
        }
        // no Alpha staked anywhere in SN1 yet
        ALPHA_ICT.with(|m| m.borrow_mut().insert(1, 500));
        unlock_at(0);
        claim_half(1, 500);
        let b = 200 * 7_200u64;
        System::set_block_number(b);
        let epoch = Weights::current_epoch();
        commit_on(1, 5, vec![1, 2], vec![3, 1]);
        System::set_block_number(b + 10);
        reveal_on(1, 5, vec![1, 2], vec![3, 1]);
        assert_ok!(Balances::force_set_balance(
            RuntimeOrigin::root(),
            POT,
            900_000
        ));
        let m6 = Balances::free_balance(6);
        Consensus::settle(epoch);
        assert!(
            Balances::free_balance(6) > m6,
            "miners paid in the first epoch"
        );
        let eps = ALPHA_EPOCHS.with(|e| e.borrow().clone());
        assert_eq!(eps.len(), 1);
        assert_eq!(eps[0].2.len(), 2, "miners get the first bonus");
        assert_eq!(eps[0].3.len(), 1, "the validator gets the first bonus");
    });
}
