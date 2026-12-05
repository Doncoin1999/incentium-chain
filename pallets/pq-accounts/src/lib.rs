//! # Post-quantum accounts (phase 1)
//!
//! Lets an account whose key is post-quantum (ML-DSA-65 or Falcon-512) sign Incentium
//! transactions. Ordinary sr25519/ed25519/ECDSA accounts, wallets and transactions are unchanged.
//!
//! ## How it works
//!
//! - The runtime has a second transaction-extension pipeline, **version 1**, used only by
//!   general (extrinsic format 5) transactions:
//!   `(AuthorizePq, CheckNonZeroSender, CheckSpecVersion, …, WeightReclaim)` — the usual
//!   extensions with [`AuthorizePq`] in front. Signed (format 4) transactions keep using
//!   version 0 exactly as before, so existing wallets and the metadata hash are unaffected.
//! - [`AuthorizePq`] carries the public key and signature ([`incentium_pq_crypto::Authorization`]).
//!   It derives the account from the key, checks the account is a valid post-quantum account
//!   (not signable by any classical key), verifies the signature over the call and every
//!   following extension (nonce, era, tip, genesis hash, spec and transaction versions, …) and
//!   then sets the origin to `Signed(account)`. Nonce, fees and weight are then handled by the
//!   usual extensions.
//! - Accounts need no registration: the address is a hash of the public key. Anyone can send
//!   ICT to it before its first transaction.
//! - **Locking an existing account** (`lock_to_pq_key`): the owner of an ordinary account sends
//!   one ordinary transaction with a post-quantum public key and a proof made with that key. From
//!   then on [`RejectPqLocked`] (first in the version-0 pipeline) refuses every ordinary signature
//!   for the account, also through `eth_transact`, and only `AuthorizePq` with that key (field
//!   `locked_account`) can act for it. Address, balance, stake and registrations stay. The lock
//!   cannot be undone with the old key; `rotate_pq_key`, signed with the current post-quantum key,
//!   moves it to a new post-quantum key.
//! - [`Enabled`] switches the whole feature on or off (`set_enabled`, Root: sudo during the launch
//!   period, a root-track referendum afterwards). It starts **off**. Turning it off only stops new
//!   post-quantum transactions; balances stay where they are and the accounts can be used again
//!   when it is turned back on.
//!
//! The protocol (domains, account rule, signed message) is specified in
//! `primitives/pq-crypto` and in `docs/PQ-ACCOUNTS.md`.
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub use incentium_pq_crypto as crypto;
pub use pallet::*;

mod extension;
pub mod weights;
pub use extension::{AuthorizePq, RejectPqLocked};
pub use weights::WeightInfo;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
#[cfg(any(feature = "runtime-benchmarks", test))]
pub mod bench_vectors;
#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

/// `InvalidTransaction::Custom` code: post-quantum transactions are switched off.
pub const PQ_DISABLED: u8 = 210;
/// `InvalidTransaction::Custom` code: an ordinary signature for an account locked to a
/// post-quantum key.
pub const PQ_LOCKED: u8 = 211;
/// `InvalidTransaction::Custom` code: `AuthorizePq` names an account that is not locked.
pub const PQ_NOT_LOCKED: u8 = 212;

#[polkadot_sdk::frame_support::pallet]
pub mod pallet {
    use super::WeightInfo;
    use codec::Encode;
    use incentium_pq_crypto::{Authorization, Scheme};
    use polkadot_sdk::frame_support::pallet_prelude::*;
    use polkadot_sdk::frame_system::pallet_prelude::*;
    use polkadot_sdk::sp_runtime::traits::Zero;

    /// The post-quantum key an existing account is locked to.
    #[derive(Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen)]
    pub struct LockInfo {
        pub scheme: Scheme,
        /// `incentium_pq_crypto::commitment(scheme, public_key)`.
        pub commitment: [u8; 64],
    }

    const STORAGE_VERSION: StorageVersion = StorageVersion::new(0);

    #[pallet::pallet]
    #[pallet::storage_version(STORAGE_VERSION)]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config:
        polkadot_sdk::frame_system::Config<AccountId: From<[u8; 32]> + AsRef<[u8; 32]>>
    {
        #[allow(deprecated)]
        type RuntimeEvent: From<Event<Self>>
            + IsType<<Self as polkadot_sdk::frame_system::Config>::RuntimeEvent>;
        /// May switch post-quantum transactions on or off (Root).
        type AdminOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        type WeightInfo: WeightInfo;
    }

    /// Whether post-quantum transactions are accepted. Off until switched on.
    #[pallet::storage]
    pub type Enabled<T> = StorageValue<_, bool, ValueQuery>;

