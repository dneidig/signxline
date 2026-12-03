//! The PDF engine of signxline.
//!
//! hayro does all the reading, and lopdf is used only to write files. Neither
//! crate's types are part of the public API. This crate depends on no other
//! signxline crate.
//!
//! A panic in a dependency is returned as [`PdfError::Internal`]. Stack
//! overflow, memory exhaustion and endless loops can't be caught, so untrusted
//! files belong in a separate process. The panic hook still runs before a
//! panic is caught, and its message can quote the document: a program that
//! logs stderr should set a hook that prints no message.
#![forbid(unsafe_code)]

mod anchor;
mod ascent;
mod document;
mod error;
mod form;
mod geometry;
mod render;
mod rewrite;
mod text;

/// The PDF builder of the integration tests, for the unit tests.
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

/// Compiles the example in the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub use anchor::{AnchorMatch, AnchorQuery};
pub use document::Document;
pub use error::PdfError;
pub use form::{ChoiceOption, FieldKind, FormField};
pub use geometry::{PageInfo, Point, Rect};
pub use render::{PageImage, RenderSize};
pub use text::{Glyph, PageText};
