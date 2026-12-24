//! The preparer and the send (Plan 1.4b Task 9c; spec §6, §7, §9.1, §11):
//! pages, anchor tabs, the fixed-tab check, the transform and its working
//! copy, the error mapping by the call in flight, the completeness check
//! before any write, the `prepare` audit event and the draft's prepare job.
//! The tests read real PDFs of the test writer through the in-process
//! `LocalRenderer` (`env_pdf()`), or answer with a `ScriptedRenderer`.

mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use common::pdf::{
    Doc, Page, form_pdf, hidden_text, letter_hello, many_x, pdf, radio_group, signed_form,
    text_field, two_pages,
};
use common::renderer::ScriptedRenderer;
use common::{
    Env, TEST_BUILD, account_path, assert_code, env, env_full, env_pdf, error_code, inline_doc,
    person,
};
use serde_json::{Value, json};
use signxline_api::jobs::{PREPARE_KIND, PURGE_KIND, draft_retention, purge};
use signxline_api::prepare::{DocumentWork, PrepareMode, PrepareWork, WorkerPreparer};
use signxline_api::render::{Call, PdfFailure, RenderFailure, Renderer, Reply};
use signxline_api::{ApiConfig, BuildId, PreparedInput, Preparer};
use signxline_core::EnvelopeId;
use signxline_core::envelope::EnvelopeStatus;
use signxline_core::geometry::{PageBox, round_px};
use signxline_core::tabs::TabType;
use signxline_core::tabs::transform::RecipientRef;
use signxline_pdf::{AnchorMatch, AnchorQuery};
use signxline_store::{
    AnchorSourceRow, BlobMeta, DocumentPrepRow, PageImageRow, PageRow, SourceState, TabFilter,
    TabKind, TabOrigin, TabRow,
};

const BAD: &str = "INVALID_REQUEST_PARAMETER";
/// A value only the test sends, so that finding it means it leaked.
const MARKER: &str = "MARKER-9c-5e1";

// ----------------------------------------------------------------- helpers

/// `POST /envelopes` with `definition`.
async fn create(e: &Env, token: &str, definition: &Value) -> (StatusCode, Value) {
    let path = account_path(e.a.id, "/envelopes");
    let (status, _, body) = e
        .call(
            "Envelopes_PostEnvelopes",
            Method::POST,
            &path,
            Some(token),
            Some(definition),
        )
        .await;
    (status, body)
}

/// The envelope ID of a `201` answer.
fn created_id(got: &(StatusCode, Value)) -> EnvelopeId {
    assert_eq!(got.0, StatusCode::CREATED, "{}", got.1);
    got.1["envelopeId"].as_str().unwrap().parse().unwrap()
}

/// `PUT /envelopes/{id}` with `status=sent`.
async fn send(e: &Env, token: &str, id: EnvelopeId) -> (StatusCode, Value) {
    let body = json!({"status": "sent"});
    e.on_envelope(
        ("Envelopes_PutEnvelope", Method::PUT),
        id,
        "",
        token,
        Some(&body),
    )
    .await
}

/// A document with `transformPdfFields`.
fn transformed(id: u32, bytes: &[u8]) -> Value {
    let mut doc = inline_doc(id, bytes);
    doc["transformPdfFields"] = json!("true");
    doc
}

/// A definition with these documents, signer 1 holding `tabs`, and signer 2.
fn definition(status: &str, documents: Vec<Value>, tabs: Value) -> Value {
    let mut one = person(1, 1);
    one["tabs"] = tabs;
    json!({
        "status": status,
        "documents": documents,
        "recipients": {"signers": [one, person(2, 1)]},
    })
}

/// A fixed tab on page 1 of document 1.
fn fixed(x: &str, y: &str) -> Value {
    json!({"documentId": "1", "pageNumber": "1", "xPosition": x, "yPosition": y})
}

async fn tabs_of(e: &Env, id: EnvelopeId) -> Vec<TabRow> {
    let mut tx = e.store.begin().await.unwrap();
    let rows = tx
        .tabs(e.a.id, &e.admin_viewer(), id, &TabFilter::default())
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    rows
}

async fn sources_of(e: &Env, id: EnvelopeId) -> Vec<AnchorSourceRow> {
    let mut tx = e.store.begin().await.unwrap();
    let rows = tx
        .anchor_sources(e.a.id, &e.admin_viewer(), id)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    rows
}

async fn preps_of(e: &Env, id: EnvelopeId) -> Vec<DocumentPrepRow> {
    let mut tx = e.store.begin().await.unwrap();
    let rows = tx
        .document_preps(e.a.id, &e.admin_viewer(), id)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    rows
}

async fn pages_of(e: &Env, id: EnvelopeId, document_id: u32) -> Vec<PageRow> {
    let mut tx = e.store.begin().await.unwrap();
    let rows = tx
        .pages(e.a.id, &e.admin_viewer(), id, document_id)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    rows
}

async fn actions(e: &Env, id: EnvelopeId) -> Vec<String> {
    e.audit_records(id)
        .await
        .into_iter()
        .map(|r| r.action)
        .collect()
}

/// The tabs of this origin.
fn with_origin(tabs: &[TabRow], origin: TabOrigin) -> Vec<TabRow> {
    tabs.iter()
        .filter(|t| t.origin == origin)
        .cloned()
        .collect()
}

/// The tabs placed from anchors.
fn anchored(tabs: &[TabRow]) -> Vec<TabRow> {
    tabs.iter()
        .filter(|t| matches!(t.origin, TabOrigin::Anchor { .. }))
        .cloned()
        .collect()
}

/// The boxes `signxline_pdf` finds for `text` in `bytes`.
fn boxes(bytes: &[u8], text: &str) -> Vec<AnchorMatch> {
    let doc = signxline_pdf::Document::open(bytes.to_vec()).unwrap();
    doc.find_anchors(&[AnchorQuery::new(text)])
        .unwrap()
        .remove(0)
}

/// The stored bytes of a blob of account A.
async fn blob_bytes(e: &Env, meta: &BlobMeta) -> Vec<u8> {
    e.api.blobs.get(&e.a, meta).await.unwrap()
}

