//! Saving a template (Plan 4.3 spec §5.4). A worker checks the content and gives back the
//! bytes that are written, so no file is written that the format refuses. A file is written
//! as a whole or not at all, and only if it is still as the app left it, or the person
//! agreed to replace it.

use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use same_file::Handle;
use serde::Serialize;
use tauri::async_runtime::spawn_blocking;
use tauri::{AppHandle, Manager, Runtime};

use crate::commands::FileKind;
use crate::document::{self, Documents};
use crate::save::{Mode, is_in, is_own_file, look_at, stage};
use crate::template::{Digest, TemplateError};
use crate::template_problems::ProblemList;
use crate::worker_protocol::{Answer, Reply, Request};
use crate::workers::{Deadline, Workers};
use crate::{log, seal_key, server, settings};

/// The end of the name that the dialog proposes.
const ENDING: &str = ".sxl.json";
/// The most characters before it.
const MAX_CHARS: usize = 100;
/// The most bytes before it: most systems allow 255 for a name.
const MAX_BYTES: usize = 240;

/// What the page asks for.
pub(crate) struct Wanted {
    /// The ID in the last view.
    pub(crate) template: u32,
    /// The number of the last change in `content`.
    pub(crate) change: u64,
    pub(crate) content: String,
    /// The person chooses a place, also if the template has a file.
    pub(crate) elsewhere: bool,
    /// The template's file is replaced also if it isn't as the app left it.
    pub(crate) replace: bool,
}

/// What became of a request to save. `src/api.ts` has the same names.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum TemplateSaved {
    Saved {
        /// The file's, without its folder.
        name: String,
        /// The person went on working meanwhile.
        unsaved: bool,
        /// Whether the app takes the file for a template when it is dropped.
        is_json: bool,
    },
    /// The person chose no place.
    Cancelled,
    /// The template's file isn't as the app left it.
    Changed,
    /// The template's file isn't there any more.
    Gone,
    /// The file is marked so that nobody writes to it.
    ReadOnly,
    /// The format doesn't allow the content.
    Problems(ProblemList),
    /// No template is open, or the ID is an older one.
    NoTemplate,
}

/// Without the file's name.
impl fmt::Debug for TemplateSaved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Saved {
                unsaved, is_json, ..
            } => f
                .debug_struct("Saved")
                .field("unsaved", unsaved)
                .field("is_json", is_json)
                .finish_non_exhaustive(),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Changed => f.write_str("Changed"),
            Self::Gone => f.write_str("Gone"),
            Self::ReadOnly => f.write_str("ReadOnly"),
            Self::Problems(list) => f.debug_tuple("Problems").field(list).finish(),
            Self::NoTemplate => f.write_str("NoTemplate"),
        }
    }
}

/// The folders in which the app keeps files of its own. Each can be one that the system
/// doesn't name.
#[derive(Clone)]
pub(crate) struct OwnFiles {
    data: Option<PathBuf>,
    settings: Option<PathBuf>,
    log: Option<PathBuf>,
}

impl OwnFiles {
    pub(crate) fn of<R: Runtime>(app: &AppHandle<R>) -> Self {
        let paths = app.path();
        Self {
            data: paths.app_data_dir().ok(),
            settings: paths.app_config_dir().ok(),
            log: paths.app_log_dir().ok(),
        }
    }

    /// Whether the target is one of these files, or the place of one that isn't there.
    /// `found` is the file at the target.
    fn has(&self, target: &Path, found: Option<&Handle>) -> bool {
        let lists: [(&Option<PathBuf>, &[&str]); 4] = [
            (&self.data, &seal_key::FILES),
            (&self.data, &server::FILES),
            (&self.settings, &settings::FILES),
            (&self.log, &log::FILES),
        ];
        let is_listed = |(dir, names): &(&Option<PathBuf>, &[&str])| {
            let dir = dir.as_ref();
            dir.is_some_and(|dir| is_own_file(dir, names, target, found))
        };
        lists.iter().any(is_listed) || self.is_old_sent(target)
    }

    /// Whether the target is a damaged list of what was sent.
    fn is_old_sent(&self, target: &Path) -> bool {
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        let dir = self.data.as_ref();
        name.to_ascii_lowercase().starts_with(server::OLD_SENT)
            && dir.is_some_and(|dir| is_in(dir, target))
    }
}

/// What became of the file.
enum Written {
    Done { path: PathBuf, digest: Digest },
    Not(TemplateSaved),
}

