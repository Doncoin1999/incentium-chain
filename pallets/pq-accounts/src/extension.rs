//! The `AuthorizePq` transaction extension.
use crate::{Config, Enabled, Pallet, WeightInfo, PQ_DISABLED};
use codec::{Decode, DecodeWithMemTracking, Encode};
use core::marker::PhantomData;
use incentium_pq_crypto::{Authorization, Scheme};
use polkadot_sdk::frame_support::{
    pallet_prelude::TransactionSource, traits::OriginTrait, CloneNoBound, EqNoBound,
    PartialEqNoBound,
};
use polkadot_sdk::sp_runtime::{
    traits::{
        AsTransactionAuthorizedOrigin, DispatchInfoOf, DispatchOriginOf, Dispatchable,
        Implication, TransactionExtension, ValidateResult,
    },
    transaction_validity::{InvalidTransaction, TransactionValidityError, ValidTransaction},
};
use polkadot_sdk::frame_support::weights::Weight;
use scale_info::TypeInfo;

/// Authorizes a general transaction with a post-quantum signature and sets its origin to
/// `Signed(account)`. Must be the first extension of its pipeline, so that the signature covers
/// the call and the data of every other extension.
#[derive(Encode, Decode, DecodeWithMemTracking, CloneNoBound, EqNoBound, PartialEqNoBound, TypeInfo)]
#[scale_info(skip_type_params(T))]
pub struct AuthorizePq<T: Config + Send + Sync> {
    pub authorization: Authorization,
    #[codec(skip)]
    _phantom: PhantomData<T>,
}

impl<T: Config + Send + Sync> AuthorizePq<T> {
    pub fn new(authorization: Authorization) -> Self {
        Self { authorization, _phantom: PhantomData }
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
        match self.authorization.scheme() {
            Scheme::MlDsa65 => T::WeightInfo::authorize_mldsa65(len),
            Scheme::Falcon512 => T::WeightInfo::authorize_falcon512(len),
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
        let account = self
            .authorization
            .verify(inherited_implication)
            .ok_or(InvalidTransaction::BadProof)?;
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
