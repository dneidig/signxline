//! The preview of the open template (Plan 4.3 spec §5.2): a worker draws a draft of it, and
//! then single pages of that draft. Only the newest preview counts. Each new one ends the
//! one before, and so does a save.

use std::fmt;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use time::OffsetDateTime;
use tokio::sync::watch;

use crate::document::Documents;
use crate::items::PageSize;
use crate::template::TemplateError;
use crate::template_problems::{ProblemList, Undrawable};
use crate::worker_protocol::{Answer, Reply, Request};
use crate::workers::{Deadline, Workers};

/// The most characters of one value.
const MAX_VALUE_CHARS: usize = 10_000;
/// The most bytes of all values and their names.
const MAX_VALUES: usize = 1 << 20;

/// What the page asks for.
pub(crate) struct Wanted {
    /// The ID in the last view.
    pub(crate) template: u32,
    /// The number of the page's last change.
    pub(crate) change: u64,
    /// Whether all changes up to that number are in `content`.
    pub(crate) is_complete: bool,
    pub(crate) content: String,
    /// What the person filled in, by the IDs of the variables. Nobody has looked at it yet.
    pub(crate) values: Value,
}

/// What became of a preview. `src/api.ts` has the same names.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum TemplatePreview {
    Drawn {
        /// The draft's number.
        preview: u64,
        pages: Vec<PageSize>,
        /// The problems of single values, which aren't in the draft.
        values: ProblemList,
    },
    /// The format doesn't allow the content, or there is no draft with these values.
    Problems(ProblemList),
    Undrawable {
        reason: Undrawable,
    },
    /// Something newer took its place.
    Superseded,
    /// No template is open, or the ID is an older one.
    NoTemplate,
}

/// What became of the wish for a preview, before anything is drawn.
pub(crate) enum Begun {
    Running(Turn),
    Superseded,
    NoTemplate,
}

/// The number of a preview, and how it hears that it isn't the newest one any more.
pub(crate) struct Turn {
    number: u64,
    newest: watch::Receiver<u64>,
}

impl Turn {
    /// Waits until this preview doesn't count any more.
    async fn superseded(&mut self) {
        let number = self.number;
        // An error says that nobody is left who could want it.
        let _ = self.newest.wait_for(|newest| *newest != number).await;
    }
}

/// A draft as a PDF, for its pages.
pub(crate) struct Draft {
    number: u64,
    file: Arc<Vec<u8>>,
    pages: usize,
}

impl Draft {
    pub(crate) fn file(&self) -> Arc<Vec<u8>> {
        Arc::clone(&self.file)
    }

    pub(crate) fn has_page(&self, page: u32) -> bool {
        usize::try_from(page).is_ok_and(|page| (1..=self.pages).contains(&page))
    }
}

/// The previews of what is open. Whatever opens, closes or loads a template again calls
/// [`Self::forget`].
#[derive(Default)]
pub(crate) struct Previews {
    /// The number of the newest one. It also rises when that one is ended.
    newest: watch::Sender<u64>,
    /// The last draft, which the page shows until there is a newer one.
    last: Option<Draft>,
}

/// Numbers and sizes only.
impl fmt::Debug for Previews {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Previews")
            .field("newest", &*self.newest.borrow())
            .field("last", &self.last.as_ref().map(|draft| draft.file.len()))
            .finish()
    }
}

impl Previews {
    /// Begins one, and ends the one before.
    pub(crate) fn begin(&mut self) -> Turn {
        self.end();
        let newest = self.newest.subscribe();
        let number = *newest.borrow();
        Turn { number, newest }
    }

    /// Ends the one that is waiting or running. The last draft stays.
    pub(crate) fn end(&mut self) {
        self.newest.send_modify(|newest| *newest += 1);
    }

    /// The same, and drops the last draft.
    pub(crate) fn forget(&mut self) {
        self.end();
        self.last = None;
    }

    /// Keeps the draft and returns its number, unless the preview was ended.
    pub(crate) fn put(&mut self, turn: &Turn, file: Vec<u8>, pages: usize) -> Option<u64> {
        let number = turn.number;
        if *self.newest.borrow() != number {
            return None;
        }
        self.last = Some(Draft {
            number,
            file: Arc::new(file),
            pages,
        });
        Some(number)
    }

