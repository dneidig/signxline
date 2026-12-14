//! Pure domain types and crypto for signxline. This crate does no I/O.
#![forbid(unsafe_code)]

pub mod crypto;
pub mod ids;

pub use crypto::{
    CryptoError, KeyRing, MasterKey, Secret, WrappedKey, generate_key, open, seal, unwrap_key,
    wrap_key,
};
pub use ids::{AccountId, BlobId, JobId, ParseIdError, UserId};
