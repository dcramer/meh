use meh_client::{
    files::in_view::{ToBring, to_bring},
    find::is_many,
    views::{CHANGE, FILE},
};
use meh_link::api::views::Place;
use meh_proto::{
    id::ThreadId,
    ui::{Icon, Row, View},
    words::count,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub const MOST_UNFOLDED: usize = 64;
const FIND_A_FILE: &str = "Filter files";

const DRAWS: [&str; 14] = [
    "column", "heading", "text", "quiet", "markdown", "facts", "rows", "diff", "code", "file",
    "buttons", "bars", "meter", "nothing",
];

fn draws(kind: &str) -> bool {
    DRAWS.contains(&kind)
}

pub fn can_show(place: &Place) -> bool {
    place.draws.iter().all(|kind| draws(kind))
}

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

pub struct Pictures<'a> {
    pub thread: ThreadId,
    pub as_of: &'a str,
    pub tried: &'a BTreeMap<String, u32>,
}

impl Pictures<'_> {
    fn mark(&self, path: &str) -> String {
        let tried = self.tried.get(path).copied().unwrap_or_default();
        format!("{}/{tried}/{}", self.thread, self.as_of)
    }
}

struct Drawing<'a> {
    pictures: &'a Pictures<'a>,
    brings: ToBring,
}

