//! Tab intake (Plan 1.4b spec §4, §5, Task 9b): the `tabs` of a signer in
//! `POST /envelopes` and in `POST` and `PUT …/recipients`, read from the
//! request's JSON into core's [`TabInput`], refused where this release does
//! not build what they ask, checked by [`check_tab`], and turned into the
//! store's rows.
//!
//! **Reading.** [`parse_tabs`] reads one signer's `tabs` object. A non-empty
//! list of [`REFUSED_TAB_LISTS`], and a field of [`REFUSED_TAB_FIELDS`] whose
//! value asks for something (`stampType` other than `signature`,
//! `senderRequired` when true), are `NOT_IMPLEMENTED_IN_THIS_RELEASE` naming
//! the list or the field, for the whole call. A value of the wrong JSON type
//! is `INVALID_REQUEST_BODY` with its path, and a radio group without radios
//! `INVALID_REQUEST_PARAMETER`, both for the whole call, before any tab is
//! checked. JSON numbers reach core as their JSON text, never reformatted, so
//! core decides what a `10.0` is. Other fields are unknown and ignored. A
//! group's `tooltip` is only noted ([`ParsedTabs::tooltip`]) for the
//! handler's log of ignored fields ([`TOOLTIP_FIELD`]).
//!
//! **Who.** Tabs belong to signers. Non-empty `tabs` on a carbon copy fail
//! that recipient with `INVALID_REQUEST_PARAMETER`; on a certified delivery
//! they are ignored ([`recipient_tabs`]).
//!
//! **Checking.** [`plan`] checks one signer's items with core, each with its
//! index (the path of an error comes from it), and refuses a second radio
//! group with the same `groupName` (byte for byte) and `documentId` on the
//! recipient, in the request or beside the stored ones. With `leave_held`
//! (`PUT …/recipients`, plan reading 6) it first leaves out the items the
//! recipient already holds. It then builds the rows ([`TabWrites`]): a
//! fixed tab is a `tab` row, an anchor tab a `pending` anchor source, a
//! radio group a row of its own and one row or source per radio. A group's
//! own placement is a copy of its first radio's: it is never placed or
//! counted, only its radios are. [`check_rows`] checks what the store does
//! not: every row is the recipient's, a radio lies on its group's document,
//! and an anchored radio's group is the source's recipient's and its search
//! is limited to that group's document. Last come the envelope's limits:
//! 10,000 tabs and 100 distinct anchor queries.
//!
//! **After the send** (spec §5.7, §9.4, plan reading 6, Task 9d). Tabs go
//! only to a holder still `created`; for any other, an item with tabs left
//! to add is `ENVELOPE_INVALID_STATUS` ([`EnvelopeTabs::draft`]). The rows
//! [`plan`] made are then placed inline by [`place_after_send`], with no
//! transaction open: `Open` on each document they need that has no stored
//! pages, `FindAnchors` for their anchors on the working copy or the
//! original, and the fixed-tab check, through the preparer in
//! [`PrepareMode::AfterSend`] within `api.send_budget_secs`. No signature
//! check, transform, stamp check or working copy runs. It gives the rows to
//! write, the placed anchor tabs, the sources' states and the pages it
//! opened ([`PlacedTabs`]), or the item's error; `write.rs` writes them in
//! the call's one compare-and-set transaction.
//!
//! Nothing here names a value: errors carry item paths (`textTabs[2]`,
//! `radioGroupTabs[0].value`) and IDs only, and every type that holds request
//! text has a hand-written `Debug` of lengths and IDs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use axum::body::Bytes;
use serde_json::{Map, Value};
use signxline_core::envelope::{RecipientKind, caller_id};
use signxline_core::geometry::PageBox;
use signxline_core::tabs::anchor::queries;
use signxline_core::tabs::numerical::{LocalePolicy, NumericalInput};
use signxline_core::tabs::{
    AnchorInput, AnchorSpec, ListItemInput, MAX_TABS_PER_ENVELOPE, MAX_TABS_PER_REQUEST, Placement,
    REFUSED_TAB_FIELDS, REFUSED_TAB_LISTS, RadioInput, Tab, TabContext, TabError, TabInput,
    TabProps, TabType, check_tab,
};
use signxline_core::{AccountId, EnvelopeId, PageId, TabId};
use signxline_store::{
    AnchorSourceRow, BlobMeta, DocumentRow, PageRow, SourceFields, SourceState, TabKind, TabOrigin,
    TabPosition, TabRow, Tx, Viewer,
};

use crate::envelopes::store_error;
use crate::error::ApiError;
use crate::guard::Caller;
use crate::prepare::{
    AnchorSourceWork, DocumentWork, FixedTabWork, PrepareMode, PrepareWork, PreparedInput,
    check_complete, invalid_on,
};
use crate::recipients::RecipientsInput;
use crate::state::ApiState;
use crate::write::{PagesWrite, corners_on, page_boxes};

/// The name a radio group's ignored `tooltip` is logged under, once per
/// account and process (spec §5.2, D-0005).
pub const TOOLTIP_FIELD: &str = "radioGroupTabs.tooltip";

/// The audit action of tabs added to a recipient by `POST` or
/// `PUT …/recipients`: the tabs by `tabId` and type only (spec §5.7).
pub const ADD_TABS_ACTION: &str = "add_tabs";

// ------------------------------------------------------------------ reading

/// One tab item of a request: its type, its index in its list, and its
/// fields as the request gave them. `Debug` shows the type, the index and
/// what [`TabInput`]'s own `Debug` shows (lengths), never a value.
#[derive(Clone)]
pub struct TabItem {
    pub tab_type: TabType,
    pub index: usize,
    pub input: TabInput,
    /// `localePolicy.useLongCurrencyFormat` was sent as neither `true` nor
    /// `false`: the item fails when it is checked.
    bad_long_currency: bool,
}

impl TabItem {
    /// The item's path in the request (`textTabs[2]`).
    pub fn path(&self) -> String {
        format!("{}[{}]", self.tab_type.list_name(), self.index)
    }
}

impl fmt::Debug for TabItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TabItem")
            .field("tab_type", &self.tab_type)
            .field("index", &self.index)
            .field("input", &self.input)
            .field("bad_long_currency", &self.bad_long_currency)
            .finish()
    }
}

/// The tab items of one signer, in the order of [`TabType::ALL`], each list
/// in the order sent.
#[derive(Clone, Default)]
pub struct ParsedTabs {
    pub items: Vec<TabItem>,
    /// A radio group of these tabs carries a `tooltip` (accepted, not
    /// stored, logged by its name only).
    pub tooltip: bool,
}

impl ParsedTabs {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

impl fmt::Debug for ParsedTabs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParsedTabs")
            .field("items", &self.items)
            .field("tooltip", &self.tooltip)
            .finish()
    }
}

/// `INVALID_REQUEST_BODY` at `path`, a path of our own field names and
/// indices.
fn body_error(path: String) -> ApiError {
    ApiError::InvalidRequestBody { path: Some(path) }
}

/// Whether a value asks for something, as `crate::fields` reads one:
/// `null`, `false`, an empty list or object, and a string that is blank or
/// says `false` (trimmed, any ASCII case) ask for nothing.
fn asks(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(_) => true,
        Value::String(s) => {
            let s = s.trim();
            !(s.is_empty() || s.eq_ignore_ascii_case("false"))
        }
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

/// `null` or an empty list.
fn empty_list(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// Whether `tabs` hold no tab: absent, `null`, or an object whose every
/// value is `null` or an empty list.
// READING: any other value (a list, a string, `{"textTabs": [{}]}`) holds
// tabs, so a carbon copy that sends it is refused (fail closed).
pub fn tabs_are_empty(tabs: Option<&Value>) -> bool {
    match tabs {
        None | Some(Value::Null) => true,
        Some(Value::Object(lists)) => lists.values().all(empty_list),
        Some(_) => false,
    }
}

/// A field that holds one value: `None` when absent or `null`; a string as
/// it is; a number as its JSON text; a boolean as `true` or `false`. A list
/// or an object is `INVALID_REQUEST_BODY` at the field's path.
fn scalar(fields: &Map<String, Value>, key: &str, at: &str) -> Result<Option<String>, ApiError> {
    match fields.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        // Never reformatted: `10.0` stays `10.0` (core refuses it where it
        // wants a whole number).
        Some(Value::Number(n)) => Ok(Some(n.to_string())),
        Some(Value::Bool(b)) => Ok(Some(b.to_string())),
        Some(_) => Err(body_error(format!("{at}.{key}"))),
    }
}

/// A field that holds a list: empty when absent or `null`.
fn list<'a>(fields: &'a Map<String, Value>, key: &str, at: &str) -> Result<&'a [Value], ApiError> {
    match fields.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(body_error(format!("{at}.{key}"))),
    }
}

/// An item of a list, which must be an object.
fn object<'a>(value: &'a Value, at: &str) -> Result<&'a Map<String, Value>, ApiError> {
    match value {
        Value::Object(fields) => Ok(fields),
        _ => Err(body_error(at.to_owned())),
    }
}

/// The first field of [`REFUSED_TAB_FIELDS`] whose value asks for something:
/// `stampType` other than `signature` (any case; absent, `null` and `""`
/// ask for nothing), every other one as [`asks`] reads it (so
/// `senderRequired` when it is true).
fn refuse_fields(fields: &Map<String, Value>) -> Result<(), ApiError> {
    for field in REFUSED_TAB_FIELDS {
        let Some(value) = fields.get(field) else {
            continue;
        };
        let refused = if field == "stampType" {
            !(value.is_null()
                || value
                    .as_str()
                    .is_some_and(|s| s.is_empty() || s.eq_ignore_ascii_case("signature")))
        } else {
            asks(value)
        };
        if refused {
            return Err(ApiError::NotImplementedInThisRelease { field });
        }
    }
    Ok(())
}

/// The anchor fields of a tab or a radio (spec §6.1).
fn anchor_input(fields: &Map<String, Value>, at: &str) -> Result<AnchorInput, ApiError> {
    let s = |key: &str| scalar(fields, key, at);
    Ok(AnchorInput {
        text: s("anchorString")?,
        x_offset: s("anchorXOffset")?,
        y_offset: s("anchorYOffset")?,
        units: s("anchorUnits")?,
        ignore_if_not_present: s("anchorIgnoreIfNotPresent")?,
        case_sensitive: s("anchorCaseSensitive")?,
        match_whole_word: s("anchorMatchWholeWord")?,
        allow_white_space: s("anchorAllowWhiteSpaceInCharacters")?,
        horizontal_alignment: s("anchorHorizontalAlignment")?,
    })
}

