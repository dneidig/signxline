//! Encrypted blob storage on a local disk or in an S3-compatible bucket.
//!
//! Each blob is sealed with AES-256-GCM under a data key of its own. The data
//! key is wrapped by the account key (with the account id as key id), and the
//! account key by the instance master key. The associated data of every blob
//! is `"<account_id>/<blob_id>"`, so a blob copied over another one, or read
//! for another account, fails authentication instead of returning other
//! bytes.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use object_store::aws::AmazonS3Builder;
use object_store::local::LocalFileSystem;
use object_store::path::Path;
use object_store::{GetOptions, ObjectStore, ObjectStoreExt, PutOptions, PutPayload};
use sha2::{Digest, Sha256};
use signxline_core::{
    AccountId, BlobId, CryptoError, KeyRing, Secret, generate_key, open, seal, unwrap_key, wrap_key,
};
use time::OffsetDateTime;

use crate::convert::ts_utc_micros;
use crate::{Account, BlobMeta};

/// The payload [`Blobs::ping`] writes and reads back. It is not secret and is
/// not encrypted.
const HEALTH_PAYLOAD: &[u8] = b"signxline blob health check";

/// Where blobs are kept. Its `Debug` output shows neither the access key id
/// nor the secret access key.
#[derive(Clone)]
pub enum BlobConfig {
    /// A folder on the local disk. It is created if it is missing.
    Disk {
        /// The folder that holds the blobs.
        path: PathBuf,
    },
    /// An S3-compatible bucket. Credentials come from these fields only,
    /// never from the environment.
    S3 {
        /// The bucket's name.
        bucket: String,
        /// The endpoint URL, for a service other than AWS (for example
        /// MinIO). It must start with `http://` or `https://`; plain
        /// `http://` is allowed only when set here explicitly.
        endpoint: Option<String>,
        /// The region.
        region: String,
        /// The access key id.
        access_key_id: String,
        /// The secret access key.
        secret_access_key: Secret,
        /// Address the bucket as a path (`<endpoint>/<bucket>`) instead of
        /// as a host name (`<bucket>.<endpoint host>`).
        path_style: bool,
    },
}

impl fmt::Debug for BlobConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BlobConfig::Disk { path } => f.debug_struct("Disk").field("path", path).finish(),
            BlobConfig::S3 {
                bucket,
                endpoint,
                region,
                path_style,
                ..
            } => f
                .debug_struct("S3")
                .field("bucket", bucket)
                .field("endpoint", endpoint)
                .field("region", region)
                .field("access_key_id", &"***")
                .field("secret_access_key", &"***")
                .field("path_style", path_style)
                .finish(),
        }
    }
}

/// Errors of the blob storage. No text holds key bytes, credentials or the
/// text of a backend response: backend errors are reduced to fixed texts.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum BlobError {
    /// There is no blob at the meta's storage key.
    #[error("blob not found")]
    NotFound,
    /// The meta is inconsistent (its storage key is not its own), or the
    /// blob decrypted but its size or SHA-256 differs from the meta.
    #[error("blob does not match its recorded meta")]
    Integrity,
    /// A key could not be unwrapped or the blob failed authentication.
    #[error("blob crypto failed: {0}")]
    Crypto(#[from] CryptoError),
    /// The storage backend failed or refused the request.
    #[error("blob storage failed: {0}")]
    Backend(String),
}

/// Maps an error of the storage backend to a fixed text. The backend's own
/// text is dropped: an S3 error body can echo the access key id and the
/// string to sign.
fn backend(err: object_store::Error) -> BlobError {
    use object_store::Error as E;
    let text = match err {
        E::NotFound { .. } => return BlobError::NotFound,
        E::Generic { store, .. } => format!("{store}: request failed"),
        E::PermissionDenied { .. } => "permission denied".to_owned(),
        E::Unauthenticated { .. } => "not authenticated".to_owned(),
        E::InvalidPath { .. } => "invalid path".to_owned(),
        E::AlreadyExists { .. } => "object already exists".to_owned(),
        E::Precondition { .. } => "precondition failed".to_owned(),
        E::NotModified { .. } => "object not modified".to_owned(),
        E::NotSupported { .. } => "operation not supported".to_owned(),
        E::NotImplemented { .. } => "operation not implemented".to_owned(),
        E::JoinError { .. } => "background task failed".to_owned(),
        E::UnknownConfigurationKey { store, .. } => {
            format!("{store}: unknown configuration key")
        }
        _ => "blob storage error".to_owned(),
    };
    BlobError::Backend(text)
}