/// The message of an error body.
fn message(body: &Value) -> &str {
    body["message"].as_str().unwrap_or("")
}

/// A Letter page box.
fn letter_box() -> PageBox {
    PageBox {
        number: 1,
        width: 612.0,
        height: 792.0,
        rotation: 0,
    }
}

/// What a document of one Letter page without fields answers.
fn ok_reply(call: &Call) -> Result<Reply, PdfFailure> {
    match call {
        Call::Open => Ok(Reply::Pages(vec![letter_box()])),
        Call::HasSignatures => Ok(Reply::Signed(false)),
        Call::FormFields { .. } => Ok(Reply::Fields(Vec::new())),
        Call::RemoveFormFields => Ok(Reply::Unchanged),
        Call::FindAnchors { queries, .. } => Ok(Reply::Matches(vec![Vec::new(); queries.len()])),
        Call::StampCheck { .. } => Ok(Reply::Stamped),
        Call::Render { .. } => Err(PdfFailure::Internal),
    }
}

/// The environment whose preparer is the worker's on `renderer`.
async fn scripted_env(renderer: &Arc<ScriptedRenderer>) -> Env {
    let renderer: Arc<dyn Renderer> = renderer.clone();
    let preparer = WorkerPreparer::new(renderer, BuildId::new(TEST_BUILD));
    env_full(ApiConfig::default(), Some(Arc::new(preparer))).await
}

// ------------------------------------------------------------------- pages

#[tokio::test]
async fn send_prepares_pages() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let got = create(
        &e,
        &token,
        &definition("sent", vec![inline_doc(1, &two_pages())], json!({})),
    )
    .await;
    let id = created_id(&got);
    assert_eq!(got.1["status"], "sent");
    let pages: Vec<(u32, f64, f64, u16)> = pages_of(&e, id, 1)
        .await
        .iter()
        .map(|p| (p.page, p.width, p.height, p.rotation))
        .collect();
    assert_eq!(pages, vec![(1, 612.0, 792.0, 0), (2, 792.0, 612.0, 90)]);
    let prep = &preps_of(&e, id).await[0];
    assert_eq!(prep.prepared_build.as_deref(), Some(TEST_BUILD));
    assert_eq!(prep.page_count, Some(2));
    assert_eq!(actions(&e, id).await, vec!["create", "prepare", "send"]);
    let prepare = &e.audit_records(id).await[1];
    assert_eq!(prepare.details["document_ids"], "1");
    // The create's one write: no compare-and-set ran.
    assert_eq!(e.read_envelope(id).await.version, 1);
}

#[tokio::test]
async fn documents_answer_pages() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let id = created_id(
        &create(
            &e,
            &token,
            &definition("sent", vec![inline_doc(1, &two_pages())], json!({})),
        )
        .await,
    );
    let first = document_pages(&e, &token, id).await;
    let pages = first.as_array().unwrap();
    assert_eq!(pages.len(), 2);
    for (page, (sequence, width, height)) in
        pages.iter().zip([("1", "612", "792"), ("2", "792", "612")])
    {
        assert_eq!(page["sequence"], sequence);
        assert_eq!(page["width"], width);
        assert_eq!(page["height"], height);
        assert_eq!(page["dpi"], "72");
        assert!(page.get("imageBytes").is_none(), "{page}");
        let page_id: &str = page["pageId"].as_str().unwrap();
        assert!(uuid::Uuid::parse_str(page_id).is_ok(), "{page_id}");
    }
    assert_eq!(document_pages(&e, &token, id).await, first);

    let path = account_path(e.a.id, &format!("/envelopes/{id}?include=documents"));
    let (status, _, envelope) = e
        .call(
            "Envelopes_GetEnvelope",
            Method::GET,
            &path,
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{envelope}");
    assert_eq!(envelope["envelopeDocuments"][0]["pages"], first);
    let path = account_path(
        e.a.id,
        &format!("/envelopes?envelope_ids={id}&include=documents"),
    );
    let (status, _, list) = e
        .call(
            "Envelopes_GetEnvelopes",
            Method::GET,
            &path,
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["envelopes"][0]["envelopeDocuments"][0]["pages"], first);
}

/// The `pages` of document 1 that `GET …/documents` answers.
async fn document_pages(e: &Env, token: &str, id: EnvelopeId) -> Value {
    let path = account_path(e.a.id, &format!("/envelopes/{id}/documents"));
    let (status, _, body) = e
        .call(
            "Documents_GetDocuments",
            Method::GET,
            &path,
            Some(token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["envelopeDocuments"][0]["pages"].clone()
}

// ----------------------------------------------------------------- anchors

#[tokio::test]
async fn anchor_tabs_placed_inline() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let tab = json!({"anchorString": "/sn1/", "anchorXOffset": "10", "anchorYOffset": "20"});
    let id = created_id(
        &create(
            &e,
            &token,
            &definition(
                "sent",
                vec![inline_doc(1, &two_pages())],
                json!({"signHereTabs": [tab]}),
            ),
        )
        .await,
    );
    let sources = sources_of(&e, id).await;
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].state, SourceState::Placed);
    let placed = anchored(&tabs_of(&e, id).await);
    assert_eq!(placed.len(), 2, "{placed:?}");
    assert_eq!(placed[0].tab_id, sources[0].source_id);
    assert_ne!(placed[1].tab_id, sources[0].source_id);
    let found = boxes(&two_pages(), "/sn1/");
    assert_eq!(found.len(), 2);
    for (tab, m) in placed.iter().zip(&found) {
        let p = tab.position.unwrap();
        assert_eq!(tab.document_id, Some(1));
        assert_eq!(p.page, m.page);
        assert_eq!(p.x, round_px(m.first.x + 10.0));
        assert_eq!(p.y, round_px(m.first.y + 20.0));
        assert_eq!((p.width, p.height), (140, 40));
        assert_eq!(tab.recipient_id, 1);
    }
    assert_eq!(actions(&e, id).await, vec!["create", "prepare", "send"]);
}