/// One radio of a group.
fn radio_input(value: &Value, at: &str) -> Result<RadioInput, ApiError> {
    let fields = object(value, at)?;
    // READING: the refused fields are refused on a radio too, although the
    // spec file's `radio` declares few of them (fail closed).
    refuse_fields(fields)?;
    let s = |key: &str| scalar(fields, key, at);
    Ok(RadioInput {
        tab_id: s("tabId")?,
        page_number: s("pageNumber")?,
        x_position: s("xPosition")?,
        y_position: s("yPosition")?,
        anchor: anchor_input(fields, at)?,
        value: s("value")?,
        selected: s("selected")?,
        locked: s("locked")?,
        required: s("required")?,
    })
}

/// One item of a list.
fn list_item_input(value: &Value, at: &str) -> Result<ListItemInput, ApiError> {
    let fields = object(value, at)?;
    let s = |key: &str| scalar(fields, key, at);
    Ok(ListItemInput {
        text: s("text")?,
        value: s("value")?,
        selected: s("selected")?,
    })
}

/// The numerical fields of a `numericalTabs` tab (spec §5.5), and whether
/// `localePolicy.useLongCurrencyFormat` was sent as something other than
/// `true` or `false` (in any case, as a boolean or a string).
fn numerical_input(
    fields: &Map<String, Value>,
    at: &str,
) -> Result<(NumericalInput, bool), ApiError> {
    let s = |key: &str| scalar(fields, key, at);
    let mut bad_long_currency = false;
    let locale_policy = match fields.get("localePolicy") {
        None | Some(Value::Null) => LocalePolicy::default(),
        Some(Value::Object(policy)) => {
            let at = format!("{at}.localePolicy");
            let p = |key: &str| scalar(policy, key, &at);
            let long_currency = match p("useLongCurrencyFormat")?.as_deref() {
                None | Some("") => false,
                Some(v) if v.eq_ignore_ascii_case("true") => true,
                Some(v) if v.eq_ignore_ascii_case("false") => false,
                Some(_) => {
                    bad_long_currency = true;
                    false
                }
            };
            LocalePolicy {
                culture: p("cultureName")?,
                currency_code: p("currencyCode")?,
                positive: p("currencyPositiveFormat")?,
                negative: p("currencyNegativeFormat")?,
                long_currency,
            }
        }
        Some(_) => return Err(body_error(format!("{at}.localePolicy"))),
    };
    let input = NumericalInput {
        numerical_value: s("numericalValue")?,
        min_numerical_value: s("minNumericalValue")?,
        max_numerical_value: s("maxNumericalValue")?,
        validation_type: s("validationType")?,
        locale_policy,
    };
    Ok((input, bad_long_currency))
}

/// One tab item of type `tab_type` at `at`.
fn tab_item(
    tab_type: TabType,
    index: usize,
    fields: &Map<String, Value>,
    at: &str,
) -> Result<TabItem, ApiError> {
    let s = |key: &str| scalar(fields, key, at);
    let mut input = TabInput {
        tab_id: s("tabId")?,
        document_id: s("documentId")?,
        page_number: s("pageNumber")?,
        x_position: s("xPosition")?,
        y_position: s("yPosition")?,
        anchor: anchor_input(fields, at)?,
        tab_label: s("tabLabel")?,
        name: s("name")?,
        tooltip: s("tooltip")?,
        locked: s("locked")?,
        required: s("required")?,
        tab_order: s("tabOrder")?,
        recipient_id: s("recipientId")?,
        width: s("width")?,
        height: s("height")?,
        scale_value: s("scaleValue")?,
        value: s("value")?,
        font: s("font")?,
        font_size: s("fontSize")?,
        bold: s("bold")?,
        max_length: s("maxLength")?,
        optional: s("optional")?,
        selected: s("selected")?,
        group_name: s("groupName")?,
        radios: Vec::new(),
        list_items: Vec::new(),
        numerical: NumericalInput::default(),
    };
    let mut bad_long_currency = false;
    match tab_type {
        TabType::RadioGroup => {
            for (j, radio) in list(fields, "radios", at)?.iter().enumerate() {
                input
                    .radios
                    .push(radio_input(radio, &format!("{at}.radios[{j}]"))?);
            }
        }
        TabType::List => {
            for (k, item) in list(fields, "listItems", at)?.iter().enumerate() {
                input
                    .list_items
                    .push(list_item_input(item, &format!("{at}.listItems[{k}]"))?);
            }
        }
        TabType::Numerical => {
            let (numerical, bad) = numerical_input(fields, at)?;
            input.numerical = numerical;
            bad_long_currency = bad;
        }
        _ => {}
    }
    Ok(TabItem {
        tab_type,
        index,
        input,
        bad_long_currency,
    })
}

/// Reads one signer's `tabs` (module documentation). Every error is the
/// whole call's.
pub fn parse_tabs(tabs: Option<&Value>) -> Result<ParsedTabs, ApiError> {
    let lists = match tabs {
        None | Some(Value::Null) => return Ok(ParsedTabs::default()),
        Some(Value::Object(lists)) => lists,
        Some(_) => return Err(body_error("tabs".to_owned())),
    };
    // READING: a refused list counts as empty only when it is `null` or
    // `[]`; any other value is refused (fail closed).
    for name in REFUSED_TAB_LISTS {
        if lists.get(name).is_some_and(|v| !empty_list(v)) {
            return Err(ApiError::NotImplementedInThisRelease { field: name });
        }
    }
    let mut parsed = ParsedTabs::default();
    for tab_type in TabType::ALL {
        let name = tab_type.list_name();
        let items: &[Value] = match lists.get(name) {
            None | Some(Value::Null) => continue,
            Some(Value::Array(items)) => items,
            Some(_) => return Err(body_error(name.to_owned())),
        };
        for (index, item) in items.iter().enumerate() {
            let at = format!("{name}[{index}]");
            let fields = object(item, &at)?;
            refuse_fields(fields)?;
            let item = tab_item(tab_type, index, fields, &at)?;
            if tab_type == TabType::RadioGroup {
                // A group without radios refuses the whole call, before any
                // tab is checked (spec §5.7).
                if item.input.radios.is_empty() {
                    return Err(ApiError::InvalidParameterAt {
                        path: format!("{at}.radios"),
                    });
                }
                if fields
                    .get("tooltip")
                    .is_some_and(|t| !(t.is_null() || t.as_str() == Some("")))
                {
                    parsed.tooltip = true;
                }
            }
            parsed.items.push(item);
        }
    }
    Ok(parsed)
}

/// The tabs of a recipient of type `kind`: a signer's as [`parse_tabs`]
/// reads them; for a carbon copy none, or, when it sent some, the item's
/// `INVALID_REQUEST_PARAMETER`; for a certified delivery none, whatever it
/// sent. The outer error is the whole call's, the inner one the item's.
pub fn recipient_tabs(
    kind: RecipientKind,
    tabs: Option<&Value>,
) -> Result<Result<ParsedTabs, ApiError>, ApiError> {
    match kind {
        RecipientKind::Signer => parse_tabs(tabs).map(Ok),
        RecipientKind::CarbonCopy if tabs_are_empty(tabs) => Ok(Ok(ParsedTabs::default())),
        RecipientKind::CarbonCopy => Ok(Err(ApiError::InvalidParameterAt {
            path: "tabs".to_owned(),
        })),
        RecipientKind::CertifiedDelivery => Ok(Ok(ParsedTabs::default())),
    }
}

/// More than [`MAX_TABS_PER_REQUEST`] tab items in one request are
/// `INVALID_REQUEST_PARAMETER` for the whole call (D-0006, D-0145).
pub fn check_request_count(items: usize) -> Result<(), ApiError> {
    if items > MAX_TABS_PER_REQUEST {
        return Err(ApiError::InvalidRequestParameter);
    }
    Ok(())
}

/// Takes the `tabs` of every recipient of a definition (`POST /envelopes`):
/// those of the signers, read by [`parse_tabs`], one entry per signer in
/// the order sent. Every error is the create's: a carbon copy's tabs
/// (`INVALID_REQUEST_PARAMETER` at `recipients.carbonCopies[i].tabs`)
/// included. A certified delivery's are dropped.
pub fn take_definition_tabs(
    recipients: Option<&mut RecipientsInput>,
) -> Result<Vec<ParsedTabs>, ApiError> {
    let Some(recipients) = recipients else {
        return Ok(Vec::new());
    };
    let mut signers = Vec::new();
    let mut items = 0;
    for signer in recipients.signers.iter_mut().flatten() {
        let parsed = parse_tabs(signer.tabs.take().as_ref())?;
        items += parsed.items.len();
        signers.push(parsed);
    }
    for (i, copy) in recipients.carbon_copies.iter_mut().flatten().enumerate() {
        if !tabs_are_empty(copy.tabs.take().as_ref()) {
            return Err(ApiError::InvalidParameterAt {
                path: format!("recipients.carbonCopies[{i}].tabs"),
            });
        }
    }
    for delivery in recipients.certified_deliveries.iter_mut().flatten() {
        delivery.tabs = None;
    }
    check_request_count(items)?;
    Ok(signers)
}

// ------------------------------------------------------------------ the rows

/// The rows a request adds: tabs (a radio group before its radios) and
/// `pending` anchor sources. `Debug` shows what the store rows' own
/// `Debug` shows: IDs, places and sizes, never a label, a value or an
/// anchor string.
#[derive(Clone, Default, PartialEq)]
pub struct TabWrites {
    pub tabs: Vec<TabRow>,
    pub sources: Vec<AnchorSourceRow>,
}

impl fmt::Debug for TabWrites {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TabWrites")
            .field("tabs", &self.tabs)
            .field("sources", &self.sources)
            .finish()
    }
}

/// The name of a row's type in an audit event.
fn kind_name(kind: TabKind) -> &'static str {
    match kind {
        TabKind::Tab(t) => t.type_name(),
        TabKind::Radio => "radio",
    }
}

/// How many tabs these rows count for (spec §5.3): every row but a radio
/// group's own (its radios count), and every `pending` source.
pub(crate) fn count_of(tabs: &[TabRow], sources: &[AnchorSourceRow]) -> usize {
    let group = TabKind::Tab(TabType::RadioGroup);
    tabs.iter().filter(|t| t.tab_type != group).count()
        + sources
            .iter()
            .filter(|s| s.state == SourceState::Pending)
            .count()
}

