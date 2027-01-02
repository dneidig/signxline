//! The open template (Plan 4.3 spec §5.1): the newest content that the app has, and
//! whether that is saved. Nothing here reads or writes a file, or waits.
//!
//! The page numbers its changes and tells the app the newest number. So the app knows of a
//! change before it has the content.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::worker_protocol::{Reason, WorkerFailure};

/// Why a command for a template failed. As for `DocumentError`, the display form is the name
/// only, so it can be logged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum TemplateError {
    /// An update is replacing the app, which then starts again.
    #[error("Updating")]
    Updating,
    /// The template is being saved already.
    #[error("Saving")]
    Saving,
    /// The page sent more than the app takes.
    #[error("TooLarge")]
    TooLarge,
    /// The worker didn't answer.
    #[error("Crashed")]
    Crashed,
    /// The person chose a file in which the app keeps something of its own.
    #[error("OwnFile")]
    OwnFile,
    /// The system doesn't let the app write there.
    #[error("CantWrite")]
    CantWrite,
    /// The page sent values that can't be, or asked for a page that isn't there.
    #[error("Refused")]
    Refused,
}

impl From<WorkerFailure> for TemplateError {
    fn from(failure: WorkerFailure) -> Self {
        match failure {
            WorkerFailure::Refused(Reason::TooLarge) => Self::TooLarge,
            _ => Self::Crashed,
        }
    }
}

/// The SHA-256 of a file.
pub(crate) type Digest = [u8; 32];

/// What became of a report that the page has changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum TemplateChanged {
    /// The app knows of them now.
    Known { unsaved: bool },
    /// No template is open, or the number is an older one.
    NoTemplate,
}

/// What the page gets. `src/api.ts` has the same names.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TemplateView {
    /// Another one for each answer.
    pub(crate) id: u32,
    /// The file's, without its folder. The title, if there is no file yet.
    pub(crate) name: String,
    /// The template as JSON.
    pub(crate) content: String,
    /// The highest number of a change that the app knows. The page goes on from it.
    pub(crate) change: u64,
    pub(crate) unsaved: bool,
    /// Changes were lost when the page was loaded again.
    pub(crate) missing: bool,
}

pub(crate) struct OpenTemplate {
    /// Another one for each opening and each loading of the page. What was sent under an
    /// older one doesn't count any more.
    id: u32,
    /// The real file, with links followed. None for one that was never saved.
    path: Option<PathBuf>,
    /// That of the file as the app last read or wrote it.
    digest: Option<Digest>,
    name: String,
    content: String,
    /// Whether nothing was missing in the content when the page sent it, such as the
    /// text in a field that is still open.
    is_complete: bool,
    /// The number of the content's last change.
    content_change: u64,
    /// The highest number that the page told.
    highest: u64,
    /// The highest number that is in the file.
    saved: u64,
    /// The last ID under which the page heard that changes are missing. That stays so
    /// until a save that began under this ID or a later one.
    lost_at: Option<u32>,
}

/// Numbers and sizes only.
impl fmt::Debug for OpenTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenTemplate")
            .field("id", &self.id)
            .field("has_path", &self.path.is_some())
            .field("content", &self.content.len())
            .field("is_complete", &self.is_complete)
            .field("content_change", &self.content_change)
            .field("highest", &self.highest)
            .field("saved", &self.saved)
            .field("lost_at", &self.lost_at)
            .finish_non_exhaustive()
    }
}

impl OpenTemplate {
    pub(crate) fn new(id: u32, name: String, path: Option<PathBuf>, content: String) -> Self {
        Self {
            id,
            path,
            digest: None,
            name,
            content,
            is_complete: true,
            content_change: 0,
            highest: 0,
            saved: 0,
            lost_at: None,
        }
    }

    /// The file was read, and had this digest then.
    pub(crate) fn with_digest(mut self, digest: Digest) -> Self {
        self.digest = Some(digest);
        self
    }

    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The file, and its digest when the app last read or wrote it.
    pub(crate) fn file(&self) -> Option<(PathBuf, Digest)> {
        self.path.clone().zip(self.digest)
    }

    pub(crate) fn is_unsaved(&self) -> bool {
        self.highest > self.saved
    }

    /// Whether the page knows of changes that aren't in the content.
    fn is_missing(&self) -> bool {
        self.highest > self.content_change || !self.is_complete
    }

    /// The page has changes up to this number. A lower one than before came late.
    pub(crate) fn changed(&mut self, change: u64) {
        self.highest = self.highest.max(change);
    }

    /// Keeps what the page sent with the number of its last change, unless newer content
    /// came before it.
    pub(crate) fn keep(&mut self, change: u64, is_complete: bool, content: String) {
        self.changed(change);
        if change >= self.content_change {
            self.content_change = change;
            self.is_complete = is_complete;
            self.content = content;
        }
    }

    /// Whether the content is newer than this change.
    pub(crate) fn has_newer(&self, change: u64) -> bool {
        self.content_change > change
    }

