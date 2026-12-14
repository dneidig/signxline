use signxline_core::{
    AccountId, CryptoError, KeyRing, MasterKey, Secret, UserId, WrappedKey, open, seal, unwrap_key,
    wrap_key,
};

const KEY_A: [u8; 32] = [7u8; 32];
const KEY_B: [u8; 32] = [9u8; 32];

#[test]
fn seal_open_roundtrip() {
    let k = [7u8; 32];
    assert_eq!(open(&k, b"a", &seal(&k, b"a", b"hi")).unwrap(), b"hi");
}

#[test]
fn wrong_aad_fails() {
    let k = [7u8; 32];
    assert!(matches!(
        open(&k, b"b", &seal(&k, b"a", b"hi")),
        Err(CryptoError::AuthFailed)
    ));
}

#[test]
fn flipped_byte_fails() {
    let k = [7u8; 32];
    let mut sealed = seal(&k, b"a", b"hello world");
    sealed[20] ^= 0x01;
    assert!(matches!(
        open(&k, b"a", &sealed),
        Err(CryptoError::AuthFailed)
    ));
}

#[test]
fn short_input_is_malformed() {
    assert!(matches!(
        open(&[0; 32], b"", &[0; 10]),
        Err(CryptoError::Malformed)
    ));
}

#[test]
fn unwrap_with_other_master_reports_ids() {
    let a = KeyRing::new(MasterKey::from_base64(&MasterKey::generate().to_base64()).unwrap());
    let b = KeyRing::new(MasterKey::generate());
    assert_ne!(a.master_id(), b.master_id());
    let (_, w) = a.new_account_key();
    assert_eq!(
        b.account_key(&w),
        Err(CryptoError::WrongKey {
            expected: a.master_id(),
            found: b.master_id(),
        })
    );
}

#[test]
fn master_key_base64_must_be_32_bytes() {
    assert!(MasterKey::from_base64("AAAA").is_err());
}

#[test]
fn master_key_debug_hides_bytes() {
    let m = MasterKey::generate();
    assert_eq!(format!("{m:?}"), format!("MasterKey({})", m.id()));
}

#[test]
fn ids_roundtrip_lowercase() {
    let id: AccountId = "9F3C2A10-0000-4000-8000-00000000000A".parse().unwrap();
    assert_eq!(id.to_string(), "9f3c2a10-0000-4000-8000-00000000000a");
}

#[test]
fn secret_debug_redacts() {
    assert_eq!(format!("{:?}", Secret("pw".into())), "Secret(***)");
}

#[test]
fn seal_output_layout() {
    use aes_gcm::aead::{Aead, Nonce, Payload};
    use aes_gcm::{Aes256Gcm, Key, KeyInit};

    let sealed = seal(&KEY_A, b"aad", b"hello");
    assert_eq!(sealed.len(), 12 + 5 + 16);
    // Decrypt without `open`: the first 12 bytes are the nonce, the rest is
    // the ciphertext followed by the tag.
    let nonce: [u8; 12] = sealed[..12].try_into().unwrap();
    let plain = Aes256Gcm::new(&Key::<Aes256Gcm>::from(KEY_A))
        .decrypt(
            &Nonce::<Aes256Gcm>::from(nonce),
            Payload {
                msg: &sealed[12..],
                aad: b"aad",
            },
        )
        .unwrap();
    assert_eq!(plain, b"hello");
}

#[test]
fn seal_uses_fresh_nonce() {
    assert_ne!(seal(&KEY_A, b"a", b"same"), seal(&KEY_A, b"a", b"same"));
}

#[test]
fn open_with_other_key_fails() {
    let sealed = seal(&KEY_A, b"a", b"hi");
    assert_eq!(open(&KEY_B, b"a", &sealed), Err(CryptoError::AuthFailed));
}

#[test]
fn truncated_sealed_fails() {
    assert_eq!(open(&KEY_A, b"", &[0u8; 27]), Err(CryptoError::Malformed));
    assert_eq!(open(&KEY_A, b"", &[0u8; 28]), Err(CryptoError::AuthFailed));
}

#[test]
fn wrap_unwrap_roundtrip() {
    let key = [3u8; 32];
    let w = wrap_key(&KEY_A, "kek-a", &key);
    assert_eq!(w.kek_id, "kek-a");
    assert_eq!(unwrap_key(&KEY_A, "kek-a", &w), Ok(key));
}

#[test]
fn wrapped_key_ciphertext_is_48_bytes() {
    let w = wrap_key(&KEY_A, "kek-a", &[3u8; 32]);
    assert_eq!(w.ciphertext.len(), 48);
}

#[test]
fn unwrap_same_id_other_key_fails() {
    let w = wrap_key(&KEY_A, "x", &[3u8; 32]);
    assert_eq!(unwrap_key(&KEY_B, "x", &w), Err(CryptoError::AuthFailed));
}

#[test]
fn unwrap_relabelled_kek_id_fails() {
    let mut w = wrap_key(&KEY_A, "x", &[3u8; 32]);
    w.kek_id = "y".to_string();
    assert_eq!(unwrap_key(&KEY_A, "y", &w), Err(CryptoError::AuthFailed));
}

