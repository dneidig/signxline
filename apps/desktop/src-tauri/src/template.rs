//! The open template (Plan 4.3 spec §5.1): the newest content that the app has, and
//! whether that is saved. Nothing here reads or writes a file, or waits.
//!
//! The page numbers its changes and tells the app the newest number. So the app knows of a
//! change before it has the content.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Why a command for a template failed. As for `DocumentError`, the display form is the name
/// only, so it can be logged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum TemplateError {
    /// An update is replacing the app, which then starts again.
    #[error("Updating")]
    Updating,
}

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
    name: String,
    content: String,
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
            name,
            content,
            content_change: 0,
            highest: 0,
            saved: 0,
            lost_at: None,
        }
    }

    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(crate) fn is_unsaved(&self) -> bool {
        self.highest > self.saved
    }

    /// Whether the page knows of changes that aren't in the content.
    fn is_missing(&self) -> bool {
        self.highest > self.content_change
    }

    /// The page has changes up to this number. A lower one than before came late.
    pub(crate) fn changed(&mut self, change: u64) {
        self.highest = self.highest.max(change);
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
    fn debug_shows_no_content() {
        let path = Some(PathBuf::from("/secret/folder"));
        let template = OpenTemplate::new(1, "secret name".into(), path, "secret text".into());
        let shown = format!("{template:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("content: 11"), "{shown}");
    }
}