#[tokio::test]
async fn anchor_not_found_fails_send() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![inline_doc(1, &letter_hello())],
            json!({"signHereTabs": [{"anchorString": "/zz/"}]}),
        ),
    )
    .await;
    assert_code(&got, "ANCHOR_TAB_STRING_NOT_FOUND");
    assert!(message(&got.1).contains("document 1"), "{}", got.1);
    assert!(!got.1.to_string().contains("/zz/"), "{}", got.1);
    assert_eq!(e.envelope_count().await, 0);
    assert_eq!(e.blob_count(), 0);

    let tab = json!({"anchorString": "/zz/", "anchorIgnoreIfNotPresent": "true"});
    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![inline_doc(1, &letter_hello())],
            json!({"signHereTabs": [tab]}),
        ),
    )
    .await;
    let id = created_id(&got);
    assert_eq!(got.1["status"], "sent");
    assert!(anchored(&tabs_of(&e, id).await).is_empty());
    assert_eq!(sources_of(&e, id).await[0].state, SourceState::Absent);
}

#[tokio::test]
async fn anchors_search_every_document() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let bytes = pdf(&[Page::with_text("Sign /sn1/ here")]);
    let tab = json!({"documentId": "2", "anchorString": "/sn1/"});
    let id = created_id(
        &create(
            &e,
            &token,
            &definition(
                "sent",
                vec![inline_doc(1, &bytes), inline_doc(2, &bytes)],
                json!({"signHereTabs": [tab]}),
            ),
        )
        .await,
    );
    let mut documents: Vec<u32> = anchored(&tabs_of(&e, id).await)
        .iter()
        .map(|t| t.document_id.unwrap())
        .collect();
    documents.sort_unstable();
    assert_eq!(documents, vec![1, 2]);
}

#[tokio::test]
async fn hidden_anchor_text_found() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let bytes = hidden_text("/hs1/");
    let id = created_id(
        &create(
            &e,
            &token,
            &definition(
                "sent",
                vec![inline_doc(1, &bytes)],
                json!({"signHereTabs": [{"anchorString": "/hs1/"}]}),
            ),
        )
        .await,
    );
    let placed = anchored(&tabs_of(&e, id).await);
    let found = boxes(&bytes, "/hs1/");
    assert_eq!((placed.len(), found.len()), (1, 1));
    let p = placed[0].position.unwrap();
    assert_eq!(p.x, round_px(found[0].first.x));
    assert_eq!(p.y, round_px(found[0].first.y));
}

#[tokio::test]
async fn anchor_match_limits() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    for count in [1001, 1002] {
        let got = create(
            &e,
            &token,
            &definition(
                "sent",
                vec![inline_doc(1, &many_x(count))],
                json!({"textTabs": [{"anchorString": "x"}]}),
            ),
        )
        .await;
        assert_code(&got, BAD);
        assert!(message(&got.1).contains("document 1"), "{count}: {}", got.1);
    }
    assert_eq!(e.envelope_count().await, 0);
    assert_eq!(e.blob_count(), 0);
}

// -------------------------------------------------------------- fixed tabs

#[tokio::test]
async fn fixed_tab_off_page_fails() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![inline_doc(1, &letter_hello())],
            json!({"textTabs": [fixed("612", "20")]}),
        ),
    )
    .await;
    assert_code(&got, BAD);
    assert!(message(&got.1).contains("document 1"), "{}", got.1);
    assert_eq!(e.envelope_count().await, 0);
    assert_eq!(e.blob_count(), 0);

    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![inline_doc(1, &letter_hello())],
            json!({"textTabs": [fixed("611", "791")]}),
        ),
    )
    .await;
    let id = created_id(&got);
    assert_eq!(got.1["status"], "sent");
    let fixed_tabs = with_origin(&tabs_of(&e, id).await, TabOrigin::Fixed);
    assert_eq!(fixed_tabs.len(), 1);
    let p = fixed_tabs[0].position.unwrap();
    assert_eq!((p.x, p.y), (611, 791));
}

// --------------------------------------------------------------- transform

#[tokio::test]
async fn transform_makes_tabs() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let original = form_pdf();
    let got = create(
        &e,
        &token,
        &definition("sent", vec![transformed(1, &original)], json!({})),
    )
    .await;
    let id = created_id(&got);
    let tabs = tabs_of(&e, id).await;
    let made = with_origin(&tabs, TabOrigin::Transform { document_id: 1 });
    assert!(!made.is_empty());
    assert_eq!(made.len(), tabs.len());
    assert!(made.iter().all(|t| t.recipient_id == 1), "{made:?}");
    let prep = &preps_of(&e, id).await[0];
    let working = e
        .read_blob_meta(prep.working_blob_id.unwrap())
        .await
        .unwrap();
    let copy = signxline_pdf::Document::open(blob_bytes(&e, &working).await).unwrap();
    assert!(copy.form_fields().unwrap().is_empty());
    let document = &e.read_documents(id).await[0];
    assert_eq!(e.read_content(document).await, original);
    assert_eq!(actions(&e, id).await, vec!["create", "prepare", "send"]);

    let mut doc = transformed(1, &original);
    doc["assignTabsToRecipientId"] = json!("2");
    let id = created_id(&create(&e, &token, &definition("sent", vec![doc], json!({}))).await);
    let made = with_origin(
        &tabs_of(&e, id).await,
        TabOrigin::Transform { document_id: 1 },
    );
    assert!(!made.is_empty());
    assert!(made.iter().all(|t| t.recipient_id == 2), "{made:?}");

    let envelopes = e.envelope_count().await;
    let blobs = e.blob_count();
    let mut doc = transformed(1, &original);
    doc["assignTabsToRecipientId"] = json!("9");
    let got = create(&e, &token, &definition("sent", vec![doc], json!({}))).await;
    assert_code(&got, BAD);
    assert_eq!(e.envelope_count().await, envelopes);
    assert_eq!(e.blob_count(), blobs);
}

