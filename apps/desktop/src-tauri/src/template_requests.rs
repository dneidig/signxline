//! What a worker does with a template (Plan 4.3 spec §5.2): it checks one, or
//! draws a draft of it.
//!
//! As in `worker_requests`, nothing here writes a log or a message. A template
//! is never refused: what is wrong with it is an answer of its own.

use signxline_fonts::Fonts;
use signxline_pdf::Document;
use signxline_templates::{Code, Draft, Problems, Template, Values, parse, render_draft};
use time::OffsetDateTime;

use crate::items::PageSize;
use crate::template_problems::{Place, PlacedProblem, ProblemList};
use crate::worker::{EXIT_CHECK, EXIT_REQUEST};
use crate::worker_protocol::{MAX_TEMPLATE, Reply};
use crate::worker_requests::{Failure, Outcome};

/// How often a draft is tried. The crate lists 100 problems at a time and a
/// template has at most 500 variables, so the sixth try has no wrong value of
/// those left. Values for others are a mistake of the app.
const TRIES: usize = 6;

/// The title in the draft's metadata, which nobody sees. The template's own
/// would stand there as it is, and a text like `/Encrypt 5` makes the PDF engine
/// take the draft for an encrypted file.
const DRAFT_TITLE: &str = "Draft";

// ------------------------------------------------------------------- check

/// Checks a template, and gives it back as the crate writes it.
pub(crate) fn check(template: &[u8]) -> Outcome {
    check_within(template, MAX_TEMPLATE)
}

/// The same with another limit for what is given back. The crate can write a
/// template longer than it was. One over the limit couldn't be opened again, so
/// that is a problem.
fn check_within(template: &[u8], limit: usize) -> Outcome {
    let template = match parse(template) {
        Ok(template) => template,
        Err(problems) => return Ok(problems_of_template(&problems)),
    };
    let file = template.to_json();
    if file.len() > limit {
        let mut problems = ProblemList::default();
        problems.add(PlacedProblem {
            place: Place::None,
            code: Code::Limit.as_str().to_owned(),
            text: "The saved file would exceed 2 MiB.".to_owned(),
        });
        return Ok((Reply::Problems(problems), Vec::new()));
    }
    let title = template.title().to_owned();
    Ok((Reply::Template { title }, vec![file]))
}

/// The answer to a template that the crate doesn't accept.
fn problems_of_template(problems: &Problems) -> (Reply, Vec<Vec<u8>>) {
    let list = ProblemList {
        first: problems
            .first
            .iter()
            .map(|problem| PlacedProblem::new(problem, false))
            .collect(),
        more: problems.more,
    };
    (Reply::Problems(list), Vec::new())
}

// ----------------------------------------------------------------- preview

/// Draws a draft of a template with the values that fit. The frames are the
/// template, then the values as a JSON object of strings.
pub(crate) fn preview(frames: Vec<Vec<u8>>, seconds: i64) -> Outcome {
    let mut frames = frames.into_iter();
    let mut next = || frames.next().ok_or(Failure::Exit(EXIT_REQUEST));
    let (template, values) = (next()?, next()?);
    // The app makes both of these itself.
    let values: Values =
        serde_json::from_slice(&values).map_err(|_| Failure::Exit(EXIT_REQUEST))?;
    let at = OffsetDateTime::from_unix_timestamp(seconds);
    let at = at.map_err(|_| Failure::Exit(EXIT_REQUEST))?;

    let template = match parse(&template) {
        Ok(template) => template,
        Err(problems) => return Ok(problems_of_template(&problems)),
    };
    let (mut draft, values) = match fill(&template, values) {
        Ok(filled) => filled,
        Err(problems) => return Ok((Reply::Problems(problems), Vec::new())),
    };
    draft.title = DRAFT_TITLE.to_owned();
    let fonts = Fonts::load(None).map_err(|_| Failure::Exit(EXIT_REQUEST))?;
    let file = match render_draft(&draft, &fonts, at) {
        Ok(file) => file,
        Err(error) => return Ok((Reply::Undrawable(error.into()), Vec::new())),
    };
    let pages = page_sizes(file.clone())?;
    Ok((Reply::Draft { pages, values }, vec![file]))
}

