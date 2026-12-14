//! Encrypted blob storage: the disk backend in a temporary folder, and an
//! S3-compatible server in `roundtrip_s3`. That test is ignored by default;
//! to run it, set `SIGNXLINE_TEST_S3_ENDPOINT`, `SIGNXLINE_TEST_S3_BUCKET`,
//! `SIGNXLINE_TEST_S3_ACCESS_KEY_ID` and `SIGNXLINE_TEST_S3_SECRET_ACCESS_KEY`
//! and run `cargo test -p signxline-store --test blobs -- --ignored`.

use std::path::{Path, PathBuf};

use signxline_core::{AccountId, CryptoError, KeyRing, MasterKey, Secret};
use signxline_store::{Account, BlobConfig, BlobError, BlobMeta, Blobs};
use time::OffsetDateTime;

/// A plaintext long and distinctive enough to search for in the stored file.
const PLAINTEXT: &[u8] = b"signxline test plaintext: 0123456789 abcdefghij ABCDEFGHIJ";

/// Two key rings over the same fresh, throwaway master key: one for the
/// blob storage, one to make accounts with.
fn rings() -> (KeyRing, KeyRing) {
    let b64 = MasterKey::generate().to_base64();
    let a = MasterKey::from_base64(&b64).expect("decode master key");
    let b = MasterKey::from_base64(&b64).expect("decode master key");
    (KeyRing::new(a), KeyRing::new(b))
}

/// A new account whose key is wrapped under `ring`'s master key.
fn account(ring: &KeyRing, name: &str) -> Account {
    let (_, wrapped_key) = ring.new_account_key();
    Account {
        id: AccountId::new(),
        name: name.to_owned(),
        wrapped_key,
        settings: serde_json::json!({}),
        created_at: OffsetDateTime::now_utc(),
    }
}

/// Blob storage on the disk folder `dir`, and a key ring for accounts.
fn disk_blobs(dir: &Path) -> (Blobs, KeyRing) {
    let (for_blobs, for_accounts) = rings();
    let cfg = BlobConfig::Disk {
        path: dir.to_path_buf(),
    };
    let blobs = Blobs::new(&cfg, for_blobs).expect("open disk blobs");
    (blobs, for_accounts)
}

/// Where the disk backend keeps the blob `meta` describes.
fn stored_file(dir: &Path, meta: &BlobMeta) -> PathBuf {
    dir.join(meta.account_id.to_string())
        .join(meta.id.to_string())
}

#[tokio::test]
async fn roundtrip_disk() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, ring) = disk_blobs(dir.path());
    let acct = account(&ring, "Roundtrip");

    let meta = blobs
        .put(&acct, "application/pdf", PLAINTEXT)
        .await
        .expect("put");
    assert_eq!(meta.account_id, acct.id);
    assert_eq!(meta.size, PLAINTEXT.len() as u64);
    assert_eq!(meta.content_type, "application/pdf");
    assert_eq!(meta.storage_key, format!("{}/{}", acct.id, meta.id));
    let expected: [u8; 32] = {
        use sha2::Digest;
        let mut out = [0u8; 32];
        out.copy_from_slice(&sha2::Sha256::digest(PLAINTEXT));
        out
    };
    assert_eq!(meta.sha256, expected);

    let got = blobs.get(&acct, &meta).await.expect("get");
    assert_eq!(got, PLAINTEXT);

    let on_disk = std::fs::read(stored_file(dir.path(), &meta)).expect("read stored file");
    assert!(
        !on_disk.windows(PLAINTEXT.len()).any(|w| w == PLAINTEXT),
        "the stored file must not hold the plaintext"
    );
}

#[tokio::test]
async fn tampered_blob_fails() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, ring) = disk_blobs(dir.path());
    let acct = account(&ring, "Tampered");
    let meta = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put");

    let file = stored_file(dir.path(), &meta);
    let mut bytes = std::fs::read(&file).expect("read stored file");
    // Past the 12-byte nonce: a byte of the ciphertext body.
    bytes[20] ^= 0x01;
    std::fs::write(&file, &bytes).expect("write stored file");

    assert_eq!(
        blobs.get(&acct, &meta).await,
        Err(BlobError::Crypto(CryptoError::AuthFailed))
    );
}