/// Prepares the draft `id` (document 1, `form_pdf`, transformed) as a
/// direct `WorkerPreparer` run, writes its working copy and its mark, then
/// clears the mark: the state a re-transform starts from. Returns the
/// first working copy's meta.
async fn prepared_then_unmarked(e: &Env, id: EnvelopeId) -> BlobMeta {
    let renderer: Arc<dyn Renderer> = e.renderer.clone();
    let preparer = WorkerPreparer::new(renderer, BuildId::new(TEST_BUILD));
    let mut work = PrepareWork::of(&[]);
    work.mode = PrepareMode::Job;
    work.documents.push(DocumentWork {
        input: PreparedInput {
            document_id: 1,
            file_extension: "pdf".to_owned(),
            bytes: form_pdf().into(),
        },
        transform: true,
        assign_to: None,
        prepared: false,
        pages: None,
    });
    work.recipients = vec![RecipientRef {
        recipient_id: 1,
        signer: true,
        routing_order: 1,
    }];
    let prepared = preparer.prepare(&work).await.unwrap();
    assert!(!prepared.transformed[0].1.is_empty());
    let bytes = prepared.working_copies[0].1.clone().unwrap();
    let meta = e
        .api
        .blobs
        .put(&e.a, "application/pdf", &bytes)
        .await
        .unwrap();
    let viewer = e.admin_viewer();
    let mut tx = e.store.begin().await.unwrap();
    tx.insert_blob_meta(&meta).await.unwrap();
    let mut prep = tx
        .document_preps(e.a.id, &viewer, id)
        .await
        .unwrap()
        .remove(0);
    prep.working_blob_id = Some(meta.id);
    prep.prepared_build = Some(TEST_BUILD.to_owned());
    prep.page_count = Some(1);
    assert!(
        tx.set_document_prep(e.a.id, &viewer, id, &prep)
            .await
            .unwrap()
    );
    // The mark cleared, as a change of the draft would.
    prep.prepared_build = None;
    prep.page_count = None;
    assert!(
        tx.set_document_prep(e.a.id, &viewer, id, &prep)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    meta
}

#[tokio::test]
async fn retransform_reads_the_original() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let id = created_id(
        &create(
            &e,
            &token,
            &definition("created", vec![transformed(1, &form_pdf())], json!({})),
        )
        .await,
    );
    let first = prepared_then_unmarked(&e, id).await;
    e.renderer.clear();
    let (status, got) = send(&e, &token, id).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let requests = e.renderer.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].document.to_vec(), form_pdf());
    assert!(
        requests[0]
            .calls
            .iter()
            .any(|c| matches!(c, Call::FormFields { .. }))
    );
    let made = with_origin(
        &tabs_of(&e, id).await,
        TabOrigin::Transform { document_id: 1 },
    );
    assert!(!made.is_empty());
    let prep = &preps_of(&e, id).await[0];
    let now = prep.working_blob_id.unwrap();
    assert_ne!(now, first.id);
    assert!(e.read_blob_meta(now).await.is_some());
    assert!(e.read_blob_meta(first.id).await.is_none());
    assert!(!e.blob_dir.join(&first.storage_key).exists());
    assert_eq!(actions(&e, id).await, vec!["create", "prepare", "send"]);
}

/// [`prepared_then_unmarked`], then an image of the first working copy
/// cached. Returns the working copy's and the image's metas.
async fn prepared_with_image(e: &Env, id: EnvelopeId) -> (BlobMeta, BlobMeta) {
    let first = prepared_then_unmarked(e, id).await;
    let image = e
        .api
        .blobs
        .put(&e.a, "image/png", b"not-a-real-png")
        .await
        .unwrap();
    let mut tx = e.store.begin().await.unwrap();
    tx.insert_blob_meta(&image).await.unwrap();
    let row = PageImageRow {
        envelope_id: id,
        document_id: 1,
        rendered_blob_id: first.id,
        page: 1,
        width: 100,
        height: 129,
        blob_id: image.id,
    };
    assert!(
        tx.insert_page_image_if_current(e.a.id, &e.admin_viewer(), id, &row)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    (first, image)
}

#[tokio::test]
async fn retransform_with_cached_image() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let draft = || definition("created", vec![transformed(1, &form_pdf())], json!({}));
    let id = created_id(&create(&e, &token, &draft()).await);
    let (first, image) = prepared_with_image(&e, id).await;
    let (status, got) = send(&e, &token, id).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    for meta in [&first, &image] {
        assert!(e.read_blob_meta(meta.id).await.is_none());
        assert!(!e.blob_dir.join(&meta.storage_key).exists());
    }
    let now = preps_of(&e, id).await[0].working_blob_id.unwrap();
    assert_ne!(now, first.id);
    assert!(e.read_blob_meta(now).await.is_some());

    // READING: a sent envelope is never purged, so `purge_draft` is checked
    // on a second draft in the same state: it leaves no `blob` row of it.
    let id = created_id(&create(&e, &token, &draft()).await);
    let (first, image) = prepared_with_image(&e, id).await;
    let original = e.read_documents(id).await[0].blob_id;
    let path = account_path(e.a.id, "/folders/recyclebin");
    let body = json!({"envelopeIds": [id.to_string()]});
    let (status, _, got) = e
        .call(
            "Folders_PutFolderById",
            Method::PUT,
            &path,
            Some(&token),
            Some(&body),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let (_, job) = e.faults.enqueued(PURGE_KIND).pop().unwrap();
    let later = e.read_envelope(id).await.deleted_at.unwrap() + time::Duration::days(400);
    let retention = draft_retention(&e.api.config);
    purge(&*e.api.store, &e.api.blobs, &job.payload, retention, later)
        .await
        .unwrap();
    let mut tx = e.store.begin().await.unwrap();
    let gone = tx
        .get_envelope(e.a.id, id, &e.admin_viewer())
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert!(gone.is_none(), "the draft was not purged");
    for blob in [original, first.id, image.id] {
        assert!(e.read_blob_meta(blob).await.is_none());
    }
}

#[tokio::test]
async fn signed_form_refused() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let got = create(
        &e,
        &token,
        &definition("sent", vec![transformed(1, &signed_form())], json!({})),
    )
    .await;
    assert_code(&got, "UNABLE_TO_LOAD_DOCUMENT");
    assert_eq!(e.envelope_count().await, 0);
    assert_eq!(e.blob_count(), 0);

    let got = create(
        &e,
        &token,
        &definition("sent", vec![inline_doc(1, &signed_form())], json!({})),
    )
    .await;
    let id = created_id(&got);
    assert_eq!(got.1["status"], "sent");
    assert_eq!(preps_of(&e, id).await[0].working_blob_id, None);
    let document = &e.read_documents(id).await[0];
    assert_eq!(e.read_content(document).await, signed_form());
    assert!(tabs_of(&e, id).await.is_empty());
}

