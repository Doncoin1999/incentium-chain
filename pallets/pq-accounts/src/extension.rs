//! The `AuthorizePq` and `RejectPqLocked` transaction extensions.
use crate::{Config, Enabled, LockedTo, Pallet, WeightInfo, PQ_DISABLED, PQ_LOCKED, PQ_NOT_LOCKED};
use codec::{Decode, DecodeWithMemTracking, Encode};
use core::marker::PhantomData;
use incentium_pq_crypto::{Authorization, Scheme};
use polkadot_sdk::frame_support::{
    pallet_prelude::TransactionSource, traits::OriginTrait, CloneNoBound, DefaultNoBound, EqNoBound,
    PartialEqNoBound,
};
use polkadot_sdk::sp_runtime::{
    traits::{
        AsSystemOriginSigner, AsTransactionAuthorizedOrigin, DispatchInfoOf, DispatchOriginOf,
        Dispatchable, Implication, TransactionExtension, ValidateResult,
    },
    transaction_validity::{InvalidTransaction, TransactionValidityError, ValidTransaction},
};
use polkadot_sdk::frame_support::{traits::Get, weights::Weight};
use scale_info::TypeInfo;

/// Authorizes a general transaction with a post-quantum signature and sets its origin to
/// `Signed(account)`. Must be the first extension of its pipeline, so that the signature covers
/// the call and the data of every other extension.
///
/// - `locked_account: None`: a fixed post-quantum account, derived from the public key.
/// - `locked_account: Some(a)`: an existing account `a` locked to this key (`lock_to_pq_key`).
#[derive(Encode, Decode, DecodeWithMemTracking, CloneNoBound, EqNoBound, PartialEqNoBound, TypeInfo)]
#[scale_info(skip_type_params(T))]
pub struct AuthorizePq<T: Config + Send + Sync> {
    pub authorization: Authorization,
    pub locked_account: Option<[u8; 32]>,
    #[codec(skip)]
    _phantom: PhantomData<T>,
}

impl<T: Config + Send + Sync> AuthorizePq<T> {
    /// For a fixed post-quantum account.
    pub fn new(authorization: Authorization) -> Self {
        Self { authorization, locked_account: None, _phantom: PhantomData }
    }
    /// For an existing account locked to the key.
    pub fn for_locked(authorization: Authorization, account: [u8; 32]) -> Self {
        Self { authorization, locked_account: Some(account), _phantom: PhantomData }
    }
}

impl<T: Config + Send + Sync> core::fmt::Debug for AuthorizePq<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "AuthorizePq({:?})", self.authorization.scheme())
    }
}

