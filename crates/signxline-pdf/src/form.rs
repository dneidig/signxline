//! Reads AcroForm fields, and finds signatures. No field may be missing without
//! an error because something before it in a list is damaged.

use std::collections::HashMap;
use std::fmt;

use hayro_syntax::Pdf;
use hayro_syntax::object::{self, Array, Dict, FromBytes, MaybeRef, Name, ObjRef, Object};
use hayro_syntax::xref::XRef;

use crate::geometry::Frame;
use crate::{PdfError, Point, Rect};

/// How many parents of a widget are looked at.
const MAX_PARENTS: usize = 32;

/// What an option or a selected choice counts against the text limit, besides
/// its text. A list of empty ones takes memory too.
const ITEM_BYTES: usize = 16;

/// A form field at one of its places. A field that is shown several times, such
/// as a radio group, has one entry for each.
#[derive(Clone, PartialEq)]
pub struct FormField {
    /// The names of the field and its parents from the outermost one, joined
    /// with ".". Empty if none of them has a name.
    pub name: String,
    pub tooltip: Option<String>,
    pub kind: FieldKind,
    /// Starts at 1.
    pub page: u32,
    pub bounds: Rect,
    /// For a check box or a radio button, the name of the state that is on.
    /// Selected choices are export values, joined with newlines.
    pub value: Option<String>,
    /// Like `value`.
    pub default_value: Option<String>,
    pub read_only: bool,
    pub required: bool,
    /// Not shown on the screen.
    pub hidden: bool,
}

/// The type of a form field, and what only that type has.
#[derive(Clone, PartialEq)]
pub enum FieldKind {
    Text {
        multiline: bool,
        max_length: Option<u32>,
    },
    CheckBox {
        /// The name of the state in which the box is ticked. Empty if the
        /// document doesn't say.
        on_state: String,
        checked: bool,
    },
    Radio {
        /// Tells the buttons of a group apart. Empty if the document doesn't
        /// say.
        on_state: String,
        checked: bool,
    },
    Choice {
        options: Vec<ChoiceOption>,
        combo: bool,
        multi_select: bool,
    },
    PushButton,
    Signature {
        signed: bool,
    },
}

/// An entry of a choice field.
#[derive(Clone, PartialEq, Eq)]
pub struct ChoiceOption {
    /// What the field's value is when this is selected.
    pub export: String,
    /// What is shown.
    pub display: String,
}

/// Leaves out all text, so that what someone typed can't end up in a log.
impl fmt::Debug for FormField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FormField")
            .field("kind", &self.kind)
            .field("page", &self.page)
            .field("bounds", &self.bounds)
            .field("read_only", &self.read_only)
            .field("required", &self.required)
            .field("hidden", &self.hidden)
            .finish_non_exhaustive()
    }
}

/// Leaves out the names of the states, and shows only how many options there
/// are.
impl fmt::Debug for FieldKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FieldKind::Text {
                multiline,
                max_length,
            } => f
                .debug_struct("Text")
                .field("multiline", multiline)
                .field("max_length", max_length)
                .finish(),
            FieldKind::CheckBox { checked, .. } => f
                .debug_struct("CheckBox")
                .field("checked", checked)
                .finish_non_exhaustive(),
            FieldKind::Radio { checked, .. } => f
                .debug_struct("Radio")
                .field("checked", checked)
                .finish_non_exhaustive(),
            FieldKind::Choice {
                options,
                combo,
                multi_select,
            } => f
                .debug_struct("Choice")
                .field("options", &options.len())
                .field("combo", combo)
                .field("multi_select", multi_select)
                .finish(),
            FieldKind::PushButton => f.write_str("PushButton"),
            FieldKind::Signature { signed } => {
                f.debug_struct("Signature").field("signed", signed).finish()
            }
        }
    }
}

/// Leaves out the text.
impl fmt::Debug for ChoiceOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChoiceOption").finish_non_exhaustive()
    }
}

/// What may be read from the form of one document. The limits don't bound the
/// memory: a stream is decoded in full before its text is counted, and a small
/// one can decode to far more than a limit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) widgets: usize,
    /// All text in UTF-8. Text that several fields inherit counts for each.
    pub(crate) text_bytes: usize,
    /// The bytes of the lists that are read, as they are in the file. A list
    /// that is read several times counts each time.
    pub(crate) list_bytes: usize,
    /// About how many bytes are parsed for the objects that are read: the
    /// annotations, their parents, their entries and what list items refer to.
    /// hayro parses an object again for each use, so one that many widgets or
    /// lists refer to counts each time. Only a dictionary that is referred to
    /// as a parent is kept and counts once, but its entries count for each widget.
    /// What can't be read doesn't count, because hayro doesn't say how long it is.
    /// Nor does what hayro looks up by itself.
    pub(crate) object_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            widgets: 100_000,
            text_bytes: 16 * 1024 * 1024,
            list_bytes: 64 * 1024 * 1024,
            object_bytes: 128 * 1024 * 1024,
        }
    }
}

/// Returns the fields in page order, and on a page in the order of its
/// annotations, or `TooComplex` when there is more than the limits allow. The
/// result is never cut short.
pub(crate) fn read(pdf: &Pdf, limits: Limits) -> Result<Vec<FormField>, PdfError> {
    let mut reader = Reader {
        left: limits,
        tree: FieldTree::new(pdf, limits.object_bytes),
    };
    let mut fields = Vec::new();
    for (number, page) in (1..).zip(pdf.pages().iter()) {
        let Some(annotations) = annotations(reader.tree.xref, page.raw())? else {
            continue;
        };
        // Before the walk, which also passes over what isn't a widget.
        reader.check_list(&annotations)?;
        let frame = Frame::new(page)?;
        for item in annotations.raw_iter() {
            let Some((id, widget)) = reader.tree.widget(item)? else {
                continue;
            };
            let widgets = reader.left.widgets.checked_sub(1);
            reader.left.widgets = widgets.ok_or(PdfError::TooComplex)?;
            let chain = reader.tree.chain(id, widget)?;
            fields.extend(reader.field(&chain, number, frame)?);
        }
    }
    Ok(fields)
}