impl TabWrites {
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty() && self.sources.is_empty()
    }

    /// Adds `other`'s rows after these.
    pub fn extend(&mut self, other: TabWrites) {
        self.tabs.extend(other.tabs);
        self.sources.extend(other.sources);
    }

    /// How many tabs these rows count for ([`count_of`]).
    pub fn count(&self) -> usize {
        count_of(&self.tabs, &self.sources)
    }

    /// The details of the audit event of these rows, added to `holder`:
    /// each row and source as `tabId:type`, nothing else (spec §5.7).
    pub fn audit_details(&self, holder: u32) -> BTreeMap<String, String> {
        let rows = self.tabs.iter().map(|t| (t.tab_id, t.tab_type));
        let sources = self.sources.iter().map(|s| (s.source_id, s.tab_type));
        let tabs: Vec<String> = rows
            .chain(sources)
            .map(|(id, kind)| format!("{id}:{}", kind_name(kind)))
            .collect();
        BTreeMap::from([
            ("recipient_id".to_owned(), holder.to_string()),
            ("tabs".to_owned(), tabs.join(",")),
        ])
    }

    /// The rows of a checked tab that is not a radio group: a `tab` row for
    /// a fixed one, a `pending` source for an anchored one.
    fn push_tab(
        &mut self,
        envelope_id: EnvelopeId,
        holder: u32,
        tab: &Tab,
    ) -> Result<(), ApiError> {
        let (Some(width), Some(height)) = (tab.width, tab.height) else {
            return Err(ApiError::internal("tabs", &"a checked tab has no size"));
        };
        match &tab.placement {
            Placement::Fixed {
                document_id,
                page,
                x,
                y,
            } => self.tabs.push(TabRow {
                envelope_id,
                tab_id: tab.tab_id,
                recipient_id: holder,
                tab_type: TabKind::Tab(tab.tab_type),
                parent_tab_id: None,
                origin: TabOrigin::Fixed,
                document_id: Some(*document_id),
                position: Some(TabPosition {
                    page: *page,
                    x: *x,
                    y: *y,
                    width,
                    height,
                }),
                label: tab.label.clone(),
                value: tab.value.clone(),
                locked: tab.locked,
                required: tab.required,
                tab_order: tab.tab_order,
                props: tab.props.clone(),
                seq: 0,
            }),
            Placement::Anchor(spec) => self.sources.push(AnchorSourceRow {
                envelope_id,
                source_id: tab.tab_id,
                recipient_id: holder,
                group_tab_id: None,
                tab_type: TabKind::Tab(tab.tab_type),
                anchor: spec.clone(),
                fields: SourceFields {
                    width: Some(width),
                    height: Some(height),
                    label: tab.label.clone(),
                    value: tab.value.clone(),
                    locked: tab.locked,
                    required: tab.required,
                    tab_order: tab.tab_order,
                    props: tab.props.clone(),
                },
                state: SourceState::Pending,
            }),
        }
        Ok(())
    }

    /// The rows of a checked radio group on `document`: the group's row,
    /// with no position (its own placement is a copy and is never used),
    /// then one row per fixed radio and one `pending` source per anchored
    /// one. A radio keeps whether it is selected in its props.
    fn push_group(&mut self, envelope_id: EnvelopeId, holder: u32, document: u32, group: &Tab) {
        self.tabs.push(TabRow {
            envelope_id,
            tab_id: group.tab_id,
            recipient_id: holder,
            tab_type: TabKind::Tab(TabType::RadioGroup),
            parent_tab_id: None,
            origin: TabOrigin::Fixed,
            document_id: Some(document),
            position: None,
            label: group.label.clone(),
            value: group.value.clone(),
            locked: group.locked,
            required: group.required,
            tab_order: group.tab_order,
            props: TabProps {
                radios: Vec::new(),
                ..group.props.clone()
            },
            seq: 0,
        });
        for radio in &group.props.radios {
            let props = TabProps {
                selected: Some(radio.selected),
                ..TabProps::default()
            };
            match &radio.placement {
                Placement::Fixed {
                    document_id,
                    page,
                    x,
                    y,
                } => self.tabs.push(TabRow {
                    envelope_id,
                    tab_id: radio.tab_id,
                    recipient_id: holder,
                    tab_type: TabKind::Radio,
                    parent_tab_id: Some(group.tab_id),
                    origin: TabOrigin::Fixed,
                    document_id: Some(*document_id),
                    position: Some(TabPosition {
                        page: *page,
                        x: *x,
                        y: *y,
                        width: radio.width,
                        height: radio.height,
                    }),
                    label: String::new(),
                    value: radio.value.clone(),
                    locked: radio.locked,
                    required: radio.required,
                    tab_order: None,
                    props,
                    seq: 0,
                }),
                Placement::Anchor(spec) => self.sources.push(AnchorSourceRow {
                    envelope_id,
                    source_id: radio.tab_id,
                    recipient_id: holder,
                    group_tab_id: Some(group.tab_id),
                    tab_type: TabKind::Radio,
                    anchor: spec.clone(),
                    fields: SourceFields {
                        width: Some(radio.width),
                        height: Some(radio.height),
                        label: String::new(),
                        value: radio.value.clone(),
                        locked: radio.locked,
                        required: radio.required,
                        tab_order: None,
                        props,
                    },
                    state: SourceState::Pending,
                }),
            }
        }
    }
}

/// What the store does not check of rows `holder` adds (brief point 6):
/// every row and source is of the envelope and of `holder`; a radio row
/// names a group row before it, of `holder`, and lies on that group's
/// document; an anchored radio's source names such a group and its search
/// is limited to that group's document; any other source is not a radio's
/// and searches every document. A row that breaks one is a fault of this
/// code, never of the request: `500`, nothing written.
pub fn check_rows(
    writes: &TabWrites,
    envelope_id: EnvelopeId,
    holder: u32,
) -> Result<(), ApiError> {
    let fault = |what: &'static str| Err(ApiError::internal("tabs", &what));
    let mut groups: BTreeMap<TabId, Option<u32>> = BTreeMap::new();
    for t in &writes.tabs {
        if t.envelope_id != envelope_id || t.recipient_id != holder {
            return fault("a tab row of another envelope or recipient");
        }
        match t.tab_type {
            TabKind::Tab(TabType::RadioGroup) => {
                if t.document_id.is_none() || t.position.is_some() {
                    return fault("a radio group of the wrong shape");
                }
                groups.insert(t.tab_id, t.document_id);
            }
            TabKind::Radio => {
                let on_its_document = t
                    .parent_tab_id
                    .and_then(|group| groups.get(&group))
                    .is_some_and(|document| document.is_some() && *document == t.document_id);
                if !on_its_document {
                    return fault("a radio off its group's document");
                }
            }
            TabKind::Tab(_) => {
                if t.parent_tab_id.is_some() {
                    return fault("a tab with a group");
                }
            }
        }
    }
    for s in &writes.sources {
        if s.envelope_id != envelope_id || s.recipient_id != holder {
            return fault("an anchor source of another envelope or recipient");
        }
        let ok = match (s.tab_type, s.group_tab_id) {
            (TabKind::Radio, Some(group)) => groups
                .get(&group)
                .is_some_and(|document| document.is_some() && s.anchor.only_document == *document),
            (TabKind::Tab(t), None) => t != TabType::RadioGroup && s.anchor.only_document.is_none(),
            _ => false,
        };
        if !ok {
            return fault("an anchor source off its group or of the wrong shape");
        }
    }
    Ok(())
}

// ----------------------------------------------------------------- checking

/// What a tab check knows of the envelope: its documents, the stored pages
/// of those that have them, and its stored tabs and anchor sources, as the
/// caller may see them.
pub struct EnvelopeTabs<'a> {
    pub envelope_id: EnvelopeId,
    /// The holder may take tabs (spec §5.7, Task 9d): the envelope is a
    /// draft, or it is sent and the holder is still `created` (its tabs are
    /// then placed inline, [`place_after_send`]). When false, an item with
    /// tabs left to add is `ENVELOPE_INVALID_STATUS`, before it is checked;
    /// one whose tabs are all held passes.
    // READING: the field keeps Task 9b's name `draft`, as the create
    // (`envelopes.rs`, not a file of Task 9d) builds it too; it now means
    // "the holder takes tabs". The create sets it true: its recipients are
    // all `created` before its send.
    pub draft: bool,
    pub documents: Vec<u32>,
    pub pages: &'a BTreeMap<u32, Vec<PageBox>>,
    pub tabs: &'a [TabRow],
    pub sources: &'a [AnchorSourceRow],
}

/// A core refusal as the API's error: the path of the field, or the
/// document the caller named.
fn tab_error(e: TabError) -> ApiError {
    match e {
        TabError::Invalid { path } => ApiError::InvalidParameterAt { path },
        TabError::UnknownDocument(document_id) => ApiError::DocumentDoesNotExist { document_id },
    }
}

/// Whether `sent` is the `tabId` of a row or source as the API answers it,
/// in any ASCII case (a client may send a GUID back upper-cased).
fn is_id(id: TabId, sent: &str) -> bool {
    id.to_string().eq_ignore_ascii_case(sent)
}

/// Whether the recipient `holder` already holds this item (plan reading 6):
/// a tab whose `tabId` names one of its tabs or `pending` sources (answered
/// under that ID), or a group whose `groupName` (byte for byte) and
/// `documentId` it holds, every radio of the item carrying the `tabId` of a
/// radio or a `pending` source of that group.
// READING: a `tabId` counts as held in the hyphenated form the server
// answers, in any ASCII case; any other form is added as a new tab, its
// `tabId` ignored.
fn is_held(item: &TabItem, env: &EnvelopeTabs<'_>, holder: u32) -> bool {
    let pending = |s: &&AnchorSourceRow| s.state == SourceState::Pending;
    if item.tab_type != TabType::RadioGroup {
        let Some(sent) = item.input.tab_id.as_deref() else {
            return false;
        };
        let own_tab = env
            .tabs
            .iter()
            .any(|t| t.recipient_id == holder && is_id(t.tab_id, sent));
        let own_source = env
            .sources
            .iter()
            .filter(pending)
            .any(|s| s.recipient_id == holder && is_id(s.source_id, sent));
        return own_tab || own_source;
    }
    let Some(document) = item
        .input
        .document_id
        .as_deref()
        .and_then(|d| caller_id(d).ok())
    else {
        return false;
    };
    let name = item.input.group_name.as_deref().unwrap_or_default();
    let group = env.tabs.iter().find(|t| {
        t.recipient_id == holder
            && t.tab_type == TabKind::Tab(TabType::RadioGroup)
            && t.document_id == Some(document)
            && t.props.group_name == name
    });
    let Some(group) = group else {
        return false;
    };
    let of_group = |sent: &str| {
        env.tabs
            .iter()
            .any(|t| t.parent_tab_id == Some(group.tab_id) && is_id(t.tab_id, sent))
            || env
                .sources
                .iter()
                .filter(pending)
                .any(|s| s.group_tab_id == Some(group.tab_id) && is_id(s.source_id, sent))
    };
    !item.input.radios.is_empty()
        && item
            .input
            .radios
            .iter()
            .all(|r| r.tab_id.as_deref().is_some_and(of_group))
}