impl<T> TransactionExtension<T::RuntimeCall> for AuthorizePq<T>
where
    T: Config + Send + Sync,
    <T::RuntimeCall as Dispatchable>::RuntimeOrigin: AsTransactionAuthorizedOrigin,
{
    const IDENTIFIER: &'static str = "AuthorizePostQuantum";
    type Implicit = ();
    type Val = (T::AccountId, Scheme);
    type Pre = ();

    fn weight(&self, call: &T::RuntimeCall) -> Weight {
        // The signed message contains the whole call; hashing it is linear in its size.
        let len = call.encoded_size() as u32;
        let w = match self.authorization.scheme() {
            Scheme::MlDsa65 => T::WeightInfo::authorize_mldsa65(len),
            Scheme::Falcon512 => T::WeightInfo::authorize_falcon512(len),
        };
        // A locked account also reads its lock.
        if self.locked_account.is_some() {
            w.saturating_add(T::DbWeight::get().reads(1))
        } else {
            w
        }
    }

    fn validate(
        &self,
        mut origin: DispatchOriginOf<T::RuntimeCall>,
        _call: &T::RuntimeCall,
        _info: &DispatchInfoOf<T::RuntimeCall>,
        _len: usize,
        _self_implicit: (),
        inherited_implication: &impl Implication,
        _source: TransactionSource,
    ) -> ValidateResult<Self::Val, T::RuntimeCall> {
        // This extension heads the pipeline: nothing before it may have authorized an origin.
        if origin.is_transaction_authorized() {
            return Err(InvalidTransaction::BadSigner.into());
        }
        if !Enabled::<T>::get() {
            return Err(InvalidTransaction::Custom(PQ_DISABLED).into());
        }
        // `verify` derives the account from the public key, rejects accounts a classical key
        // could sign for, and checks the signature over the full implication (extension version,
        // call, and the explicit and implicit data of every following extension).
        let account = match self.locked_account {
            None => self
                .authorization
                .verify(inherited_implication)
                .ok_or(InvalidTransaction::BadProof)?,
            Some(account) => {
                // The account must be locked to exactly this key.
                let lock = LockedTo::<T>::get(T::AccountId::from(account))
                    .ok_or(InvalidTransaction::Custom(PQ_NOT_LOCKED))?;
                if lock.scheme != self.authorization.scheme()
                    || lock.commitment != self.authorization.commitment()
                    || !self.authorization.verify_for(&account, inherited_implication)
                {
                    return Err(InvalidTransaction::BadProof.into());
                }
                account
            }
        };
        let who: T::AccountId = account.into();
        origin.set_caller_from_signed(who.clone());
        Ok((ValidTransaction::default(), (who, self.authorization.scheme()), origin))
    }

    fn prepare(
        self,
        val: Self::Val,
        _origin: &DispatchOriginOf<T::RuntimeCall>,
        _call: &T::RuntimeCall,
        _info: &DispatchInfoOf<T::RuntimeCall>,
        _len: usize,
    ) -> Result<Self::Pre, TransactionValidityError> {
        Pallet::<T>::note_authorized(val.0, val.1);
        Ok(())
    }
}

/// Refuses ordinary (classical) signatures for accounts locked to a post-quantum key. First in
/// the version-0 pipeline, so it sees the origin the transaction's signature, or `eth_transact`,
/// produced. It is not in the version-1 (post-quantum) pipeline. Encodes to nothing.
#[derive(Encode, Decode, DecodeWithMemTracking, CloneNoBound, EqNoBound, PartialEqNoBound, TypeInfo, DefaultNoBound)]
#[scale_info(skip_type_params(T))]
pub struct RejectPqLocked<T: Config + Send + Sync>(#[codec(skip)] PhantomData<T>);

impl<T: Config + Send + Sync> RejectPqLocked<T> {
    pub fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T: Config + Send + Sync> core::fmt::Debug for RejectPqLocked<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "RejectPqLocked")
    }
}

impl<T> TransactionExtension<T::RuntimeCall> for RejectPqLocked<T>
where
    T: Config + Send + Sync,
    <T::RuntimeCall as Dispatchable>::RuntimeOrigin: AsSystemOriginSigner<T::AccountId> + Clone,
{
    const IDENTIFIER: &'static str = "RejectPqLocked";
    type Implicit = ();
    type Val = ();
    type Pre = ();

    fn weight(&self, _call: &T::RuntimeCall) -> Weight {
        T::DbWeight::get().reads(1)
    }

    fn validate(
        &self,
        origin: DispatchOriginOf<T::RuntimeCall>,
        _call: &T::RuntimeCall,
        _info: &DispatchInfoOf<T::RuntimeCall>,
        _len: usize,
        _self_implicit: (),
        _inherited_implication: &impl Implication,
        _source: TransactionSource,
    ) -> ValidateResult<Self::Val, T::RuntimeCall> {
        if let Some(who) = origin.as_system_origin_signer() {
            if LockedTo::<T>::contains_key(who) {
                return Err(InvalidTransaction::Custom(PQ_LOCKED).into());
            }
        }
        Ok((ValidTransaction::default(), (), origin))
    }

    polkadot_sdk::sp_runtime::impl_tx_ext_default!(T::RuntimeCall; prepare);
}