    /// The last draft, if it has this number.
    pub(crate) fn draft(&self, number: u64) -> Option<&Draft> {
        self.last.as_ref().filter(|draft| draft.number == number)
    }
}

/// Keeps the content, and has a worker draw a draft of it. If something newer comes
/// meanwhile, the worker is ended.
pub(crate) async fn preview(
    documents: &Documents,
    workers: &Workers,
    wanted: Wanted,
) -> Result<TemplatePreview, TemplateError> {
    let Wanted {
        template,
        change,
        is_complete,
        content,
        values,
    } = wanted;
    let values = values_file(&values);
    let has_values = values.is_some();
    let begun = documents.begin_preview(template, change, is_complete, &content, has_values)?;
    let mut turn = match begun {
        Begun::Running(turn) => turn,
        Begun::Superseded => return Ok(TemplatePreview::Superseded),
        Begun::NoTemplate => return Ok(TemplatePreview::NoTemplate),
    };
    let call = workers.call(
        Request::TemplatePreview {
            seconds: OffsetDateTime::now_utc().unix_timestamp(),
        },
        vec![content.into_bytes(), values.unwrap_or_default()],
        Deadline::Template,
    );
    // The branch that isn't taken is dropped. For the call, that ends its worker, or its
    // place in the queue.
    let answer = tokio::select! {
        biased;
        () = turn.superseded() => return Ok(TemplatePreview::Superseded),
        answer = call => answer,
    };
    let Answer { reply, mut bytes } = answer?;
    match reply {
        Reply::Draft { pages, values } => {
            let draft = bytes.pop().ok_or(TemplateError::Crashed)?;
            let number = documents.end_preview(&turn, draft, pages.len());
            Ok(match number {
                Some(preview) => TemplatePreview::Drawn {
                    preview,
                    pages,
                    values,
                },
                None => TemplatePreview::Superseded,
            })
        }
        Reply::Problems(list) => Ok(TemplatePreview::Problems(list)),
        Reply::Undrawable(reason) => Ok(TemplatePreview::Undrawable { reason }),
        _ => Err(TemplateError::Crashed),
    }
}