#[tokio::test]
async fn signed_wins_over_later_errors() {
    let refuse_rewrite = ScriptedRenderer::by_call(|call| match call {
        Call::HasSignatures => Ok(Reply::Signed(true)),
        Call::RemoveFormFields => Err(PdfFailure::CannotRewrite),
        other => ok_reply(other),
    });
    // `Cpu` at `FormFields`, after `Open` and `HasSignatures` answered.
    let cpu = ScriptedRenderer::failing(RenderFailure::Cpu, 2);
    for renderer in [refuse_rewrite, cpu] {
        let e = scripted_env(&renderer).await;
        let token = e.token_a(&e.sender_a).await;
        let got = create(
            &e,
            &token,
            &definition("sent", vec![transformed(1, &form_pdf())], json!({})),
        )
        .await;
        assert_code(&got, "UNABLE_TO_LOAD_DOCUMENT");
        assert_eq!(e.envelope_count().await, 0);
    }
}

#[tokio::test]
async fn stamp_check_failure_fails_send() {
    for failure in [PdfFailure::UnsupportedText, PdfFailure::CannotRewrite] {
        let renderer = ScriptedRenderer::by_call(move |call| match call {
            Call::StampCheck { .. } => Err(failure),
            other => ok_reply(other),
        });
        let e = scripted_env(&renderer).await;
        let token = e.token_a(&e.sender_a).await;
        let got = create(
            &e,
            &token,
            &definition("sent", vec![inline_doc(1, &letter_hello())], json!({})),
        )
        .await;
        assert_code(&got, "PDF_VALIDATION_FAILED");
        let requests = renderer.requests();
        assert_eq!(requests.len(), 1);
        for request in &requests {
            let stamps = request
                .calls
                .iter()
                .filter(|c| matches!(c, Call::StampCheck { .. }))
                .count();
            assert_eq!(stamps, 1);
        }
    }
}

/// What a create with `status=sent` of `letter_hello`, with an anchor tab
/// and, when `transform`, the transform, answers through `renderer`.
async fn answer_of(renderer: &Arc<ScriptedRenderer>, transform: bool) -> (StatusCode, Value) {
    let e = scripted_env(renderer).await;
    let token = e.token_a(&e.sender_a).await;
    let doc = if transform {
        transformed(1, &letter_hello())
    } else {
        inline_doc(1, &letter_hello())
    };
    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![doc],
            json!({"signHereTabs": [{"anchorString": "/a/", "anchorIgnoreIfNotPresent": "true"}]}),
        ),
    )
    .await;
    assert_eq!(e.envelope_count().await, 0, "{}", got.1);
    got
}

#[tokio::test]
async fn error_mapping() {
    // The calls of a document with an anchor: Open, HasSignatures,
    // FindAnchors, StampCheck.
    let got = answer_of(&ScriptedRenderer::failing(RenderFailure::Cpu, 2), false).await;
    assert_code(&got, "ANCHOR_TAG_PROCESSING_FAILURE");
    let got = answer_of(&ScriptedRenderer::failing(RenderFailure::Cpu, 0), false).await;
    assert_code(&got, "PDF_VALIDATION_FAILED");
    for failure in [
        RenderFailure::Wall,
        RenderFailure::Aborted,
        RenderFailure::TooLarge,
        RenderFailure::Crashed {
            detail: "test".to_owned(),
        },
    ] {
        for (at, code) in [
            (0, "PDF_VALIDATION_FAILED"),
            (1, "PDF_VALIDATION_FAILED"),
            (2, "ANCHOR_TAG_PROCESSING_FAILURE"),
            (3, "PDF_VALIDATION_FAILED"),
        ] {
            let got = answer_of(&ScriptedRenderer::failing(failure.clone(), at), false).await;
            assert_code(&got, code);
        }
    }
    for failure in [
        RenderFailure::Protocol,
        RenderFailure::Unavailable,
        RenderFailure::Busy,
    ] {
        let got = answer_of(&ScriptedRenderer::failing(failure, 0), false).await;
        assert_eq!(got.0, StatusCode::INTERNAL_SERVER_ERROR, "{}", got.1);
        assert_eq!(got.1, Value::Null);
    }

    // A library failure, by the call it came from.
    for failure in [
        PdfFailure::PasswordRequired,
        PdfFailure::UnsupportedEncryption,
        PdfFailure::Malformed,
        PdfFailure::NoPages,
        PdfFailure::InvalidSize,
        PdfFailure::TooComplex,
        PdfFailure::UnsupportedText,
        PdfFailure::CannotRewrite,
        PdfFailure::Internal,
    ] {
        let at_open = ScriptedRenderer::by_call(move |call| match call {
            Call::Open => Err(failure),
            other => ok_reply(other),
        });
        assert_code(&answer_of(&at_open, false).await, "PDF_VALIDATION_FAILED");
        let at_anchors = ScriptedRenderer::by_call(move |call| match call {
            Call::FindAnchors { .. } => Err(failure),
            other => ok_reply(other),
        });
        assert_code(
            &answer_of(&at_anchors, false).await,
            "ANCHOR_TAG_PROCESSING_FAILURE",
        );
        let at_fields = ScriptedRenderer::by_call(move |call| match call {
            Call::FormFields { .. } => Err(failure),
            other => ok_reply(other),
        });
        assert_code(&answer_of(&at_fields, true).await, "PDF_VALIDATION_FAILED");
    }
    let too_many_matches = ScriptedRenderer::by_call(|call| match call {
        Call::FindAnchors { .. } => Err(PdfFailure::TooManyMatches),
        other => ok_reply(other),
    });
    assert_code(&answer_of(&too_many_matches, false).await, BAD);
    let too_many_fields = ScriptedRenderer::by_call(|call| match call {
        Call::FormFields { .. } => Err(PdfFailure::TooManyFields),
        other => ok_reply(other),
    });
    assert_code(&answer_of(&too_many_fields, true).await, BAD);

    // READING: on a document with the transform, a limit or a crash after
    // `HasSignatures` has answered is `UNABLE_TO_LOAD_DOCUMENT`, as its
    // answer is not known (it may have been `Signed(true)`).
    let got = answer_of(&ScriptedRenderer::failing(RenderFailure::Cpu, 0), true).await;
    assert_code(&got, "PDF_VALIDATION_FAILED");
    let got = answer_of(&ScriptedRenderer::failing(RenderFailure::Cpu, 3), true).await;
    assert_code(&got, "UNABLE_TO_LOAD_DOCUMENT");
}

