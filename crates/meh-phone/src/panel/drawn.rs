use meh_client::{
    files,
    find::is_many,
    views::{CHANGE, FILE},
};
use meh_link::api::views::Place;
use meh_proto::{
    ui::{Icon, Row, View},
    words::count,
};
use serde::Serialize;
use serde_json::{Value, json};

const MOST_PICTURES: usize = 8;
const FIND_A_FILE: &str = "Filter files";

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Sum {
    pub says: String,
    pub counts: (u64, u64),
}

pub struct Drawn {
    pub view: Value,
    pub sum: Option<Sum>,
}

pub fn text_of(at: &Value) -> String {
    at.to_string()
}

pub fn read(at: &str) -> Option<Value> {
    let at = serde_json::from_str::<Value>(at).ok();
    at.filter(|at| !at.is_null())
}

fn unfolds(view: &View) -> Option<&[Row]> {
    let View::Rows { rows, .. } = view else {
        return None;
    };
    let is_a_change = |row: &Row| row.counts.is_some() && row.open.is_some();
    (!rows.is_empty() && rows.iter().all(is_a_change)).then_some(rows)
}

fn parts(view: &View) -> &[View] {
    match view {
        View::Column { children } => children,
        its => std::slice::from_ref(its),
    }
}

pub fn rows_that_unfold(view: &View) -> Option<&[Row]> {
    parts(view).iter().find_map(unfolds)
}

pub fn page(view: &View, mark: &str, asked: Option<&Value>) -> Drawn {
    let Some(rows) = rows_that_unfold(view) else {
        let view = whole(view, mark);
        return Drawn { view, sum: None };
    };
    let mut asked = asked.filter(|at| rows.iter().all(|row| row.open.as_ref() != Some(at)));
    let mut left = MOST_PICTURES;
    let shown = parts(view).iter();
    let shown = shown.filter(|part| !matches!(part, View::Buttons { .. }));
    let children = shown.map(|part| match unfolds(part) {
        Some(rows) => unfolding(rows, asked.take()),
        None => drawn(part, mark, &mut left),
    });
    let mut view = json!({"view": "column", "children": children.collect::<Vec<_>>()});
    keeps_as_text(&mut view);
    let counts = rows.iter().filter_map(|row| row.counts);
    let sum = |(added, removed), (its, other): (u32, u32)| {
        (added + u64::from(its), removed + u64::from(other))
    };
    let sum = Sum {
        says: count(rows.len() as u64, "file"),
        counts: counts.fold((0, 0), sum),
    };
    Drawn {
        view,
        sum: Some(sum),
    }
}

pub fn whole(view: &View, mark: &str) -> Value {
    let mut view = drawn(view, mark, &mut MOST_PICTURES.clone());
    keeps_as_text(&mut view);
    view
}

fn unfolding(rows: &[Row], asked: Option<&Value>) -> Value {
    let asked = asked.map(|at| Row {
        title: path_in(at, &[CHANGE.to_owned()]).unwrap_or_default(),
        open: Some(at.clone()),
        ..Row::default()
    });
    let rows: Vec<_> = asked.iter().chain(rows).collect();
    let find = is_many(rows.len()).then_some(FIND_A_FILE);
    json!({"view": "unfolds", "rows": rows, "find": find})
}

fn drawn(view: &View, mark: &str, pictures: &mut usize) -> Value {
    match view {
        View::Column { children } => {
            let children = children.iter().map(|part| drawn(part, mark, pictures));
            json!({"view": "column", "children": children.collect::<Vec<_>>()})
        }
        View::File { path } if files::picture(path).is_none() => {
            json!(View::nothing(last_of(path), "meh can't show this file."))
        }
        View::File { path } => match pictures.checked_sub(1) {
            Some(left) => {
                *pictures = left;
                json!({"view": "picture", "path": path, "name": last_of(path), "mark": mark})
            }
            None => json!(View::Unknown),
        },
        View::Rows { rows, find: None } if is_many(rows.len()) && are_files(rows) => {
            let find = Some(FIND_A_FILE.to_owned());
            let rows = rows.clone();
            json!(View::Rows { rows, find })
        }
        its => json!(its),
    }
}

fn are_files(rows: &[Row]) -> bool {
    let is_one = |row: &Row| matches!(row.icon, Some(Icon::File | Icon::Folder));
    rows.iter().all(is_one)
}

fn keeps_as_text(value: &mut Value) {
    match value {
        Value::Array(all) => all.iter_mut().for_each(keeps_as_text),
        Value::Object(all) => {
            for (name, its) in all {
                match name.as_str() {
                    "open" | "action" if !its.is_null() => *its = json!(text_of(its)),
                    _ => keeps_as_text(its),
                }
            }
        }
        _ => {}
    }
}

fn last_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn path_in(at: &Value, opens: &[String]) -> Option<String> {
    let known = opens
        .iter()
        .filter(|what| [CHANGE, FILE].contains(&what.as_str()));
    let mut paths = known.filter_map(|what| at.get(what)?.as_str());
    paths.find(|path| !path.is_empty()).map(str::to_owned)
}

pub fn title(place: &Place, at: Option<&Value>, view: Option<&View>) -> (String, Option<String>) {
    let by_view = || match view.map(parts) {
        Some([View::Diff { path, .. } | View::Code { path, .. } | View::File { path }]) => {
            Some(path.clone())
        }
        _ => None,
    };
    let path = at.and_then(|at| path_in(at, &place.opens).or_else(by_view));
    let Some(path) = path else {
        return (place.name.clone(), None);
    };
    let name = last_of(&path).to_owned();
    (name.clone(), (name != path).then_some(path))
}

