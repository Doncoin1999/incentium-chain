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
pub use extension::AuthorizePq;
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

#[polkadot_sdk::frame_support::pallet]
pub mod pallet {
    use super::WeightInfo;
    use incentium_pq_crypto::Scheme;
    use polkadot_sdk::frame_support::pallet_prelude::*;
    use polkadot_sdk::frame_system::pallet_prelude::*;

    const STORAGE_VERSION: StorageVersion = StorageVersion::new(0);

    #[pallet::pallet]
    #[pallet::storage_version(STORAGE_VERSION)]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config: polkadot_sdk::frame_system::Config<AccountId: From<[u8; 32]>> {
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
    }

    #[pallet::error]
    pub enum Error<T> {
        /// The switch already has this value.
        Unchanged,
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
    }

    impl<T: Config> Pallet<T> {
        pub(crate) fn note_authorized(who: T::AccountId, scheme: Scheme) {
            Self::deposit_event(Event::Authorized { who, scheme });
        }
    }
}
