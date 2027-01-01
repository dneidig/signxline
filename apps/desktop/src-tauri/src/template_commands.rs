//! The commands for templates (Plan 4.3 spec §5.5). `commands.rs` hands them on, because
//! all of the app's own commands are registered from there.

use tauri::{AppHandle, Manager, Runtime, State};

use crate::commands::{FileKind, PageLog, close_document, logged, pick_and_open};
use crate::document::{CloseOutcome, DocumentError, Documents, OpenOutcome};
use crate::starters::{self, Starter};
use crate::template::{TemplateChanged, TemplateError, TemplateView};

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