    /// The content with this number was written to this file. `began_at` is the ID that
    /// the template had when the save began.
    pub(crate) fn saved(
        &mut self,
        began_at: u32,
        change: u64,
        name: String,
        path: PathBuf,
        digest: Digest,
    ) {
        self.saved = self.saved.max(change);
        self.name = name;
        self.path = Some(path);
        self.digest = Some(digest);
        // If the page was loaded again meanwhile, `lost_at` is a later one.
        if self.lost_at == Some(began_at) {
            self.lost_at = None;
        }
    }

    /// For a page that was loaded, perhaps again: under a new ID, since the page before
    /// may still have calls on their way.
    pub(crate) fn renew(&mut self, id: u32) -> TemplateView {
        self.id = id;
        // The next content doesn't bring back what was lost.
        if self.is_missing() || self.lost_at.is_some() {
            self.lost_at = Some(id);
        }
        TemplateView {
            id,
            name: self.name.clone(),
            content: self.content.clone(),
            change: self.highest,
            unsaved: self.is_unsaved(),
            missing: self.lost_at.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn template() -> OpenTemplate {
        OpenTemplate::new(7, "a.sxl.json".into(), None, "{}".into())
    }

    #[test]
    fn a_change_makes_it_unsaved() {
        let mut template = template();
        assert!(!template.is_unsaved() && !template.is_missing());
        template.changed(0);
        assert!(!template.is_unsaved());
        template.changed(3);
        assert!(template.is_unsaved() && template.is_missing());
        // It came late.
        template.changed(2);
        assert_eq!(template.highest, 3);
    }

    #[test]
    fn loaded_again_goes_on_from_the_highest() {
        let mut template = template();
        let view = json!(template.renew(8));
        let expected = json!({
            "id": 8, "name": "a.sxl.json", "content": "{}", "change": 0,
            "unsaved": false, "missing": false,
        });
        assert_eq!(view, expected);
        template.changed(5);
        let view = template.renew(9);
        assert_eq!((view.id, view.change, view.unsaved), (9, 5, true));
        assert_eq!(template.id(), 9);
    }

    #[test]
    fn loaded_again_with_changes_missing() {
        let mut template = template();
        template.changed(1);
        assert!(template.renew(8).missing);
        assert_eq!(template.lost_at, Some(8));
        // As after the next content: what was lost isn't in it.
        template.content_change = 1;
        assert!(!template.is_missing());
        assert!(template.renew(9).missing);
        assert_eq!(template.lost_at, Some(9));
    }

    #[test]
    fn older_content_is_not_kept() {
        let mut template = template();
        template.keep(4, false, "four".into());
        assert!(template.is_unsaved() && template.is_missing());
        // It counts all the same that there was a change.
        template.keep(3, true, "three".into());
        assert_eq!((template.content.as_str(), template.highest), ("four", 4));
        assert!(template.is_missing());
        template.keep(4, true, "four, complete".into());
        assert_eq!(template.content, "four, complete");
        assert!(template.is_unsaved() && !template.is_missing());
    }

    #[test]
    fn a_save_counts_for_its_number() {
        let save = |template: &mut OpenTemplate, began_at, change| {
            let path = PathBuf::from("/b.json");
            template.saved(began_at, change, "b.json".into(), path, [1; 32]);
        };
        let mut template = template();
        template.changed(5);
        save(&mut template, 7, 4);
        assert!(template.is_unsaved());
        assert_eq!(template.name, "b.json");
        assert_eq!(template.file(), Some((PathBuf::from("/b.json"), [1; 32])));
        save(&mut template, 7, 5);
        assert!(!template.is_unsaved());
        // The number never goes down.
        save(&mut template, 7, 2);
        assert!(!template.is_unsaved());

        // What was lost is so until a save that began after the last loading.
        template.changed(6);
        assert!(template.renew(8).missing);
        save(&mut template, 7, 6);
        assert!(template.renew(9).missing);
        template.keep(6, true, "{}".into());
        save(&mut template, 9, 6);
        let view = template.renew(10);
        assert!(!view.missing && !view.unsaved);
    }

    #[test]
    fn a_save_from_between_two_loadings_brings_nothing_back() {
        let mut template = template();
        template.changed(1);
        assert!(template.renew(8).missing);
        // A save begins now, and the page is loaded again before it ends.
        template.keep(1, true, "{}".into());
        assert!(template.renew(9).missing);
        template.saved(8, 1, "a.json".into(), "/a.json".into(), [1; 32]);
        let view = template.renew(10);
        assert!(view.missing && !view.unsaved);
    }

    #[test]
    fn debug_shows_no_content() {
        let path = Some(PathBuf::from("/secret/folder"));
        let template = OpenTemplate::new(1, "secret name".into(), path, "secret text".into());
        let shown = format!("{template:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("content: 11"), "{shown}");
    }
}