pub fn saves(view: &View) -> Option<&str> {
    let files = view.files();
    let (first, rest) = files.split_first()?;
    rest.iter().all(|its| its == first).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, open: Value) -> Row {
        Row {
            title: path.to_owned(),
            counts: Some((3, 1)),
            open: Some(open),
            ..Row::default()
        }
    }

    fn view(its: Value) -> View {
        serde_json::from_value(its).expect("a view")
    }

    #[test]
    fn changes_unfold_whoever_answers_them_and_nothing_else_does() {
        let rows = vec![change("a.rs", json!({"b": 1})), change("b.rs", json!(7))];
        let button = json!({"view": "buttons", "buttons": [{"label": "Open", "action": "open"}]});
        let quiet = json!({"view": "quiet", "text": "Since yesterday"});
        let children = [button, quiet.clone(), json!(View::rows(rows.clone()))];
        let all = view(json!({"view": "column", "children": children}));
        let drawn = page(&all, "", None);
        let sum = Sum {
            says: "2 files".to_owned(),
            counts: (6, 2),
        };
        assert_eq!(drawn.sum, Some(sum));
        let parts = drawn.view["children"].as_array().expect("parts");
        assert_eq!(parts[0], quiet, "buttons aren't there yet");
        assert_eq!(parts[1]["view"], "unfolds");
        assert_eq!(parts[1]["find"], Value::Null);
        assert_eq!(parts[1]["rows"][0]["open"], "{\"b\":1}");
        assert_eq!(parts[1]["rows"][1]["open"], "7");

        let mut plain = rows;
        plain[1].counts = None;
        let drawn = page(&View::rows(plain), "", None);
        assert_eq!((&drawn.view["view"], drawn.sum), (&json!("rows"), None));
        let none = page(&View::rows(vec![]), "", None);
        assert_eq!(none.view["view"], "rows");
    }

    #[test]
    fn a_change_that_was_asked_for_is_there_once() {
        let row = |path: &str| change(path, json!({"change": path}));
        let all = View::rows((0..9).map(|n| row(&n.to_string())).collect());
        let rows = |asked: &str| {
            let drawn = page(&all, "", Some(&json!({"change": asked})));
            let its = drawn.view["children"][0].clone();
            assert_eq!(its["find"], "Filter files");
            let rows = its["rows"].as_array().expect("rows").clone();
            (
                rows.len(),
                rows[0]["title"].clone(),
                drawn.sum.unwrap().says,
            )
        };
        assert_eq!(rows("4"), (9, json!("0"), "9 files".to_owned()));
        assert_eq!(
            rows("gone.rs"),
            (10, json!("gone.rs"), "9 files".to_owned())
        );
    }

    #[test]
    fn a_file_is_a_picture_or_says_that_it_cant_be_shown() {
        let file = |path: &str| View::File {
            path: path.to_owned(),
        };
        let shown = whole(&file("art/a.png"), "m");
        let expected =
            json!({"view": "picture", "path": "art/a.png", "name": "a.png", "mark": "m"});
        assert_eq!(shown, expected);
        let shown = whole(&file("out/.env"), "m");
        assert_eq!(
            (&shown["view"], &shown["title"]),
            (&json!("nothing"), &json!(".env"))
        );
        assert_eq!(shown["text"], "meh can't show this file.");

        let children = vec![file("a.png"); MOST_PICTURES + 1];
        let shown = whole(&View::Column { children }, "m");
        assert_eq!(shown["children"][MOST_PICTURES]["view"], "unknown");
    }

    #[test]
    fn only_one_file_at_a_time_can_be_saved() {
        let code = |path: &str, saves| View::Code {
            path: path.to_owned(),
            text: String::new(),
            line: None,
            saves,
        };
        let both = |one, other| View::Column {
            children: vec![one, other],
        };
        assert_eq!(saves(&code("a", true)), Some("a"));
        assert_eq!(saves(&code("a", false)), None);
        assert_eq!(saves(&both(code("a", true), code("a", true))), Some("a"));
        assert_eq!(saves(&both(code("a", true), code("b", true))), None);
        assert_eq!(saves(&both(code("a", true), code("b", false))), Some("a"));
    }

    #[test]
    fn a_page_is_named_by_the_path_it_shows() {
        let place = |opens: &[&str]| Place {
            extension: "own:toy".to_owned(),
            inside: meh_link::api::views::Inside::Thread,
            name: "Toy".to_owned(),
            icon: String::new(),
            picture: None,
            from: String::new(),
            opens: opens.iter().map(|&what| what.to_owned()).collect(),
        };
        let named = |name: &str, path: Option<&str>| (name.to_owned(), path.map(str::to_owned));
        let (src, start) = (json!({"file": "a/src"}), json!({"file": ""}));
        assert_eq!(
            title(&place(&["file"]), Some(&src), None),
            named("src", Some("a/src"))
        );
        assert_eq!(
            title(&place(&["file"]), Some(&start), None),
            named("Toy", None)
        );
        assert_eq!(title(&place(&[]), Some(&src), None), named("Toy", None));
        let diff = view(json!({"view": "diff", "path": "b.rs", "text": ""}));
        assert_eq!(
            title(&place(&[]), Some(&src), Some(&diff)),
            named("b.rs", None)
        );
        assert_eq!(title(&place(&[]), None, Some(&diff)), named("Toy", None));
    }

    #[test]
    fn parts_a_phone_doesnt_know_leave_the_rest() {
        let all = view(json!({"view": "column", "children": [
            {"view": "hologram"}, {"view": "text", "text": "Hi"},
        ]}));
        let shown = whole(&all, "");
        assert_eq!(shown["children"][0], json!({"view": "unknown"}));
        assert_eq!(shown["children"][1]["text"], "Hi");
    }
}