#[tokio::test]
async fn form_without_fields_writes_no_working_copy() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let got = create(
        &e,
        &token,
        &definition("sent", vec![transformed(1, &letter_hello())], json!({})),
    )
    .await;
    let id = created_id(&got);
    assert_eq!(got.1["status"], "sent");
    let prep = &preps_of(&e, id).await[0];
    assert_eq!(prep.working_blob_id, None);
    assert_eq!(prep.prepared_build.as_deref(), Some(TEST_BUILD));
    assert!(tabs_of(&e, id).await.is_empty());
    assert_eq!(e.blob_count(), 1);
}

#[tokio::test]
async fn draft_enqueues_prepare() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let id = created_id(
        &create(
            &e,
            &token,
            &definition("created", vec![inline_doc(1, &letter_hello())], json!({})),
        )
        .await,
    );
    let jobs = e.faults.enqueued(PREPARE_KIND);
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0].1;
    assert_eq!(job.dedupe_key, Some(format!("prepare:{id}:1")));
    assert_eq!(job.payload["senderUserId"], e.sender_a.id.to_string());
    assert_eq!(job.payload["envelopeId"], id.to_string());
    assert_eq!(job.payload["accountId"], e.a.id.to_string());
    assert_eq!(job.payload["version"], 1);

    created_id(
        &create(
            &e,
            &token,
            &definition("sent", vec![inline_doc(1, &letter_hello())], json!({})),
        )
        .await,
    );
    assert_eq!(e.faults.enqueued(PREPARE_KIND).len(), 1);
}

#[tokio::test]
async fn transform_refusal_names_the_type() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let rect = [72.0, 600.0, 272.0, 620.0];
    let zip = Doc::new(vec![Page::default()])
        .field(text_field("DocusignZIP5Code", 1, rect, None))
        .build();
    let got = create(
        &e,
        &token,
        &definition("sent", vec![transformed(1, &zip)], json!({})),
    )
    .await;
    assert_code(&got, "NOT_IMPLEMENTED_IN_THIS_RELEASE");
    assert!(message(&got.1).contains("zip"), "{}", got.1);
    assert!(!got.1.to_string().contains("DocusignZIP5Code"), "{}", got.1);

    let number = Doc::new(vec![Page::default()])
        .field(text_field("DocusignNumber", 1, rect, Some("abc")))
        .build();
    let got = create(
        &e,
        &token,
        &definition("sent", vec![transformed(1, &number)], json!({})),
    )
    .await;
    assert_code(&got, BAD);
    assert!(message(&got.1).contains("document 1"), "{}", got.1);
    assert!(!got.1.to_string().contains("DocusignNumber"), "{}", got.1);

    let mut doc = transformed(1, &form_pdf());
    doc["assignTabsToRecipientId"] = json!("3");
    let definition = json!({
        "status": "sent",
        "documents": [doc],
        "recipients": {"signers": [person(1, 1)], "carbonCopies": [person(3, 1)]},
    });
    assert_code(&create(&e, &token, &definition).await, BAD);
    assert_eq!(e.envelope_count().await, 0);
    assert_eq!(e.blob_count(), 0);
}

#[tokio::test]
async fn transform_label_match_checked() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let rect = [300.0, 600.0, 400.0, 620.0];
    let form = |value: &str| {
        Doc::new(vec![
            Page::with_text("/tt/").text(72.0, 500.0, 12.0, "/tt/"),
        ])
        .field(text_field("Total", 1, rect, Some(value)))
        .build()
    };
    let labelled = |extra: Value| {
        let mut tab = fixed("10", "20");
        tab["tabLabel"] = json!("Total");
        for (key, value) in extra.as_object().unwrap() {
            tab[key] = value.clone();
        }
        tab
    };

    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![transformed(1, &form("abc"))],
            json!({"numberTabs": [labelled(json!({}))]}),
        ),
    )
    .await;
    assert_code(&got, BAD);
    assert!(message(&got.1).contains("document 1"), "{}", got.1);
    for hidden in ["Total", "abc"] {
        assert!(!got.1.to_string().contains(hidden), "{hidden}: {}", got.1);
    }
    assert_eq!(e.envelope_count().await, 0);

    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![transformed(1, &form("12"))],
            json!({"numberTabs": [labelled(json!({}))]}),
        ),
    )
    .await;
    let id = created_id(&got);
    let tabs = tabs_of(&e, id).await;
    let number = with_origin(&tabs, TabOrigin::Fixed);
    assert_eq!(number.len(), 1);
    assert_eq!(number[0].value, "12");
    let made = with_origin(&tabs, TabOrigin::Transform { document_id: 1 });
    assert!(made.iter().all(|t| t.label != "Total"), "{made:?}");

    for tabs in [
        json!({"textTabs": [labelled(json!({})), labelled(json!({"xPosition": "50"}))]}),
        json!({"signHereTabs": [labelled(json!({}))]}),
    ] {
        let got = create(
            &e,
            &token,
            &definition("sent", vec![transformed(1, &form("12"))], tabs),
        )
        .await;
        assert_code(&got, BAD);
    }

    let source = json!({"anchorString": "/tt/", "tabLabel": "Total"});
    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![transformed(1, &form("12"))],
            json!({"textTabs": [source]}),
        ),
    )
    .await;
    let id = created_id(&got);
    let placed = anchored(&tabs_of(&e, id).await);
    assert_eq!(placed.len(), 2, "{placed:?}");
    assert!(placed.iter().all(|t| t.value == "12"));
    assert_eq!(sources_of(&e, id).await[0].fields.value, "12");
}