/// Parses a storage key into a backend path.
fn parse_path(key: &str) -> Result<Path, BlobError> {
    Path::parse(key).map_err(|e| BlobError::Backend(e.to_string()))
}

/// The associated data and the storage key of a blob.
fn blob_name(account: AccountId, id: BlobId) -> String {
    format!("{account}/{id}")
}

/// Fails with [`BlobError::Integrity`] unless the meta's storage key is the
/// one its account and id give.
fn check_storage_key(meta: &BlobMeta) -> Result<(), BlobError> {
    if meta.storage_key == blob_name(meta.account_id, meta.id) {
        Ok(())
    } else {
        Err(BlobError::Integrity)
    }
}

/// The error for an endpoint that is not an `http://` or `https://` URL.
fn bad_endpoint() -> BlobError {
    BlobError::Backend("blob endpoint must start with http:// or https://".to_owned())
}

/// The error for a bucket name outside the S3 naming rules.
fn bad_bucket() -> BlobError {
    BlobError::Backend("blob bucket name does not follow the S3 naming rules".to_owned())
}

/// Whether `endpoint` starts with `http://` or `https://` and names a host.
fn endpoint_ok(endpoint: &str) -> bool {
    ["http://", "https://"].iter().any(|s| {
        endpoint
            .strip_prefix(s)
            .is_some_and(|rest| !rest.is_empty())
    })
}

/// Whether `bucket` follows the S3 naming rules: 3 to 63 characters of
/// lower-case letters, digits, `.` and `-`, starting and ending with a
/// letter or digit. Checked before the name goes into a host name.
fn bucket_ok(bucket: &str) -> bool {
    let alnum = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let b = bucket.as_bytes();
    (3..=63).contains(&b.len())
        && b.iter().all(|&c| alnum(c) || c == b'.' || c == b'-')
        && b.first().is_some_and(|&c| alnum(c))
        && b.last().is_some_and(|&c| alnum(c))
}

/// Puts `bucket` in front of the host of `endpoint`
/// (`scheme://host[:port][/rest]` → `scheme://<bucket>.host[:port][/rest]`),
/// as object_store uses the endpoint as given for virtual-hosted requests.
fn virtual_host_endpoint(endpoint: &str, bucket: &str) -> Result<String, BlobError> {
    if !endpoint_ok(endpoint) {
        return Err(bad_endpoint());
    }
    if !bucket_ok(bucket) {
        return Err(bad_bucket());
    }
    let (scheme, rest) = endpoint.split_once("://").ok_or_else(bad_endpoint)?;
    Ok(format!("{scheme}://{bucket}.{rest}"))
}

/// Encrypted blob storage over a disk folder or an S3 bucket.
pub struct Blobs {
    /// The backend.
    store: Arc<dyn ObjectStore>,
    /// Unwraps account keys.
    keys: KeyRing,
    /// Which backend this is, for `Debug`.
    kind: &'static str,
}

impl fmt::Debug for Blobs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Blobs")
            .field("backend", &self.kind)
            .finish_non_exhaustive()
    }
}