/// The annotations of a page. No entry, `null` and a reference to an object
/// that doesn't exist or is `null` mean none (ISO 32000-2, 7.3.10). Anything
/// else that isn't an array is an error, or the fields of the page would be
/// lost without one, or stay in a file that is written without them. A
/// reference to an object that can't be read means none too: hayro returns the
/// same for it as for a missing one.
pub(crate) fn annotations<'a>(
    xref: &'a XRef,
    page: &Dict<'a>,
) -> Result<Option<Array<'a>>, PdfError> {
    if !page.contains_key("Annots") {
        return Ok(None);
    }
    let entry = page.get_raw::<Object<'a>>("Annots");
    let value = match entry.ok_or(PdfError::Malformed)? {
        MaybeRef::Ref(id) => xref.get::<Object<'a>>(id.into()),
        MaybeRef::NotRef(object) => Some(object),
    };
    match value {
        None | Some(Object::Null(_)) => Ok(None),
        Some(Object::Array(annotations)) => Ok(Some(annotations)),
        Some(_) => Err(PdfError::Malformed),
    }
}

/// Whether any object of the file is a signature. The tree of fields isn't
/// followed: it can be damaged or lack the field, and a missed signature would
/// be broken without a warning. A signature that nothing refers to any more
/// counts too.
pub(crate) fn has_signatures(pdf: &Pdf) -> bool {
    // hayro repairs its list of objects when it meets a wrong offset, but the
    // running scan still uses the old list. So what the repair found is only
    // seen by a second scan.
    let scan = || pdf.objects().into_iter().any(holds_signature);
    scan() || scan()
}

/// Looks at an object and at everything written directly inside it.
fn holds_signature(object: Object<'_>) -> bool {
    let mut pending = vec![object];
    while let Some(object) = pending.pop() {
        let dict = match object {
            Object::Dict(dict) => dict,
            Object::Stream(stream) => stream.dict().clone(),
            Object::Array(array) => {
                pending.extend(array.raw_iter().filter_map(direct));
                continue;
            }
            _ => continue,
        };
        if is_signature(&dict) || is_signed_field(&dict) {
            return true;
        }
        pending.extend(dict.entries().filter_map(|(_, value)| direct(value)));
    }
    false
}

fn direct(item: MaybeRef<Object<'_>>) -> Option<Object<'_>> {
    match item {
        MaybeRef::NotRef(object) => Some(object),
        MaybeRef::Ref(_) => None,
    }
}

/// `/Type` is optional in a signature, and `/ByteRange` is in all but very old
/// ones.
fn is_signature(dict: &Dict<'_>) -> bool {
    let has_type = matches!(
        own(dict, "Type"),
        Some(Object::Name(name)) if matches!(name.as_str(), "Sig" | "DocTimeStamp")
    );
    has_type || dict.contains_key("ByteRange")
}

/// Only a signature field has a dictionary as its value. The type isn't looked
/// at, because it can be inherited.
fn is_signed_field(dict: &Dict<'_>) -> bool {
    let is_field = ["FT", "T", "Kids", "Parent"]
        .iter()
        .any(|key| dict.contains_key(key));
    is_field && matches!(own(dict, "V"), Some(Object::Dict(_)))
}

/// The entry of a dictionary. `null` is the same as no entry.
fn own<'a>(dict: &Dict<'a>, key: &str) -> Option<Object<'a>> {
    let value = dict.get::<Object<'a>>(key);
    value.filter(|value| !matches!(value, Object::Null(_)))
}

/// The bits of a flags entry.
fn flags(value: Option<Object<'_>>) -> u32 {
    let number = value.and_then(Object::into_number);
    number.map_or(0, |number| number.as_i64() as u32)
}

/// Whether a bit is set. As in ISO 32000, the lowest one is bit 1.
fn has_bit(flags: u32, bit: u32) -> bool {
    flags & (1 << (bit - 1)) != 0
}

/// hayro ends an array without an error at an item that is damaged in certain
/// ways, and the items after it are lost. A copy with a mark at its end shows
/// whether the end is reached.
pub(crate) fn check_complete(array: &Array<'_>) -> Result<(), PdfError> {
    const MARK: &[u8] = b"SignxlineEnd";
    let copy = [b"[", array.data(), b"\n/", MARK, b"]"].concat();
    let copy = Array::from_bytes(&copy).ok_or(PdfError::Malformed)?;
    match copy.raw_iter().last() {
        Some(MaybeRef::NotRef(Object::Name(name))) if *name == *MARK => Ok(()),
        _ => Err(PdfError::Malformed),
    }
}

/// About how many bytes of this object are parsed to read it. The data of a
/// stream doesn't count here, though hayro searches it when its length is wrong.
/// It counts as text if it is used. Numbers and the like are nearly always too
/// short to count.
fn parsed_bytes(object: &Object<'_>) -> usize {
    match object {
        Object::Dict(dict) => dict.data().len(),
        Object::Array(array) => array.data().len(),
        Object::Stream(stream) => stream.dict().data().len(),
        Object::String(text) => text.as_bytes().len(),
        Object::Name(name) => name.len(),
        _ => 0,
    }
}

/// Reads the objects of the form, and follows widgets to their parents.
struct FieldTree<'a> {
    xref: &'a XRef,
    /// What is left of `Limits::object_bytes`.
    left: usize,
    /// Many widgets can share a parent with a long list of kids.
    parents: HashMap<ObjRef, Dict<'a>>,
}

impl<'a> FieldTree<'a> {
    fn new(pdf: &'a Pdf, object_bytes: usize) -> Self {
        FieldTree {
            xref: pdf.xref(),
            left: object_bytes,
            parents: HashMap::new(),
        }
    }

