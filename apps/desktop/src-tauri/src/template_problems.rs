//! What a worker says is wrong with a template (Plan 4.3 spec §5.2 and §5.3):
//! the problems that the template crate finds, and why a draft can't be drawn.
//!
//! The worker makes these from the crate's own. The app checks them again
//! (`is_sound`), because a template may have taken its worker over. No `Debug`
//! here shows a place, an ID, a character or a text.

use std::fmt;

use serde::{Deserialize, Serialize};
use signxline_templates::{Code, Problem, RenderError};

/// The most problems in a list. The others are only counted.
pub(crate) const MAX_PROBLEMS: usize = 100;

/// The longest place, in characters.
const MAX_PLACE: usize = 1000;

/// The crate's kinds of problems.
const CODES: [Code; 7] = [
    Code::Invalid,
    Code::Unknown,
    Code::Duplicate,
    Code::Limit,
    Code::Reference,
    Code::Newer,
    Code::Missing,
];

/// The longest text of a problem, in characters.
const MAX_TEXT: usize = 1000;

/// The longest ID that the format allows.
const MAX_ID: usize = 64;

/// Whether a character can change how the text around it is shown: a control
/// character, or one of those for lines and directions that the format refuses
/// too.
fn is_hidden(character: char) -> bool {
    character.is_control() || matches!(character, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Whether a text has at most this many characters, and none that is hidden.
/// It looks at no more of the text than that.
pub(crate) fn is_plain(text: &str, most: usize) -> bool {
    text.chars().nth(most).is_none() && !text.chars().any(is_hidden)
}

/// Whether this is an ID as the format has them.
fn is_id(text: &str) -> bool {
    text.len() <= MAX_ID
        && text.starts_with(|first: char| first.is_ascii_lowercase())
        && text
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

// ---------------------------------------------------------------- problems

/// Where a problem is.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Place {
    /// A JSON pointer into the template.
    Pointer(String),
    /// The ID of a variable.
    Variable(String),
    /// Not known, or the whole file.
    None,
}

/// The kind only.
impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Place::Pointer(_) => "Pointer",
            Place::Variable(_) => "Variable",
            Place::None => "None",
        })
    }
}

impl Place {
    /// The place that the crate names. That of a value is its name, whatever it
    /// looks like.
    fn new(name: &str, is_value: bool) -> Place {
        if !is_value && name.is_empty() {
            Place::None
        } else if !is_value && name.starts_with('/') {
            Place::pointer(name)
        } else {
            Place::variable(name)
        }
    }

    /// A pointer can hold a key of the file, which may be very long or have
    /// hidden characters. It is cut to its last parent that the app accepts, so
    /// that the person sees the problem and not that the worker crashed.
    fn pointer(mut name: &str) -> Place {
        while !is_plain(name, MAX_PLACE) {
            name = name.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
        if name.is_empty() {
            Place::None
        } else {
            Place::Pointer(name.to_owned())
        }
    }

    /// An ID has at most 64 plain characters. Only the name of a value that the
    /// template doesn't declare can be anything else, and it is cut for the same
    /// reason.
    fn variable(name: &str) -> Place {
        let plain = name.chars().filter(|character| !is_hidden(*character));
        Place::Variable(plain.take(MAX_PLACE).collect())
    }

    fn is_sound(&self) -> bool {
        match self {
            Place::Pointer(name) => name.starts_with('/') && is_plain(name, MAX_PLACE),
            Place::Variable(name) => is_plain(name, MAX_PLACE),
            Place::None => true,
        }
    }
}

/// One problem of a template or of a value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacedProblem {
    pub place: Place,
    /// The crate's name for the kind of problem.
    pub code: String,
    /// The crate's sentence. The page shows it as text, never as HTML.
    pub text: String,
}

/// The kind of place and the length of the text only.
impl fmt::Debug for PlacedProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlacedProblem")
            .field("place", &self.place)
            .field("characters", &self.text.chars().count())
            .finish_non_exhaustive()
    }
}

impl PlacedProblem {
    /// The crate's problem. `is_value` says that its place is the name of a
    /// value that was given.
    pub(crate) fn new(problem: &Problem, is_value: bool) -> PlacedProblem {
        PlacedProblem {
            place: Place::new(&problem.place, is_value),
            code: problem.code.as_str().to_owned(),
            text: problem.text.clone(),
        }
    }

    fn is_sound(&self) -> bool {
        let is_known = CODES.iter().any(|code| code.as_str() == self.code);
        self.place.is_sound() && is_known && is_plain(&self.text, MAX_TEXT)
    }
}

/// The first problems, and how many more there are.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProblemList {
    pub first: Vec<PlacedProblem>,
    pub more: usize,
}

/// The numbers only.
impl fmt::Debug for ProblemList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProblemList")
            .field("first", &self.first.len())
            .field("more", &self.more)
            .finish()
    }
}

impl ProblemList {
    /// Adds a problem. Past the first [`MAX_PROBLEMS`] it is only counted.
    pub(crate) fn add(&mut self, problem: PlacedProblem) {
        if self.first.len() < MAX_PROBLEMS {
            self.first.push(problem);
        } else {
            self.more += 1;
        }
    }

    /// Whether the app takes this list. It looks at no problem of one that is
    /// too long.
    pub(crate) fn is_sound(&self) -> bool {
        self.first.len() <= MAX_PROBLEMS && self.first.iter().all(PlacedProblem::is_sound)
    }