#[tokio::test]
async fn radio_groups_in_preparation() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let bytes = pdf(&[Page::with_text("Pick /sn1/ here")]);
    let group = json!({"documentId": "2", "groupName": "g", "radios": [
        {"anchorString": "/sn1/", "value": "a"},
    ]});
    let id = created_id(
        &create(
            &e,
            &token,
            &definition(
                "sent",
                vec![inline_doc(1, &bytes), inline_doc(2, &bytes)],
                json!({"radioGroupTabs": [group]}),
            ),
        )
        .await,
    );
    let tabs = tabs_of(&e, id).await;
    let radios: Vec<&TabRow> = tabs
        .iter()
        .filter(|t| t.tab_type == TabKind::Radio)
        .collect();
    assert_eq!(radios.len(), 1, "{tabs:?}");
    assert_eq!(radios[0].document_id, Some(2));
    assert!(matches!(radios[0].origin, TabOrigin::Anchor { .. }));
    let group_row = tabs
        .iter()
        .find(|t| t.tab_type == TabKind::Tab(TabType::RadioGroup))
        .unwrap();
    assert_eq!(radios[0].parent_tab_id, Some(group_row.tab_id));

    let form = Doc::new(vec![Page::default()])
        .field(radio_group(
            "DocusignRadioColor",
            &[
                (1, [72.0, 520.0, 86.0, 534.0], "red"),
                (1, [100.0, 520.0, 114.0, 534.0], "blue"),
            ],
            None,
        ))
        .build();
    let sent_group = json!({"documentId": "1", "groupName": "DocusignRadioColor", "radios": [
        {"pageNumber": "1", "xPosition": "10", "yPosition": "10", "value": "a"},
    ]});
    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![transformed(1, &form)],
            json!({"radioGroupTabs": [sent_group]}),
        ),
    )
    .await;
    assert_code(&got, BAD);
    assert!(message(&got.1).contains("document 1"), "{}", got.1);
    assert_eq!(e.envelope_count().await, 1);
}

#[tokio::test]
async fn error_messages_name_ids_only() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let anchored_tab =
        json!({"anchorString": MARKER, "value": MARKER, "tabLabel": MARKER, "tooltip": MARKER});
    let mut off_page = fixed("700", "20");
    off_page["value"] = json!(MARKER);
    off_page["tabLabel"] = json!(MARKER);
    off_page["tooltip"] = json!(MARKER);
    let form = Doc::new(vec![Page::default()])
        .field(text_field(
            MARKER,
            1,
            [300.0, 600.0, 400.0, 620.0],
            Some(MARKER),
        ))
        .build();
    let mut number = fixed("10", "20");
    number["tabLabel"] = json!(MARKER);
    let mut bodies = Vec::new();
    for definition in [
        definition(
            "sent",
            vec![inline_doc(1, &letter_hello())],
            json!({"textTabs": [anchored_tab]}),
        ),
        definition(
            "sent",
            vec![inline_doc(1, &letter_hello())],
            json!({"textTabs": [off_page]}),
        ),
        definition(
            "sent",
            vec![transformed(1, &form)],
            json!({"numberTabs": [number]}),
        ),
    ] {
        let got = create(&e, &token, &definition).await;
        assert_eq!(got.0, StatusCode::BAD_REQUEST, "{}", got.1);
        assert!(!error_code(&got.1).is_empty(), "{}", got.1);
        bodies.push(got.1);
    }
    for body in &bodies {
        assert!(!body.to_string().contains("MARKER"), "{body}");
    }
    assert_eq!(e.envelope_count().await, 0);
}

// ------------------------------------------------------------- draft sends

#[tokio::test]
async fn draft_put_send_prepares() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let id = created_id(
        &create(
            &e,
            &token,
            &definition(
                "created",
                vec![inline_doc(1, &letter_hello())],
                json!({"textTabs": [fixed("10", "20")]}),
            ),
        )
        .await,
    );
    let before = tabs_of(&e, id).await;
    let (status, got) = send(&e, &token, id).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(e.read_envelope(id).await.status, EnvelopeStatus::Sent);
    assert_eq!(tabs_of(&e, id).await, before);
    assert_eq!(pages_of(&e, id, 1).await.len(), 1);
    assert_eq!(actions(&e, id).await, vec!["create", "prepare", "send"]);

    let id = created_id(
        &create(
            &e,
            &token,
            &definition("created", vec![transformed(1, &form_pdf())], json!({})),
        )
        .await,
    );
    let (status, got) = send(&e, &token, id).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(e.read_envelope(id).await.status, EnvelopeStatus::Sent);
    let made = with_origin(
        &tabs_of(&e, id).await,
        TabOrigin::Transform { document_id: 1 },
    );
    assert!(!made.is_empty());
    let working = preps_of(&e, id).await[0].working_blob_id.unwrap();
    assert!(e.read_blob_meta(working).await.is_some());
    assert_eq!(actions(&e, id).await, vec!["create", "prepare", "send"]);
}

/// The stored preparation state of document `document_id`.
async fn prep_of(e: &Env, id: EnvelopeId, document_id: u32) -> DocumentPrepRow {
    preps_of(e, id)
        .await
        .into_iter()
        .find(|p| p.document_id == document_id)
        .unwrap()
}