/// The values as the worker reads them. None if they aren't an object of texts, or are
/// more than the app takes.
fn values_file(values: &Value) -> Option<Vec<u8>> {
    let mut size = 0;
    for (name, value) in values.as_object()? {
        let value = value.as_str()?;
        size += name.len() + value.len();
        if size > MAX_VALUES || value.chars().nth(MAX_VALUE_CHARS).is_some() {
            return None;
        }
    }
    serde_json::to_vec(values).ok()
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::path::PathBuf;

    use serde_json::json;
    use tauri::Manager;
    use tauri::ipc::{InvokeResponseBody, IpcResponse};
    use tauri::test::{mock_builder, mock_context, noop_assets};

    use super::*;
    use crate::commands::{self, PageLog};
    use crate::document::{CloseOutcome, OpenOutcome};
    use crate::log;
    use crate::starters::{self, EMPTY};
    use crate::worker::tests::workers;
    use crate::workers::{Deadlines, WorkerCommand};

    /// The empty template with this title, and a date `start` that stands in its text.
    fn content(title: &str) -> String {
        let mut template: Value = serde_json::from_str(EMPTY).unwrap();
        template["title"] = json!(title);
        template["variables"] = json!([{ "id": "start", "type": "date", "label": "Start" }]);
        let blank = json!({ "type": "variable", "attrs": { "id": "start" } });
        template["body"]["content"] = json!([{ "type": "paragraph", "content": [blank] }]);
        template.to_string()
    }

    fn opened() -> Documents {
        let documents = Documents::default();
        open(&documents);
        documents
    }

    fn open(documents: &Documents) {
        let result = documents.new_template("Untitled", EMPTY.into());
        assert_eq!(result, Ok(OpenOutcome::Opened));
    }

    fn id(documents: &Documents) -> u32 {
        documents.template().unwrap().id
    }

    fn wanted(template: u32, change: u64, content: String) -> Wanted {
        Wanted {
            template,
            change,
            is_complete: true,
            content,
            values: json!({}),
        }
    }

    /// The number of the draft.
    fn drawn(result: Result<TemplatePreview, TemplateError>) -> u64 {
        match result {
            Ok(TemplatePreview::Drawn { preview, .. }) => preview,
            other => panic!("{other:?}"),
        }
    }

    const SUPERSEDED: Result<TemplatePreview, TemplateError> = Ok(TemplatePreview::Superseded);

    /// Runs the preview, and `then` once its worker runs. Both are on this thread and polled
    /// in this order, so the preview can't go on before `then` has begun.
    async fn while_it_runs<T>(
        documents: &Documents,
        workers: &Workers,
        wanted: Wanted,
        then: impl Future<Output = T>,
    ) -> (Result<TemplatePreview, TemplateError>, T) {
        let before = workers.started();
        let then = async {
            while workers.started() == before {
                tokio::task::yield_now().await;
            }
            then.await
        };
        tokio::join!(biased; preview(documents, workers, wanted), then)
    }

    /// Waits until no process has this ID.
    async fn assert_ends(pid: u32) {
        #[cfg(unix)]
        {
            use rustix::process::{Pid, test_kill_process};

            let pid = Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
            while test_kill_process(pid) != Err(rustix::io::Errno::SRCH) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        }
        #[cfg(not(unix))]
        let _ = pid;
    }

    #[tokio::test]
    async fn a_draft_and_its_pages() {
        let documents = opened();
        let workers = workers();
        let mut wanted = wanted(id(&documents), 1, content("A"));
        wanted.values = json!({ "start": "2027-01-31" });
        let result = preview(&documents, &workers, wanted).await;
        let Ok(TemplatePreview::Drawn {
            preview,
            pages,
            values,
        }) = result
        else {
            panic!("{result:?}");
        };
        assert_eq!((pages.len(), values), (1, ProblemList::default()));

        let page = |page, width| documents.preview_page(&workers, preview, page, width);
        let png = page(1, 100).await.unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(png[16..20], 100_u32.to_be_bytes());
        for (number, width) in [(0, 100), (2, 100), (1, 0), (1, 8193)] {
            let result = page(number, width).await;
            assert_eq!(result, Err(TemplateError::Refused), "{number}, {width}");
        }
        assert_eq!(workers.started(), 2);
    }

    /// What the page reads, in `src/api.ts`.
    #[tokio::test]
    async fn answers_have_their_form() {
        let documents = opened();
        let workers = workers();
        let id = id(&documents);
        let answer = |content: String, values: Value| {
            let wanted = Wanted {
                values,
                ..wanted(id, 1, content)
            };
            let preview = preview(&documents, &workers, wanted);
            async { serde_json::to_value(preview.await.unwrap()).unwrap() }
        };

        let drawn = answer(content("A"), json!({ "start": "soon" })).await;
        assert_eq!(drawn["kind"], "drawn");
        assert!(drawn["preview"].is_u64());
        assert_eq!(drawn["pages"].as_array().map(Vec::len), Some(1));
        let place = &drawn["values"]["first"][0]["place"];
        assert_eq!(*place, json!({ "variable": "start" }));
        assert_eq!(drawn["values"]["more"], 0);

        let problems = answer("{}".into(), json!({})).await;
        assert_eq!(problems["kind"], "problems");
        assert!(problems["first"].as_array().is_some_and(|p| !p.is_empty()));
        assert_eq!(problems["more"], 0);

        let mut strange: Value = serde_json::from_str(EMPTY).unwrap();
        let text = json!({ "type": "text", "text": "\u{13000}" });
        strange["body"]["content"][0]["content"] = json!([text]);
        let undrawable = answer(strange.to_string(), json!({})).await;
        let reason = json!({ "character": "\u{13000}" });
        assert_eq!(
            undrawable,
            json!({ "kind": "undrawable", "reason": reason })
        );

        let to_json = |outcome| serde_json::to_value(outcome).unwrap();
        let superseded = to_json(TemplatePreview::Superseded);
        assert_eq!(superseded, json!({ "kind": "superseded" }));
        let none = to_json(TemplatePreview::NoTemplate);
        assert_eq!(none, json!({ "kind": "noTemplate" }));
    }

    #[tokio::test]
    async fn without_a_template_nothing_is_drawn() {
        let documents = Documents::default();
        let workers = workers();
        let none = Ok(TemplatePreview::NoTemplate);
        let result = preview(&documents, &workers, wanted(1, 1, content("A"))).await;
        assert_eq!(result, none);

        // The page before, whose content isn't taken either.
        open(&documents);
        let old = id(&documents);
        let _ = id(&documents);
        let result = preview(&documents, &workers, wanted(old, 1, content("A"))).await;
        assert_eq!(result, none);
        let view = documents.template().unwrap();
        assert_eq!((view.content.as_str(), view.change), (EMPTY, 0));
        assert_eq!(workers.started(), 0);
    }

    #[tokio::test]
    async fn a_newer_preview_ends_the_running_one() {
        let documents = opened();
        let workers = workers();
        let id = id(&documents);
        let newer = async {
            let pid = workers.last_pid().unwrap();
            let newer = preview(&documents, &workers, wanted(id, 2, content("B"))).await;
            (pid, newer)
        };
        let first = wanted(id, 1, content("A"));
        let (first, (pid, newer)) = while_it_runs(&documents, &workers, first, newer).await;
        assert_eq!(first, SUPERSEDED);
        drawn(newer);
        assert_eq!(workers.started(), 2);
        assert_ends(pid).await;
    }

    /// A worker that would never answer, so only ending it ends the preview.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_running_preview_is_ended_and_not_awaited() {
        let newer: fn(&Documents, u32) = |documents, id| {
            let begun = documents.begin_preview(id, 2, true, &content("B"), true);
            assert!(matches!(begun, Ok(Begun::Running(_))));
        };
        let save: fn(&Documents, u32) = |documents, id| {
            let saving = documents.begin_template_save(id, 2, &content("B"));
            assert!(matches!(saving, Ok(Some(_))));
        };
        let close: fn(&Documents, u32) = |documents, _| {
            assert_eq!(documents.close(true).0, CloseOutcome::Closed);
        };
        let sleep = WorkerCommand {
            program: PathBuf::from("/bin/sleep"),
            args: vec!["3600".into()],
        };
        let hanging = Workers::new(sleep, Deadlines::all(std::time::Duration::from_secs(600)));
        for end_it in [newer, save, close] {
            let documents = opened();
            let id = id(&documents);
            let end_it = async {
                end_it(&documents, id);
                hanging.last_pid().unwrap()
            };
            let first = wanted(id, 1, content("A"));
            let (first, pid) = while_it_runs(&documents, &hanging, first, end_it).await;
            assert_eq!(first, SUPERSEDED);
            assert_ends(pid).await;
        }
        // Each got its turn, so the one before it had given up its own.
        assert_eq!(hanging.started(), 3);
    }

    #[tokio::test]
    async fn a_waiting_preview_is_dropped() {
        let documents = opened();
        let workers = workers();
        let id = id(&documents);
        // Polled first, so it has the only worker and the others wait for it.
        let other = workers.call(
            Request::TemplateCheck,
            vec![content("A").into_bytes()],
            Deadline::Template,
        );
        let (other, first, newer) = tokio::join!(
            biased;
            other,
            preview(&documents, &workers, wanted(id, 1, content("A"))),
            preview(&documents, &workers, wanted(id, 2, content("B"))),
        );
        assert!(other.is_ok());
        assert_eq!(first, SUPERSEDED);
        drawn(newer);
        assert_eq!(workers.started(), 2);
    }

    /// The page doesn't show what the one before would have drawn. So the draft that it does
    /// show has to stay.
    #[tokio::test]
    async fn a_refused_preview_ends_the_running_one() {
        let too_long: fn(u32) -> Wanted = |id| wanted(id, 3, " ".repeat((16 << 20) + 1));
        let bad_values: fn(u32) -> Wanted = |id| Wanted {
            values: json!(null),
            ..wanted(id, 3, content("C"))
        };
        for (refused, error) in [
            (too_long, TemplateError::TooLarge),
            (bad_values, TemplateError::Refused),
        ] {
            let documents = opened();
            let workers = workers();
            let id = id(&documents);
            let draft = drawn(preview(&documents, &workers, wanted(id, 1, content("A"))).await);
            let refused = preview(&documents, &workers, refused(id));
            let running = wanted(id, 2, content("B"));
            let (running, refused) = while_it_runs(&documents, &workers, running, refused).await;
            assert_eq!((running, refused), (SUPERSEDED, Err(error)));
            let page = documents.preview_page(&workers, draft, 1, 100).await;
            assert!(page.is_ok_and(|png| !png.is_empty()));
        }
    }

    /// Calls can overtake each other. The one that comes late is the older one.
    #[tokio::test]
    async fn a_late_preview_ends_nothing() {
        let documents = opened();
        let workers = workers();
        let id = id(&documents);
        let late = preview(&documents, &workers, wanted(id, 1, content("A")));
        let newer = wanted(id, 2, content("B"));
        let (newer, late) = while_it_runs(&documents, &workers, newer, late).await;
        drawn(newer);
        assert_eq!(late, SUPERSEDED);
        assert_eq!(workers.started(), 1);
        assert_eq!(documents.template().unwrap().content, content("B"));
    }

    #[tokio::test]
    async fn a_save_ends_a_preview() {
        let documents = opened();
        let workers = workers();
        let id = id(&documents);
        let save = async {
            let pid = workers.last_pid().unwrap();
            let saving = documents.begin_template_save(id, 1, &content("A"));
            assert!(matches!(saving, Ok(Some(_))));
            // None begins while the save goes on.
            let during = preview(&documents, &workers, wanted(id, 2, content("B"))).await;
            (pid, during)
        };
        let first = wanted(id, 1, content("A"));
        let (first, (pid, during)) = while_it_runs(&documents, &workers, first, save).await;
        assert_eq!((first, during), (SUPERSEDED, SUPERSEDED));
        assert_eq!(workers.started(), 1);
        assert_ends(pid).await;

        // After it, the page asks again, with the same number.
        drawn(preview(&documents, &workers, wanted(id, 2, content("B"))).await);
    }

    #[tokio::test]
    async fn the_content_is_kept_when_superseded() {
        let documents = opened();
        let workers = workers();
        let first = id(&documents);

        // By a newer one, whose own content is too long to be kept.
        let newer = Wanted {
            content: " ".repeat((16 << 20) + 1),
            ..wanted(first, 2, String::new())
        };
        let newer = preview(&documents, &workers, newer);
        let older = wanted(first, 1, content("A"));
        let (older, newer) = while_it_runs(&documents, &workers, older, newer).await;
        assert_eq!((older, newer), (SUPERSEDED, Err(TemplateError::TooLarge)));
        let view = documents.template().unwrap();
        assert_eq!((view.content, view.change), (content("A"), 2));
        assert!(view.unsaved && view.missing);

        // By a save.
        let saving = documents.begin_template_save(view.id, 3, &content("B"));
        let during = preview(&documents, &workers, wanted(view.id, 4, content("C"))).await;
        assert_eq!(during, SUPERSEDED);
        drop(saving);
        let view = documents.template().unwrap();
        assert_eq!((view.content, view.change), (content("C"), 4));
    }

    #[tokio::test]
    async fn the_content_is_kept_when_the_worker_crashes() {
        let documents = opened();
        let nothing = WorkerCommand {
            program: PathBuf::new(),
            args: Vec::new(),
        };
        let broken = Workers::new(nothing, Deadlines::APP);
        let result = preview(&documents, &broken, wanted(id(&documents), 1, content("A"))).await;
        assert_eq!(result, Err(TemplateError::Crashed));
        let view = documents.template().unwrap();
        assert_eq!((view.content, view.change), (content("A"), 1));
        assert!(view.unsaved && !view.missing);
    }

    /// Whatever they are, neither the answer nor the log says it.
    #[tokio::test]
    async fn values_are_never_quoted() {
        log::testing::install();
        let app = mock_builder().build(mock_context(noop_assets())).unwrap();
        app.manage(PageLog::default());
        app.manage(opened());
        app.manage(workers());
        let documents = app.state::<Documents>();
        let id = id(&documents);
        log::testing::take();

        let long = "x".repeat(MAX_VALUE_CHARS + 1);
        let many: serde_json::Map<_, _> = (0..120)
            .map(|number| (format!("v{number}"), json!("x".repeat(9_000))))
            .collect();
        let refused = [
            json!("secret"),
            json!(["secret"]),
            json!(null),
            json!({ "secret": null }),
            json!({ "start": 5 }),
            json!({ "start": ["secret"] }),
            json!({ "start": { "secret": "secret" } }),
            json!({ "first": "allowed", "start": long }),
            Value::Object(many),
        ];
        let count = refused.len();
        for (change, values) in (1..).zip(refused) {
            let call = commands::preview_template(
                app.state(),
                app.state(),
                app.state(),
                id,
                change,
                true,
                content(&format!("{change}")),
                values,
            );
            let error = call.await.unwrap_err();
            let error = serde_json::to_value(error).unwrap();
            assert_eq!(error, json!({ "kind": "refused" }), "{change}");
        }
        let text = log::testing::take();
        assert_eq!(text.lines().count(), count, "{text}");
        let end = ": preview_template failed: Refused";
        assert!(text.lines().all(|line| line.ends_with(end)), "{text}");
        assert_eq!(app.state::<Workers>().started(), 0);
    }

    #[tokio::test]
    async fn the_content_is_kept_when_values_are_refused() {
        let documents = opened();
        let refused = Wanted {
            values: json!(["secret"]),
            ..wanted(id(&documents), 1, content("A"))
        };
        let result = preview(&documents, &workers(), refused).await;
        assert_eq!(result, Err(TemplateError::Refused));
        let view = documents.template().unwrap();
        assert_eq!((view.content, view.change), (content("A"), 1));
        assert!(view.unsaved && !view.missing);
    }

    #[test]
    fn values_up_to_the_limits() {
        // By characters and not by bytes.
        let long = "é".repeat(MAX_VALUE_CHARS);
        let values = json!({ "a": long, "b": "" });
        let file = values_file(&values).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&file).unwrap(), values);
        assert!(values_file(&json!({ "a": format!("{long}x") })).is_none());

        // With their names, which have three bytes each.
        let all = |last: usize| {
            let rest = MAX_VALUES - 104 * 10_003 - 3;
            let value = |number| if number < 104 { 10_000 } else { rest + last };
            (0..105)
                .map(|number| (format!("{number:03}"), json!("x".repeat(value(number)))))
                .collect::<serde_json::Map<_, _>>()
        };
        assert!(values_file(&Value::Object(all(0))).is_some());
        assert!(values_file(&Value::Object(all(1))).is_none());
    }

    #[tokio::test]
    async fn no_preview_during_an_update() {
        let documents = opened();
        let workers = workers();
        let id = id(&documents);
        // Without a change, so that an update may begin.
        let draft = drawn(preview(&documents, &workers, wanted(id, 0, EMPTY.into())).await);
        assert!(documents.hold());
        let updating = Err(TemplateError::Updating);
        let page = documents.preview_page(&workers, draft, 1, 100).await;
        assert_eq!(page, Err(TemplateError::Updating));
        // For the number of another draft too.
        let page = documents.preview_page(&workers, draft + 1, 1, 100).await;
        assert_eq!(page, Err(TemplateError::Updating));
        let result = preview(&documents, &workers, wanted(id, 1, content("A"))).await;
        assert_eq!(result, updating);
        assert_eq!(workers.started(), 1);

        documents.release();
        let view = documents.template().unwrap();
        assert!(view.unsaved);
        assert_eq!((view.content, view.change), (content("A"), 1));
    }

    #[tokio::test]
    async fn incomplete_content_is_marked() {
        let documents = opened();
        let workers = workers();
        let incomplete = Wanted {
            is_complete: false,
            ..wanted(id(&documents), 1, content("A"))
        };
        drawn(preview(&documents, &workers, incomplete).await);
        // The page is loaded again, and the text in the open field is gone.
        let view = documents.template().unwrap();
        assert_eq!(view.content, content("A"));
        assert!(view.missing);
    }

    #[tokio::test]
    async fn a_preview_keeps_the_wish_to_end() {
        let documents = opened();
        let id = id(&documents);
        assert!(documents.template_changed(id, 1, true).is_ok());
        assert!(!documents.ask_to_close());
        drawn(preview(&documents, &workers(), wanted(id, 2, content("A"))).await);
        assert!(documents.is_close_asked());
    }

    #[tokio::test]
    async fn a_page_of_an_older_preview() {
        let documents = opened();
        let workers = workers();
        let id = id(&documents);
        let first = drawn(preview(&documents, &workers, wanted(id, 1, content("A"))).await);

        // The old pages stay until there are new ones, also if there never are any.
        let problems = preview(&documents, &workers, wanted(id, 2, "{}".into())).await;
        assert!(matches!(problems, Ok(TemplatePreview::Problems(_))));
        let page = documents.preview_page(&workers, first, 1, 100).await;
        assert!(page.is_ok_and(|png| !png.is_empty()));

        let second = drawn(preview(&documents, &workers, wanted(id, 3, content("B"))).await);
        assert_ne!(first, second);
        let started = workers.started();
        // Also for a page that the newer one doesn't have.
        for page in [1, 7] {
            let page = documents.preview_page(&workers, first, page, 100).await;
            assert_eq!(page, Ok(Vec::new()));
        }
        assert_eq!(workers.started(), started);
    }

    #[tokio::test]
    async fn template_ready_is_logged_once() {
        log::testing::install();
        let app = mock_builder().build(mock_context(noop_assets())).unwrap();
        app.manage(PageLog::default());
        app.manage(opened());
        app.manage(workers());
        let id = id(&app.state::<Documents>());
        log::testing::take();
        let preview = |change: u64, content: String| {
            commands::preview_template(
                app.state(),
                app.state(),
                app.state(),
                id,
                change,
                true,
                content,
                json!({}),
            )
        };

        // Only a draft counts.
        let problems = preview(1, "{}".into()).await;
        assert!(matches!(problems, Ok(TemplatePreview::Problems(_))));
        assert_eq!(log::testing::take(), "");
        let first = drawn(preview(2, starters::all()[0].content.to_owned()).await);
        let second = drawn(preview(3, content("A")).await);
        let text = log::testing::take();
        assert_eq!(text.lines().count(), 1, "{text}");
        let end = " INFO signxline_desktop_lib::commands: template ready\n";
        assert!(text.ends_with(end), "{text}");

        // The pages go through as bytes, and say nothing in the log.
        for (number, is_empty) in [(first, true), (second, false)] {
            let page =
                commands::preview_page(app.state(), app.state(), app.state(), number, 1, 100);
            let Ok(InvokeResponseBody::Raw(png)) = page.await.unwrap().body() else {
                panic!("not bytes");
            };
            assert_eq!(png.is_empty(), is_empty);
        }
        assert_eq!(log::testing::take(), "");
    }

    #[tokio::test]
    async fn loading_again_drops_the_draft() {
        let load: fn(&Documents) = |documents| {
            let _ = id(documents);
        };
        let open_another: fn(&Documents) = open;
        let close: fn(&Documents) = |documents| {
            assert_eq!(documents.close(true).0, CloseOutcome::Closed);
        };
        for drop_it in [load, open_another, close] {
            let documents = opened();
            let workers = workers();
            // Without a change, so that another one can be opened.
            let wanted = || wanted(id(&documents), 0, EMPTY.into());
            let draft = drawn(preview(&documents, &workers, wanted()).await);
            drop_it(&documents);
            let page = documents.preview_page(&workers, draft, 1, 100).await;
            assert_eq!(page, Ok(Vec::new()));

            // One that runs is ended.
            if documents.template().is_none() {
                open(&documents);
            }
            let then = async { drop_it(&documents) };
            let (running, ()) = while_it_runs(&documents, &workers, wanted(), then).await;
            assert_eq!(running, SUPERSEDED);
        }
    }

    /// Also if the worker had answered already.
    #[test]
    fn only_the_newest_draft_is_kept() {
        let mut previews = Previews::default();
        let first = previews.begin();
        let second = previews.begin();
        assert_eq!(previews.put(&first, b"first".to_vec(), 1), None);
        let number = previews.put(&second, b"second".to_vec(), 1).unwrap();
        assert!(previews.draft(number).is_some());
        previews.end();
        assert_eq!(previews.put(&second, b"again".to_vec(), 1), None);
        assert_eq!(**previews.draft(number).unwrap().file(), *b"second");
        previews.forget();
        assert!(previews.draft(number).is_none());
    }

    #[test]
    fn debug_shows_sizes_only() {
        let mut previews = Previews::default();
        let turn = previews.begin();
        previews.put(&turn, b"secret".to_vec(), 1);
        assert_eq!(
            format!("{previews:?}"),
            "Previews { newest: 1, last: Some(6) }"
        );
    }
}