impl Blobs {
    /// Opens the blob storage `cfg` names, with `keys` to unwrap account
    /// keys. A disk folder is created if it is missing; on disk each write
    /// is synced (file and folder) before [`Blobs::put`] returns, so the
    /// blob is durable before the caller commits its meta.
    ///
    /// # Errors
    /// [`BlobError::Backend`] if the folder cannot be created, an endpoint
    /// does not start with `http://` or `https://`, the bucket name does
    /// not follow the S3 naming rules, or the backend refuses the
    /// configuration.
    pub fn new(cfg: &BlobConfig, keys: KeyRing) -> Result<Blobs, BlobError> {
        let (store, kind): (Arc<dyn ObjectStore>, &'static str) = match cfg {
            BlobConfig::Disk { path } => {
                std::fs::create_dir_all(path).map_err(|e| BlobError::Backend(e.to_string()))?;
                let fs = LocalFileSystem::new_with_prefix(path)
                    .map_err(backend)?
                    .with_fsync(true);
                (Arc::new(fs), "disk")
            }
            BlobConfig::S3 {
                bucket,
                endpoint,
                region,
                access_key_id,
                secret_access_key,
                path_style,
            } => {
                if !bucket_ok(bucket) {
                    return Err(bad_bucket());
                }
                let mut builder = AmazonS3Builder::new()
                    .with_bucket_name(bucket)
                    .with_region(region)
                    .with_access_key_id(access_key_id)
                    .with_secret_access_key(secret_access_key.expose())
                    .with_virtual_hosted_style_request(!path_style);
                if let Some(endpoint) = endpoint {
                    if !endpoint_ok(endpoint) {
                        return Err(bad_endpoint());
                    }
                    let url = if *path_style {
                        endpoint.clone()
                    } else {
                        virtual_host_endpoint(endpoint, bucket)?
                    };
                    if url.starts_with("http://") {
                        builder = builder.with_allow_http(true);
                    }
                    builder = builder.with_endpoint(url);
                }
                let s3 = builder.build().map_err(backend)?;
                (Arc::new(s3), "s3")
            }
        };
        Ok(Blobs { store, keys, kind })
    }

    /// Encrypts `bytes` for `account` under a fresh data key and stores
    /// them at `"<account_id>/<blob_id>"`. It does not record the blob: the
    /// caller inserts the returned meta in its transaction
    /// ([`crate::Tx::insert_blob_meta`]).
    ///
    /// # Errors
    /// [`BlobError::Crypto`] if the account key does not unwrap;
    /// [`BlobError::Backend`] if the backend fails.
    ///
    /// # Panics
    /// If the operating system's random number generator fails.
    pub async fn put(
        &self,
        account: &Account,
        content_type: &str,
        bytes: &[u8],
    ) -> Result<BlobMeta, BlobError> {
        let id = BlobId::new();
        let account_key = self.keys.account_key(&account.wrapped_key)?;
        let dek = generate_key();
        let wrapped_dek = wrap_key(&account_key, &account.id.to_string(), &dek);
        let name = blob_name(account.id, id);
        let sealed = seal(&dek, name.as_bytes(), bytes);
        let size = u64::try_from(bytes.len())
            .map_err(|_| BlobError::Backend("blob too large".to_owned()))?;
        let mut sha256 = [0u8; 32];
        sha256.copy_from_slice(&Sha256::digest(bytes));
        let created_at = ts_utc_micros(OffsetDateTime::now_utc())
            .map_err(|e| BlobError::Backend(e.to_string()))?;

        let path = parse_path(&name)?;
        self.store
            .put_opts(&path, PutPayload::from(sealed), PutOptions::default())
            .await
            .map_err(backend)?;

        Ok(BlobMeta {
            id,
            account_id: account.id,
            sha256,
            size,
            content_type: content_type.to_owned(),
            wrapped_dek,
            storage_key: name,
            created_at,
        })
    }

