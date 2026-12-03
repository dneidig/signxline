//! Builds the PDFs the tests use.
//!
//! Unit tests in `src/` include this file with `#[path]`, so it uses lopdf
//! only and never `signxline_pdf`. Each test binary uses a part of it.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use lopdf::encryption::crypt_filters::{Aes128CryptFilter, CryptFilter};
use lopdf::xref::XrefType;
use lopdf::{
    Dictionary, Document, EncryptionState, EncryptionVersion, Object, Permissions, Stream,
    dictionary,
};

/// One page. The default is a Letter page with a line of text in Helvetica.
#[derive(Clone)]
pub struct Page {
    /// `[x0, y0, x1, y1]` in user space, like `crop_box`.
    pub media_box: [f64; 4],
    pub crop_box: Option<[f64; 4]>,
    pub rotate: Option<i64>,
    /// The content stream, written uncompressed.
    pub content: Vec<u8>,
    /// The font resources: name and font dictionary.
    pub fonts: Vec<(String, Dictionary)>,
}

impl Default for Page {
    fn default() -> Self {
        Page {
            media_box: [0.0, 0.0, 612.0, 792.0],
            crop_box: None,
            rotate: None,
            content: b"BT /F1 12 Tf 72 720 Td (Hello) Tj ET".to_vec(),
            fonts: vec![("F1".to_string(), helvetica())],
        }
    }
}

/// The standard Helvetica, not embedded.
pub fn helvetica() -> Dictionary {
    dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    }
}

/// Builds a document with these pages in a flat page tree. It can be changed
/// before it is saved with [`save_classic`] or [`save_modern`]. The trailer has
/// an `/ID`, which encryption needs.
pub fn document(pages: &[Page]) -> Document {
    let mut doc = Document::with_version("1.7");
    let tree = doc.new_object_id();

    let mut kids: Vec<Object> = Vec::new();
    for page in pages {
        let mut fonts = Dictionary::new();
        for (name, font) in &page.fonts {
            let font = doc.add_object(font.clone());
            fonts.set(name.as_str(), font);
        }
        let content = doc.add_object(Stream::new(Dictionary::new(), page.content.clone()));
        let mut dict = dictionary! {
            "Type" => "Page",
            "Parent" => tree,
            "MediaBox" => numbers(&page.media_box),
            "Resources" => dictionary! { "Font" => fonts },
            "Contents" => content,
        };
        if let Some(crop_box) = &page.crop_box {
            dict.set("CropBox", numbers(crop_box));
        }
        if let Some(rotate) = page.rotate {
            dict.set("Rotate", rotate);
        }
        kids.push(doc.add_object(dict).into());
    }

    let root = dictionary! {
        "Type" => "Pages",
        "Count" => kids.len() as i64,
        "Kids" => kids,
    };
    doc.set_object(tree, root);
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    doc.trailer.set("Root", catalog);
    let id = Object::string_literal("signxline-test-1");
    doc.trailer.set("ID", vec![id.clone(), id]);
    doc
}

fn numbers(values: &[f64]) -> Vec<Object> {
    values.iter().map(|value| Object::from(*value)).collect()
}

/// Encrypts the document with 128-bit RC4 (`/V 2`).
pub fn encrypt(doc: &mut Document, owner_password: &str, user_password: &str) {
    let state = EncryptionState::try_from(EncryptionVersion::V2 {
        document: doc,
        owner_password,
        user_password,
        key_length: 128,
        permissions: Permissions::all(),
    })
    .expect("encryption state");
    doc.encrypt(&state).expect("encrypt");
}

/// Encrypts the document with 128-bit AES (`/V 4`), with the empty user
/// password. The crypt filter is called `StdCF`.
pub fn encrypt_aes(doc: &mut Document) {
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes128CryptFilter);
    let state = EncryptionState::try_from(EncryptionVersion::V4 {
        document: doc,
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: "owner",
        user_password: "",
        permissions: Permissions::all(),
    })
    .expect("encryption state");
    doc.encrypt(&state).expect("encrypt");
}

/// Saves with a classic cross-reference table.
pub fn save_classic(mut doc: Document) -> Vec<u8> {
    doc.reference_table.cross_reference_type = XrefType::CrossReferenceTable;
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).expect("save");
    bytes
}

/// Saves with object streams and a cross-reference stream. lopdf leaves out
/// the object streams when the document is encrypted.
pub fn save_modern(mut doc: Document) -> Vec<u8> {
    let mut bytes = Vec::new();
    doc.save_modern(&mut bytes).expect("save");
    bytes
}