/// Checks the content and writes it. `pick` asks the person for a place, with a name to
/// begin with.
pub(crate) async fn save(
    documents: &Documents,
    workers: &Workers,
    wanted: Wanted,
    pick: impl FnOnce(String) -> Option<PathBuf> + Send + 'static,
    own: OwnFiles,
) -> Result<TemplateSaved, TemplateError> {
    let Wanted {
        template,
        change,
        content,
        elsewhere,
        replace,
    } = wanted;
    let saving = documents.begin_template_save(template, change, &content)?;
    let Some(mut saving) = saving else {
        return Ok(TemplateSaved::NoTemplate);
    };
    // Never with what is kept, which can be newer by now.
    let Answer { reply, mut bytes } = workers
        .call(
            Request::TemplateCheck,
            vec![content.into_bytes()],
            Deadline::Template,
        )
        .await?;
    let title = match reply {
        Reply::Template { title } => title,
        Reply::Problems(list) => return Ok(TemplateSaved::Problems(list)),
        _ => return Err(TemplateError::Crashed),
    };
    let bytes = bytes.pop().ok_or(TemplateError::Crashed)?;

    let (target, expected) = match saving.file.take().filter(|_| !elsewhere) {
        Some((path, digest)) => (path, (!replace).then_some(digest)),
        None => {
            let name = proposed_name(&title);
            // On a thread of its own, because it waits for the person.
            let picked = spawn_blocking(move || pick(name)).await;
            // The path is used as the person chose it. Adding a missing ending now could
            // name another file, about which the dialog didn't ask.
            let Some(target) = picked.map_err(|_| TemplateError::CantWrite)? else {
                return Ok(TemplateSaved::Cancelled);
            };
            (target, None)
        }
    };
    let written = spawn_blocking(move || write(&target, expected, &bytes, &own, || ())).await;
    match written.unwrap_or(Err(TemplateError::CantWrite))? {
        Written::Not(outcome) => Ok(outcome),
        Written::Done { path, digest } => {
            let is_json = FileKind::of(&path) == FileKind::Template;
            let (name, unsaved) = saving.mark_saved(path, digest);
            Ok(TemplateSaved::Saved {
                name,
                unsaved,
                is_json,
            })
        }
    }
}

/// Writes the file that the target leads to. With `expected`, only if that is there and has
/// this digest. `staged` is called when all is written but the file doesn't have its name.
fn write(
    target: &Path,
    expected: Option<Digest>,
    bytes: &[u8],
    own: &OwnFiles,
    staged: impl FnOnce(),
) -> Result<Written, TemplateError> {
    let Some(target) = real_path(target)? else {
        return match expected {
            Some(_) => Ok(Written::Not(TemplateSaved::Gone)),
            None => Err(TemplateError::CantWrite),
        };
    };
    let is_free = || fs::symlink_metadata(&target).is_err();
    let was_free = is_free();
    if let Some(reason) = reason_not_to_write(&target, expected, own)? {
        return Ok(Written::Not(reason));
    }
    let file = stage(&target, bytes, Mode::Normal).map_err(|_| TemplateError::CantWrite)?;
    staged();
    // Again, because a slow disk can take seconds for that, and another program can write
    // the file meanwhile.
    if let Some(reason) = reason_not_to_write(&target, expected, own)? {
        return Ok(Written::Not(reason));
    }
    // Nobody was asked about a file that came meanwhile. The next try asks.
    if was_free && !is_free() {
        return Err(TemplateError::CantWrite);
    }
    file.persist(&target)
        .map_err(|_| TemplateError::CantWrite)?;
    Ok(Written::Done {
        path: target,
        digest: document::digest(bytes),
    })
}

/// What the person has to hear instead. No file is open any more after this, because
/// Windows may not replace one that is.
fn reason_not_to_write(
    target: &Path,
    expected: Option<Digest>,
    own: &OwnFiles,
) -> Result<Option<TemplateSaved>, TemplateError> {
    let found = look_at(target).map_err(|_| TemplateError::CantWrite)?;
    if own.has(target, found.as_ref()) {
        return Err(TemplateError::OwnFile);
    }
    if found.is_none() {
        return Ok(expected.map(|_| TemplateSaved::Gone));
    }
    drop(found);
    let about = fs::metadata(target).map_err(|_| TemplateError::CantWrite)?;
    if about.permissions().readonly() {
        return Ok(Some(TemplateSaved::ReadOnly));
    }
    let Some(expected) = expected else {
        return Ok(None);
    };
    let now = document::template_digest(target).map_err(|_| TemplateError::CantWrite)?;
    Ok((now != Some(expected)).then_some(TemplateSaved::Changed))
}