/// The radio groups of `holder` among these rows, as (`groupName`,
/// `documentId`).
fn groups_of(tabs: &[TabRow], holder: u32) -> Vec<(String, u32)> {
    tabs.iter()
        .filter(|t| t.recipient_id == holder && t.tab_type == TabKind::Tab(TabType::RadioGroup))
        .filter_map(|t| Some((t.props.group_name.clone(), t.document_id?)))
        .collect()
}

/// Checks the tab items of the signer `holder` and builds their rows (module
/// documentation). `added` are the rows this call adds already, for other
/// recipients. With `leave_held`, the items `holder` holds are left out:
/// neither checked, added nor changed. Every error is the item's (on a
/// create, the create's), except a server fault.
pub fn plan(
    env: &EnvelopeTabs<'_>,
    added: &TabWrites,
    holder: u32,
    parsed: &ParsedTabs,
    leave_held: bool,
) -> Result<TabWrites, ApiError> {
    if parsed.is_empty() {
        return Ok(TabWrites::default());
    }
    let pages_of = |document: u32| env.pages.get(&document).cloned();
    let pages: &dyn Fn(u32) -> Option<Vec<PageBox>> = &pages_of;
    let mut groups = groups_of(env.tabs, holder);
    groups.extend(groups_of(&added.tabs, holder));
    let mut writes = TabWrites::default();
    for item in &parsed.items {
        if leave_held && is_held(item, env, holder) {
            continue;
        }
        if !env.draft {
            return Err(ApiError::EnvelopeInvalidStatus);
        }
        if item.bad_long_currency {
            return Err(ApiError::InvalidParameterAt {
                path: format!("{}.localePolicy.useLongCurrencyFormat", item.path()),
            });
        }
        let ctx = TabContext {
            holder,
            documents: &env.documents,
            pages: Some(pages),
            index: item.index,
        };
        let tab = check_tab(item.tab_type, &item.input, &ctx).map_err(tab_error)?;
        if item.tab_type != TabType::RadioGroup {
            writes.push_tab(env.envelope_id, holder, &tab)?;
            continue;
        }
        // Core has checked the group's `documentId`.
        let document = item
            .input
            .document_id
            .as_deref()
            .and_then(|d| caller_id(d).ok())
            .ok_or_else(|| ApiError::internal("tabs", &"a checked radio group has no document"))?;
        let pair = (tab.props.group_name.clone(), document);
        if groups.contains(&pair) {
            return Err(ApiError::InvalidParameterAt { path: item.path() });
        }
        groups.push(pair);
        writes.push_group(env.envelope_id, holder, document, &tab);
    }
    check_rows(&writes, env.envelope_id, holder)?;

    let total = count_of(env.tabs, env.sources) + added.count() + writes.count();
    if total > MAX_TABS_PER_ENVELOPE {
        return Err(ApiError::InvalidRequestParameter);
    }
    let specs: Vec<&AnchorSpec> = env
        .sources
        .iter()
        .filter(|s| s.state != SourceState::Deleted)
        .chain(&added.sources)
        .chain(&writes.sources)
        .map(|s| &s.anchor)
        .collect();
    if queries(&specs).is_err() {
        return Err(ApiError::InvalidRequestParameter);
    }
    Ok(writes)
}

/// Whether the envelope holds a tab or an anchor source that is not
/// `deleted`.
pub fn holds_tabs(tabs: &[TabRow], sources: &[AnchorSourceRow]) -> bool {
    !tabs.is_empty() || sources.iter().any(|s| s.state != SourceState::Deleted)
}

// ---------------------------------------------------------- after the send

/// What the tabs of one holder add (spec §5.7, §9.4): on a draft only its
/// rows ([`TabWrites`]); after the send also the anchor tabs placed inline,
/// the sources placed and absent, and the pages the call opened that the
/// rows rest on. `Debug` shows IDs, counts and what the rows' own `Debug`
/// shows, never a label, a value or an anchor string.
#[derive(Clone, Default)]
pub(crate) struct PlacedTabs {
    /// The rows and the sources, which are written `pending`.
    pub(crate) writes: TabWrites,
    /// The anchor tabs placed (origin `anchor`).
    pub(crate) placed: Vec<TabRow>,
    pub(crate) placed_sources: Vec<TabId>,
    pub(crate) absent_sources: Vec<TabId>,
    /// The pages of the documents this call opened that the rows need.
    pub(crate) pages: Vec<PagesWrite>,
}

impl fmt::Debug for PlacedTabs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pages: Vec<(u32, usize, usize)> = self
            .pages
            .iter()
            .map(|p| (p.document_id, p.pages.len(), p.checks.len()))
            .collect();
        f.debug_struct("PlacedTabs")
            .field("writes", &self.writes)
            .field("placed", &self.placed)
            .field("placed_sources", &self.placed_sources)
            .field("absent_sources", &self.absent_sources)
            .field("pages", &pages)
            .finish()
    }
}

impl PlacedTabs {
    /// The rows of a draft, which preparation places later.
    pub(crate) fn of(writes: TabWrites) -> PlacedTabs {
        PlacedTabs {
            writes,
            ..PlacedTabs::default()
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.writes.is_empty()
            && self.placed.is_empty()
            && self.placed_sources.is_empty()
            && self.absent_sources.is_empty()
            && self.pages.is_empty()
    }

    /// How many tabs these leave on the envelope once written: every row
    /// but a radio group's own, and every placed tab (a source placed or
    /// absent no longer counts).
    pub(crate) fn count(&self) -> usize {
        let group = TabKind::Tab(TabType::RadioGroup);
        let rows = self.writes.tabs.iter().filter(|t| t.tab_type != group);
        let pending = self
            .writes
            .sources
            .iter()
            .filter(|s| !self.placed_sources.contains(&s.source_id))
            .filter(|s| !self.absent_sources.contains(&s.source_id));
        rows.count() + pending.count() + self.placed.len()
    }

    /// The details of their audit event: [`TabWrites::audit_details`], and
    /// after it each placed tab with an ID of its own (the first tab of a
    /// source has the source's ID, which is listed already), as
    /// `tabId:type`.
    pub(crate) fn audit_details(&self, holder: u32) -> BTreeMap<String, String> {
        let mut details = self.writes.audit_details(holder);
        let listed: BTreeSet<TabId> = self
            .writes
            .tabs
            .iter()
            .map(|t| t.tab_id)
            .chain(self.writes.sources.iter().map(|s| s.source_id))
            .collect();
        let more: Vec<String> = self
            .placed
            .iter()
            .filter(|t| !listed.contains(&t.tab_id))
            .map(|t| format!("{}:{}", t.tab_id, kind_name(t.tab_type)))
            .collect();
        if !more.is_empty()
            && let Some(tabs) = details.get_mut("tabs")
        {
            for entry in more {
                if !tabs.is_empty() {
                    tabs.push(',');
                }
                tabs.push_str(&entry);
            }
        }
        details
    }

    /// These tabs as the write's own read finds the stored pages (`stored`):
    /// a document this call opened whose list a read has stored since the
    /// call's first read is not written again, and the tabs on it must lie
    /// on that list, else the item fails with `INVALID_REQUEST_PARAMETER`
    /// on that document (spec §9.4, Task 6's `ListExists`).
    pub(crate) fn checked_against(
        mut self,
        stored: &BTreeMap<u32, Vec<PageBox>>,
    ) -> Result<PlacedTabs, ApiError> {
        let mut kept = Vec::with_capacity(self.pages.len());
        for write in self.pages {
            match stored.get(&write.document_id) {
                Some(pages) if !corners_on(&write.checks, pages) => {
                    return Err(invalid_on(write.document_id));
                }
                Some(_) => {}
                None => kept.push(write),
            }
        }
        self.pages = kept;
        Ok(self)
    }
}

/// A document of a sent envelope as [`place_after_send`] needs it: its
/// current blob (its working copy, else its original), its stored pages,
/// the pages this call opened, and its bytes once read. `Debug` shows IDs,
/// counts and the bytes' length only.
struct SentDocument {
    document_id: u32,
    file_extension: String,
    blob: BlobMeta,
    stored: Option<Vec<PageBox>>,
    opened: Option<Vec<PageRow>>,
    bytes: Option<Bytes>,
}

impl fmt::Debug for SentDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SentDocument")
            .field("document_id", &self.document_id)
            .field("file_extension", &self.file_extension)
            .field("blob_id", &self.blob.id)
            .field("stored", &self.stored.as_ref().map(Vec::len))
            .field("opened", &self.opened.as_ref().map(Vec::len))
            .field("bytes_len", &self.bytes.as_ref().map(Bytes::len))
            .finish()
    }
}

impl SentDocument {
    /// Its pages: the stored ones, else those this call opened.
    fn pages(&self) -> Option<Vec<PageBox>> {
        self.stored
            .clone()
            .or_else(|| self.opened.as_deref().map(page_boxes))
    }

    /// Its current blob's bytes, read once per call, with no transaction
    /// open.
    async fn bytes(&mut self, state: &ApiState, caller: &Caller) -> Result<Bytes, ApiError> {
        if let Some(bytes) = &self.bytes {
            return Ok(bytes.clone());
        }
        let bytes = state
            .blobs
            .get(&caller.account, &self.blob)
            .await
            .map_err(|e| ApiError::internal("blob get", &e))?;
        let bytes = Bytes::from(bytes);
        self.bytes = Some(bytes.clone());
        Ok(bytes)
    }
}

/// A sent envelope's documents as [`place_after_send`] reads and keeps
/// them for one call: what one item's placement opened, the next one's
/// uses. `Debug` shows IDs and counts.
#[derive(Debug)]
pub(crate) struct SentEnvelope {
    pub(crate) envelope_id: EnvelopeId,
    documents: Vec<SentDocument>,
}