#[tokio::test]
async fn swapped_blob_fails() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, ring) = disk_blobs(dir.path());
    let acct = account(&ring, "Swapped");
    let a = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put A");
    let b = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put B");

    std::fs::copy(stored_file(dir.path(), &a), stored_file(dir.path(), &b)).expect("copy A over B");

    assert_eq!(
        blobs.get(&acct, &b).await,
        Err(BlobError::Crypto(CryptoError::AuthFailed))
    );
}

#[tokio::test]
async fn other_account_cannot_read() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, ring) = disk_blobs(dir.path());
    let first = account(&ring, "First");
    let second = account(&ring, "Second");
    let meta = blobs
        .put(&first, "text/plain", PLAINTEXT)
        .await
        .expect("put");

    assert_eq!(
        blobs.get(&second, &meta).await,
        Err(BlobError::Crypto(CryptoError::AuthFailed)),
        "another account must not read the blob"
    );
}

/// Puts a blob for a new account, then cuts its stored file down to `len` bytes
/// (`None`: by its last byte) and returns what `get` gives.
async fn get_after_truncating(len: Option<usize>) -> Result<Vec<u8>, BlobError> {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, ring) = disk_blobs(dir.path());
    let acct = account(&ring, "Truncated");
    let meta = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put");

    let file = stored_file(dir.path(), &meta);
    let mut bytes = std::fs::read(&file).expect("read stored file");
    let keep = len.unwrap_or(bytes.len() - 1);
    bytes.truncate(keep);
    std::fs::write(&file, &bytes).expect("write stored file");

    blobs.get(&acct, &meta).await
}

#[tokio::test]
async fn truncated_short_blob_fails() {
    assert_eq!(
        get_after_truncating(Some(10)).await,
        Err(BlobError::Crypto(CryptoError::Malformed))
    );
}

#[tokio::test]
async fn truncated_blob_fails() {
    assert_eq!(
        get_after_truncating(None).await,
        Err(BlobError::Crypto(CryptoError::AuthFailed))
    );
}

#[tokio::test]
async fn empty_blob_fails() {
    assert_eq!(
        get_after_truncating(Some(0)).await,
        Err(BlobError::Crypto(CryptoError::Malformed))
    );
}

#[tokio::test]
async fn storage_key_pointing_elsewhere_fails() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, ring) = disk_blobs(dir.path());
    let acct = account(&ring, "Elsewhere");
    let a = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put A");
    let mut b = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put B");

    b.storage_key = a.storage_key.clone();

    assert_eq!(blobs.get(&acct, &b).await, Err(BlobError::Integrity));
    assert_eq!(blobs.delete(&b).await, Err(BlobError::Integrity));
    assert_eq!(
        blobs.get(&acct, &a).await.expect("A is untouched"),
        PLAINTEXT
    );
}

#[tokio::test]
async fn swapped_data_key_fails() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, ring) = disk_blobs(dir.path());
    let acct = account(&ring, "Swapped key");
    let a = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put A");
    let mut b = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put B");

    b.wrapped_dek = a.wrapped_dek.clone();

    assert_eq!(
        blobs.get(&acct, &b).await,
        Err(BlobError::Crypto(CryptoError::AuthFailed))
    );
}

#[tokio::test]
async fn cross_account_file_copy_fails() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, ring) = disk_blobs(dir.path());
    let first = account(&ring, "First");
    let second = account(&ring, "Second");
    let a = blobs
        .put(&first, "text/plain", PLAINTEXT)
        .await
        .expect("put A");
    let b = blobs
        .put(&second, "text/plain", PLAINTEXT)
        .await
        .expect("put B");

    std::fs::copy(stored_file(dir.path(), &a), stored_file(dir.path(), &b)).expect("copy A over B");

    assert_eq!(
        blobs.get(&second, &b).await,
        Err(BlobError::Crypto(CryptoError::AuthFailed))
    );
}