    /// How many of the problems listed are at a variable.
    pub(crate) fn variables(&self) -> usize {
        let is_variable = |problem: &&PlacedProblem| matches!(problem.place, Place::Variable(_));
        self.first.iter().filter(is_variable).count()
    }
}

// ----------------------------------------------------------------- drawing

/// Why a draft can't be drawn. The sentences for these are the page's own.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Undrawable {
    /// The spot with this ID is wider than its place.
    Spot(String),
    /// No font of the app can draw this character, or a mark that belongs to it:
    /// the crate names the first one of what is drawn as one.
    Character(char),
    /// Something doesn't fit. The crate doesn't say what.
    NoRoom,
    /// It has more than 500 pages.
    Pages,
    /// The PDF could not be written.
    Writer,
}

/// The kind only.
impl fmt::Debug for Undrawable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Undrawable::Spot(_) => "Spot",
            Undrawable::Character(_) => "Character",
            Undrawable::NoRoom => "NoRoom",
            Undrawable::Pages => "Pages",
            Undrawable::Writer => "Writer",
        })
    }
}

impl From<RenderError> for Undrawable {
    fn from(error: RenderError) -> Undrawable {
        match error {
            RenderError::SpotTooWide(id) => Undrawable::Spot(id),
            RenderError::Missing(character, _) => Undrawable::Character(character),
            RenderError::Invalid => Undrawable::NoRoom,
            RenderError::Pages => Undrawable::Pages,
            // Its text is that of another crate, which could quote the template.
            RenderError::Pdf(_) => Undrawable::Writer,
        }
    }
}

impl Undrawable {
    /// Whether the app takes this. No text that the format allows has a hidden
    /// character, so none can be missing.
    pub(crate) fn is_sound(&self) -> bool {
        match self {
            Undrawable::Spot(id) => is_id(id),
            Undrawable::Character(character) => !is_hidden(*character),
            Undrawable::NoRoom | Undrawable::Pages | Undrawable::Writer => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde::Serialize;
    use serde_json::{Value, json};
    use signxline_templates::{Code, Problem};

    use super::{CODES, Place, PlacedProblem, ProblemList, Undrawable, is_plain};

    fn json_of(value: impl Serialize) -> Value {
        serde_json::to_value(value).unwrap()
    }

    #[test]
    fn hidden_characters_are_not_plain() {
        for (character, expected) in [
            ('\u{2027}', true),
            ('\u{2028}', false),
            ('\u{202e}', false),
            ('\u{202f}', true),
            ('\u{2065}', true),
            ('\u{2066}', false),
            ('\u{2069}', false),
            ('\u{206a}', true),
            ('\u{7f}', false),
            // Words in Persian and Hindi need this one.
            ('\u{200c}', true),
        ] {
            let text = format!("a{character}b");
            assert_eq!(is_plain(&text, 3), expected, "{character:?}");
        }
    }

    /// A new kind in the crate doesn't compile here. That is the reminder to put
    /// it into the list too, which the test itself can't tell.
    #[test]
    fn every_kind_of_problem_is_known() {
        let number = |code: Code| match code {
            Code::Invalid => 0,
            Code::Unknown => 1,
            Code::Duplicate => 2,
            Code::Limit => 3,
            Code::Reference => 4,
            Code::Newer => 5,
            Code::Missing => 6,
        };
        assert_eq!(CODES.map(number), [0, 1, 2, 3, 4, 5, 6]);
    }

    /// The name of a value that the template doesn't declare can be any text.
    #[test]
    fn the_name_of_a_value_is_cut() {
        let long = "\u{e9}".repeat(1001);
        for (name, expected) in [
            ("name", "name"),
            ("/name", "/name"),
            ("", ""),
            ("a\nb\u{202e}c\u{2069}", "abc"),
            (&long, &long[..2000]),
            (&format!("\n{long}"), &long[..2000]),
        ] {
            let problem = Problem {
                place: name.to_owned(),
                code: Code::Unknown,
                text: "This variable is not declared.".to_owned(),
            };
            let placed = PlacedProblem::new(&problem, true);
            assert!(placed.place == Place::Variable(expected.to_owned()));
            assert!(placed.is_sound());
        }
    }

    /// The page gets these, so `api.ts` has to declare the same forms.
    #[test]
    fn the_page_gets_these_forms() {
        let problem = |place| PlacedProblem {
            place,
            code: "invalid".to_owned(),
            text: "A sentence.".to_owned(),
        };
        let list = ProblemList {
            first: vec![
                problem(Place::Pointer("/title".to_owned())),
                problem(Place::Variable("name".to_owned())),
                problem(Place::None),
            ],
            more: 2,
        };
        let expected = json!({
            "first": [
                { "place": { "pointer": "/title" }, "code": "invalid", "text": "A sentence." },
                { "place": { "variable": "name" }, "code": "invalid", "text": "A sentence." },
                { "place": "none", "code": "invalid", "text": "A sentence." },
            ],
            "more": 2,
        });
        assert_eq!(json_of(list), expected);

        for (reason, expected) in [
            (Undrawable::Spot("s".to_owned()), json!({ "spot": "s" })),
            (Undrawable::Character('x'), json!({ "character": "x" })),
            (Undrawable::NoRoom, json!("no_room")),
            (Undrawable::Pages, json!("pages")),
            (Undrawable::Writer, json!("writer")),
        ] {
            assert_eq!(json_of(reason), expected);
        }
    }
}
