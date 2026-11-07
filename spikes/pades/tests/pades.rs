use cms::content_info::ContentInfo;
use cms::signed_data::SignedData;
use der::{Decode, Encode};
use pades::{SealError, seal, test_ca_and_seal_key};
use sha2::{Digest, Sha256};

const PLACEHOLDER: usize = 16384;

fn fixture() -> Vec<u8> {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../.cache/code-examples-node/demo_documents/World_Wide_Corp_lorem.pdf");
    std::fs::read(p).expect("run spikes/fetch-fixtures.sh first")
}

fn sealed() -> Vec<u8> {
    let (_, k) = test_ca_and_seal_key();
    seal(&fixture(), &k, PLACEHOLDER).expect("seal")
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

fn byte_range(pdf: &[u8]) -> [usize; 4] {
    let at = find(pdf, b"/ByteRange").expect("/ByteRange");
    let open = at + pdf[at..].iter().position(|&b| b == b'[').unwrap();
    let close = open + pdf[open..].iter().position(|&b| b == b']').unwrap();
    let s = std::str::from_utf8(&pdf[open + 1..close]).unwrap();
    let v: Vec<usize> = s.split_whitespace().map(|n| n.parse().unwrap()).collect();
    [v[0], v[1], v[2], v[3]]
}

fn signed_data(pdf: &[u8]) -> SignedData {
    let [_, a, b, _] = byte_range(pdf);
    let hex = &pdf[a + 1..b - 1];
    let bytes: Vec<u8> = hex
        .chunks(2)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap())
        .collect();
    // trailing zero padding after the DER blob is allowed (ISO 32000-2 12.8.1)
    let ci = ContentInfo::from_der(&bytes[..der_len(&bytes)]).expect("ContentInfo");
    ci.content.decode_as::<SignedData>().expect("SignedData")
}

/// Total length of the outer DER TLV.
fn der_len(b: &[u8]) -> usize {
    let l = b[1];
    if l < 0x80 {
        2 + l as usize
    } else {
        let n = (l & 0x7f) as usize;
        let mut len = 0usize;
        for &x in &b[2..2 + n] {
            len = (len << 8) | x as usize;
        }
        2 + n + len
    }
}

#[test]
fn byte_range_covers_all_but_contents() {
    let pdf = sealed();
    let [z, a, b, c] = byte_range(&pdf);
    assert_eq!(z, 0);
    let gap = b - a;
    assert_eq!(gap, 2 * PLACEHOLDER + 2, "gap is `<` + hex + `>`");
    assert_eq!(b + c, pdf.len());
    assert_eq!(pdf[a], b'<');
    assert_eq!(pdf[b - 1], b'>');
    // the original is an exact prefix (incremental update)
    let orig = fixture();
    assert_eq!(&pdf[..orig.len()], &orig[..]);
}

#[test]
fn cms_digest_matches_byte_range() {
    let pdf = sealed();
    let [z, a, b, c] = byte_range(&pdf);
    let mut h = Sha256::new();
    h.update(&pdf[z..z + a]);
    h.update(&pdf[b..b + c]);
    let digest = h.finalize();
    let sd = signed_data(&pdf);
    assert!(sd.encap_content_info.econtent.is_none(), "detached");
    let si = sd.signer_infos.0.get(0).unwrap();
    let attrs = si.signed_attrs.as_ref().unwrap();
    let md = attrs.iter().find(|a| a.oid == const_oid::db::rfc5911::ID_MESSAGE_DIGEST).expect("messageDigest");
    let v = md.values.get(0).unwrap();
    let os = der::asn1::OctetString::from_der(&v.to_der().unwrap()).unwrap();
    assert_eq!(os.as_bytes(), &digest[..]);
    assert!(attrs.iter().all(|a| a.oid != const_oid::db::rfc5911::ID_SIGNING_TIME), "no signingTime in PAdES B-B");
}

#[test]
fn has_signing_certificate_v2() {
    let sd = signed_data(&sealed());
    let si = sd.signer_infos.0.get(0).unwrap();
    let oid = der::asn1::ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.16.2.47");
    assert!(si.signed_attrs.as_ref().unwrap().iter().any(|a| a.oid == oid));
}

#[test]
fn subfilter_is_etsi_cades_detached() {
    let pdf = sealed();
    assert!(find(&pdf, b"/SubFilter /ETSI.CAdES.detached").is_some() || find(&pdf, b"/SubFilter/ETSI.CAdES.detached").is_some());
    assert!(find(&pdf, b"/Filter /Adobe.PPKLite").is_some() || find(&pdf, b"/Filter/Adobe.PPKLite").is_some());
}

#[test]
fn placeholder_too_small_is_error() {
    let (_, k) = test_ca_and_seal_key();
    let pdf = fixture();
    match seal(&pdf, &k, 64) {
        Err(SealError::PlaceholderTooSmall { needed, have }) => {
            assert_eq!(have, 64);
            assert!(needed > 64);
        }
        other => panic!("expected PlaceholderTooSmall, got {:?}", other.map(|v| v.len())),
    }
}