    /// Existing accounts locked to a post-quantum key: ordinary signatures are refused for them.
    #[pallet::storage]
    pub type LockedTo<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, LockInfo, OptionQuery>;

    #[pallet::genesis_config]
    #[derive(polkadot_sdk::frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        /// Accept post-quantum transactions from block 0 (new chains and devnets).
        pub enabled: bool,
        #[serde(skip)]
        pub _phantom: core::marker::PhantomData<T>,
    }

    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            Enabled::<T>::put(self.enabled);
        }
    }

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// Post-quantum transactions were switched on (`true`) or off (`false`).
        EnabledSet { enabled: bool },
        /// A transaction was authorized by a post-quantum signature.
        Authorized { who: T::AccountId, scheme: Scheme },
        /// An existing account was locked to a post-quantum key: ordinary signatures no longer
        /// work for it.
        Locked { who: T::AccountId, scheme: Scheme },
        /// A locked account moved to a new post-quantum key.
        KeyRotated { who: T::AccountId, scheme: Scheme },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// The switch already has this value.
        Unchanged,
        /// Post-quantum transactions are switched off, so an account cannot be locked now.
        Disabled,
        /// The account is already locked to a post-quantum key (use `rotate_pq_key`).
        AlreadyLocked,
        /// The account is not locked to a post-quantum key.
        NotLocked,
        /// The proof does not show that the caller holds the post-quantum key.
        BadProof,
        /// The new key is the key the account is already locked to.
        SameKey,
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Switch post-quantum transactions on or off.
        #[pallet::call_index(0)]
        #[pallet::weight(T::WeightInfo::set_enabled())]
        pub fn set_enabled(origin: OriginFor<T>, enabled: bool) -> DispatchResult {
            T::AdminOrigin::ensure_origin(origin)?;
            ensure!(Enabled::<T>::get() != enabled, Error::<T>::Unchanged);
            Enabled::<T>::put(enabled);
            Self::deposit_event(Event::EnabledSet { enabled });
            Ok(())
        }

        /// Lock the caller's account to a post-quantum key. `proof` is a lock proof made with
        /// that key (`Keypair::sign_lock(account, genesis_hash)`), so nobody can lock an account
        /// to a key they do not hold. Irreversible with the old key: afterwards only the
        /// post-quantum key can sign for the account.
        #[pallet::call_index(1)]
        #[pallet::weight(T::WeightInfo::lock_to_pq_key())]
        pub fn lock_to_pq_key(origin: OriginFor<T>, proof: Authorization) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(Enabled::<T>::get(), Error::<T>::Disabled);
            ensure!(!LockedTo::<T>::contains_key(&who), Error::<T>::AlreadyLocked);
            ensure!(proof.verify_lock(who.as_ref(), &Self::genesis_hash()), Error::<T>::BadProof);
            let scheme = proof.scheme();
            LockedTo::<T>::insert(&who, LockInfo { scheme, commitment: proof.commitment() });
            Self::deposit_event(Event::Locked { who, scheme });
            Ok(())
        }

        /// Move a locked account to a new post-quantum key. Only the account itself can call it,
        /// and for a locked account that means a transaction signed with its current
        /// post-quantum key (ordinary signatures are refused). `proof` is a lock proof made with
        /// the new key.
        #[pallet::call_index(2)]
        #[pallet::weight(T::WeightInfo::rotate_pq_key())]
        pub fn rotate_pq_key(origin: OriginFor<T>, proof: Authorization) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let old = LockedTo::<T>::get(&who).ok_or(Error::<T>::NotLocked)?;
            ensure!(proof.verify_lock(who.as_ref(), &Self::genesis_hash()), Error::<T>::BadProof);
            let new = LockInfo { scheme: proof.scheme(), commitment: proof.commitment() };
            ensure!(new != old, Error::<T>::SameKey);
            let scheme = new.scheme;
            LockedTo::<T>::insert(&who, new);
            Self::deposit_event(Event::KeyRotated { who, scheme });
            Ok(())
        }
    }

    impl<T: Config> Pallet<T> {
        /// Block 0's hash: lock proofs are bound to this chain.
        pub fn genesis_hash() -> [u8; 32] {
            let mut out = [0u8; 32];
            let encoded = polkadot_sdk::frame_system::Pallet::<T>::block_hash(BlockNumberFor::<T>::zero()).encode();
            let n = encoded.len().min(32);
            out[..n].copy_from_slice(&encoded[..n]);
            out
        }

        pub(crate) fn note_authorized(who: T::AccountId, scheme: Scheme) {
            Self::deposit_event(Event::Authorized { who, scheme });
        }
    }
}