    /// Reads and decrypts the blob `meta` describes, for `account`. Before
    /// any read it checks that the meta belongs to `account` and that its
    /// storage key is its own. The associated data is built from
    /// `account.id` and `meta.id`, never from the storage key.
    ///
    /// # Errors
    /// [`BlobError::Integrity`] if the storage key is not
    /// `"<account_id>/<blob_id>"` of the meta, or the plaintext's size or
    /// SHA-256 differs from the meta; [`BlobError::Crypto`] (`AuthFailed`)
    /// if the meta belongs to another account, and [`BlobError::Crypto`] if
    /// a key does not unwrap or the blob fails authentication (altered,
    /// swapped or cut short); [`BlobError::NotFound`] if nothing is stored
    /// there; [`BlobError::Backend`] if the backend fails.
    pub async fn get(&self, account: &Account, meta: &BlobMeta) -> Result<Vec<u8>, BlobError> {
        if meta.account_id != account.id {
            return Err(BlobError::Crypto(CryptoError::AuthFailed));
        }
        check_storage_key(meta)?;
        let path = parse_path(&meta.storage_key)?;
        let stored = self
            .store
            .get_opts(&path, GetOptions::default())
            .await
            .map_err(backend)?
            .bytes()
            .await
            .map_err(backend)?;
        let account_key = self.keys.account_key(&account.wrapped_key)?;
        let dek = unwrap_key(&account_key, &account.id.to_string(), &meta.wrapped_dek)?;
        let plaintext = open(&dek, blob_name(account.id, meta.id).as_bytes(), &stored)?;
        let size_matches = u64::try_from(plaintext.len()).is_ok_and(|n| n == meta.size);
        if !size_matches || Sha256::digest(&plaintext).as_slice() != meta.sha256.as_slice() {
            return Err(BlobError::Integrity);
        }
        Ok(plaintext)
    }

    /// Deletes the blob `meta` describes. A blob that is already gone is
    /// not an error, so that a job may run this more than once.
    ///
    /// # Errors
    /// [`BlobError::Integrity`] if the storage key is not
    /// `"<account_id>/<blob_id>"` of the meta (nothing is deleted);
    /// [`BlobError::Backend`] if the backend fails.
    pub async fn delete(&self, meta: &BlobMeta) -> Result<(), BlobError> {
        check_storage_key(meta)?;
        let path = parse_path(&meta.storage_key)?;
        match self.store.delete(&path).await.map_err(backend) {
            Ok(()) | Err(BlobError::NotFound) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Checks that the backend answers: writes a small unencrypted object
    /// under `_health/`, reads it back and deletes it.
    ///
    /// # Errors
    /// [`BlobError::Backend`] if a step fails or the read gives other bytes;
    /// [`BlobError::NotFound`] if the object is gone before it is read.
    pub async fn ping(&self) -> Result<(), BlobError> {
        let path = parse_path(&format!("_health/{}", BlobId::new()))?;
        self.store
            .put_opts(
                &path,
                PutPayload::from(HEALTH_PAYLOAD.to_vec()),
                PutOptions::default(),
            )
            .await
            .map_err(backend)?;
        let read = match self.store.get_opts(&path, GetOptions::default()).await {
            Ok(got) => got.bytes().await.map_err(backend),
            Err(e) => Err(backend(e)),
        };
        // Delete before judging the read, so that a failed check leaves
        // nothing behind.
        let deleted = self.store.delete(&path).await.map_err(backend);
        let read = read?;
        deleted?;
        if &read[..] != HEALTH_PAYLOAD {
            return Err(BlobError::Backend(
                "health check read back other bytes".to_owned(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_host_endpoint_puts_the_bucket_in_the_host() {
        assert_eq!(
            virtual_host_endpoint("https://s3.example.com", "docs"),
            Ok("https://docs.s3.example.com".to_owned())
        );
        assert_eq!(
            virtual_host_endpoint("http://127.0.0.1:9000/x", "docs"),
            Ok("http://docs.127.0.0.1:9000/x".to_owned())
        );
        assert_eq!(
            virtual_host_endpoint("s3.example.com", "docs"),
            Err(bad_endpoint())
        );
        for endpoint in ["ftp://host", "xhttps://host", "HTTP://host", "https://"] {
            assert_eq!(
                virtual_host_endpoint(endpoint, "docs"),
                Err(bad_endpoint()),
                "{endpoint}"
            );
        }
        assert_eq!(
            virtual_host_endpoint("https://s3.example.com", "evil.example/"),
            Err(bad_bucket())
        );
    }

    #[test]
    fn bucket_names_follow_s3_rules() {
        for good in ["docs", "my-bucket.1", "abc", &"a".repeat(63)] {
            assert!(bucket_ok(good), "{good}");
        }
        for bad in [
            "",
            "ab",
            "Docs",
            "-docs",
            "docs-",
            "a/b",
            "a b",
            &"a".repeat(64),
        ] {
            assert!(!bucket_ok(bad), "{bad}");
        }
    }
}