/// The path with all links followed, so that the file is replaced and not a link to it. The
/// file needn't be there. None if its folder isn't there either. A link that leads nowhere
/// can't be written to: its file can be on a disk that is missing now.
fn real_path(target: &Path) -> Result<Option<PathBuf>, TemplateError> {
    let real = |path: &Path| match fs::canonicalize(path) {
        Ok(path) => Ok(Some(path)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(TemplateError::CantWrite),
    };
    if let Some(path) = real(target)? {
        return Ok(Some(path));
    }
    if fs::symlink_metadata(target).is_ok() {
        return Err(TemplateError::CantWrite);
    }
    let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(TemplateError::CantWrite);
    };
    Ok(real(folder)?.map(|folder| folder.join(name)))
}

/// A name for the file, from the template's title, without what a system refuses in names.
fn proposed_name(title: &str) -> String {
    let is_outer = |c: char| c.is_whitespace() || c == '.';
    let is_refused = |c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c);
    let allowed: String = title.chars().filter(|c| !is_refused(*c)).collect();
    let mut name = String::new();
    for c in allowed.trim_matches(is_outer).chars().take(MAX_CHARS) {
        if name.len() + c.len_utf8() > MAX_BYTES {
            break;
        }
        name.push(c);
    }
    let name = match name.trim_end_matches(is_outer) {
        "" => "template",
        name => name,
    };
    let mark = if is_device(name) { "_" } else { "" };
    format!("{mark}{name}{ENDING}")
}