#[test]
fn unwrap_tampered_ciphertext_fails() {
    let mut w = wrap_key(&KEY_A, "x", &[3u8; 32]);
    w.ciphertext[0] ^= 0x01;
    assert_eq!(unwrap_key(&KEY_A, "x", &w), Err(CryptoError::AuthFailed));
}

#[test]
fn keyring_roundtrip() {
    let ring = KeyRing::new(MasterKey::generate());
    let (key, w) = ring.new_account_key();
    assert_eq!(w.kek_id, ring.master_id());
    assert_eq!(ring.account_key(&w), Ok(key));
}

#[test]
fn master_key_base64_roundtrip() {
    let m = MasterKey::generate();
    let b64 = m.to_base64();
    let back = MasterKey::from_base64(&b64).unwrap();
    assert_eq!(back.to_base64(), b64);
    assert_eq!(back.id(), m.id());
}

#[test]
fn master_key_id_is_16_lower_hex() {
    let id = MasterKey::generate().id();
    assert_eq!(id.len(), 16);
    assert!(
        id.chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    );
}

#[test]
fn master_key_rejects_33_bytes() {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    let b64 = STANDARD.encode([1u8; 33]);
    assert_eq!(
        MasterKey::from_base64(&b64).unwrap_err(),
        CryptoError::Malformed
    );
    assert_eq!(
        MasterKey::from_base64("not base64!").unwrap_err(),
        CryptoError::Malformed
    );
}

#[test]
fn wrapped_key_serde_roundtrip() {
    let w = wrap_key(&KEY_A, "kek-a", &[3u8; 32]);
    let json = serde_json::to_string(&w).unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["kek_id"], "kek-a");
    assert_eq!(value["nonce"].as_str().unwrap().len(), 16);
    assert!(value["ciphertext"].is_string());
    let back: WrappedKey = serde_json::from_str(&json).unwrap();
    assert_eq!(back, w);
}

#[test]
fn wrapped_key_rejects_short_nonce() {
    // "AAAAAAAAAAAAAAA=" decodes to 11 bytes.
    let json = r#"{"kek_id":"k","nonce":"AAAAAAAAAAAAAAA=","ciphertext":"AAAA"}"#;
    assert!(serde_json::from_str::<WrappedKey>(json).is_err());
}

#[test]
fn ids_serialise_as_strings() {
    let id: UserId = "9f3c2a10-0000-4000-8000-00000000000a".parse().unwrap();
    assert_eq!(
        serde_json::to_string(&id).unwrap(),
        "\"9f3c2a10-0000-4000-8000-00000000000a\""
    );
    let upper: UserId = serde_json::from_str("\"9F3C2A10-0000-4000-8000-00000000000A\"").unwrap();
    assert_eq!(upper, id);
    for bad in [
        "9f3c2a1000004000800000000000000a",
        "{9f3c2a10-0000-4000-8000-00000000000a}",
        "urn:uuid:9f3c2a10-0000-4000-8000-00000000000a",
    ] {
        assert!(bad.parse::<UserId>().is_err(), "parse accepted {bad}");
        let quoted = format!("\"{bad}\"");
        assert!(
            serde_json::from_str::<UserId>(&quoted).is_err(),
            "serde accepted {bad}"
        );
    }
}

#[test]
fn ids_reject_bad_36_byte_inputs() {
    for bad in [
        // A hyphen in the wrong place.
        "9f3c2a100-000-4000-8000-00000000000a",
        // Hyphens in place, one letter that is not hex.
        "9f3c2a10-0000-4000-8000-00000000000g",
        // Hyphens in place, a two-byte letter at the end.
        "9f3c2a10-0000-4000-8000-0000000000\u{e9}",
        // Eighteen two-byte letters.
        "\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}",
    ] {
        assert_eq!(bad.len(), 36, "test input {bad} is not 36 bytes");
        assert!(bad.parse::<UserId>().is_err(), "parse accepted {bad}");
        let quoted = format!("\"{bad}\"");
        assert!(
            serde_json::from_str::<UserId>(&quoted).is_err(),
            "serde accepted {bad}"
        );
    }
    assert!("".parse::<UserId>().is_err());
}

#[test]
fn new_ids_are_v4() {
    assert_eq!(AccountId::new().0.get_version_num(), 4);
}

#[test]
fn secret_serde_is_transparent() {
    let s = Secret("pw".into());
    assert_eq!(serde_json::to_string(&s).unwrap(), "\"pw\"");
    let back: Secret = serde_json::from_str("\"pw\"").unwrap();
    assert_eq!(back.expose(), "pw");
}

#[test]
fn keyring_debug_hides_key() {
    let m = MasterKey::generate();
    let b64 = m.to_base64();
    let id = m.id();
    let ring = KeyRing::new(m);
    let shown = format!("{ring:?}");
    assert!(!shown.contains(&b64));
    assert!(shown.contains(&id));
}