#[test]
fn debug_redacts_credentials() {
    let cfg = BlobConfig::S3 {
        bucket: "docs".to_owned(),
        endpoint: Some("https://s3.example.com".to_owned()),
        region: "us-east-1".to_owned(),
        access_key_id: "AKIDTESTONLY123".to_owned(),
        secret_access_key: Secret("secret-test-only-456".to_owned()),
        path_style: false,
    };
    let text = format!("{cfg:?}");
    assert!(!text.contains("AKIDTESTONLY123"), "key id shown: {text}");
    assert!(!text.contains("secret-test-only-456"), "secret shown");
}

#[test]
fn endpoint_without_scheme_is_refused() {
    let (for_blobs, _) = rings();
    let cfg = BlobConfig::S3 {
        bucket: "docs".to_owned(),
        endpoint: Some("s3.example.com".to_owned()),
        region: "us-east-1".to_owned(),
        access_key_id: "AKIDTESTONLY123".to_owned(),
        secret_access_key: Secret("secret-test-only-456".to_owned()),
        path_style: false,
    };
    assert!(matches!(
        Blobs::new(&cfg, for_blobs),
        Err(BlobError::Backend(_))
    ));
}

#[tokio::test]
async fn missing_blob_not_found() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, ring) = disk_blobs(dir.path());
    let acct = account(&ring, "Missing");
    let meta = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put");

    std::fs::remove_file(stored_file(dir.path(), &meta)).expect("remove stored file");

    assert_eq!(blobs.get(&acct, &meta).await, Err(BlobError::NotFound));
    assert_eq!(blobs.delete(&meta).await, Ok(()), "delete is idempotent");
}

#[tokio::test]
async fn integrity_mismatch_fails() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, ring) = disk_blobs(dir.path());
    let acct = account(&ring, "Integrity");
    let meta = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put");

    let mut altered = meta.clone();
    altered.sha256[0] ^= 0x01;

    assert_eq!(blobs.get(&acct, &altered).await, Err(BlobError::Integrity));
}

#[tokio::test]
async fn ping_disk() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let (blobs, _) = disk_blobs(dir.path());

    blobs.ping().await.expect("ping");

    let health = dir.path().join("_health");
    if health.exists() {
        let left = std::fs::read_dir(&health).expect("read _health").count();
        assert_eq!(left, 0, "ping must leave no file under _health");
    }
}

/// A required setting of the S3 test; panics when it is unset or empty.
fn s3_var(name: &str) -> String {
    match std::env::var(name) {
        Ok(value) if !value.is_empty() => value,
        _ => panic!("roundtrip_s3 needs {name}; see the doc comment of this file"),
    }
}

#[tokio::test]
#[ignore = "needs an S3 server; set SIGNXLINE_TEST_S3_* and run with --ignored"]
async fn roundtrip_s3() {
    let endpoint = s3_var("SIGNXLINE_TEST_S3_ENDPOINT");
    let (for_blobs, ring) = rings();
    let cfg = BlobConfig::S3 {
        bucket: s3_var("SIGNXLINE_TEST_S3_BUCKET"),
        endpoint: Some(endpoint),
        region: "us-east-1".to_owned(),
        access_key_id: s3_var("SIGNXLINE_TEST_S3_ACCESS_KEY_ID"),
        secret_access_key: Secret(s3_var("SIGNXLINE_TEST_S3_SECRET_ACCESS_KEY")),
        path_style: true,
    };
    let blobs = Blobs::new(&cfg, for_blobs).expect("open S3 blobs");
    let acct = account(&ring, "S3");

    let meta = blobs
        .put(&acct, "text/plain", PLAINTEXT)
        .await
        .expect("put");
    assert_eq!(blobs.get(&acct, &meta).await.expect("get"), PLAINTEXT);

    blobs.ping().await.expect("ping");

    blobs.delete(&meta).await.expect("delete");
    assert_eq!(blobs.get(&acct, &meta).await, Err(BlobError::NotFound));
}