/// Whether Windows takes a file with this name for a device, whatever follows a dot.
fn is_device(name: &str) -> bool {
    let first = name.split('.').next().unwrap_or_default();
    let first = first.trim_end().to_ascii_uppercase();
    if let Some(number) = first
        .strip_prefix("COM")
        .or_else(|| first.strip_prefix("LPT"))
    {
        let mut number = number.chars();
        let is_number = |c: char| c.is_ascii_digit() || "¹²³".contains(c);
        return number.next().is_some_and(is_number) && number.next().is_none();
    }
    ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&first.as_str())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::*;
    use crate::document::{CloseOutcome, OpenOutcome};
    use crate::starters::EMPTY;
    use crate::template::TemplateChanged;
    use crate::worker::tests::workers;

    /// The empty template with this title.
    fn content(title: &str) -> String {
        let mut template: Value = serde_json::from_str(EMPTY).unwrap();
        template["title"] = json!(title);
        template.to_string()
    }

    /// What the worker gives back for it.
    async fn checked(content: &str) -> Vec<u8> {
        let frames = vec![content.as_bytes().to_vec()];
        let workers = workers();
        let call = workers.call(Request::TemplateCheck, frames, Deadline::Template);
        call.await.unwrap().bytes.pop().unwrap()
    }

    fn title_in(path: &Path) -> String {
        let file: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        file["title"].as_str().unwrap().to_owned()
    }

    fn no_dialog(_: String) -> Option<PathBuf> {
        panic!("the person was asked")
    }

    /// An open template, and a folder for files.
    struct Opened {
        dir: TempDir,
        documents: Documents,
        own: OwnFiles,
    }

    impl Opened {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let documents = Documents::default();
            let result = documents.new_template("Untitled", EMPTY.into());
            assert_eq!(result, Ok(OpenOutcome::Opened));
            let folder = |name: &str| {
                let folder = dir.path().join("own").join(name);
                fs::create_dir_all(&folder).unwrap();
                Some(folder)
            };
            let own = OwnFiles {
                data: folder("data"),
                settings: folder("settings"),
                log: folder("log"),
            };
            Self {
                dir,
                documents,
                own,
            }
        }

        /// With the file `a.sxl.json`, whose title is "Before".
        async fn with_file() -> (Self, PathBuf) {
            let opened = Self::new();
            let path = opened.path("a.sxl.json");
            fs::write(&path, content("Before")).unwrap();
            opened.open(&path).await;
            (opened, path)
        }

        async fn open(&self, path: &Path) {
            let workers = workers();
            let result = self.documents.open_template_file(&workers, path.to_owned());
            assert_eq!(result.await, Ok(OpenOutcome::Opened));
        }

        fn path(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        /// As the page asks for it when it has changed the title.
        fn wanted(&self, change: u64, title: &str) -> Wanted {
            let id = self.documents.template().unwrap().id;
            let result = self.documents.template_changed(id, change, true);
            assert!(result.is_ok());
            Wanted {
                template: id,
                change,
                content: content(title),
                elsewhere: false,
                replace: false,
            }
        }

        async fn save(
            &self,
            wanted: Wanted,
            pick: impl FnOnce(String) -> Option<PathBuf> + Send + 'static,
        ) -> Result<TemplateSaved, TemplateError> {
            save(&self.documents, &workers(), wanted, pick, self.own.clone()).await
        }

        /// To this target, which the person chooses.
        async fn save_to(&self, target: &Path) -> Result<TemplateSaved, TemplateError> {
            let target = target.to_owned();
            self.save(self.wanted(1, "After"), |_| Some(target)).await
        }

        fn is_unsaved(&self) -> bool {
            self.documents.template().unwrap().unsaved
        }

        /// What is in the folder beside the app's own files.
        fn files(&self) -> Vec<String> {
            let files = fs::read_dir(self.dir.path()).unwrap();
            let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
            let mut names: Vec<_> = names.filter(|name| name != "own").collect();
            names.sort();
            names
        }
    }

    fn saved(name: &str) -> Result<TemplateSaved, TemplateError> {
        Ok(TemplateSaved::Saved {
            name: name.into(),
            unsaved: false,
            is_json: true,
        })
    }

    #[tokio::test]
    async fn saved_bytes_are_the_workers() {
        let (opened, path) = Opened::with_file().await;
        let mut wanted = opened.wanted(1, "After");
        // The worker writes it in its own way.
        wanted.content = format!("  {}\n\n", wanted.content);
        let expected = checked(&wanted.content).await;
        assert_ne!(expected, wanted.content.as_bytes());

        assert_eq!(opened.save(wanted, no_dialog).await, saved("a.sxl.json"));
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert!(!opened.is_unsaved());
        assert_eq!(opened.files(), ["a.sxl.json"]);
        // The file is now as the app left it, so nothing is asked the next time.
        let result = opened.save(opened.wanted(2, "Again"), no_dialog).await;
        assert_eq!(result, saved("a.sxl.json"));
        assert_eq!(title_in(&path), "Again");
    }

    #[tokio::test]
    async fn a_save_writes_its_own_content() {
        let opened = Opened::new();
        let path = opened.path("a.json");
        let wanted = opened.wanted(1, "First");
        let (documents, target) = (opened.documents.clone(), path.clone());
        let id = wanted.template;
        let result = opened.save(wanted, move |_| {
            // Kept before it is refused, because a save is running.
            let second = documents.begin_template_save(id, 2, &content("Second"));
            assert_eq!(second.err(), Some(TemplateError::Saving));
            Some(target)
        });
        let expected = TemplateSaved::Saved {
            name: "a.json".into(),
            unsaved: true,
            is_json: true,
        };
        assert_eq!(result.await, Ok(expected));
        assert_eq!(title_in(&path), "First");
        let view = opened.documents.template().unwrap();
        assert!(view.unsaved && !view.missing);
        assert_eq!(view.content, content("Second"));
    }

    #[tokio::test]
    async fn a_first_save_asks_once() {
        for is_taken in [false, true] {
            let opened = Opened::new();
            let path = opened.path("chosen.sxl.json");
            if is_taken {
                fs::write(&path, "something else").unwrap();
            }
            let asked = Arc::new(AtomicUsize::new(0));
            let (count, target) = (Arc::clone(&asked), path.clone());
            let result = opened.save(opened.wanted(1, "My: title"), move |name| {
                count.fetch_add(1, Ordering::Relaxed);
                assert_eq!(name, "My title.sxl.json");
                Some(target)
            });
            assert_eq!(result.await, saved("chosen.sxl.json"));
            assert_eq!(asked.load(Ordering::Relaxed), 1);
            assert_eq!(title_in(&path), "My: title");
            assert_eq!(opened.documents.template().unwrap().name, "chosen.sxl.json");
            // From now on that is its file.
            let result = opened.save(opened.wanted(2, "Later"), no_dialog).await;
            assert_eq!(result, saved("chosen.sxl.json"));
            assert_eq!(title_in(&path), "Later");
        }
    }

    #[tokio::test]
    async fn saved_elsewhere_the_first_file_stays() {
        let (opened, path) = Opened::with_file().await;
        // Nothing is asked about the first file, which isn't written.
        fs::remove_file(&path).unwrap();
        let other = opened.path("b.sxl.json");
        let mut wanted = opened.wanted(1, "After");
        wanted.elsewhere = true;
        let target = other.clone();
        let result = opened.save(wanted, |_| Some(target)).await;
        assert_eq!(result, saved("b.sxl.json"));
        assert_eq!(opened.files(), ["b.sxl.json"]);
        let result = opened.save(opened.wanted(2, "Later"), no_dialog).await;
        assert_eq!(result, saved("b.sxl.json"));
        assert_eq!(title_in(&other), "Later");
    }

    #[tokio::test]
    async fn a_cancelled_save_changes_nothing() {
        let opened = Opened::new();
        for change in [1, 2] {
            let result = opened.save(opened.wanted(change, "After"), |_| None).await;
            assert_eq!(result, Ok(TemplateSaved::Cancelled));
            assert!(opened.is_unsaved());
        }
        assert!(opened.files().is_empty());
        assert_eq!(opened.documents.close(true).0, CloseOutcome::Closed);
    }

    #[tokio::test]
    async fn problems_write_nothing() {
        let (opened, path) = Opened::with_file().await;
        let before = fs::read(&path).unwrap();
        for elsewhere in [false, true] {
            let mut wanted = opened.wanted(1, "After");
            wanted.content = "{}".into();
            wanted.elsewhere = elsewhere;
            let result = opened.save(wanted, no_dialog).await.unwrap();
            let value = json!(result);
            assert_eq!(value["kind"], "problems");
            assert!(!value["first"].as_array().unwrap().is_empty());
            assert!(matches!(result, TemplateSaved::Problems(_)));
        }
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(opened.is_unsaved());
    }

    #[tokio::test]
    async fn content_over_the_limits() {
        let (opened, path) = Opened::with_file().await;
        let before = fs::read(&path).unwrap();
        // More than a file may have, but the page may send it.
        let mut wanted = opened.wanted(1, "After");
        wanted.content = content(&"a".repeat(3 << 20));
        let result = opened.save(wanted, no_dialog).await;
        assert!(
            matches!(result, Ok(TemplateSaved::Problems(_))),
            "{result:?}"
        );

        let id = opened.documents.template().unwrap().id;
        let wanted = Wanted {
            template: id,
            change: 5,
            content: " ".repeat((16 << 20) + 1),
            elsewhere: false,
            replace: false,
        };
        let result = opened.save(wanted, no_dialog).await;
        assert_eq!(result, Err(TemplateError::TooLarge));
        // The change is known, and that its content isn't here.
        let view = opened.documents.template().unwrap();
        assert!(view.unsaved && view.missing);
        assert_eq!(view.change, 5);
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_write_keeps_the_file() {
        use std::os::unix::fs::PermissionsExt;

        let opened = Opened::new();
        let folder = opened.path("folder");
        fs::create_dir(&folder).unwrap();
        let path = folder.join("a.sxl.json");
        fs::write(&path, content("Before")).unwrap();
        opened.open(&path).await;
        let rights = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
        rights(0o555);
        if fs::write(folder.join("probe"), "").is_ok() {
            // For root, no folder is without the right to write.
            rights(0o755);
            return;
        }
        let result = opened.save(opened.wanted(1, "After"), no_dialog).await;
        rights(0o755);
        assert_eq!(result, Err(TemplateError::CantWrite));
        assert_eq!(title_in(&path), "Before");
        assert!(opened.is_unsaved());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        // Nothing of the state changed, so the file is still the one that was read.
        let result = opened.save(opened.wanted(2, "After"), no_dialog).await;
        assert_eq!(result, saved("a.sxl.json"));
    }

    #[tokio::test]
    async fn a_target_that_is_no_file_cant_be_written() {
        let opened = Opened::new();
        fs::create_dir(opened.path("folder")).unwrap();
        for target in ["folder", "no folder/a.json"] {
            let result = opened.save_to(&opened.path(target)).await;
            assert_eq!(result, Err(TemplateError::CantWrite), "{target}");
        }
        assert_eq!(opened.files(), ["folder"]);
    }

    /// Saves, which answers this and writes nothing. Then again with `replace`.
    async fn is_asked_about(opened: &Opened, path: &Path, outcome: TemplateSaved) {
        let before = fs::read(path).ok();
        let result = opened.save(opened.wanted(1, "After"), no_dialog).await;
        assert_eq!(result, Ok(outcome));
        assert_eq!(fs::read(path).ok(), before);
        assert!(opened.is_unsaved());

        let mut wanted = opened.wanted(1, "After");
        wanted.replace = true;
        assert_eq!(opened.save(wanted, no_dialog).await, saved("a.sxl.json"));
        assert_eq!(title_in(path), "After");
        assert!(!opened.is_unsaved());
    }

    #[tokio::test]
    async fn a_changed_file_is_asked_about() {
        // Also if it became longer than a template may be.
        for other in [content("Another"), " ".repeat((2 << 20) + 1)] {
            let (opened, path) = Opened::with_file().await;
            fs::write(&path, other).unwrap();
            is_asked_about(&opened, &path, TemplateSaved::Changed).await;
        }
    }

    #[tokio::test]
    async fn a_missing_file_is_asked_about() {
        let (opened, path) = Opened::with_file().await;
        fs::remove_file(&path).unwrap();
        is_asked_about(&opened, &path, TemplateSaved::Gone).await;
    }

    #[tokio::test]
    async fn a_missing_folder_is_asked_about() {
        let opened = Opened::new();
        let folder = opened.path("folder");
        fs::create_dir(&folder).unwrap();
        let path = folder.join("a.sxl.json");
        fs::write(&path, content("Before")).unwrap();
        opened.open(&path).await;
        fs::remove_dir_all(&folder).unwrap();
        let result = opened.save(opened.wanted(1, "After"), no_dialog).await;
        assert_eq!(result, Ok(TemplateSaved::Gone));
        // The app makes no folders.
        let mut wanted = opened.wanted(1, "After");
        wanted.replace = true;
        let result = opened.save(wanted, no_dialog).await;
        assert_eq!(result, Err(TemplateError::CantWrite));
        assert!(opened.files().is_empty());
    }

    #[tokio::test]
    async fn a_read_only_file_is_kept() {
        let (opened, path) = Opened::with_file().await;
        let writable = fs::metadata(&path).unwrap().permissions();
        let mut rights = writable.clone();
        rights.set_readonly(true);
        fs::set_permissions(&path, rights).unwrap();
        for (elsewhere, replace) in [(false, false), (false, true), (true, false)] {
            let mut wanted = opened.wanted(1, "After");
            (wanted.elsewhere, wanted.replace) = (elsewhere, replace);
            let target = path.clone();
            let result = opened.save(wanted, |_| Some(target)).await;
            assert_eq!(result, Ok(TemplateSaved::ReadOnly));
        }
        assert_eq!(title_in(&path), "Before");
        assert!(opened.is_unsaved());
        // Windows couldn't remove it.
        fs::set_permissions(&path, writable).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_stays_a_link() {
        use std::os::unix::fs::symlink;

        // Opened by a link, and then chosen by one.
        let opened = Opened::new();
        for (file, link, is_opened) in [("a.json", "b.json", true), ("c.json", "d.json", false)] {
            let (file, link) = (opened.path(file), opened.path(link));
            fs::write(&file, content("Before")).unwrap();
            symlink(&file, &link).unwrap();
            let name = file.file_name().unwrap().to_str().unwrap();
            if is_opened {
                opened.open(&link).await;
                let result = opened.save(opened.wanted(1, "After"), no_dialog).await;
                assert_eq!(result, saved(name));
            } else {
                let mut wanted = opened.wanted(2, "After");
                wanted.elsewhere = true;
                let target = link.clone();
                let result = opened.save(wanted, |_| Some(target)).await;
                assert_eq!(result, saved(name));
            }
            assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
            assert!(!fs::symlink_metadata(&file).unwrap().is_symlink());
            assert_eq!(title_in(&file), "After");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_that_leads_nowhere_stays() {
        let opened = Opened::new();
        let link = opened.path("link.json");
        // The second is the place of an own file that isn't there.
        for missing in ["missing.json", "own/settings/settings.json"] {
            let missing = opened.path(missing);
            std::os::unix::fs::symlink(&missing, &link).unwrap();
            let result = opened.save_to(&link).await;
            assert_eq!(result, Err(TemplateError::CantWrite));
            assert_eq!(fs::read_link(&link).unwrap(), missing);
            assert!(!missing.exists());
            fs::remove_file(&link).unwrap();
        }
        assert!(opened.files().is_empty());
    }

    /// Writing can take long, and only after it does the file get its name.
    #[test]
    fn a_change_while_it_is_written_is_seen() {
        let opened = Opened::new();
        let path = opened.path("a.json");
        let before = Some(document::digest(b"before"));
        let outcome = |expected, staged: &dyn Fn()| {
            fs::write(&path, "before").unwrap();
            match write(&path, expected, b"after", &opened.own, staged).unwrap() {
                Written::Done { .. } => None,
                Written::Not(outcome) => Some(outcome),
            }
        };
        let other = || fs::write(&path, "another program").unwrap();
        assert_eq!(outcome(before, &other), Some(TemplateSaved::Changed));
        assert_eq!(fs::read(&path).unwrap(), b"another program");
        let gone = || fs::remove_file(&path).unwrap();
        assert_eq!(outcome(before, &gone), Some(TemplateSaved::Gone));
        assert!(opened.files().is_empty());
        assert_eq!(outcome(before, &|| ()), None);
        assert_eq!(fs::read(&path).unwrap(), b"after");
        assert_eq!(opened.files(), ["a.json"]);

        // The name was free when the dialog asked.
        let path = opened.path("b.json");
        let other = || fs::write(&path, "another program").unwrap();
        let result = write(&path, None, b"after", &opened.own, other);
        assert_eq!(result.err(), Some(TemplateError::CantWrite));
        assert_eq!(fs::read(&path).unwrap(), b"another program");
        assert_eq!(opened.files(), ["a.json", "b.json"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rights_are_kept() {
        use std::os::unix::fs::PermissionsExt;

        for mode in [0o600, 0o640, 0o664] {
            let (opened, path) = Opened::with_file().await;
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            let result = opened.save(opened.wanted(1, "After"), no_dialog).await;
            assert_eq!(result, saved("a.sxl.json"));
            assert_eq!(title_in(&path), "After");
            let now = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(now & 0o777, mode);
        }
    }

    #[tokio::test]
    async fn own_files_are_never_written() {
        let opened = Opened::new();
        let own = [
            ("data", "seal-key.p12"),
            ("data", "seal-key.pem"),
            ("data", "connection.json"),
            ("data", "connection.json.bad"),
            ("data", "sent.json"),
            ("data", "sent.json.0123.bad"),
            ("data", "server.lock"),
            ("settings", "settings.json"),
            ("settings", "settings.json.bad"),
            ("log", "signxline.log"),
            ("log", "signxline.log.1"),
        ];
        for (folder, name) in own {
            let folder = opened.path("own").join(folder);
            let path = folder.join(name);
            let other_way = folder
                .join("..")
                .join(folder.file_name().unwrap())
                .join(name);
            let capitals = folder.join(name.to_uppercase());
            for target in [&path, &other_way, &capitals] {
                let result = opened.save_to(target).await;
                assert_eq!(result, Err(TemplateError::OwnFile), "{target:?}");
                assert!(!path.exists() && !capitals.exists());
            }

            fs::write(&path, "the app's").unwrap();
            let mut targets = vec![path.clone(), other_way, capitals.clone()];
            // By another name of the file. For the old lists, only links are followed.
            let link = opened.path("link.json");
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&path, &link).unwrap();
                targets.push(link.clone());
            }
            let second = opened.path("second.json");
            if !name.starts_with("sent.json.") {
                fs::hard_link(&path, &second).unwrap();
                targets.push(second.clone());
            }
            for target in &targets {
                let result = opened.save_to(target).await;
                assert_eq!(result, Err(TemplateError::OwnFile), "{target:?}");
                assert_eq!(fs::read_to_string(&path).unwrap(), "the app's");
            }
            for name in [link, second] {
                let _ = fs::remove_file(name);
            }
            assert!(opened.files().is_empty());
        }
        assert!(opened.is_unsaved());
        // Another file there, and these names elsewhere, are the person's.
        for target in ["own/data/a.json", "settings.json", "sent.json.0123.bad"] {
            let path = opened.path(target);
            let mut wanted = opened.wanted(1, "After");
            wanted.elsewhere = true;
            let chosen = path.clone();
            let result = opened.save(wanted, |_| Some(chosen)).await;
            assert!(
                matches!(result, Ok(TemplateSaved::Saved { .. })),
                "{target}"
            );
            assert_eq!(title_in(&path), "After", "{target}");
        }
    }

    #[tokio::test]
    async fn changes_during_a_save_stay_unsaved() {
        let opened = Opened::new();
        let wanted = opened.wanted(1, "After");
        let (documents, id) = (opened.documents.clone(), wanted.template);
        let target = opened.path("a.json");
        let result = opened.save(wanted, move |_| {
            let known = documents.template_changed(id, 2, true);
            assert_eq!(known, Ok(TemplateChanged::Known { unsaved: true }));
            Some(target)
        });
        let result = json!(result.await.unwrap());
        let expected = json!({
            "kind": "saved", "name": "a.json", "unsaved": true, "isJson": true,
        });
        assert_eq!(result, expected);
        assert!(opened.is_unsaved());
    }

    #[tokio::test]
    async fn closing_waits_for_a_save() {
        let opened = Opened::new();
        let documents = opened.documents.clone();
        let target = opened.path("a.json");
        let result = opened.save(opened.wanted(1, "After"), move |_| {
            for force in [false, true] {
                assert_eq!(documents.close(force), (CloseOutcome::Saving, false));
            }
            assert!(!documents.hold());
            let other = documents.new_template("Other", EMPTY.into());
            assert_eq!(other, Ok(OpenOutcome::Unsaved));
            assert!(!documents.ask_to_close());
            Some(target)
        });
        assert_eq!(result.await, saved("a.json"));
        // The person wanted to end the app.
        let closed = opened.documents.close(false);
        assert_eq!(closed, (CloseOutcome::Closed, true));
    }

    /// So that the app still ends after "save, and then end".
    #[tokio::test]
    async fn a_save_keeps_the_wish_to_end() {
        let opened = Opened::new();
        let wanted = opened.wanted(1, "After");
        assert!(!opened.documents.ask_to_close());
        let target = opened.path("a.json");
        assert_eq!(opened.save(wanted, |_| Some(target)).await, saved("a.json"));
        assert!(opened.documents.is_close_asked());
    }

    #[tokio::test]
    async fn nothing_is_saved_during_an_update() {
        let (opened, path) = Opened::with_file().await;
        let id = opened.documents.template().unwrap().id;
        assert!(opened.documents.hold());
        let wanted = || Wanted {
            template: id,
            change: 1,
            content: content("After"),
            elsewhere: false,
            replace: false,
        };
        let result = opened.save(wanted(), no_dialog).await;
        assert_eq!(result, Err(TemplateError::Updating));
        assert_eq!(title_in(&path), "Before");
        // The content is kept all the same.
        opened.documents.release();
        assert!(!opened.documents.hold());
        let view = opened.documents.template().unwrap();
        assert!(view.unsaved && !view.missing);
        assert_eq!(view.content, content("After"));
        // That answer had another ID.
        let result = opened.save(wanted(), no_dialog).await;
        assert_eq!(result, Ok(TemplateSaved::NoTemplate));
    }

    #[tokio::test]
    async fn loaded_again_during_a_save() {
        let opened = Opened::new();
        let documents = opened.documents.clone();
        let target = opened.path("a.json");
        let result = opened.save(opened.wanted(1, "After"), move |_| {
            let view = documents.template().unwrap();
            assert!(view.unsaved && !view.missing);
            Some(target)
        });
        // It began with an older ID, and counts.
        assert_eq!(result.await, saved("a.json"));
        let view = opened.documents.template().unwrap();
        assert!(!view.unsaved && !view.missing);
        assert_eq!(view.name, "a.json");

        // With a change that the page lost. A save that began before that doesn't bring it
        // back, and the next one does.
        let wanted = opened.wanted(2, "Later");
        let (documents, id) = (opened.documents.clone(), wanted.template);
        let mut wanted = wanted;
        wanted.elsewhere = true;
        let target = opened.path("b.json");
        let result = opened.save(wanted, move |_| {
            assert!(documents.template_changed(id, 3, true).is_ok());
            assert!(documents.template().unwrap().missing);
            Some(target)
        });
        assert!(result.await.is_ok());
        let view = opened.documents.template().unwrap();
        assert!(view.unsaved && view.missing);
        let result = opened.save(opened.wanted(3, "Last"), no_dialog).await;
        assert_eq!(result, saved("b.json"));
        assert!(!opened.documents.template().unwrap().missing);
    }

    #[tokio::test]
    async fn a_name_without_json_is_kept() {
        let opened = Opened::new();
        for (name, is_json) in [("a", false), ("a.txt", false), ("A.JSON", true)] {
            let path = opened.path(name);
            let result = opened.save_to(&path).await;
            let expected = TemplateSaved::Saved {
                name: name.into(),
                unsaved: false,
                is_json,
            };
            assert_eq!(result, Ok(expected));
            assert_eq!(title_in(&path), "After");
            // The next one is asked about again.
            assert_eq!(opened.documents.close(false).0, CloseOutcome::Closed);
            let result = opened.documents.new_template("Untitled", EMPTY.into());
            assert_eq!(result, Ok(OpenOutcome::Opened));
        }
        assert_eq!(opened.files(), ["A.JSON", "a", "a.txt"]);
    }

    #[test]
    fn names_are_cleaned() {
        for (title, name) in [
            ("Mutual NDA", "Mutual NDA"),
            ("", "template"),
            (" . .. ", "template"),
            ("<>:\"/\\|?*", "template"),
            ("../../etc/passwd", "etcpasswd"),
            ("a\u{0}b\nc\u{7f}\u{85}d", "abcd"),
            (" .hidden. ", "hidden"),
            ("Version 1.2", "Version 1.2"),
            ("? a :", "a"),
            ("Vertrag für Zoë – 合同", "Vertrag für Zoë – 合同"),
            ("CON", "_CON"),
            ("nul.txt", "_nul.txt"),
            ("Aux .b", "_Aux .b"),
            ("com1", "_com1"),
            ("LPT¹", "_LPT¹"),
            ("conin$", "_conin$"),
            ("COM", "COM"),
            ("COM10", "COM10"),
            ("Contract", "Contract"),
        ] {
            assert_eq!(proposed_name(title), format!("{name}.sxl.json"), "{title}");
        }
        let long = "a".repeat(200);
        assert_eq!(proposed_name(&long), format!("{}.sxl.json", &long[..100]));
        // What is cut off can leave a space at the end.
        let long = format!("{} {}", "a".repeat(99), "b".repeat(99));
        assert_eq!(proposed_name(&long), format!("{}.sxl.json", &long[..99]));
        // 200 characters that the format allows, of 4 bytes each.
        let name = proposed_name(&"𝒜".repeat(200));
        assert_eq!(name, format!("{}.sxl.json", "𝒜".repeat(60)));
        assert!(name.len() < 255);
    }

    #[test]
    fn debug_shows_no_name() {
        let saved = saved("secret.json").unwrap();
        let shown = format!("{saved:?}");
        assert_eq!(shown, "Saved { unsaved: false, is_json: true, .. }");
    }
}