    fn charge(&mut self, bytes: usize) -> Result<(), PdfError> {
        self.left = self.left.checked_sub(bytes).ok_or(PdfError::TooComplex)?;
        Ok(())
    }

    /// An item of an array, with `None` for a reference that leads nowhere. An
    /// item that is written in the array counts with it.
    fn item(&mut self, item: MaybeRef<Object<'a>>) -> Result<Option<Object<'a>>, PdfError> {
        let id = match item {
            MaybeRef::Ref(id) => id,
            MaybeRef::NotRef(object) => return Ok(Some(object)),
        };
        let object = self.xref.get::<Object<'a>>(id.into());
        self.charge(object.as_ref().map_or(0, parsed_bytes))?;
        Ok(object)
    }

    /// The dictionary that a reference leads to. It is read as one and not as any
    /// object: hayro then also gives the dictionary of a damaged stream.
    fn dict(&mut self, id: ObjRef) -> Result<Option<Dict<'a>>, PdfError> {
        let dict = self.xref.get::<Dict<'a>>(id.into());
        self.charge(dict.as_ref().map_or(0, |dict| dict.data().len()))?;
        Ok(dict)
    }

    /// Like `dict`, but returns an object of another type too. Looking for one can
    /// still find a dictionary. If a wrong offset leads to another object that
    /// isn't one, hayro only notices the wrong number, and repairs its list of
    /// objects, when it reads any type of object. Later reads use the repaired list
    /// too, as after any other repair. It can hold an older version of an object
    /// that was updated in a stream.
    fn dict_or_other(&mut self, id: ObjRef) -> Result<Option<Object<'a>>, PdfError> {
        match self.dict(id)? {
            Some(dict) => Ok(Some(Object::Dict(dict))),
            None => self.item(MaybeRef::Ref(id)),
        }
    }

    /// Like `own`, for an entry that must be a dictionary. Like `dict_or_other`, it
    /// looks for any object when there is no dictionary.
    fn own_dict(&mut self, dict: &Dict<'a>, key: &str) -> Result<Option<Dict<'a>>, PdfError> {
        if let Some(entry) = dict.get::<Dict<'a>>(key) {
            self.charge(entry.data().len())?;
            return Ok(Some(entry));
        }
        Ok(match self.own(dict, key)? {
            Some(Object::Dict(entry)) => Some(entry),
            Some(Object::Stream(stream)) => Some(stream.dict().clone()),
            _ => None,
        })
    }

    /// The entry of a dictionary. One that is written in the dictionary is parsed
    /// each time too, so it counts like one that is referred to.
    fn own(&mut self, dict: &Dict<'a>, key: &str) -> Result<Option<Object<'a>>, PdfError> {
        let entry = own(dict, key);
        self.charge(entry.as_ref().map_or(0, parsed_bytes))?;
        Ok(entry)
    }

    /// The entry of the widget, or of the nearest parent that has one.
    fn inherited(&mut self, chain: &[Dict<'a>], key: &str) -> Result<Option<Object<'a>>, PdfError> {
        for field in chain {
            if let Some(value) = self.own(field, key)? {
                return Ok(Some(value));
            }
        }
        Ok(None)
    }

    /// Returns `None` for an item that isn't a widget. Another list is an error,
    /// or a widget in it would be missing without one. One that can't be read is
    /// passed over: hayro returns the same for it as for a missing object.
    fn widget(
        &mut self,
        item: MaybeRef<Object<'a>>,
    ) -> Result<Option<(Option<ObjRef>, Dict<'a>)>, PdfError> {
        let id = item.as_obj_ref();
        let object = match id {
            Some(id) => self.dict_or_other(id)?,
            None => self.item(item)?,
        };
        let widget = match object {
            Some(Object::Dict(dict)) => dict,
            Some(Object::Stream(stream)) if id.is_some() => stream.dict().clone(),
            // A stream can't be written in a list, and can hide items after it.
            Some(Object::Array(_) | Object::Stream(_)) => return Err(PdfError::Malformed),
            _ => return Ok(None),
        };
        // Read as any object, so that a wrong offset is noticed.
        let is_widget = matches!(
            self.own(&widget, "Subtype")?,
            Some(Object::Name(subtype)) if subtype.as_str() == "Widget"
        );
        Ok(is_widget.then_some((id, widget)))
    }

    /// The widget and its parents, nearest first. Ends at a cycle.
    fn chain(&mut self, id: Option<ObjRef>, widget: Dict<'a>) -> Result<Vec<Dict<'a>>, PdfError> {
        let mut seen: Vec<ObjRef> = id.into_iter().collect();
        let mut chain = vec![widget];
        while let Some(field) = chain.last()
            && chain.len() <= MAX_PARENTS
        {
            let parent = match field.get_ref("Parent") {
                Some(id) if seen.contains(&id) => None,
                Some(id) => {
                    seen.push(id);
                    self.parent(id)?
                }
                None => self.own_dict(field, "Parent")?,
            };
            let Some(parent) = parent else {
                break;
            };
            chain.push(parent);
        }
        Ok(chain)
    }

    /// One that isn't found is looked for again the next time, because hayro can
    /// have repaired its list of objects by then.
    fn parent(&mut self, id: ObjRef) -> Result<Option<Dict<'a>>, PdfError> {
        if let Some(parent) = self.parents.get(&id) {
            return Ok(Some(parent.clone()));
        }
        let parent = match self.dict_or_other(id)? {
            Some(Object::Dict(dict)) => dict,
            Some(Object::Stream(stream)) => stream.dict().clone(),
            _ => return Ok(None),
        };
        self.parents.insert(id, parent.clone());
        Ok(Some(parent))
    }

    /// The first state in the normal appearance of a button that isn't `Off`.
    fn first_on_state(&mut self, widget: &Dict<'a>) -> Result<Option<Vec<u8>>, PdfError> {
        let Some(appearance) = self.own_dict(widget, "AP")? else {
            return Ok(None);
        };
        match self.own(&appearance, "N")? {
            Some(Object::Dict(states)) => Ok(first_on_state(&states)),
            _ => Ok(None),
        }
    }
}

struct Reader<'a> {
    /// What is left of the document's limits.
    left: Limits,
    tree: FieldTree<'a>,
}

impl<'a> Reader<'a> {
    /// Returns `None` for a widget without a known type or a usable position.
    fn field(
        &mut self,
        chain: &[Dict<'a>],
        page: u32,
        frame: Frame,
    ) -> Result<Option<FormField>, PdfError> {
        let widget = &chain[0];
        let place = self.tree.own(widget, "Rect")?;
        if let Some(Object::Array(corners)) = &place {
            // `bounds` reads numbers only. Reading any object first makes hayro
            // notice a wrong offset.
            for item in corners.raw_iter().take(4) {
                self.tree.item(item)?;
            }
        }
        let Some(bounds) = place.and_then(|place| bounds(place, frame)) else {
            return Ok(None);
        };
        let Some(Object::Name(field_type)) = self.tree.inherited(chain, "FT")? else {
            return Ok(None);
        };
        let field_flags = flags(self.tree.inherited(chain, "Ff")?);
        let value = self.tree.inherited(chain, "V")?;
        let kind = match field_type.as_str() {
            "Tx" => FieldKind::Text {
                multiline: has_bit(field_flags, 13),
                max_length: self
                    .tree
                    .inherited(chain, "MaxLen")?
                    .and_then(Object::into_number)
                    .and_then(|length| u32::try_from(length.as_i64()).ok()),
            },
            "Btn" if has_bit(field_flags, 17) => FieldKind::PushButton,
            "Btn" => self.button(widget, has_bit(field_flags, 16), value.as_ref())?,
            "Ch" => FieldKind::Choice {
                options: {
                    let options = self.tree.inherited(chain, "Opt")?;
                    self.options(options)?
                },
                combo: has_bit(field_flags, 18),
                multi_select: has_bit(field_flags, 22),
            },
            "Sig" => FieldKind::Signature {
                signed: matches!(value, Some(Object::Dict(_))),
            },
            _ => return Ok(None),
        };
        let (value, default_value) = match kind {
            FieldKind::PushButton | FieldKind::Signature { .. } => (None, None),
            _ => {
                let value = self.value(value)?;
                let default_value = self.tree.inherited(chain, "DV")?;
                (value, self.value(default_value)?)
            }
        };
        let (name, tooltip) = self.name_and_tooltip(chain)?;
        let widget_flags = flags(self.tree.own(widget, "F")?);
        Ok(Some(FormField {
            name,
            tooltip,
            kind,
            page,
            bounds,
            value,
            default_value,
            read_only: has_bit(field_flags, 1),
            required: has_bit(field_flags, 2),
            // Hidden and NoView.
            hidden: has_bit(widget_flags, 2) || has_bit(widget_flags, 6),
        }))
    }

    /// A widget without a name is a part of the nearest parent that has one, so
    /// the tooltip is looked for up to there. A tooltip isn't inherited.
    fn name_and_tooltip(
        &mut self,
        chain: &[Dict<'a>],
    ) -> Result<(String, Option<String>), PdfError> {
        let mut tooltip = None;
        let mut parts = Vec::new();
        for field in chain {
            if parts.is_empty() && tooltip.is_none() {
                let text = self.tree.own(field, "TU")?;
                tooltip = self.text(text)?;
            }
            let part = self.tree.own(field, "T")?;
            let part = self.text(part)?;
            if let Some(part) = part.filter(|part| !part.is_empty()) {
                if !parts.is_empty() {
                    self.charge(1)?;
                }
                parts.push(part);
            }
        }
        parts.reverse();
        Ok((parts.join("."), tooltip))
    }

    /// A check box or a radio button. A missing `/AS` is replaced by the
    /// field's value.
    fn button(
        &mut self,
        widget: &Dict<'a>,
        radio: bool,
        value: Option<&Object<'a>>,
    ) -> Result<FieldKind, PdfError> {
        let shown = self.tree.own(widget, "AS")?;
        let shown = shown.as_ref().and_then(state);
        let value = value.and_then(state);
        let is_on = |state: &&[u8]| **state != *b"Off";
        let on_state = self.tree.first_on_state(widget)?;
        let on_state = on_state
            .or_else(|| shown.filter(is_on).map(<[u8]>::to_vec))
            // The value of a radio group says nothing about a single button.
            .or_else(|| {
                let value = value.filter(|_| !radio);
                value.filter(is_on).map(<[u8]>::to_vec)
            })
            .unwrap_or_default();
        let checked = !on_state.is_empty() && shown.or(value) == Some(on_state.as_slice());
        let on_state = self.name(&on_state)?;
        Ok(if radio {
            FieldKind::Radio { on_state, checked }
        } else {
            FieldKind::CheckBox { on_state, checked }
        })
    }

    /// Each option is a string, or an array of the export value and the text
    /// that is shown. Anything else is left out.
    fn options(&mut self, options: Option<Object<'a>>) -> Result<Vec<ChoiceOption>, PdfError> {
        let mut read = Vec::new();
        let Some(Object::Array(options)) = options else {
            return Ok(read);
        };
        for option in options.raw_iter() {
            self.charge(ITEM_BYTES)?;
            let (export, display) = match self.tree.item(option)? {
                Some(Object::Array(pair)) => {
                    let mut pair = pair.raw_iter();
                    let mut next = || pair.next().map(|item| self.tree.item(item)).transpose();
                    (next()?.flatten(), next()?.flatten())
                }
                option => (option, None),
            };
            let Some(export) = self.text(export)? else {
                continue;
            };
            let display = match self.text(display)? {
                Some(display) => display,
                None => {
                    self.charge(export.len())?;
                    export.clone()
                }
            };
            read.push(ChoiceOption { export, display });
        }
        self.check_list(&options)?;
        Ok(read)
    }

    /// A text, the name of a state, or an array of selected choices.
    fn value(&mut self, value: Option<Object<'a>>) -> Result<Option<String>, PdfError> {
        let Some(Object::Array(selected)) = value else {
            return self.text(value);
        };
        let mut lines = Vec::new();
        for item in selected.raw_iter() {
            self.charge(ITEM_BYTES)?;
            let item = self.tree.item(item)?;
            lines.extend(self.text(item)?);
        }
        self.check_list(&selected)?;
        Ok((!lines.is_empty()).then(|| lines.join("\n")))
    }

    /// The text of a string, a stream or a name.
    fn text(&mut self, object: Option<Object<'a>>) -> Result<Option<String>, PdfError> {
        match object {
            Some(Object::String(text)) => self.decode(&text).map(Some),
            Some(Object::Stream(stream)) => {
                // Also when it can't be decoded, or it could be tried again for
                // each widget. hayro can't stop at a size, so the decoded text
                // is counted only once all of it is in memory.
                self.charge(stream.raw_data().len())?;
                match stream.decoded_data() {
                    Ok(text) => self.decode(&text).map(Some),
                    Err(_) => Ok(None),
                }
            }
            Some(Object::Name(name)) => self.name(&name).map(Some),
            _ => Ok(None),
        }
    }

    fn decode(&mut self, bytes: &[u8]) -> Result<String, PdfError> {
        // Text is at least this long without its byte order mark, unless it has
        // language codes, which are skipped. They count too, or a long string
        // of them could be read again for each widget.
        let least = bytes.len().saturating_sub(3) / 2;
        if least > self.left.text_bytes {
            return Err(PdfError::TooComplex);
        }
        let text = decode_text(bytes);
        self.charge(text.len().max(least))?;
        Ok(text)
    }

    fn name(&mut self, bytes: &[u8]) -> Result<String, PdfError> {
        let name = String::from_utf8_lossy(bytes);
        self.charge(name.len())?;
        Ok(name.into_owned())
    }

    /// Takes bytes from what is left of the text limit.
    fn charge(&mut self, bytes: usize) -> Result<(), PdfError> {
        let left = self.left.text_bytes.checked_sub(bytes);
        self.left.text_bytes = left.ok_or(PdfError::TooComplex)?;
        Ok(())
    }

    /// Takes the bytes of a list from what is left of the list limit, and then
    /// checks that the list can be read to its end, which copies it.
    fn check_list(&mut self, list: &Array<'a>) -> Result<(), PdfError> {
        let left = self.left.list_bytes.checked_sub(list.data().len());
        self.left.list_bytes = left.ok_or(PdfError::TooComplex)?;
        check_complete(list)
    }
}

/// The place of a widget, or `None` if it isn't a finite rectangle.
fn bounds(place: Object<'_>, frame: Frame) -> Option<Rect> {
    let object::Rect { x0, y0, x1, y1 } = object::Rect::try_from(place).ok()?;
    if ![x0, y0, x1, y1].iter().all(|value| value.is_finite()) {
        return None;
    }
    Some(frame.rect_to_displayed(Point { x: x0, y: y0 }, Point { x: x1, y: y1 }))
}

/// The state that an entry names. Some writers use a string.
fn state<'o>(object: &'o Object<'_>) -> Option<&'o [u8]> {
    match object {
        Object::Name(name) => Some(name.as_ref()),
        Object::String(text) => Some(text.as_bytes()),
        _ => None,
    }
}

/// The first of the states of a button that isn't `Off`.
fn first_on_state(states: &Dict<'_>) -> Option<Vec<u8>> {
    let mut names: Vec<Name<'_>> = states.keys().filter(|name| **name != *b"Off").collect();
    if names.len() > 1 {
        // hayro doesn't keep the order, so the entries are read as an array.
        let entries = states.data().strip_prefix(b"<<")?.strip_suffix(b">>")?;
        let entries = [b"[".as_slice(), entries, b"]".as_slice()].concat();
        let first = Array::from_bytes(&entries).and_then(|entries| {
            entries.raw_iter().find_map(|item| match item {
                MaybeRef::NotRef(Object::Name(name)) => {
                    names.iter().position(|known| **known == *name)
                }
                _ => None,
            })
        });
        if let Some(first) = first {
            names.swap(0, first);
        }
    }
    names.first().map(|name| name.to_vec())
}

/// Decodes a text string (ISO 32000-2, 7.9.2.2).
fn decode_text(bytes: &[u8]) -> String {
    if let Some(text) = bytes.strip_prefix(b"\xFE\xFF") {
        decode_utf16(text)
    } else if let Some(text) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        String::from_utf8_lossy(text).into_owned()
    } else {
        bytes.iter().map(|byte| pdf_doc_char(*byte)).collect()
    }
}

/// Decodes UTF-16BE without the language codes, which stand between two escape
/// characters.
fn decode_utf16(bytes: &[u8]) -> String {
    const ESCAPE: u16 = 0x1B;
    /// A language and a country of two letters each. The standard packs two
    /// letters into a unit, but one letter for each is accepted too.
    const LONGEST_CODE: usize = 4;

    let units = bytes.as_chunks::<2>().0.iter();
    let units: Vec<u16> = units.map(|unit| u16::from_be_bytes(*unit)).collect();
    let mut text = Vec::with_capacity(units.len());
    let mut rest = units.as_slice();
    while let [unit, after @ ..] = rest {
        let mut code = after.iter().take(LONGEST_CODE + 1);
        if *unit == ESCAPE
            && let Some(end) = code.position(|unit| *unit == ESCAPE)
        {
            rest = &after[end + 1..];
        } else {
            text.push(*unit);
            rest = after;
        }
    }
    String::from_utf16_lossy(&text)
}

/// PDFDocEncoding (ISO 32000-2, Annex D). It is Latin-1 except for these two
/// ranges and the undefined codes 0x7F, 0x9F and 0xAD.
fn pdf_doc_char(byte: u8) -> char {
    const FROM_18: [char; 8] = [
        '\u{02D8}', '\u{02C7}', '\u{02C6}', '\u{02D9}', '\u{02DD}', '\u{02DB}', '\u{02DA}',
        '\u{02DC}',
    ];
    const FROM_80: [char; 33] = [
        '\u{2022}', '\u{2020}', '\u{2021}', '\u{2026}', '\u{2014}', '\u{2013}', '\u{0192}',
        '\u{2044}', '\u{2039}', '\u{203A}', '\u{2212}', '\u{2030}', '\u{201E}', '\u{201C}',
        '\u{201D}', '\u{2018}', '\u{2019}', '\u{201A}', '\u{2122}', '\u{FB01}', '\u{FB02}',
        '\u{0141}', '\u{0152}', '\u{0160}', '\u{0178}', '\u{017D}', '\u{0131}', '\u{0142}',
        '\u{0153}', '\u{0161}', '\u{017E}', '\u{FFFD}', '\u{20AC}',
    ];
    match byte {
        0x18..=0x1F => FROM_18[usize::from(byte - 0x18)],
        0x80..=0xA0 => FROM_80[usize::from(byte - 0x80)],
        0x7F | 0xAD => char::REPLACEMENT_CHARACTER,
        _ => char::from(byte),
    }
}

#[cfg(test)]
mod tests {
    use lopdf::{Dictionary, dictionary};

    use super::*;
    use crate::common;

    fn string(text: &str) -> lopdf::Object {
        lopdf::Object::string_literal(text)
    }

    /// A page with these fields.
    fn open(fields: &[Dictionary]) -> Pdf {
        let mut doc = common::document(&[common::Page::default()]);
        for field in fields {
            common::add_field(&mut doc, 1, field.clone());
        }
        Pdf::new(common::save_classic(doc)).expect("the file must open")
    }

    fn count(pdf: &Pdf, limits: Limits) -> Result<usize, PdfError> {
        read(pdf, limits).map(|fields| fields.len())
    }

    #[track_caller]
    fn assert_text_bytes(pdf: &Pdf, fields: usize, text_bytes: usize) {
        let limits = |text_bytes| Limits {
            text_bytes,
            ..Default::default()
        };
        assert_eq!(count(pdf, limits(text_bytes)), Ok(fields));
        assert_eq!(
            count(pdf, limits(text_bytes - 1)),
            Err(PdfError::TooComplex)
        );
    }

    #[track_caller]
    fn assert_list_bytes(pdf: &Pdf, fields: usize, list_bytes: usize) {
        let limits = |list_bytes| Limits {
            list_bytes,
            ..Default::default()
        };
        assert_eq!(count(pdf, limits(list_bytes)), Ok(fields));
        assert_eq!(
            count(pdf, limits(list_bytes - 1)),
            Err(PdfError::TooComplex)
        );
    }

    /// The list of annotations of the first page.
    fn first_annotations(pdf: &Pdf) -> Array<'_> {
        let page = pdf.pages().iter().next().expect("a page");
        page.raw()
            .get::<Array<'_>>("Annots")
            .expect("the annotations")
    }

    #[test]
    fn field_limits_are_errors() {
        let field = dictionary! { "FT" => "Tx", "T" => string("a"), "V" => string("bcd") };
        let pdf = open(&[field.clone(), field]);
        let widgets = |widgets| Limits {
            widgets,
            ..Default::default()
        };
        assert_eq!(count(&pdf, widgets(1)), Err(PdfError::TooComplex));
        assert_eq!(count(&pdf, widgets(2)), Ok(2));
        assert_text_bytes(&pdf, 2, 8);
    }

    #[test]
    fn inherited_text_counts_for_each_widget() {
        let mut doc = common::document(&[common::Page::default()]);
        let parent = doc.add_object(dictionary! {
            "FT" => "Ch",
            "T" => string("c"),
            "Opt" => vec![string("x"), string("")],
        });
        for _ in 0..2 {
            common::add_field(&mut doc, 1, dictionary! { "Parent" => parent });
        }
        let pdf = Pdf::new(common::save_classic(doc)).expect("the file must open");
        // The name, and "x" for both the export value and the display text.
        assert_text_bytes(&pdf, 2, 2 * (1 + 2 + 2 * ITEM_BYTES));
    }

    #[test]
    fn inherited_lists_count_for_each_widget() {
        let mut doc = common::document(&[common::Page::default()]);
        let parent = doc.add_object(dictionary! {
            "FT" => "Ch",
            "T" => string("c"),
            "Opt" => vec![string("x"), string("y")],
        });
        for _ in 0..2 {
            common::add_field(&mut doc, 1, dictionary! { "Parent" => parent });
        }
        let pdf = Pdf::new(common::save_classic(doc)).expect("the file must open");
        let annotations = first_annotations(&pdf);
        let widget = annotations.iter::<Dict<'_>>().next().expect("a widget");
        let parent = widget.get::<Dict<'_>>("Parent").expect("the parent");
        let options = parent.get::<Array<'_>>("Opt").expect("the options");
        // The list of the page once, and the options for each widget.
        let bytes = annotations.data().len() + 2 * options.data().len();
        assert_list_bytes(&pdf, 2, bytes);
    }

    #[test]
    fn selected_choices_count_as_a_list() {
        let selected = vec![string("x"), string("y")];
        let pdf = open(&[dictionary! { "FT" => "Ch", "V" => selected }]);
        let annotations = first_annotations(&pdf);
        let widget = annotations.iter::<Dict<'_>>().next().expect("a widget");
        let selected = widget.get::<Array<'_>>("V").expect("the choices");
        let bytes = annotations.data().len() + selected.data().len();
        assert_list_bytes(&pdf, 1, bytes);
    }

    #[test]
    fn annotations_that_are_not_widgets_count() {
        let mut doc = common::document(&[common::Page::default()]);
        for _ in 0..50 {
            let link = dictionary! { "Type" => "Annot", "Subtype" => "Link" };
            common::add_annotation(&mut doc, 1, link);
        }
        let pdf = Pdf::new(common::save_classic(doc)).expect("the file must open");
        let bytes = first_annotations(&pdf).data().len();
        assert_list_bytes(&pdf, 0, bytes);
    }

    /// The smallest limit with which the fields can be read.
    fn object_bytes(doc: lopdf::Document) -> usize {
        let pdf = Pdf::new(common::save_classic(doc)).expect("the file must open");
        let is_enough = |object_bytes| {
            let limits = Limits {
                object_bytes,
                ..Default::default()
            };
            match read(&pdf, limits) {
                Ok(_) => true,
                Err(error) => {
                    assert_eq!(error, PdfError::TooComplex);
                    false
                }
            }
        };
        let (mut low, mut high) = (0, Limits::default().object_bytes);
        assert!(is_enough(high));
        while low < high {
            let middle = low + (high - low) / 2;
            if is_enough(middle) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }

    /// A dictionary of more than 10,000 bytes that is no use in a form.
    fn large_dict() -> Dictionary {
        dictionary! { "Padding" => string(&"x".repeat(10_000)) }
    }

    /// `doc` makes a file with that many references to a large dictionary. Each
    /// further one must cost the same.
    #[track_caller]
    fn assert_each_reference_counts(doc: impl Fn(usize) -> lopdf::Document) {
        let [one, two, three] = [1, 2, 3].map(|references| object_bytes(doc(references)));
        assert!(two - one > 10_000, "{one} {two}");
        assert_eq!(three - two, two - one);
    }

    #[test]
    fn each_reference_to_an_annotation_counts() {
        assert_each_reference_counts(|references| {
            let mut doc = common::document(&[common::Page::default()]);
            let id = doc.add_object(large_dict());
            let list = vec![lopdf::Object::Reference(id); references];
            common::page_mut(&mut doc, 1).set("Annots", list);
            doc
        });
    }

    #[test]
    fn each_reference_to_an_item_that_is_no_annotation_counts() {
        assert_each_reference_counts(|references| {
            let mut doc = common::document(&[common::Page::default()]);
            let id = doc.add_object(string(&"x".repeat(10_001)));
            let list = vec![lopdf::Object::Reference(id); references];
            common::page_mut(&mut doc, 1).set("Annots", list);
            doc
        });
    }

    #[test]
    fn each_reference_in_a_list_of_choices_counts() {
        for key in ["Opt", "V", "DV"] {
            assert_each_reference_counts(|references| {
                let mut doc = common::document(&[common::Page::default()]);
                let id = doc.add_object(large_dict());
                let list = lopdf::Object::Array(vec![id.into(); references]);
                let mut field = dictionary! { "FT" => "Ch" };
                field.set(key, list);
                common::add_field(&mut doc, 1, field);
                doc
            });
        }
    }

    /// Entries that are read, whether each refers to the dictionary or holds it.
    #[test]
    fn entries_of_each_widget_count() {
        let keys = ["FT", "Ff", "V", "DV", "MaxLen", "T", "TU", "F"];
        for key in keys {
            for is_reference in [true, false] {
                let with = |is_large: bool| {
                    let mut doc = common::document(&[common::Page::default()]);
                    let value = if is_large {
                        large_dict()
                    } else {
                        Dictionary::new()
                    };
                    let value: lopdf::Object = if is_reference {
                        doc.add_object(value).into()
                    } else {
                        value.into()
                    };
                    let mut field = dictionary! { "FT" => "Tx" };
                    field.set(key, value);
                    common::add_field(&mut doc, 1, field);
                    object_bytes(doc)
                };
                let more = with(true) - with(false);
                // One that is written in the widget counts with it as well.
                let least = if is_reference { 10_000 } else { 20_000 };
                assert!(more > least, "{key} {is_reference}: {more}");
            }
        }
    }

    #[test]
    fn appearance_and_place_count() {
        let with = |key: &str, value: lopdf::Object| {
            let mut doc = common::document(&[common::Page::default()]);
            let value = doc.add_object(value);
            let mut field = dictionary! { "FT" => "Btn" };
            field.set(key, value);
            common::add_field(&mut doc, 1, field);
            object_bytes(doc)
        };
        for key in ["AP", "AS"] {
            let more = with(key, large_dict().into()) - with(key, Dictionary::new().into());
            assert!(more > 10_000, "{key}: {more}");
        }
        // What follows the four numbers isn't used.
        let place = |more: usize| lopdf::Object::Array(vec![100.into(); 4 + more]);
        let more = with("Rect", place(5_000)) - with("Rect", place(0));
        assert!(more > 10_000, "{more}");
        // Of a type that can't be used.
        for key in ["AP", "Rect", "Subtype"] {
            let more = with(key, string(&"x".repeat(10_001))) - with(key, string(""));
            assert!(more > 10_000, "{key}: {more}");
        }
        let corner = |corner: lopdf::Object| {
            let mut doc = common::document(&[common::Page::default()]);
            let mut place = vec![100.into(); 4];
            place[0] = doc.add_object(corner).into();
            common::add_field(&mut doc, 1, dictionary! { "FT" => "Tx", "Rect" => place });
            object_bytes(doc)
        };
        let more = corner(string(&"x".repeat(10_001))) - corner(string(""));
        assert!(more > 10_000, "{more}");
    }

    #[test]
    fn states_of_each_button_count() {
        let with = |buttons: usize| {
            let mut doc = common::document(&[common::Page::default()]);
            let states = doc.add_object(dictionary! { "On" => large_dict() });
            for _ in 0..buttons {
                let field = dictionary! {
                    "FT" => "Btn",
                    "AP" => dictionary! { "N" => states },
                };
                common::add_field(&mut doc, 1, field);
            }
            object_bytes(doc)
        };
        let one = with(1);
        assert!(one > 10_000);
        assert_eq!(with(3), 3 * one);
    }

    /// hayro doesn't find the field type at first. A wrong offset then makes it
    /// search the file for objects, so the second widget has one.
    #[test]
    fn entry_found_by_a_late_repair_is_read() {
        let mut doc = common::document(&[common::Page::default()]);
        let name = doc.add_object(lopdf::Object::Name(b"Tx".to_vec()));
        let widgets = [0, 1].map(|_| common::add_field(&mut doc, 1, dictionary! { "FT" => name }));
        let mut bytes = common::save_classic(doc);
        let table = bytes.windows(5).rposition(|window| window == b"\nxref");
        let table = table.expect("the table");
        // The entry of an object: its offset is wrong, or it isn't in use.
        let mut change = |(number, _): lopdf::ObjectId, at: usize, with: u8| {
            let lines: Vec<usize> = bytes[table + 1..]
                .iter()
                .enumerate()
                .filter_map(|(at, byte)| (*byte == b'\n').then_some(table + 2 + at))
                .collect();
            let entry = lines[1 + number as usize];
            bytes[entry + at] = with;
        };
        change(name, 17, b'f');
        change(widgets[1], 1, b'9');
        let pdf = Pdf::new(bytes).expect("the file must open");
        assert_eq!(count(&pdf, Limits::default()), Ok(1));
    }

    /// An appearance that refers back to its widget has no states.
    #[test]
    fn appearance_that_is_the_widget_has_no_states() {
        let mut doc = common::document(&[common::Page::default()]);
        let id = common::add_field(&mut doc, 1, dictionary! { "FT" => "Btn", "AS" => "Yes" });
        let appearance = doc.add_object(dictionary! { "N" => id });
        let field = doc.get_dictionary_mut(id).expect("the field");
        field.set("AP", appearance);
        let pdf = Pdf::new(common::save_classic(doc)).expect("the file must open");
        let fields = read(&pdf, Limits::default()).expect("the fields");
        let kind = FieldKind::CheckBox {
            on_state: "Yes".into(),
            checked: true,
        };
        assert!(fields[0].kind == kind);
    }

    #[test]
    fn field_that_is_its_own_value_is_not_signed() {
        let mut doc = common::document(&[common::Page::default()]);
        let id = common::add_field(&mut doc, 1, dictionary! { "FT" => "Sig" });
        let field = doc.get_dictionary_mut(id).expect("the field");
        field.set("V", id);
        let pdf = Pdf::new(common::save_classic(doc)).expect("the file must open");
        let fields = read(&pdf, Limits::default()).expect("the fields");
        assert!(fields[0].kind == FieldKind::Signature { signed: false });
    }

    /// A parent is kept, so it is parsed once for all its widgets.
    #[test]
    fn shared_parent_counts_once() {
        let with = |is_large: bool| {
            let mut doc = common::document(&[common::Page::default()]);
            let mut parent = if is_large {
                large_dict()
            } else {
                Dictionary::new()
            };
            parent.set("FT", "Tx");
            let parent = doc.add_object(parent);
            for _ in 0..3 {
                common::add_field(&mut doc, 1, dictionary! { "Parent" => parent });
            }
            object_bytes(doc)
        };
        let more = with(true) - with(false);
        assert!((10_000..10_100).contains(&more), "{more}");
    }

    /// A parent that can't be used isn't kept.
    #[test]
    fn each_reference_to_a_parent_that_is_no_dictionary_counts() {
        assert_each_reference_counts(|references| {
            let mut doc = common::document(&[common::Page::default()]);
            let parent = doc.add_object(string(&"x".repeat(10_001)));
            for _ in 0..references {
                common::add_field(&mut doc, 1, dictionary! { "Parent" => parent });
            }
            doc
        });
    }

    #[test]
    fn empty_choices_and_streams_count() {
        let selected = vec![string(""); 3];
        let pdf = open(&[dictionary! { "FT" => "Ch", "V" => selected }]);
        // The newlines between them aren't counted as well.
        assert_text_bytes(&pdf, 1, 3 * ITEM_BYTES);

        let mut doc = common::document(&[common::Page::default()]);
        let text = lopdf::Stream::new(Dictionary::new(), b"abc".to_vec());
        let text = doc.add_object(text);
        common::add_field(&mut doc, 1, dictionary! { "FT" => "Tx", "V" => text });
        let pdf = Pdf::new(common::save_classic(doc)).expect("the file must open");
        // Once as it is in the file, and once decoded.
        assert_text_bytes(&pdf, 1, 3 + 3);
    }

    #[test]
    fn skipped_language_codes_count() {
        // Six bytes for each code, of which nothing is left.
        let codes = b"\x00\x1Ben\x00\x1B".repeat(100);
        let text = [b"\xFE\xFF".to_vec(), codes].concat();
        assert_eq!(decode_text(&text), "");
        let value = lopdf::Object::string_literal(text);
        let pdf = open(&[dictionary! { "FT" => "Tx", "V" => value }]);
        assert_text_bytes(&pdf, 1, 299);
    }

    #[test]
    fn pdf_doc_encoding_has_every_code() {
        let undefined: Vec<u8> = (0..=255)
            .filter(|byte| pdf_doc_char(*byte) == char::REPLACEMENT_CHARACTER)
            .collect();
        assert_eq!(undefined, [0x7F, 0x9F, 0xAD]);
        // The first and last of each range.
        let bytes = b"\t\x18\x1F ~\x80\x9E\xA0\xA1\xFF";
        assert_eq!(decode_text(bytes), "\t˘˜ ~•ž€¡ÿ");
        assert_eq!(decode_text(b"\x84\x8A\x90\x92\x93\x97"), "—−’™ﬁŠ");
    }
}