impl<'a> Drawing<'a> {
    fn of(view: &View, pictures: &'a Pictures<'a>) -> Self {
        let brings = to_bring(view);
        Self { pictures, brings }
    }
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

pub fn page(view: &View, pictures: &Pictures, asked: Option<&Value>) -> Drawn {
    let all = || parts(view).iter().filter_map(unfolds).flatten();
    if all().next().is_none() {
        let view = whole(view, pictures);
        return Drawn { view, sum: None };
    }
    let mut asked = asked.filter(|at| all().all(|row| row.open.as_ref() != Some(at)));
    let drawing = Drawing::of(view, pictures);
    let shown = parts(view).iter();
    let shown = shown.filter(|part| !matches!(part, View::Buttons { .. }));
    let mut had = BTreeSet::new();
    let mut sum = Sum::default();
    let children = shown.map(|part| {
        let Some(rows) = unfolds(part) else {
            return drawn(part, &drawing);
        };
        let is_new = |row: &&Row| had.insert(row.open.as_ref().map(text_of));
        let rows: Vec<_> = rows.iter().filter(is_new).collect();
        for (added, removed) in rows.iter().filter_map(|row| row.counts) {
            sum.counts.0 += u64::from(added);
            sum.counts.1 += u64::from(removed);
        }
        unfolding(&rows, asked.take())
    });
    let mut view = json!({"view": "column", "children": children.collect::<Vec<_>>()});
    keeps_as_text(&mut view);
    sum.says = count(had.len() as u64, "file");
    Drawn {
        view,
        sum: Some(sum),
    }
}

pub fn whole(view: &View, pictures: &Pictures) -> Value {
    let mut view = drawn(view, &Drawing::of(view, pictures));
    keeps_as_text(&mut view);
    view
}

fn unfolding(rows: &[&Row], asked: Option<&Value>) -> Value {
    let asked = asked.map(|at| Row {
        title: path_in(at, &[CHANGE.to_owned()]).unwrap_or_default(),
        open: Some(at.clone()),
        ..Row::default()
    });
    let rows: Vec<_> = asked.iter().chain(rows.iter().copied()).collect();
    let find = is_many(rows.len()).then_some(FIND_A_FILE);
    json!({"view": "unfolds", "rows": rows, "find": find, "most": MOST_UNFOLDED})
}

fn drawn(view: &View, drawing: &Drawing) -> Value {
    match view {
        View::Column { children } => {
            let children = children.iter().map(|part| drawn(part, drawing));
            json!({"view": "column", "children": children.collect::<Vec<_>>()})
        }
        View::File { path } => {
            let name = last_of(path);
            let left_out = drawing.brings.others.iter().find(|(its, _)| its == path);
            if let Some((_, why)) = left_out {
                return json!(View::nothing(name, *why));
            }
            let mark = drawing.pictures.mark(path);
            json!({"view": "picture", "path": path, "name": name, "mark": mark})
        }
        View::Rows { rows, find: None } if is_many(rows.len()) && are_files(rows) => {
            let find = Some(FIND_A_FILE.to_owned());
            let rows = rows.clone();
            json!(View::Rows { rows, find })
        }
        its => {
            let said = json!(its);
            let is_drawn = said["view"].as_str().is_some_and(draws);
            is_drawn
                .then_some(said)
                .unwrap_or_else(|| json!(View::Unknown))
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::files::in_view::{CANT_SHOW, MOST, TOO_MANY};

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

    fn page(view: &View, asked: Option<&Value>) -> Drawn {
        super::page(view, &pictures(&BTreeMap::new()), asked)
    }

    fn whole(view: &View) -> Value {
        super::whole(view, &pictures(&BTreeMap::new()))
    }

    fn thread() -> ThreadId {
        let its = "0000000001YERSQN9J25A00JE5";
        its.parse().expect("an ID")
    }

    fn pictures(tried: &BTreeMap<String, u32>) -> Pictures<'_> {
        Pictures {
            thread: thread(),
            as_of: "m",
            tried,
        }
    }

    #[test]
    fn changes_unfold_whoever_answers_them_and_nothing_else_does() {
        let rows = vec![change("a.rs", json!({"b": 1})), change("b.rs", json!(7))];
        let button = json!({"view": "buttons", "buttons": [{"label": "Open", "action": "open"}]});
        let quiet = json!({"view": "quiet", "text": "Since yesterday"});
        let children = [button, quiet.clone(), json!(View::rows(rows.clone()))];
        let all = view(json!({"view": "column", "children": children}));
        let drawn = page(&all, None);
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
        let drawn = page(&View::rows(plain), None);
        assert_eq!((&drawn.view["view"], drawn.sum), (&json!("rows"), None));
        let none = page(&View::rows(vec![]), None);
        assert_eq!(none.view["view"], "rows");
    }

    #[test]
    fn a_change_that_was_asked_for_is_there_once() {
        let row = |path: &str| change(path, json!({"change": path}));
        let all = View::rows((0..9).map(|n| row(&n.to_string())).collect());
        let rows = |asked: &str| {
            let drawn = page(&all, Some(&json!({"change": asked})));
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
    fn each_list_of_changes_unfolds_and_a_change_is_only_in_the_first() {
        let list =
            |paths: &[&str]| View::rows(paths.iter().map(|its| change(its, json!(its))).collect());
        let children = vec![
            list(&["a", "b"]),
            View::nothing("Staged", ""),
            list(&["b", "c"]),
        ];
        let drawn = page(&View::Column { children }, Some(&json!("gone")));
        let titles = |part: usize| {
            let its = &drawn.view["children"][part];
            assert_eq!(
                (&its["view"], &its["most"]),
                (&json!("unfolds"), &json!(64))
            );
            let rows = its["rows"].as_array().expect("rows").iter();
            rows.map(|row| row["open"].clone()).collect::<Vec<_>>()
        };
        assert_eq!(titles(0), ["\"gone\"", "\"a\"", "\"b\""]);
        assert_eq!(titles(2), ["\"c\""]);
        let sum = Sum {
            says: "3 files".to_owned(),
            counts: (9, 3),
        };
        assert_eq!(drawn.sum, Some(sum));
    }

    #[test]
    fn a_file_is_a_picture_or_says_why_it_isnt_there() {
        let file = |path: &str| View::File {
            path: path.to_owned(),
        };
        let shown = whole(&file("art/a.png"));
        let mark = format!("{}/0/m", thread());
        let expected =
            json!({"view": "picture", "path": "art/a.png", "name": "a.png", "mark": mark});
        assert_eq!(shown, expected);
        let shown = whole(&file("out/.env"));
        assert_eq!(
            (&shown["view"], &shown["title"], &shown["text"]),
            (&json!("nothing"), &json!(".env"), &json!(CANT_SHOW))
        );

        let children = (0..=MOST).map(|at| file(&format!("{at}.png")));
        let children = children.collect();
        let shown = whole(&View::Column { children });
        assert_eq!(shown["children"][MOST - 1]["view"], "picture");
        assert_eq!(shown["children"][MOST]["text"], TOO_MANY);
    }

    #[test]
    fn only_a_picture_that_is_tried_again_gets_another_mark() {
        let file = |path: &str| View::File {
            path: path.to_owned(),
        };
        let children = vec![file("a.png"), file("b.png")];
        let view = View::Column { children };
        let tried = BTreeMap::from([("b.png".to_owned(), 1)]);
        let (had, now) = (whole(&view), super::whole(&view, &pictures(&tried)));
        assert_eq!(had["children"][0], now["children"][0]);
        assert_ne!(had["children"][1]["mark"], now["children"][1]["mark"]);
    }

    fn toy(opens: &[&str]) -> Place {
        Place {
            extension: "own:toy".to_owned(),
            inside: meh_link::api::views::Inside::Thread,
            name: "Toy".to_owned(),
            icon: String::new(),
            picture: None,
            from: String::new(),
            opens: opens.iter().map(|&what| what.to_owned()).collect(),
            draws: vec![],
        }
    }

    #[test]
    fn a_page_is_named_by_the_path_it_shows() {
        let named = |name: &str, path: Option<&str>| (name.to_owned(), path.map(str::to_owned));
        let (src, start) = (json!({"file": "a/src"}), json!({"file": ""}));
        assert_eq!(
            title(&toy(&["file"]), Some(&src), None),
            named("src", Some("a/src"))
        );
        assert_eq!(
            title(&toy(&["file"]), Some(&start), None),
            named("Toy", None)
        );
        assert_eq!(title(&toy(&[]), Some(&src), None), named("Toy", None));
        let diff = view(json!({"view": "diff", "path": "b.rs", "text": ""}));
        assert_eq!(
            title(&toy(&[]), Some(&src), Some(&diff)),
            named("b.rs", None)
        );
        assert_eq!(title(&toy(&[]), None, Some(&diff)), named("Toy", None));
    }

    #[test]
    fn a_panel_that_needs_what_a_phone_doesnt_draw_isnt_for_it() {
        let place = |kinds: &[&str]| Place {
            draws: kinds.iter().map(|&kind| kind.to_owned()).collect(),
            ..toy(&[])
        };
        assert!(DRAWS.iter().all(|kind| View::has_a_kind(kind)));
        assert!(can_show(&place(&[])) && can_show(&place(&DRAWS)));
        for odd in ["graph", "terminal", "a kind from later"] {
            assert!(!can_show(&place(&["rows", odd])), "{odd}");
        }
        let table = json!({"view": "table", "head": ["A"], "rows": [["1"]]});
        assert_eq!(whole(&view(table)), json!({"view": "unknown"}));
        let shown = DRAWS.into_iter().filter_map(|kind| {
            let its = json!({
                "view": kind, "children": [], "text": "", "rows": [], "path": "a.png", "buttons": [],
                "label": "", "values": [], "first": "", "last": "", "percent": 1.0, "title": "",
            });
            let shown = whole(&view(its))["view"].clone();
            (shown == "unknown").then_some(kind)
        });
        assert_eq!(shown.collect::<Vec<_>>(), [""; 0], "what's listed is drawn");
    }

    #[test]
    fn parts_a_phone_doesnt_know_leave_the_rest() {
        let all = view(json!({"view": "column", "children": [
            {"view": "hologram"}, {"view": "text", "text": "Hi"},
        ]}));
        let shown = whole(&all);
        assert_eq!(shown["children"][0], json!({"view": "unknown"}));
        assert_eq!(shown["children"][1]["text"], "Hi");
    }
}