/// Puts the values in, and leaves out those that don't fit, so that one
/// half-typed date doesn't empty the preview. Gives the draft and the problems
/// of what was left out, or the problems for which there is no draft.
fn fill(template: &Template, mut values: Values) -> Result<(Draft, ProblemList), ProblemList> {
    let mut left_out = ProblemList::default();
    let mut tries = 1;
    loop {
        let problems = match template.preview(&values) {
            Ok(draft) => return Ok((draft, left_out)),
            Err(problems) => problems,
        };
        // A limit names the blank at which the total was passed, which need not
        // be the one that is too long.
        let ends = problems
            .first
            .iter()
            .any(|problem| problem.code == Code::Limit || !values.contains_key(&problem.place));
        if ends || tries == TRIES {
            return Err(joined(&problems, left_out, &values));
        }
        // Those that are only counted come again in the next try.
        for problem in &problems.first {
            values.remove(&problem.place);
            left_out.add(PlacedProblem::new(problem, true));
        }
        tries += 1;
    }
}

/// The problems that ended the tries, then those of the values left out before.
/// In this order, because only the first ones are listed, and the person has to
/// see why there is no draft.
fn joined(last: &Problems, left_out: ProblemList, values: &Values) -> ProblemList {
    let mut list = ProblemList::default();
    for problem in &last.first {
        let is_value = values.contains_key(&problem.place);
        list.add(PlacedProblem::new(problem, is_value));
    }
    for problem in left_out.first {
        list.add(problem);
    }
    list.more += last.more + left_out.more;
    list
}