impl SentEnvelope {
    /// Reads, in `tx` (the call's first read), the current blob of each of
    /// `documents`, with the account and the `Viewer`; `stored` are their
    /// stored pages (`Held::pages`).
    // READING: after the send a document's stored list counts whatever
    // build stored it or marked the document (spec §9.4); only a document
    // without any stored page is opened.
    pub(crate) async fn read(
        tx: &mut (dyn Tx + '_),
        account: AccountId,
        viewer: &Viewer,
        envelope_id: EnvelopeId,
        documents: &[DocumentRow],
        stored: &BTreeMap<u32, Vec<PageBox>>,
    ) -> Result<SentEnvelope, ApiError> {
        let preps = tx
            .document_preps(account, viewer, envelope_id)
            .await
            .map_err(store_error)?;
        let mut out = Vec::with_capacity(documents.len());
        for doc in documents {
            let current = preps
                .iter()
                .find(|p| p.document_id == doc.document_id)
                .and_then(|p| p.working_blob_id)
                .unwrap_or(doc.blob_id);
            let blob = tx
                .get_blob_meta(account, current)
                .await
                .map_err(store_error)?
                .ok_or_else(|| ApiError::internal("tabs", &"a document has no blob row"))?;
            out.push(SentDocument {
                document_id: doc.document_id,
                file_extension: doc.file_extension.clone(),
                blob,
                stored: stored.get(&doc.document_id).cloned(),
                opened: None,
                bytes: None,
            });
        }
        Ok(SentEnvelope {
            envelope_id,
            documents: out,
        })
    }

    /// The pages known now: the stored ones, and those this call opened.
    pub(crate) fn pages(&self) -> BTreeMap<u32, Vec<PageBox>> {
        self.documents
            .iter()
            .filter_map(|d| Some((d.document_id, d.pages()?)))
            .collect()
    }

    fn find(&self, document_id: u32) -> Option<&SentDocument> {
        self.documents.iter().find(|d| d.document_id == document_id)
    }

    fn find_mut(&mut self, document_id: u32) -> Option<&mut SentDocument> {
        self.documents
            .iter_mut()
            .find(|d| d.document_id == document_id)
    }
}

/// Places the rows `writes` that [`plan`] made for `holder` on a sent
/// envelope (spec §9.4, plan reading 6), with no transaction open:
///
/// - the documents they need: a fixed tab's or radio's document, every
///   document for an anchor tab, the group's document for an anchored
///   radio;
/// - one request per document that needs one, through the preparer in
///   [`PrepareMode::AfterSend`] on the `Send` slot, before `deadline` (the
///   call's `api.send_budget_secs`): `Open` when it has no pages yet, and
///   `FindAnchors` with every query of these anchors when one may search
///   it;
/// - the fixed-tab check, and the anchors placed, against those pages.
///
/// `others` counts the envelope's tabs besides these (stored, and added by
/// the call before). Gives the rows to write, the placed tabs, the sources'
/// states and the pages the rows need that this call opened, or the item's
/// error (`ApiError::Internal` is a server fault, the whole call's). The
/// pages it opens are kept in `sent` for the next item, whatever becomes of
/// this one. Task 11's `POST …/tabs` calls it too.
pub(crate) async fn place_after_send(
    state: &ApiState,
    caller: &Caller,
    sent: &mut SentEnvelope,
    holder: u32,
    writes: TabWrites,
    others: usize,
    deadline: tokio::time::Instant,
) -> Result<PlacedTabs, ApiError> {
    if writes.is_empty() {
        return Ok(PlacedTabs::default());
    }
    let fault = |what: &'static str| ApiError::internal("tabs", &what);
    check_rows(&writes, sent.envelope_id, holder)?;
    let group = TabKind::Tab(TabType::RadioGroup);
    let others = others + writes.tabs.iter().filter(|t| t.tab_type != group).count();
    if others > MAX_TABS_PER_ENVELOPE {
        return Err(ApiError::InvalidRequestParameter);
    }

    let mut needed: BTreeSet<u32> = BTreeSet::new();
    let mut fixed = Vec::new();
    for t in &writes.tabs {
        if let (Some(document_id), Some(p)) = (t.document_id, t.position) {
            needed.insert(document_id);
            fixed.push(FixedTabWork {
                tab_id: t.tab_id,
                document_id,
                page: p.page,
                x: p.x,
                y: p.y,
                // No `tabLabel` matching after the send: no transform runs.
                label: String::new(),
                radio: t.tab_type == TabKind::Radio,
            });
        }
    }
    for s in &writes.sources {
        match s.anchor.only_document {
            Some(document_id) => {
                needed.insert(document_id);
            }
            None => needed.extend(sent.documents.iter().map(|d| d.document_id)),
        }
    }
    if needed.iter().any(|d| sent.find(*d).is_none()) {
        return Err(fault("a tab of no document of the envelope"));
    }

    let mut out = PlacedTabs::of(writes);
    let opens = needed
        .iter()
        .any(|d| sent.find(*d).is_some_and(|doc| doc.pages().is_none()));
    if out.writes.sources.is_empty() && !opens {
        // Every page is known: the fixed-tab check alone, as on a draft.
        for tab in &fixed {
            let pages = sent
                .find(tab.document_id)
                .and_then(SentDocument::pages)
                .ok_or_else(|| fault("a fixed tab on a document without pages"))?;
            if !corners_on(&[(tab.page, tab.x, tab.y)], &pages) {
                return Err(invalid_on(tab.document_id));
            }
        }
    } else {
        let mut documents = Vec::with_capacity(needed.len());
        for document_id in &needed {
            let doc = sent
                .find_mut(*document_id)
                .ok_or_else(|| fault("a tab of no document of the envelope"))?;
            let bytes = doc.bytes(state, caller).await?;
            let pages = doc.pages();
            documents.push(DocumentWork {
                input: PreparedInput {
                    document_id: *document_id,
                    file_extension: doc.file_extension.clone(),
                    bytes,
                },
                transform: false,
                assign_to: None,
                prepared: pages.is_some(),
                pages,
            });
        }
        let sources = out
            .writes
            .sources
            .iter()
            .map(|s| AnchorSourceWork {
                source_id: s.source_id,
                recipient_id: s.recipient_id,
                label: String::new(),
                spec: s.anchor.clone(),
            })
            .collect();
        let work = PrepareWork {
            mode: PrepareMode::AfterSend,
            documents,
            sources,
            fixed: fixed.clone(),
            sender_labels: BTreeMap::new(),
            recipients: Vec::new(),
            stored_tab_count: others,
            blocked: None,
        };
        let first = needed.first().copied().unwrap_or(0);
        // READING: one budget of `api.send_budget_secs` holds for the
        // worker work of the whole call; an item whose work does not end
        // within it fails with `UNABLE_TO_LOAD_DOCUMENT` on its first
        // document, as a send does (D-0006), and so does every later item
        // that needs worker work.
        // The budget may be spent before this item's work starts: then it
        // fails at once, whatever the worker would answer.
        if tokio::time::Instant::now() >= deadline {
            return Err(ApiError::UnableToLoadDocument { document_id: first });
        }
        let run = state.preparer.prepare(&work);
        let prepared = match tokio::time::timeout_at(deadline, run).await {
            Ok(Ok(prepared)) => prepared,
            Ok(Err((err, _document_id))) => return Err(err),
            Err(_elapsed) => return Err(ApiError::UnableToLoadDocument { document_id: first }),
        };
        // Fails closed, whatever the preparer was.
        check_complete(&work, &prepared)?;
        if !prepared.working_copies.is_empty()
            || !prepared.transformed.is_empty()
            || !prepared.sender_values.is_empty()
        {
            return Err(fault("a placement after the send changed a document"));
        }
        for doc in work.documents.iter().filter(|d| !d.prepared) {
            let document_id = doc.input.document_id;
            let sizes = prepared
                .documents
                .iter()
                .find(|p| p.document_id == document_id)
                .map_or(&[][..], |p| p.pages.as_slice());
            if sizes.is_empty() {
                return Err(fault("a document after the send was not opened"));
            }
            let rows = sizes
                .iter()
                .zip(1..)
                .map(|(s, page)| PageRow {
                    document_id,
                    page,
                    page_id: PageId::new(),
                    width: s.width,
                    height: s.height,
                    rotation: s.rotation,
                })
                .collect();
            let opened = sent
                .find_mut(document_id)
                .ok_or_else(|| fault("a tab of no document of the envelope"))?;
            opened.opened = Some(rows);
        }
        for placed in &prepared.placed {
            let source = out
                .writes
                .sources
                .iter()
                .find(|s| s.source_id == placed.source)
                .ok_or_else(|| fault("a placed tab of no source"))?;
            let (Some(width), Some(height)) = (source.fields.width, source.fields.height) else {
                return Err(fault("an anchor source has no size"));
            };
            let radio = source.tab_type == TabKind::Radio;
            out.placed.push(TabRow {
                envelope_id: sent.envelope_id,
                tab_id: placed.tab_id,
                recipient_id: source.recipient_id,
                tab_type: source.tab_type,
                parent_tab_id: if radio { source.group_tab_id } else { None },
                origin: TabOrigin::Anchor {
                    source_id: source.source_id,
                },
                document_id: Some(placed.position.document_id),
                position: Some(TabPosition {
                    page: placed.position.page,
                    x: placed.position.x,
                    y: placed.position.y,
                    width,
                    height,
                }),
                label: source.fields.label.clone(),
                value: source.fields.value.clone(),
                locked: source.fields.locked,
                required: source.fields.required,
                tab_order: source.fields.tab_order,
                props: source.fields.props.clone(),
                seq: 0,
            });
            if !out.placed_sources.contains(&placed.source) {
                out.placed_sources.push(placed.source);
            }
        }
        out.absent_sources = prepared.absent_sources.clone();
        if out.placed.iter().any(|t| t.recipient_id != holder) {
            return Err(fault("a placed tab of another recipient"));
        }
    }

    // The pages this call opened that the rows need, with the corners on
    // them, for the write (`write.rs`, `write_pages`).
    for document_id in &needed {
        let doc = sent
            .find(*document_id)
            .ok_or_else(|| fault("a tab of no document of the envelope"))?;
        if doc.stored.is_some() {
            continue;
        }
        let Some(rows) = &doc.opened else {
            return Err(fault("a document after the send has no pages"));
        };
        let on_it = |d: Option<u32>| d == Some(*document_id);
        let checks = fixed
            .iter()
            .filter(|t| t.document_id == *document_id)
            .map(|t| (t.page, t.x, t.y))
            .chain(
                out.placed
                    .iter()
                    .filter(|t| on_it(t.document_id))
                    .filter_map(|t| t.position.map(|p| (p.page, p.x, p.y))),
            )
            .collect();
        out.pages.push(PagesWrite {
            document_id: *document_id,
            opened_blob: doc.blob.id,
            pages: rows.clone(),
            checks,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use signxline_core::tabs::{Alignment, Units};

    use super::*;

    const MARKER: &str = "MARKER-7ab5-9b";

    fn parse(value: Value) -> Result<ParsedTabs, ApiError> {
        parse_tabs(Some(&value))
    }

    fn envelope<'a>(
        id: EnvelopeId,
        pages: &'a BTreeMap<u32, Vec<PageBox>>,
        tabs: &'a [TabRow],
        sources: &'a [AnchorSourceRow],
    ) -> EnvelopeTabs<'a> {
        EnvelopeTabs {
            envelope_id: id,
            draft: true,
            documents: vec![1, 2],
            pages,
            tabs,
            sources,
        }
    }

    fn planned(value: Value) -> Result<TabWrites, ApiError> {
        let pages = BTreeMap::new();
        let env = envelope(EnvelopeId::new(), &pages, &[], &[]);
        plan(&env, &TabWrites::default(), 1, &parse(value)?, false)
    }

    fn fixed(x: u32) -> Value {
        json!({"documentId": "1", "pageNumber": "1", "xPosition": x.to_string(), "yPosition": "10"})
    }

    #[test]
    fn numbers_reach_core_as_their_text() {
        let parsed = parse(json!({"textTabs": [{
            "documentId": 1, "pageNumber": 1, "xPosition": 10.0, "yPosition": "5",
            "locked": true, "tabLabel": null,
        }]}))
        .unwrap();
        let input = &parsed.items[0].input;
        assert_eq!(input.document_id.as_deref(), Some("1"));
        assert_eq!(input.x_position.as_deref(), Some("10.0"));
        assert_eq!(input.locked.as_deref(), Some("true"));
        assert!(input.tab_label.is_none());
        // Core decides: a whole number is wanted, so `10.0` is refused.
        assert_eq!(
            planned(json!({"textTabs": [{
                "documentId": 1, "pageNumber": 1, "xPosition": 10.0, "yPosition": 5,
            }]}))
            .unwrap_err(),
            ApiError::InvalidParameterAt {
                path: "textTabs[0].xPosition".to_owned()
            }
        );
        assert!(
            planned(json!({"textTabs": [{
                "documentId": 1, "pageNumber": 1, "xPosition": 10, "yPosition": 5,
            }]}))
            .is_ok()
        );
    }

    #[test]
    fn items_keep_their_type_and_index() {
        let parsed = parse(json!({
            "signHereTabs": [fixed(1), fixed(2)],
            "textTabs": [fixed(3)],
            "unknownTabs": [{"x": 1}],
        }))
        .unwrap();
        let got: Vec<_> = parsed.items.iter().map(|i| (i.tab_type, i.index)).collect();
        assert_eq!(
            got,
            vec![
                (TabType::SignHere, 0),
                (TabType::SignHere, 1),
                (TabType::Text, 0)
            ]
        );
        assert_eq!(parsed.items[2].path(), "textTabs[0]");
        // The path of a core error comes from the item's index.
        let err = planned(json!({"textTabs": [fixed(1), {"documentId": "1"}]})).unwrap_err();
        assert_eq!(
            err,
            ApiError::InvalidParameterAt {
                path: "textTabs[1].pageNumber".to_owned()
            }
        );
    }

    #[test]
    fn wrong_shapes_name_their_path() {
        for (value, path) in [
            (json!("x"), "tabs"),
            (json!([]), "tabs"),
            (json!({"textTabs": {}}), "textTabs"),
            (json!({"textTabs": [1]}), "textTabs[0]"),
            (
                json!({"textTabs": [{"xPosition": [1]}]}),
                "textTabs[0].xPosition",
            ),
            (
                json!({"radioGroupTabs": [{"radios": {}}]}),
                "radioGroupTabs[0].radios",
            ),
            (
                json!({"radioGroupTabs": [{"radios": ["x"]}]}),
                "radioGroupTabs[0].radios[0]",
            ),
            (
                json!({"listTabs": [{"listItems": [[]]}]}),
                "listTabs[0].listItems[0]",
            ),
            (
                json!({"numericalTabs": [{"localePolicy": "x"}]}),
                "numericalTabs[0].localePolicy",
            ),
        ] {
            assert_eq!(
                parse(value.clone()).unwrap_err(),
                ApiError::InvalidRequestBody {
                    path: Some(path.to_owned())
                },
                "{value}"
            );
        }
        assert!(parse_tabs(None).unwrap().is_empty());
        assert!(parse(Value::Null).unwrap().is_empty());
    }

    #[test]
    fn refused_lists_and_fields_name_themselves() {
        for name in REFUSED_TAB_LISTS {
            for value in [json!([{}]), json!("x"), json!({})] {
                assert_eq!(
                    parse(json!({ name: value })).unwrap_err(),
                    ApiError::NotImplementedInThisRelease { field: name }
                );
            }
            assert!(parse(json!({ name: [] })).unwrap().is_empty());
            assert!(parse(json!({ name: null })).unwrap().is_empty());
        }
        for field in REFUSED_TAB_FIELDS {
            let mut tab = fixed(1);
            tab[field] = json!("x");
            assert_eq!(
                parse(json!({"textTabs": [tab.clone()]})).unwrap_err(),
                ApiError::NotImplementedInThisRelease { field }
            );
            // On a radio too.
            let group = json!({"documentId": "1", "radios": [tab]});
            assert_eq!(
                parse(json!({"radioGroupTabs": [group]})).unwrap_err(),
                ApiError::NotImplementedInThisRelease { field }
            );
            // `stampType` asks for nothing only when absent, `null`, `""` or
            // `signature` (below); every other field as `asks` reads it.
            let nothing: Vec<Value> = if field == "stampType" {
                vec![json!(""), Value::Null]
            } else {
                vec![
                    json!(false),
                    json!(""),
                    json!("false"),
                    Value::Null,
                    json!([]),
                ]
            };
            for nothing in nothing {
                let mut tab = fixed(1);
                tab[field] = nothing;
                assert!(parse(json!({"textTabs": [tab]})).is_ok(), "{field}");
            }
        }
        for (value, refused) in [
            (json!("stamp"), true),
            (json!("x"), true),
            (json!(true), true),
            (json!(false), true),
            (json!("signature"), false),
            (json!("Signature"), false),
        ] {
            let mut tab = fixed(1);
            tab["stampType"] = value;
            assert_eq!(parse(json!({"signHereTabs": [tab]})).is_err(), refused);
        }
        for (value, refused) in [
            (json!(true), true),
            (json!("true"), true),
            (json!("TRUE"), true),
            (json!(false), false),
            (json!("false"), false),
        ] {
            let mut tab = fixed(1);
            tab["senderRequired"] = value;
            assert_eq!(parse(json!({"textTabs": [tab]})).is_err(), refused);
        }
    }

    #[test]
    fn a_group_without_radios_refuses_the_call() {
        for group in [
            json!({"documentId": "1", "groupName": "g"}),
            json!({"documentId": "1", "groupName": "g", "radios": []}),
            json!({"documentId": "1", "groupName": "g", "radios": null}),
        ] {
            // Before any tab is checked: the text tab before it has no
            // position at all.
            let value = json!({"textTabs": [{}], "radioGroupTabs": [group]});
            assert_eq!(
                parse(value).unwrap_err(),
                ApiError::InvalidParameterAt {
                    path: "radioGroupTabs[0].radios".to_owned()
                }
            );
        }
    }

    #[test]
    fn long_currency_format_is_read_from_strings() {
        let tab = |v: Value| {
            json!({"numericalTabs": [{
                "documentId": "1", "pageNumber": "1", "xPosition": "1", "yPosition": "1",
                "numericalValue": "5", "validationType": "currency",
                "localePolicy": {"useLongCurrencyFormat": v},
            }]})
        };
        for (sent, long) in [
            (json!("true"), true),
            (json!("TRUE"), true),
            (json!(true), true),
            (json!("false"), false),
            (json!(false), false),
            (Value::Null, false),
        ] {
            let parsed = parse(tab(sent.clone())).unwrap();
            assert_eq!(
                parsed.items[0].input.numerical.locale_policy.long_currency, long,
                "{sent}"
            );
            assert!(planned(tab(sent)).is_ok());
        }
        for sent in [json!("yes"), json!(1), json!(MARKER)] {
            assert_eq!(
                planned(tab(sent)).unwrap_err(),
                ApiError::InvalidParameterAt {
                    path: "numericalTabs[0].localePolicy.useLongCurrencyFormat".to_owned()
                }
            );
        }
    }

    #[test]
    fn tooltip_of_a_group_is_noted() {
        let group = |tooltip: Value| {
            json!({"radioGroupTabs": [{
                "documentId": "1", "groupName": "g", "tooltip": tooltip,
                "radios": [{"pageNumber": "1", "xPosition": "1", "yPosition": "1"}],
            }]})
        };
        assert!(parse(group(json!(MARKER))).unwrap().tooltip);
        assert!(!parse(group(json!(""))).unwrap().tooltip);
        assert!(!parse(group(Value::Null)).unwrap().tooltip);
        let mut tab = fixed(1);
        tab["tooltip"] = json!(MARKER);
        assert!(!parse(json!({"textTabs": [tab]})).unwrap().tooltip);
    }

    #[test]
    fn carbon_copies_and_certified_deliveries() {
        let some = json!({"textTabs": [fixed(1)]});
        let refused = ApiError::InvalidParameterAt {
            path: "tabs".to_owned(),
        };
        assert_eq!(
            recipient_tabs(RecipientKind::CarbonCopy, Some(&some))
                .unwrap()
                .unwrap_err(),
            refused
        );
        for empty in [json!({}), json!({"textTabs": []}), Value::Null] {
            let got = recipient_tabs(RecipientKind::CarbonCopy, Some(&empty)).unwrap();
            assert!(got.unwrap().is_empty());
        }
        assert_eq!(
            recipient_tabs(RecipientKind::CarbonCopy, Some(&json!("x")))
                .unwrap()
                .unwrap_err(),
            refused
        );
        // Ignored on a certified delivery, whatever it holds.
        for anything in [some.clone(), json!({"zipTabs": [{}]}), json!(5)] {
            let got = recipient_tabs(RecipientKind::CertifiedDelivery, Some(&anything)).unwrap();
            assert!(got.unwrap().is_empty());
        }
        assert_eq!(
            recipient_tabs(RecipientKind::Signer, Some(&some))
                .unwrap()
                .unwrap()
                .items
                .len(),
            1
        );
    }

    #[test]
    fn rows_of_fixed_anchor_and_group_tabs() {
        let writes = planned(json!({
            "textTabs": [fixed(5)],
            "signHereTabs": [{"anchorString": "/sn1/"}],
            "radioGroupTabs": [{
                "documentId": "2", "groupName": "g",
                "radios": [
                    {"pageNumber": "1", "xPosition": "1", "yPosition": "1", "selected": "true"},
                    {"anchorString": "/r/"},
                ],
            }],
        }))
        .unwrap();
        // Rows for the text tab, the group and its fixed radio; one source
        // each for the anchor tab and the anchored radio.
        assert_eq!(writes.tabs.len(), 3);
        assert_eq!(writes.sources.len(), 2);
        let group = &writes.tabs[1];
        assert_eq!(group.tab_type, TabKind::Tab(TabType::RadioGroup));
        assert_eq!(group.document_id, Some(2));
        assert!(group.position.is_none() && group.props.radios.is_empty());
        let radio = &writes.tabs[2];
        assert_eq!(radio.tab_type, TabKind::Radio);
        assert_eq!(radio.parent_tab_id, Some(group.tab_id));
        assert_eq!(radio.document_id, Some(2));
        assert_eq!(radio.props.selected, Some(true));
        let anchored = &writes.sources[1];
        assert_eq!(anchored.group_tab_id, Some(group.tab_id));
        assert_eq!(anchored.anchor.only_document, Some(2));
        assert_eq!(anchored.state, SourceState::Pending);
        assert!(writes.sources[0].group_tab_id.is_none());
        // The group's own placement is not counted: three tabs, two sources.
        assert_eq!(writes.count(), 4);
    }

    /// Brief point 6: what the store does not check.
    #[test]
    fn rows_of_another_recipient_or_document_are_a_fault() {
        let id = EnvelopeId::new();
        let pages = BTreeMap::new();
        let env = envelope(id, &pages, &[], &[]);
        let parsed = parse(json!({"radioGroupTabs": [{
            "documentId": "1", "groupName": "g",
            "radios": [
                {"pageNumber": "1", "xPosition": "1", "yPosition": "1"},
                {"anchorString": "/r/"},
            ],
        }]}))
        .unwrap();
        let good = plan(&env, &TabWrites::default(), 1, &parsed, false).unwrap();
        assert_eq!(check_rows(&good, id, 1), Ok(()));
        assert_eq!(check_rows(&good, id, 2), Err(ApiError::Internal));
        assert_eq!(
            check_rows(&good, EnvelopeId::new(), 1),
            Err(ApiError::Internal)
        );

        // A fixed radio on another document than its group's.
        let mut bad = good.clone();
        bad.tabs[1].document_id = Some(2);
        assert_eq!(check_rows(&bad, id, 1), Err(ApiError::Internal));
        // An anchored radio whose search is not its group's document.
        let mut bad = good.clone();
        bad.sources[0].anchor.only_document = Some(2);
        assert_eq!(check_rows(&bad, id, 1), Err(ApiError::Internal));
        let mut bad = good.clone();
        bad.sources[0].anchor.only_document = None;
        assert_eq!(check_rows(&bad, id, 1), Err(ApiError::Internal));
        // An anchored radio of a group of another recipient.
        let mut bad = good.clone();
        bad.sources[0].recipient_id = 2;
        assert_eq!(check_rows(&bad, id, 2), Err(ApiError::Internal));
        assert_eq!(check_rows(&bad, id, 1), Err(ApiError::Internal));
        // An anchored radio whose group is not among the rows.
        let mut bad = good.clone();
        bad.sources[0].group_tab_id = Some(TabId::new());
        assert_eq!(check_rows(&bad, id, 1), Err(ApiError::Internal));
        // A radio whose group is not before it.
        let mut bad = good.clone();
        bad.tabs.swap(0, 1);
        assert_eq!(check_rows(&bad, id, 1), Err(ApiError::Internal));
        // A plain source that searches one document only.
        let mut bad = planned(json!({"signHereTabs": [{"anchorString": "/x/"}]})).unwrap();
        let envelope_id = bad.sources[0].envelope_id;
        assert_eq!(check_rows(&bad, envelope_id, 1), Ok(()));
        bad.sources[0].anchor.only_document = Some(1);
        assert_eq!(check_rows(&bad, envelope_id, 1), Err(ApiError::Internal));
    }

    #[test]
    fn groups_are_unique_per_recipient_and_document() {
        let group = |doc: &str, name: &str| {
            json!({"documentId": doc, "groupName": name,
                   "radios": [{"pageNumber": "1", "xPosition": "1", "yPosition": "1"}]})
        };
        assert_eq!(
            planned(json!({"radioGroupTabs": [group("1", "g"), group("1", "g")]})).unwrap_err(),
            ApiError::InvalidParameterAt {
                path: "radioGroupTabs[1]".to_owned()
            }
        );
        // Byte for byte: another case is another group.
        assert!(planned(json!({"radioGroupTabs": [group("1", "g"), group("1", "G")]})).is_ok());
        assert!(planned(json!({"radioGroupTabs": [group("1", "g"), group("2", "g")]})).is_ok());

        // Beside a stored group of the recipient, not of another one.
        let id = EnvelopeId::new();
        let pages = BTreeMap::new();
        let stored = plan(
            &envelope(id, &pages, &[], &[]),
            &TabWrites::default(),
            1,
            &parse(json!({"radioGroupTabs": [group("1", "g")]})).unwrap(),
            false,
        )
        .unwrap();
        let env = envelope(id, &pages, &stored.tabs, &stored.sources);
        let again = parse(json!({"radioGroupTabs": [group("1", "g")]})).unwrap();
        assert_eq!(
            plan(&env, &TabWrites::default(), 1, &again, true).unwrap_err(),
            ApiError::InvalidParameterAt {
                path: "radioGroupTabs[0]".to_owned()
            }
        );
        assert!(plan(&env, &TabWrites::default(), 2, &again, true).is_ok());
    }

    #[test]
    fn held_items_are_left_out() {
        let id = EnvelopeId::new();
        let pages = BTreeMap::new();
        let first = parse(json!({
            "textTabs": [fixed(1)],
            "signHereTabs": [{"anchorString": "/a/"}],
            "radioGroupTabs": [{"documentId": "1", "groupName": "g", "radios": [
                {"pageNumber": "1", "xPosition": "1", "yPosition": "1"},
                {"anchorString": "/r/"},
            ]}],
        }))
        .unwrap();
        let stored = plan(
            &envelope(id, &pages, &[], &[]),
            &TabWrites::default(),
            1,
            &first,
            false,
        )
        .unwrap();
        let text_id = stored
            .tabs
            .iter()
            .find(|t| t.tab_type == TabKind::Tab(TabType::Text));
        let text_id = text_id.unwrap().tab_id.to_string();
        let source_id = stored.sources[0].source_id.to_string();
        let radio_id = stored.tabs[2].tab_id.to_string();
        let radio_source = stored.sources[1].source_id.to_string();
        let env = envelope(id, &pages, &stored.tabs, &stored.sources);

        let mut text = fixed(1);
        text["tabId"] = json!(text_id);
        let echo = parse(json!({
            "textTabs": [text.clone()],
            "signHereTabs": [{"tabId": source_id, "anchorString": "/a/"}],
            "radioGroupTabs": [{"documentId": "1", "groupName": "g", "radios": [
                {"tabId": radio_id, "pageNumber": "1", "xPosition": "1", "yPosition": "1"},
                {"tabId": radio_source, "anchorString": "/r/"},
            ]}],
        }))
        .unwrap();
        let writes = plan(&env, &TabWrites::default(), 1, &echo, true).unwrap();
        assert!(writes.is_empty(), "{writes:?}");
        // Not held by another recipient: added, the group's pair is free.
        // The text tab, the anchor tab and the two radios count.
        let writes = plan(&env, &TabWrites::default(), 2, &echo, true).unwrap();
        assert_eq!(writes.count(), 4);
        // One more tab without a `tabId`: exactly that one is added.
        let more = parse(json!({"textTabs": [text, fixed(7)]})).unwrap();
        let writes = plan(&env, &TabWrites::default(), 1, &more, true).unwrap();
        assert_eq!(writes.tabs.len(), 1);
        assert_eq!(writes.tabs[0].position.unwrap().x, 7);
        // A group whose radios carry no `tabId`s is no echo: a second group.
        let fresh = parse(
            json!({"radioGroupTabs": [{"documentId": "1", "groupName": "g",
            "radios": [{"pageNumber": "1", "xPosition": "1", "yPosition": "1"}]}]}),
        )
        .unwrap();
        assert!(plan(&env, &TabWrites::default(), 1, &fresh, true).is_err());
        // Without `leave_held` nothing is left out.
        let writes = plan(&env, &TabWrites::default(), 1, &more, false).unwrap();
        assert_eq!(writes.tabs.len(), 2);

        // A holder that takes no tabs (after the send, no longer `created`):
        // an echo of what is held passes, a tab left to add is
        // `ENVELOPE_INVALID_STATUS`, before it is checked.
        let sent = EnvelopeTabs {
            draft: false,
            ..envelope(id, &pages, &stored.tabs, &stored.sources)
        };
        assert!(
            plan(&sent, &TabWrites::default(), 1, &echo, true)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            plan(&sent, &TabWrites::default(), 1, &more, true).unwrap_err(),
            ApiError::EnvelopeInvalidStatus
        );
        let unchecked = parse(json!({"textTabs": [{}]})).unwrap();
        assert_eq!(
            plan(&sent, &TabWrites::default(), 1, &unchecked, true).unwrap_err(),
            ApiError::EnvelopeInvalidStatus
        );
        assert!(
            plan(
                &sent,
                &TabWrites::default(),
                1,
                &ParsedTabs::default(),
                true
            )
            .is_ok()
        );
    }

    #[test]
    fn envelope_limits() {
        let id = EnvelopeId::new();
        let pages = BTreeMap::new();
        let env = envelope(id, &pages, &[], &[]);
        // 100 distinct queries pass, the 101st is refused.
        let anchors: Vec<Value> = (0..101)
            .map(|i| json!({"anchorString": format!("/q{i}/")}))
            .collect();
        let ok = parse(json!({"signHereTabs": anchors[..100]})).unwrap();
        assert!(plan(&env, &TabWrites::default(), 1, &ok, false).is_ok());
        let over = parse(json!({"signHereTabs": anchors})).unwrap();
        assert_eq!(
            plan(&env, &TabWrites::default(), 1, &over, false).unwrap_err(),
            ApiError::InvalidRequestParameter
        );
        // Counted with what the call added before.
        let before = plan(&env, &TabWrites::default(), 1, &ok, false).unwrap();
        let one = parse(json!({"signHereTabs": [{"anchorString": "/other/"}]})).unwrap();
        assert_eq!(
            plan(&env, &before, 2, &one, false).unwrap_err(),
            ApiError::InvalidRequestParameter
        );
        assert_eq!(check_request_count(MAX_TABS_PER_REQUEST), Ok(()));
        assert_eq!(
            check_request_count(MAX_TABS_PER_REQUEST + 1),
            Err(ApiError::InvalidRequestParameter)
        );
    }

    #[test]
    fn stored_pages_are_checked() {
        let id = EnvelopeId::new();
        let letter = PageBox {
            number: 1,
            width: 612.0,
            height: 792.0,
            rotation: 0,
        };
        let pages = BTreeMap::from([(1, vec![letter])]);
        let env = envelope(id, &pages, &[], &[]);
        let at = |x: u32| parse(json!({"textTabs": [fixed(x)]})).unwrap();
        assert!(plan(&env, &TabWrites::default(), 1, &at(611), false).is_ok());
        assert_eq!(
            plan(&env, &TabWrites::default(), 1, &at(612), false).unwrap_err(),
            ApiError::InvalidParameterAt {
                path: "textTabs[0].xPosition".to_owned()
            }
        );
        let unknown = parse(json!({"textTabs": [{
            "documentId": "9", "pageNumber": "1", "xPosition": "1", "yPosition": "1",
        }]}))
        .unwrap();
        assert_eq!(
            plan(&env, &TabWrites::default(), 1, &unknown, false).unwrap_err(),
            ApiError::DocumentDoesNotExist { document_id: 9 }
        );
    }

    #[test]
    fn holds_tabs_ignores_deleted_sources() {
        let writes = planned(json!({"signHereTabs": [{"anchorString": "/a/"}]})).unwrap();
        assert!(holds_tabs(&[], &writes.sources));
        let mut deleted = writes.sources.clone();
        deleted[0].state = SourceState::Deleted;
        assert!(!holds_tabs(&[], &deleted));
        assert!(!holds_tabs(&[], &[]));
    }

    #[test]
    fn audit_details_name_ids_and_types_only() {
        let writes = planned(json!({
            "textTabs": [{"documentId": "1", "pageNumber": "1", "xPosition": "1",
                          "yPosition": "1", "value": MARKER, "tabLabel": MARKER}],
            "signHereTabs": [{"anchorString": MARKER}],
        }))
        .unwrap();
        let details = writes.audit_details(3);
        assert_eq!(details["recipient_id"], "3");
        let tabs = &details["tabs"];
        assert!(!tabs.contains("MARKER"), "{tabs}");
        let expected = format!(
            "{}:text,{}:signHere",
            writes.tabs[0].tab_id, writes.sources[0].source_id
        );
        assert_eq!(tabs, &expected);
        assert_eq!(details.len(), 2);
    }

    /// Brief point 7: no value, label, anchor, tooltip, group name or tab
    /// ID the caller sent shows in `Debug` or in an error.
    #[test]
    fn debug_hides_values() {
        let value = json!({
            "textTabs": [{"tabId": MARKER, "documentId": "1", "pageNumber": "1",
                          "xPosition": "1", "yPosition": "1", "value": MARKER,
                          "tabLabel": MARKER, "tooltip": MARKER, "name": MARKER}],
            "signHereTabs": [{"anchorString": MARKER, "tabLabel": MARKER}],
            "radioGroupTabs": [{"documentId": "1", "groupName": MARKER, "tooltip": MARKER,
                "radios": [{"value": MARKER, "pageNumber": "1", "xPosition": "1",
                            "yPosition": "1"}]}],
            "listTabs": [{"documentId": "1", "pageNumber": "1", "xPosition": "1",
                          "yPosition": "1",
                          "listItems": [{"text": MARKER, "value": MARKER}]}],
        });
        let parsed = parse(value.clone()).unwrap();
        let shown = format!("{parsed:?}");
        assert!(!shown.contains("MARKER"), "{shown}");
        let writes = planned(value).unwrap();
        let shown = format!("{writes:?}");
        assert!(!shown.contains("MARKER"), "{shown}");
        assert!(
            shown.contains(&writes.tabs[0].tab_id.to_string()),
            "{shown}"
        );

        // Errors name paths, never what was sent.
        for bad in [
            json!({"textTabs": [{"documentId": MARKER}]}),
            json!({"textTabs": [{"documentId": "1", "pageNumber": MARKER}]}),
            json!({"signHereTabs": [{"anchorString": MARKER, "anchorUnits": MARKER}]}),
            json!({"radioGroupTabs": [{"documentId": "1", "groupName": MARKER, "value": MARKER,
                "radios": [{"value": "a", "pageNumber": "1", "xPosition": "1",
                            "yPosition": "1"}]}]}),
            json!({"textTabs": [{"customTabId": MARKER}]}),
            json!({"textTabs": [{"xPosition": {"MARKER": 1}}]}),
        ] {
            let err = match parse(bad.clone()) {
                Ok(parsed) => {
                    let pages = BTreeMap::new();
                    let env = envelope(EnvelopeId::new(), &pages, &[], &[]);
                    plan(&env, &TabWrites::default(), 1, &parsed, false).unwrap_err()
                }
                Err(e) => e,
            };
            let text = format!("{err:?} {}", err.message());
            assert!(!text.contains("MARKER"), "{text}");
        }
    }

    #[test]
    fn anchor_fields_reach_core() {
        let writes = planned(json!({"signHereTabs": [{
            "anchorString": "/sn1/", "anchorXOffset": "10", "anchorYOffset": -2.5,
            "anchorUnits": "inches", "anchorIgnoreIfNotPresent": true,
            "anchorCaseSensitive": "true", "anchorMatchWholeWord": "TRUE",
            "anchorAllowWhiteSpaceInCharacters": false,
            "anchorHorizontalAlignment": "right",
        }]}))
        .unwrap();
        let a = &writes.sources[0].anchor;
        assert_eq!((a.x_offset, a.y_offset), (10.0, -2.5));
        assert_eq!(a.units, Units::Inches);
        assert!(a.ignore_if_not_present && a.case_sensitive && a.whole_word);
        assert!(!a.allow_white_space);
        assert_eq!(a.alignment, Alignment::Right);
        assert_eq!(a.only_document, None);
    }

    /// A placed tab of `source`, on page 1 of document 1 at `x`.
    fn placed_of(source: &AnchorSourceRow, tab_id: TabId, x: i64) -> TabRow {
        TabRow {
            envelope_id: source.envelope_id,
            tab_id,
            recipient_id: source.recipient_id,
            tab_type: source.tab_type,
            parent_tab_id: None,
            origin: TabOrigin::Anchor {
                source_id: source.source_id,
            },
            document_id: Some(1),
            position: Some(TabPosition {
                page: 1,
                x,
                y: 10,
                width: 140,
                height: 40,
            }),
            label: source.fields.label.clone(),
            value: source.fields.value.clone(),
            locked: source.fields.locked,
            required: source.fields.required,
            tab_order: source.fields.tab_order,
            props: source.fields.props.clone(),
            seq: 0,
        }
    }

    /// Task 9d, brief point 8: what is placed after the send shows IDs and
    /// counts only, and its audit details name `tabId:type` only.
    #[test]
    fn placed_tabs_debug_hides_values() {
        let writes = planned(json!({
            "textTabs": [{"documentId": "1", "pageNumber": "1", "xPosition": "1",
                          "yPosition": "1", "value": MARKER, "tabLabel": MARKER}],
            "signHereTabs": [{"anchorString": MARKER, "tabLabel": MARKER}],
        }))
        .unwrap();
        let source = writes.sources[0].clone();
        let second = TabId::new();
        let placed = PlacedTabs {
            placed: vec![
                placed_of(&source, source.source_id, 5),
                placed_of(&source, second, 50),
            ],
            placed_sources: vec![source.source_id],
            pages: vec![PagesWrite {
                document_id: 1,
                opened_blob: signxline_core::BlobId::new(),
                pages: Vec::new(),
                checks: vec![(1, 5, 10)],
            }],
            ..PlacedTabs::of(writes.clone())
        };
        let shown = format!("{placed:?}");
        assert!(!shown.contains("MARKER"), "{shown}");
        assert!(shown.contains(&second.to_string()), "{shown}");

        let details = placed.audit_details(1);
        let tabs = &details["tabs"];
        assert!(!tabs.contains("MARKER"), "{tabs}");
        // The source's own ID once, the second placed tab after it.
        let expected = format!(
            "{}:text,{}:signHere,{second}:signHere",
            writes.tabs[0].tab_id, source.source_id
        );
        assert_eq!(tabs, &expected);
        // Text tab and two placed tabs; the source counts no more.
        assert_eq!(placed.count(), 3);
        assert_eq!(PlacedTabs::of(writes).count(), 2);
    }

    /// Task 9d: a list stored by a read since the call's first read is
    /// not written again, and the tabs on it must fit it.
    #[test]
    fn placed_tabs_checked_against_stored_pages() {
        let letter = PageBox {
            number: 1,
            width: 612.0,
            height: 792.0,
            rotation: 0,
        };
        let opened = |checks: Vec<(u32, i64, i64)>| PlacedTabs {
            pages: vec![PagesWrite {
                document_id: 1,
                opened_blob: signxline_core::BlobId::new(),
                pages: Vec::new(),
                checks,
            }],
            ..PlacedTabs::default()
        };
        let none = BTreeMap::new();
        let kept = opened(vec![(1, 700, 10)]).checked_against(&none).unwrap();
        assert_eq!(kept.pages.len(), 1);
        let stored = BTreeMap::from([(1, vec![letter])]);
        let fits = opened(vec![(1, 611, 10)]).checked_against(&stored).unwrap();
        assert!(fits.pages.is_empty());
        for off in [(1, 612, 10), (2, 1, 1)] {
            assert_eq!(
                opened(vec![off]).checked_against(&stored).unwrap_err(),
                invalid_on(1)
            );
        }
    }

    #[test]
    fn sent_document_debug_hides_bytes() {
        let doc = SentDocument {
            document_id: 3,
            file_extension: "pdf".to_owned(),
            blob: BlobMeta {
                id: signxline_core::BlobId::new(),
                account_id: AccountId::new(),
                sha256: [0; 32],
                size: 21,
                content_type: "application/pdf".to_owned(),
                wrapped_dek: signxline_core::WrappedKey {
                    kek_id: "k".to_owned(),
                    nonce: [0; 12],
                    ciphertext: Vec::new(),
                },
                storage_key: "key".to_owned(),
                created_at: time::OffsetDateTime::UNIX_EPOCH,
            },
            stored: None,
            opened: None,
            bytes: Some(Bytes::from_static(b"%PDF-1.7 MARKER-9d-1")),
        };
        let shown = format!("{doc:?}");
        assert!(!shown.contains("MARKER"), "{shown}");
        assert!(!shown.contains("PDF"), "{shown}");
        assert!(shown.contains("bytes_len: Some(20)"), "{shown}");
    }
}
