//! The commands for templates (Plan 4.3 spec §5.5). `commands.rs` hands them on, because
//! all of the app's own commands are registered from there.

use std::sync::Arc;

use serde_json::Value;
use tauri::ipc::Response;
use tauri::{AppHandle, Manager, Runtime, State};

use crate::commands::{FileKind, PageLog, close_document, logged, pick_and_open};
use crate::dialogs::Dialogs;
use crate::document::{CloseOutcome, DocumentError, Documents, OpenOutcome};
use crate::starters::{self, Starter};
use crate::template::{TemplateChanged, TemplateError, TemplateView};
use crate::template_preview::{self, TemplatePreview};
use crate::template_save::{self, OwnFiles, TemplateSaved, Wanted};
use crate::workers::Workers;

/// Opens an empty template, or the starter agreement with this name. It has no file yet.
#[tauri::command(async)]
pub(crate) fn new_template(
    documents: State<'_, Documents>,
    log: State<'_, PageLog>,
    starter: Option<String>,
) -> Result<OpenOutcome, DocumentError> {
    let (title, content) = match starter.as_deref().map(starters::find) {
        None => (starters::EMPTY_TITLE, starters::EMPTY),
        Some(Some(starter)) => (starter.title.as_str(), starter.content),
        Some(None) => return logged(&log, "new_template", Err(DocumentError::Refused)),
    };
    let result = documents.new_template(title, content.to_owned());
    logged(&log, "new_template", result)
}

/// The starter agreements: the name, title and notice of each.
#[tauri::command(async)]
pub(crate) fn starters() -> &'static [Starter] {
    starters::all()
}

/// Asks the person for a file and opens it as a template, whatever its name is. The page
/// gets no path.
#[tauri::command]
pub(crate) async fn open_template<R: Runtime>(
    app: AppHandle<R>,
) -> Result<OpenOutcome, DocumentError> {
    let result = pick_and_open(&app, FileKind::Template).await;
    logged(&app.state::<PageLog>(), "open_template", result)
}

/// None if no template is open. Each answer has another ID.
#[tauri::command(async)]
pub(crate) fn template(documents: State<'_, Documents>) -> Option<TemplateView> {
    documents.template()
}

/// `template` is the ID in the last view, and `change` the number of the page's last
/// change. `goes_on` says that the person went on working.
#[tauri::command(async)]
pub(crate) fn template_changed(
    documents: State<'_, Documents>,
    log: State<'_, PageLog>,
    template: u32,
    change: u64,
    goes_on: bool,
) -> Result<TemplateChanged, TemplateError> {
    let result = documents.template_changed(template, change, goes_on);
    logged(&log, "template_changed", result)
}

/// Checks the content and writes it to the template's file. If there is none yet, or the
/// person wants it `elsewhere`, they choose the place. `change` is the number of the page's
/// last change, which is in the content. With `replace`, the template's file is written
/// also if it isn't as the app left it.
#[tauri::command]
pub(crate) async fn save_template<R: Runtime>(
    app: AppHandle<R>,
    template: u32,
    change: u64,
    content: String,
    elsewhere: bool,
    replace: bool,
) -> Result<TemplateSaved, TemplateError> {
    let wanted = Wanted {
        template,
        change,
        content,
        elsewhere,
        replace,
    };
    let dialogs = app.state::<Arc<dyn Dialogs<R>>>().inner().clone();
    let handle = app.clone();
    let pick = move |name: String| dialogs.template_target(&handle, &name);
    let own = OwnFiles::of(&app);
    let documents = app.state::<Documents>();
    let workers = app.state::<Workers>();
    let result = template_save::save(&documents, &workers, wanted, pick, own).await;
    logged(&app.state::<PageLog>(), "save_template", result)
}

/// Draws a draft of the template. `change` is the number of the page's last change, and
/// `complete` says whether all of them are in the content. `values` is read by the app and
/// not by Tauri, whose error would quote what the person typed.
#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "three of them are the app's own state"
)]
pub(crate) async fn preview_template(
    documents: State<'_, Documents>,
    workers: State<'_, Workers>,
    log: State<'_, PageLog>,
    template: u32,
    change: u64,
    complete: bool,
    content: String,
    values: Value,
) -> Result<TemplatePreview, TemplateError> {
    let wanted = template_preview::Wanted {
        template,
        change,
        is_complete: complete,
        content,
        values,
    };
    let result = template_preview::preview(&documents, &workers, wanted).await;
    if matches!(result, Ok(TemplatePreview::Drawn { .. })) {
        log.template_ready();
    }
    logged(&log, "preview_template", result)
}

/// A page of the draft as a PNG, in bytes and not as JSON. `preview` is the draft's number.
/// Nothing if there is a newer one.
#[tauri::command]
pub(crate) async fn preview_page(
    documents: State<'_, Documents>,
    workers: State<'_, Workers>,
    log: State<'_, PageLog>,
    preview: u64,
    page: u32,
    width: u32,
) -> Result<Response, TemplateError> {
    let result = documents.preview_page(&workers, preview, page, width).await;
    logged(&log, "preview_page", result).map(Response::new)
}

/// Closes what is open, as `close_document` does, and like that ends the app if the person
/// wanted that.
#[tauri::command(async)]
pub(crate) fn close_template<R: Runtime>(
    app: AppHandle<R>,
    documents: State<'_, Documents>,
    force: bool,
) -> CloseOutcome {
    close_document(app, documents, force)
}