/// Brief point 1, spec §7.1: `transformPdfFields` is each document's own.
/// `PUT …/documents` stores it, and `assignTabsToRecipientId`, for each
/// document it adds; a document without the flag is not transformed,
/// although the envelope's flag is set.
#[tokio::test]
async fn put_documents_keeps_each_documents_flag() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let id = created_id(
        &create(
            &e,
            &token,
            &definition("created", vec![transformed(1, &form_pdf())], json!({})),
        )
        .await,
    );
    let mut third = transformed(3, &form_pdf());
    third["assignTabsToRecipientId"] = json!("2");
    let body = json!({"documents": [inline_doc(2, &form_pdf()), third]});
    let (status, got) = e
        .on_envelope(
            ("Documents_PutDocuments", Method::PUT),
            id,
            "/documents",
            &token,
            Some(&body),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert!(e.read_envelope(id).await.transform_pdf_fields);
    let second = prep_of(&e, id, 2).await;
    assert!(!second.transform_pdf_fields);
    assert_eq!(second.assign_tabs_to_recipient_id, None);
    let stored = prep_of(&e, id, 3).await;
    assert!(stored.transform_pdf_fields);
    assert_eq!(stored.assign_tabs_to_recipient_id, Some(2));

    let (status, got) = send(&e, &token, id).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let tabs = tabs_of(&e, id).await;
    let first = with_origin(&tabs, TabOrigin::Transform { document_id: 1 });
    assert!(!first.is_empty());
    assert!(first.iter().all(|t| t.recipient_id == 1), "{first:?}");
    let third = with_origin(&tabs, TabOrigin::Transform { document_id: 3 });
    assert!(!third.is_empty());
    assert!(third.iter().all(|t| t.recipient_id == 2), "{third:?}");
    assert!(with_origin(&tabs, TabOrigin::Transform { document_id: 2 }).is_empty());
    assert!(prep_of(&e, id, 1).await.working_blob_id.is_some());
    assert!(prep_of(&e, id, 3).await.working_blob_id.is_some());
    assert_eq!(prep_of(&e, id, 2).await.working_blob_id, None);
    let documents = e.read_documents(id).await;
    let second = documents.iter().find(|d| d.document_id == 2).unwrap();
    let kept = signxline_pdf::Document::open(e.read_content(second).await).unwrap();
    assert!(!kept.form_fields().unwrap().is_empty());
}

/// A document `PUT …/documents` replaces takes the flag sent with it: an
/// unflagged `letter_hello` replaced by a flagged `form_pdf` is transformed
/// on the send.
#[tokio::test]
async fn put_documents_replace_takes_its_flag() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let id = created_id(
        &create(
            &e,
            &token,
            &definition("created", vec![inline_doc(1, &letter_hello())], json!({})),
        )
        .await,
    );
    assert!(!prep_of(&e, id, 1).await.transform_pdf_fields);
    let body = json!({"documents": [transformed(1, &form_pdf())]});
    let (status, got) = e
        .on_envelope(
            ("Documents_PutDocuments", Method::PUT),
            id,
            "/documents",
            &token,
            Some(&body),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert!(prep_of(&e, id, 1).await.transform_pdf_fields);
    let (status, got) = send(&e, &token, id).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let made = with_origin(
        &tabs_of(&e, id).await,
        TabOrigin::Transform { document_id: 1 },
    );
    assert!(!made.is_empty());
    assert!(prep_of(&e, id, 1).await.working_blob_id.is_some());
}

/// Spec §7.1: a create transforms only the documents that ask.
#[tokio::test]
async fn create_transforms_only_flagged_documents() {
    let e = env_pdf().await;
    let token = e.token_a(&e.sender_a).await;
    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![inline_doc(1, &form_pdf()), transformed(2, &form_pdf())],
            json!({}),
        ),
    )
    .await;
    let id = created_id(&got);
    assert_eq!(got.1["status"], "sent");
    let tabs = tabs_of(&e, id).await;
    assert!(with_origin(&tabs, TabOrigin::Transform { document_id: 1 }).is_empty());
    assert!(!with_origin(&tabs, TabOrigin::Transform { document_id: 2 }).is_empty());
    assert_eq!(prep_of(&e, id, 1).await.working_blob_id, None);
    assert!(prep_of(&e, id, 2).await.working_blob_id.is_some());
}

/// Through `env()`, whose preparer is `HeaderCheck`: it answers no source
/// and no pages, so a send that needs them fails closed (spec §9.1).
#[tokio::test]
async fn send_with_incomplete_preparation_fails_closed() {
    let e = env().await;
    let token = e.token_a(&e.sender_a).await;
    let id = created_id(
        &create(
            &e,
            &token,
            &definition(
                "created",
                vec![inline_doc(1, &common::pdf(100))],
                json!({"signHereTabs": [{"anchorString": "/sn1/"}]}),
            ),
        )
        .await,
    );
    let before = e.read_envelope(id).await;
    let tabs = tabs_of(&e, id).await;
    let sources = sources_of(&e, id).await;
    let (status, got) = send(&e, &token, id).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{got}");
    assert_eq!(got, Value::Null);
    let after = e.read_envelope(id).await;
    assert_eq!(
        (after.status, after.version),
        (EnvelopeStatus::Created, before.version)
    );
    assert_eq!(tabs_of(&e, id).await, tabs);
    assert_eq!(sources_of(&e, id).await, sources);
    assert_eq!(sources[0].state, SourceState::Pending);
    let done = actions(&e, id).await;
    assert!(
        !done.iter().any(|a| a == "prepare" || a == "send"),
        "{done:?}"
    );

    let envelopes = e.envelope_count().await;
    let blobs = e.blob_count();
    let got = create(
        &e,
        &token,
        &definition(
            "sent",
            vec![inline_doc(1, &common::pdf(100))],
            json!({"textTabs": [fixed("10", "20")]}),
        ),
    )
    .await;
    assert_eq!(got.0, StatusCode::INTERNAL_SERVER_ERROR, "{}", got.1);
    assert_eq!(e.envelope_count().await, envelopes);
    assert_eq!(e.blob_count(), blobs);

    let got = create(
        &e,
        &token,
        &definition("sent", vec![inline_doc(1, &common::pdf(100))], json!({})),
    )
    .await;
    let id = created_id(&got);
    assert_eq!(got.1["status"], "sent");
    assert_eq!(e.read_envelope(id).await.status, EnvelopeStatus::Sent);
    assert_eq!(actions(&e, id).await, vec!["create", "send"]);
}
