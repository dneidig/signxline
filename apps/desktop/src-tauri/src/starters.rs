//! What a new template begins as: the empty one, or a starter agreement of `templates/`.
//! They are built into the app (Plan 4.3 spec §5.6), so no other program can change them.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

/// The title in [`EMPTY`].
pub(crate) const EMPTY_TITLE: &str = "Untitled template";

/// A valid file from the first moment: no roles, and one empty paragraph.
pub(crate) const EMPTY: &str = r#"{"format":"signxline-template","version":1,"title":"Untitled template","language":"en-US","page":{"size":"letter"},"roles":[],"variables":[],"body":{"type":"doc","content":[{"type":"paragraph"}]}}"#;

/// The name of each file, without its endings, and the file.
macro_rules! files {
    ($($name:literal),* $(,)?) => {
        &[$((
            $name,
            include_str!(concat!("../../../../templates/", $name, ".sxl.json")),
        )),*]
    };
}

/// In the order of `templates/README.md`.
const FILES: &[(&str, &str)] = files![
    "mutual-nda",
    "one-way-nda",
    "contractor-agreement",
    "statement-of-work",
    "offer-letter",
    "media-release",
    "bill-of-sale",
    "contract-amendment",
];

/// A starter agreement, as the page lists it. `src/api.ts` has the same names.
#[derive(Serialize)]
pub(crate) struct Starter {
    /// What the page asks for it by.
    name: &'static str,
    pub(crate) title: String,
    /// What the person should know before using it.
    notice: String,
    #[serde(skip)]
    pub(crate) content: &'static str,
}

/// The two parts of a file that the list shows.
#[derive(Deserialize)]
struct Shown {
    title: String,
    notice: String,
}

/// Read once. A test shows that none of the files is left out here.
static STARTERS: LazyLock<Vec<Starter>> = LazyLock::new(|| {
    let read = |&(name, content): &(&'static str, &'static str)| {
        let Shown { title, notice } = serde_json::from_str(content).ok()?;
        Some(Starter {
            name,
            title,
            notice,
            content,
        })
    };
    FILES.iter().filter_map(read).collect()
});

pub(crate) fn all() -> &'static [Starter] {
    &STARTERS
}

pub(crate) fn find(name: &str) -> Option<&'static Starter> {
    all().iter().find(|starter| starter.name == name)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;

    use serde_json::json;

    use super::*;
    use crate::worker::tests::workers;
    use crate::worker_protocol::{Reply, Request};
    use crate::workers::Deadline;

    /// As the worker gives a template back, with its title.
    async fn checked(content: &str) -> String {
        let bytes = vec![content.as_bytes().to_vec()];
        let workers = workers();
        let call = workers.call(Request::TemplateCheck, bytes, Deadline::Template);
        match call.await.unwrap().reply {
            Reply::Template { title } => title,
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn starters_are_the_library() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../templates");
        let files = fs::read_dir(folder).unwrap();
        let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
        let library: BTreeSet<String> = names.filter(|name| name != "README.md").collect();
        let own = all().iter().map(|own| format!("{}.sxl.json", own.name));
        assert_eq!(own.collect::<BTreeSet<_>>(), library);
        assert_eq!(all().len(), 8);

        for starter in all() {
            let name = starter.name;
            assert_eq!(checked(starter.content).await, starter.title, "{name}");
            assert!(!starter.notice.is_empty(), "{name}");
            let found = find(name).unwrap();
            assert_eq!(found.content, starter.content, "{name}");
            let listed = json!({
                "name": name, "title": starter.title, "notice": starter.notice,
            });
            assert_eq!(json!(starter), listed);
        }
        for name in [
            "",
            "README",
            "mutual-nda.sxl.json",
            "../templates/mutual-nda",
        ] {
            assert!(find(name).is_none(), "{name}");
        }
    }

    #[tokio::test]
    async fn the_empty_template_is_valid() {
        assert_eq!(checked(EMPTY).await, EMPTY_TITLE);
    }
}