/// The pages of the draft, as the PDF engine finds them, which draws them later.
fn page_sizes(file: Vec<u8>) -> Result<Vec<PageSize>, Failure> {
    let document = Document::open(file).map_err(|_| Failure::Exit(EXIT_CHECK))?;
    Ok(document.pages().iter().map(PageSize::from).collect())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use serde_json::{Value, json};

    use super::check_within;
    use crate::items::PageSize;
    use crate::template_problems::{Place, PlacedProblem, ProblemList, Undrawable};
    use crate::worker::tests::workers;
    use crate::worker_protocol::{Answer, Reply, Request, WorkerFailure};
    use crate::workers::Deadline;

    /// A Letter page.
    const LETTER: PageSize = PageSize {
        width: 612.0,
        height: 792.0,
        rotation: 0,
    };

    // ------------------------------------------------------- the templates

    fn template(variables: Value, content: Value) -> Value {
        json!({
            "format": "signxline-template",
            "version": 1,
            "title": "Untitled template",
            "language": "en-US",
            "page": { "size": "letter" },
            "roles": [{ "id": "client", "name": "Client" }],
            "variables": variables,
            "body": { "type": "doc", "content": content },
        })
    }

    /// The one that the app begins with (spec §3).
    fn empty() -> Value {
        let mut empty = template(json!([]), json!([{ "type": "paragraph" }]));
        empty["roles"] = json!([]);
        empty
    }

    fn blank(id: &str) -> Value {
        json!({ "type": "variable", "attrs": { "id": id } })
    }

    /// One paragraph.
    fn paragraph(content: Vec<Value>) -> Value {
        json!([{ "type": "paragraph", "content": content }])
    }

    fn text(text: &str) -> Value {
        json!({ "type": "text", "text": text })
    }

    // --------------------------------------------------------- the workers

    const PREVIEW: Request = Request::TemplatePreview {
        seconds: 1_800_000_000,
    };

    /// Sends a request to a real worker.
    async fn call(request: Request, frames: Vec<Vec<u8>>) -> Answer {
        let result = workers().call(request, frames, Deadline::Template).await;
        result.unwrap()
    }

    async fn preview(template: &Value, values: &Value) -> Answer {
        let frames = [template, values].map(|value| value.to_string().into_bytes());
        call(PREVIEW, frames.into()).await
    }

    struct Drawn {
        pages: Vec<PageSize>,
        values: ProblemList,
        /// The text of the first page.
        text: String,
    }

    /// The draft, read back with another library.
    async fn drawn(template: &Value, values: &Value) -> Drawn {
        let answer = preview(template, values).await;
        let (pages, values) = match answer.reply {
            Reply::Draft { pages, values } => (pages, values),
            other => panic!("no draft: {other:?}"),
        };
        let file = lopdf::Document::load_mem(&answer.bytes[0]).unwrap();
        assert_eq!(file.get_pages().len(), pages.len());
        Drawn {
            pages,
            values,
            text: file.extract_text(&[1]).unwrap(),
        }
    }

    fn problems(answer: Answer) -> ProblemList {
        match answer.reply {
            Reply::Problems(problems) => problems,
            other => panic!("no problems: {other:?}"),
        }
    }

    /// The place and the code of each problem listed.
    fn listed(problems: &ProblemList) -> Vec<(Place, &str)> {
        let first = problems.first.iter();
        first
            .map(|problem| (problem.place.clone(), problem.code.as_str()))
            .collect()
    }

    fn pointer(place: &str) -> Place {
        Place::Pointer(place.into())
    }

    fn variable(id: &str) -> Place {
        Place::Variable(id.into())
    }

    // ------------------------------------------------- checked and drawn

    /// Checks a template and draws it without a value.
    async fn is_checked_and_drawn(source: &Value) -> Drawn {
        let frames = vec![source.to_string().into_bytes()];
        let answer = call(Request::TemplateCheck, frames).await;
        let title = match answer.reply {
            Reply::Template { title } => title,
            other => panic!("not accepted: {other:?}"),
        };
        assert_eq!(source["title"], title);
        let saved: Value = serde_json::from_slice(&answer.bytes[0]).unwrap();
        assert!(saved == *source, "another template came back");

        let drawn = drawn(source, &json!({})).await;
        assert_eq!(drawn.values, ProblemList::default());
        assert!(drawn.pages.iter().all(|page| *page == LETTER));
        assert!(drawn.text.contains("DRAFT"));
        drawn
    }

    #[tokio::test]
    async fn each_starter_agreement_is_checked_and_drawn() {
        let folder: PathBuf = [env!("CARGO_MANIFEST_DIR"), "../../..", "templates"]
            .iter()
            .collect();
        let mut found = 0;
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|ending| ending != "json") {
                continue;
            }
            let source = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            is_checked_and_drawn(&source).await;
            found += 1;
        }
        assert!(found >= 8, "{found} files");
    }

    #[tokio::test]
    async fn the_empty_template_is_drawn() {
        let drawn = is_checked_and_drawn(&empty()).await;
        assert_eq!(drawn.pages, [LETTER]);
    }

    /// What is `null` stays so, and what is left out isn't put in.
    #[tokio::test]
    async fn a_check_gives_the_file_back() {
        let spot = json!({ "type": "spot", "attrs": {
            "id": "sign_client", "role": "client", "kind": "sign",
            "label": null, "required": null, "width": null,
        } });
        let content = json!([
            { "type": "paragraph", "attrs": { "textAlign": null }, "content": [spot] },
            { "type": "paragraph" },
        ]);
        let source = template(json!([]), content);
        for name in ["notice", "sources", "footer"] {
            assert!(source.get(name).is_none());
        }
        is_checked_and_drawn(&source).await;
    }

    // ------------------------------------------------------------ problems

    #[tokio::test]
    async fn problems_have_their_places() {
        let mut attribute = empty();
        attribute["body"]["content"][0]["attrs"] = json!({ "colour": "red" });
        let undeclared = template(json!([]), paragraph(vec![blank("nobody")]));
        let mut control = empty();
        control["page"]["a\u{1}b"] = json!(0);
        let mut turned = empty();
        turned["page"]["a\u{202e}b"] = json!(0);
        // A key that is too long is cut away with its slash: what is left is
        // the page's settings, or the whole file.
        let long = "x".repeat(1_000_000);
        for (file, place, code) in [
            (
                attribute.to_string(),
                pointer("/body/content/0/attrs/colour"),
                "unknown",
            ),
            (
                undeclared.to_string(),
                pointer("/body/content/0/content/0/attrs/id"),
                "reference",
            ),
            (
                r#"{"format":1,"format":1}"#.to_owned(),
                pointer("/format"),
                "duplicate",
            ),
            (
                format!(r#"{{"page":{{"{long}":0}}}}"#),
                pointer("/page"),
                "unknown",
            ),
            (format!(r#"{{"{long}":0}}"#), Place::None, "unknown"),
            (control.to_string(), pointer("/page"), "unknown"),
            (turned.to_string(), pointer("/page"), "unknown"),
        ] {
            let file = file.into_bytes();
            let expected = [(place, code)];
            let answer = call(Request::TemplateCheck, vec![file.clone()]).await;
            let found = problems(answer);
            assert!(listed(&found) == expected, "{expected:?}: {found:?}");
            assert_eq!(found.more, 0);
            // A preview finds the same.
            let answer = call(PREVIEW, vec![file, b"{}".to_vec()]).await;
            assert!(problems(answer) == found, "{expected:?}");
        }
    }

    #[test]
    fn a_result_over_the_limit_is_a_problem() {
        let source = empty().to_string().into_bytes();
        let (_, frames) = check_within(&source, usize::MAX).unwrap();
        let length = frames[0].len();

        let (reply, frames) = check_within(&source, length).unwrap();
        assert!(matches!(reply, Reply::Template { .. }), "{reply:?}");
        assert_eq!(frames.len(), 1);

        let (reply, frames) = check_within(&source, length - 1).unwrap();
        let Reply::Problems(problems) = reply else {
            panic!("another reply");
        };
        assert_eq!(listed(&problems), [(Place::None, "limit")]);
        assert!(frames.is_empty());
    }

    // -------------------------------------------------------------- values

    fn date(id: &str) -> Value {
        json!({ "id": id, "label": "Date", "type": "date" })
    }

    #[tokio::test]
    async fn bad_values_are_left_out() {
        let name = json!({ "id": "name", "label": "Name", "type": "text" });
        let variables = json!([name, date("start"), date("end")]);
        let content = vec![
            blank("name"),
            text(" "),
            blank("start"),
            text(" "),
            blank("end"),
        ];
        let source = template(variables, paragraph(content));
        // February has no 30th day.
        let values = json!({ "name": "Cedar", "start": "2026-02-30", "end": "2026-03-01" });
        let found = drawn(&source, &values).await;
        assert_eq!(listed(&found.values), [(variable("start"), "invalid")]);
        assert_eq!(found.values.more, 0);
        assert!(found.text.contains("Cedar"));
        assert!(found.text.contains("2026-03-01"));
        assert!(!found.text.contains("2026-02-30"));

        let ids: Vec<String> = (0..150).map(|number| format!("d{number}")).collect();
        let variables = ids.iter().map(|id| date(id)).collect();
        let source = template(variables, json!([{ "type": "paragraph" }]));
        let values = ids.iter().map(|id| (id.clone(), json!("soon"))).collect();
        let found = drawn(&source, &Value::Object(values)).await;
        let expected: Vec<_> = ids[..100]
            .iter()
            .map(|id| (variable(id), "invalid"))
            .collect();
        assert_eq!(listed(&found.values), expected);
        assert_eq!(found.values.more, 50);

        let found = drawn(&empty(), &json!({ "nobody": "Cedar" })).await;
        assert_eq!(listed(&found.values), [(variable("nobody"), "unknown")]);
    }

    /// Five tries leave 500 values out, so that the sixth has none, or some that
    /// end the request.
    #[tokio::test]
    async fn a_sixth_try_that_fails_ends_the_preview() {
        let undeclared = |count: usize| -> Value {
            let values = (0..count).map(|number| (format!("n{number}"), json!("x")));
            Value::Object(values.collect())
        };
        let found = drawn(&empty(), &undeclared(500)).await.values;
        assert_eq!((found.first.len(), found.more), (100, 400));
        let found = problems(preview(&empty(), &undeclared(501)).await);
        assert_eq!((found.first.len(), found.more), (100, 401));
    }

    /// The app never sends these: the page can't make them, and its own check
    /// comes first.
    #[tokio::test]
    async fn values_that_are_no_texts_are_a_mistake_of_the_app() {
        for values in ["[]", r#"{"name":1}"#, "", "{"] {
            let frames = vec![empty().to_string().into_bytes(), values.into()];
            let result = workers().call(PREVIEW, frames, Deadline::Template).await;
            assert_eq!(result.unwrap_err(), WorkerFailure::Crashed, "{values}");
        }
    }

    #[tokio::test]
    async fn a_bad_value_shows_the_default() {
        let wood = json!({
            "id": "wood", "label": "Wood", "type": "choice",
            "options": ["Cedar", "Birch"], "default": "Birch",
        });
        let source = template(json!([wood]), paragraph(vec![blank("wood")]));
        let found = drawn(&source, &json!({ "wood": "Maple" })).await;
        assert_eq!(listed(&found.values), [(variable("wood"), "invalid")]);
        assert!(found.text.contains("Birch"), "{}", found.text);
        assert!(!found.text.contains("Maple"), "{}", found.text);
    }

    // -------------------------------------------------------------- limits

    /// The longest value.
    fn longest() -> String {
        "x".repeat(10_000)
    }

    /// 210 blanks for `long`, which pass 2 MiB with the longest value, and a date.
    fn often(long: Value) -> Value {
        let content = paragraph(vec![blank("long"); 210]);
        template(json!([long, date("start")]), content)
    }

    #[tokio::test]
    async fn limits_passed_by_defaults_alone_are_problems() {
        let long = json!({ "id": "long", "label": "Long", "type": "text", "default": longest() });
        let found = problems(preview(&often(long), &json!({})).await);
        assert_eq!(listed(&found), [(variable("long"), "limit")]);

        // 1 MiB is 1,048,576 characters here, so 104 of these fit.
        let long = |number: usize| {
            let id = format!("v{number}");
            json!({ "id": id, "label": "Long", "type": "text", "default": longest() })
        };
        let variables = (0..105).map(long).collect();
        let source = template(variables, json!([{ "type": "paragraph" }]));
        let found = problems(preview(&source, &json!({})).await);
        assert_eq!(listed(&found), [(variable("v104"), "limit")]);
    }

    #[tokio::test]
    async fn a_limit_passed_by_a_value_ends_the_preview() {
        let source = often(json!({ "id": "long", "label": "Long", "type": "text" }));
        let limit = (variable("long"), "limit");
        let found = problems(preview(&source, &json!({ "long": longest() })).await);
        assert_eq!(listed(&found), std::slice::from_ref(&limit));

        // The date is left out first, and listed after what ended the preview.
        let values = json!({ "long": longest(), "start": "2026-02-30" });
        let found = problems(preview(&source, &values).await);
        assert_eq!(listed(&found), [limit, (variable("start"), "invalid")]);
        assert_eq!(found.more, 0);
    }

    // ------------------------------------------------------------- drawing

    /// To the PDF engine, this text could be the entry of an encrypted file.
    #[tokio::test]
    async fn text_that_looks_like_an_encryption_is_drawn() {
        const TEXT: &str = "/Encrypt 5 0 R";
        let spot = json!({ "type": "spot", "attrs": {
            "id": "note", "role": "client", "kind": "text", "label": TEXT,
        } });
        let name = json!({ "id": "name", "label": TEXT, "type": "text" });
        let content = json!([
            { "type": "heading", "attrs": { "level": 1 }, "content": [text(TEXT)] },
            { "type": "paragraph", "content": [blank("name"), spot] },
        ]);
        let mut source = template(json!([name]), content);
        source["title"] = json!(TEXT);
        source["roles"][0]["name"] = json!(TEXT);
        for values in [json!({}), json!({ "name": TEXT })] {
            let found = drawn(&source, &values).await;
            assert_eq!(found.pages, [LETTER]);
            assert!(found.text.contains(TEXT));
        }
    }

    /// The worker ends if the PDF engine can't open what was drawn.
    #[tokio::test]
    async fn the_longest_draft_is_drawn() {
        // 499 breaks make 500 pages.
        let mut content = vec![json!({ "type": "pageBreak" }); 499];
        content.push(json!({ "type": "paragraph" }));
        let source = template(json!([]), Value::Array(content));
        let found = drawn(&source, &json!({})).await;
        assert!(found.pages == vec![LETTER; 500], "{}", found.pages.len());
    }

    #[tokio::test]
    async fn what_cannot_be_drawn_is_said() {
        // A twelfth of the page is narrower than a signature.
        let spot = json!({ "type": "spot", "attrs": {
            "id": "sign_client", "role": "client", "kind": "sign",
        } });
        let cell = |content: Vec<Value>| -> Value {
            json!({ "type": "tableCell", "content": paragraph(content) })
        };
        let mut cells = vec![cell(vec![spot])];
        cells.resize(12, cell(Vec::new()));
        let row = json!({ "type": "tableRow", "content": cells });
        let narrow = json!([{ "type": "table", "content": [row] }]);

        // 500 breaks make 501 pages.
        let mut long = vec![json!({ "type": "pageBreak" }); 500];
        long.push(json!({ "type": "paragraph" }));

        for (content, expected) in [
            (narrow, Undrawable::Spot("sign_client".into())),
            (paragraph(vec![text("🦀")]), Undrawable::Character('🦀')),
            (Value::Array(long), Undrawable::Pages),
        ] {
            let answer = preview(&template(json!([]), content), &json!({})).await;
            assert!(answer.bytes.is_empty());
            let found = match answer.reply {
                Reply::Undrawable(found) => found,
                other => panic!("{expected:?}: {other:?}"),
            };
            assert!(found == expected, "{expected:?}: {found:?}");
        }
    }

    // ------------------------------------------------------------- hostile

    /// None of these even does that: the crate stops at the 33rd array, and
    /// takes the other two for no JSON.
    #[tokio::test]
    async fn hostile_files_end_the_worker_only() {
        let workers = workers();
        let invalid = (Place::None, "invalid");
        for (name, file, expected) in [
            (
                "nesting",
                "[".repeat(100_000).into_bytes(),
                (pointer(&"/0".repeat(32)), "limit"),
            ),
            ("digits", vec![b'1'; 2 << 20], invalid.clone()),
            ("no UTF-8", b"{\"title\":\"\xFF\xFE\"}".to_vec(), invalid),
        ] {
            for request in [Request::TemplateCheck, PREVIEW] {
                let mut frames = vec![file.clone()];
                if request.frames() == 2 {
                    frames.push(b"{}".to_vec());
                }
                let answer = workers.call(request, frames, Deadline::Template).await;
                let found = problems(answer.unwrap());
                let expected = std::slice::from_ref(&expected);
                assert!(listed(&found) == expected, "{name}: {found:?}");
                assert_eq!(found.more, 0, "{name}");

                let next = vec![empty().to_string().into_bytes()];
                let next = workers.call(Request::TemplateCheck, next, Deadline::Template);
                let reply = next.await.unwrap().reply;
                assert!(matches!(reply, Reply::Template { .. }), "{name}: {reply:?}");
            }
        }
    }

    #[test]
    fn debug_shows_sizes_only() {
        let problem = |place| PlacedProblem {
            place,
            code: "MARKER-CODE".into(),
            text: "MARKER-TEXT".into(),
        };
        let list = ProblemList {
            first: vec![
                problem(pointer("/MARKER-KEY")),
                problem(variable("MARKER-ID")),
                problem(Place::None),
            ],
            more: 4321,
        };
        let title = "MARKER-TITLE".to_owned();
        let shown = [
            format!("{:?}", list.first),
            format!("{list:?}"),
            format!("{:?}", Reply::Template { title }),
            format!("{:?}", Reply::Problems(list.clone())),
            format!(
                "{:?}",
                Reply::Draft {
                    pages: vec![LETTER; 77],
                    values: list,
                }
            ),
            format!(
                "{:?}",
                Reply::Undrawable(Undrawable::Spot("MARKER-SPOT".into()))
            ),
            format!("{:?}", Reply::Undrawable(Undrawable::Character('🦀'))),
        ];
        for shown in &shown {
            assert!(!shown.contains("MARKER"), "{shown}");
            assert!(!shown.contains('🦀'), "{shown}");
        }
        // The length of a text and of the title, and the numbers of problems and
        // of pages.
        for (shown, size) in shown.iter().zip(["11", "4321", "12", "4321", "77"]) {
            assert!(shown.contains(size), "{shown}");
        }
    }
}
