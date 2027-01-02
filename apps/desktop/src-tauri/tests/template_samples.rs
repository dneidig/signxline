//! What the editor writes is what the format accepts. The page's tests compare what it
//! writes with the files in `src/template/samples/written`, and these give the same files to
//! the reader of the format. So neither side can change alone.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// As `src/template/schema.test.ts` names them.
const NAMES: [&str; 5] = ["constructor", "empties", "empty", "every-node", "nulls"];

fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/template/samples")
}

/// The name of each JSON file in the folder, in order.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ending| ending == "json"))
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn every_sample_is_tested() {
    assert_eq!(names(&samples()), NAMES);
    assert_eq!(names(&samples().join("written")), NAMES);
}

#[test]
fn what_the_editor_writes_is_accepted() {
    for name in NAMES {
        let bytes = fs::read(samples().join("written").join(format!("{name}.json"))).unwrap();
        let template = signxline_templates::parse(&bytes)
            .unwrap_or_else(|problems| panic!("{name}: {problems:?}"));
        // The app keeps every value that the page sent.
        let sent: Value = serde_json::from_slice(&bytes).unwrap();
        let kept: Value = serde_json::from_slice(&template.to_json()).unwrap();
        assert_eq!(kept, sent, "{name}");
    }
}

/// Otherwise they would show nothing about the files that the editor gets.
#[test]
fn what_the_samples_begin_as_is_accepted_too() {
    for name in NAMES {
        let bytes = fs::read(samples().join(format!("{name}.json"))).unwrap();
        if let Err(problems) = signxline_templates::parse(&bytes) {
            panic!("{name}: {problems:?}");
        }
    }
}
