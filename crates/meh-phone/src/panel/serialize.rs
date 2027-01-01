use crate::{icons, panel::expanded_item::ShownId};
use meh_client::{
    attachments,
    files::{
        self,
        view_files::{ToBring, to_bring},
    },
    filter_threshold::is_many,
    project_icon,
    views::{
        CHANGE, DialogView, FILE, FOOTER_BUTTONS_ON_A_PHONE, Leads, SelectAction, SelectControl,
        To,
        charts::{chart_layout, last_said, placed, waterfall_bar, waterfall_ticks},
        icon_beside_address, is_segmented_pick, leads_to, unfolding_rows,
    },
};
use meh_link::api::{Index, views::Place};
use meh_phone_api::ProjectIcon;
use meh_proto::{
    formatting::count,
    id::ThreadId,
    ui::{Icon, Row, View},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub const MOST_UNFOLDED: usize = 64;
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

pub struct Around<'a> {
    index: &'a Index,
    pictures: Option<Pictures<'a>>,
    brings: ToBring,
    on_top: Vec<SelectControl>,
    picked: Option<&'a Value>,
}

impl<'a> Around<'a> {
    pub fn of(
        view: &View,
        index: &'a Index,
        pictures: Option<Pictures<'a>>,
        picked: Option<&'a Value>,
    ) -> Self {
        Self {
            index,
            pictures,
            brings: to_bring(view),
            on_top: view.on_top().iter().filter_map(SelectControl::of).collect(),
            picked,
        }
    }

    fn project_icon(&self) -> Option<ProjectIcon> {
        let thread = self.pictures.as_ref()?.thread;
        let target = self.index.threads.get(&thread)?.target;
        let icon = project_icon::of_target(&self.index.state.projects, target)?;
        Some(icons::of_project(&icon))
    }

    fn is_a_pick(&self, open: &Value) -> bool {
        let mut on_top = self.on_top.iter();
        on_top.any(|pick| pick.that_opens(open).is_some())
    }
}

fn unfolds(view: &View) -> Option<&[Row]> {
    unfolding_rows(view)
}

fn parts(view: &View) -> &[View] {
    match view {
        View::Column { children } => children,
        its => std::slice::from_ref(its),
    }
}

pub fn fills_the_page(view: &View) -> bool {
    matches!(
        parts(view),
        [View::Code { .. } | View::Diff { .. } | View::File { .. }]
    )
}

pub fn first(view: &View) -> Option<&Value> {
    parts(view).iter().find_map(|part| match part {
        View::Rows { rows, .. } => rows.iter().find_map(|row| row.open.as_ref()),
        _ => None,
    })
}

pub fn page(view: &View, around: &Around, asked: Option<&Value>) -> Drawn {
    let all = || parts(view).iter().filter_map(unfolds).flatten();
    if all().next().is_none() {
        let view = whole(view, around);
        return Drawn { view, sum: None };
    }
    let mut asked = asked.filter(|at| all().all(|row| row.open.as_ref() != Some(at)));
    let mut had = BTreeSet::new();
    let mut sum = Sum::default();
    let children = parts(view).iter().map(|part| {
        let Some(rows) = unfolds(part) else {
            return drawn(part, around);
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

pub fn whole(view: &View, around: &Around) -> Value {
    if let [View::File { path }] = parts(view)
        && around.pictures.is_some()
        && attachments::picture(path).is_none()
        && files::viewed_kind(path).is_some()
    {
        return json!({
            "view": "file",
            "thing": ShownId::File(path.clone()),
            "name": last_of(path),
        });
    }
    let mut view = drawn(view, around);
    keeps_as_text(&mut view);
    view
}

fn names_who_signs_in(its: &mut Value, to: &str) {
    match its {
        Value::Array(all) => all.iter_mut().for_each(|its| names_who_signs_in(its, to)),
        Value::Object(all) => {
            if let Some(its) = all.get_mut("sign_in") {
                *its = json!(to);
            }
            all.values_mut().for_each(|its| names_who_signs_in(its, to));
        }
        _ => {}
    }
}

pub fn dialog(view: &View, around: &Around, sign_in: &str) -> (Value, Value) {
    let DialogView { body, footer } = DialogView::of(view, FOOTER_BUTTONS_ON_A_PHONE);
    let body = body.unwrap_or(View::Column { children: vec![] });
    let mut footer = json!(
        footer.map(|its| { json!({"apart": its.apart, "more": its.more, "buttons": its.buttons}) })
    );
    keeps_as_text(&mut footer);
    let mut body = whole(&body, around);
    for its in [&mut body, &mut footer] {
        names_who_signs_in(its, sign_in);
    }
    (body, footer)
}

pub fn picks(view: &View, around: &Around) -> Vec<Value> {
    let picks = view.on_top().iter();
    picks.map(|pick| drawn(pick, around)).collect()
}

fn picks_that_open(view: &View, around: &Around) -> Vec<Value> {
    if let View::Column { children } = view {
        let all = children.iter().map(|part| picks_that_open(part, around));
        return all.flatten().collect();
    }
    let mut its = SelectControl::of(view).map(|its| pick(&its, around));
    let lines = its.as_mut().and_then(|its| its["lines"].as_array_mut());
    if let Some(lines) = lines {
        lines.retain(|line| !line["opens"].is_null());
    }
    let its = its.filter(|its| its["lines"] != json!([]));
    its.into_iter().collect()
}

pub fn still_open(view: &View, around: &Around) -> Option<Value> {
    let picks = picks_that_open(view, around);
    (!picks.is_empty()).then(|| json!({"view": "column", "children": picks}))
}

pub fn threads_of(view: &View, index: &Index) -> Vec<Leads> {
    match view {
        View::Column { children } => {
            let all = children.iter().flat_map(|part| threads_of(part, index));
            all.collect()
        }
        View::Rows { rows, .. } => {
            let rows = rows.iter().filter(|row| row.thread.is_some());
            rows.map(|row| leads_to(index, row)).collect()
        }
        _ => vec![],
    }
}

fn pick(its: &SelectControl, around: &Around) -> Value {
    let picked = around.picked.and_then(|at| its.that_opens(at));
    let chosen = picked.unwrap_or(its.chosen.as_ref());
    let lines = its.lines(chosen).into_iter().map(|line| {
        let (opens, does) = match line.then {
            SelectAction::Opens(at) => (Some(text_of(&at.unwrap_or_default())), None),
            SelectAction::Does(action) => (None, Some(text_of(&action))),
        };
        json!({
            "name": line.label,
            "mark": {"icon": line.icon},
            "is_chosen": line.is_on,
            "opens": opens,
            "does": does,
        })
    });
    json!({
        "view": "pick",
        "label": its.label,
        "detail": its.detail,
        "says": its.says(chosen),
        "is_segmented": is_segmented_pick(its),
        "lines": lines.collect::<Vec<_>>(),
    })
}

fn row(row: &Row, total_ms: Option<f64>, around: &Around) -> Value {
    let Leads { title, mark, to } = leads_to(around.index, row);
    let mut said = json!(row);
    said["title"] = json!(title);
    said["state"] = json!(mark);
    said["working"] = json!(mark == Some(meh_proto::thread::State::Working));
    let (thread, open) = match to {
        Some(To::Thread(thread)) => (Some(thread), None),
        Some(To::View(open)) => (None, Some(open)),
        Some(To::Destination(_)) | None => (None, None),
    };
    for (at, button) in row.buttons.iter().enumerate() {
        if let Some(icon) = icon_beside_address(row, button) {
            said["buttons"][at]["icon"] = json!(icon);
        }
    }
    said["is_a_pick"] = json!(open.as_ref().is_some_and(|open| around.is_a_pick(open)));
    if row.icon == Some(Icon::Project) {
        said["project_icon"] = json!(around.project_icon());
    }
    (said["thread"], said["open"]) = (json!(thread), json!(open));
    if !row.trend.is_empty() {
        let shares = placed(row.trend.iter().map(|point| point.value));
        let points = row.trend.iter().zip(shares);
        let points = points.map(|(point, share)| json!({"share": share, "says": point.says}));
        said["trend"] = json!(points.collect::<Vec<_>>());
        said["last"] = json!(last_said(&row.trend));
    }
    if let (Some(timing), Some(total)) = (&row.timing, total_ms)
        && let Some(bar) = waterfall_bar(timing, total)
    {
        said["timing"] = json!({
            "start_ms": timing.start_ms,
            "duration_ms": timing.duration_ms,
            "left": bar.left,
            "width": bar.width,
        });
    }
    said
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

fn drawn(view: &View, around: &Around) -> Value {
    match view {
        View::Column { children } => {
            let children = children.iter().map(|part| drawn(part, around));
            json!({"view": "column", "children": children.collect::<Vec<_>>()})
        }
        View::File { path } => {
            let name = last_of(path);
            let Some(pictures) = &around.pictures else {
                return json!(View::Unknown);
            };
            let left_out = around.brings.others.iter().find(|(its, _)| its == path);
            if let Some((_, why)) = left_out {
                return json!(View::nothing_since(name, *why));
            }
            let mark = pictures.mark(path);
            json!({"view": "picture", "path": path, "name": name, "mark": mark})
        }
        View::Pick { .. } => json!(SelectControl::of(view).map(|its| pick(&its, around))),
        View::Rows {
            rows,
            find,
            total_ms,
        } => {
            let valid_total = total_ms.filter(|total| total.is_finite() && *total > 0.0);
            let rows = rows.iter().map(|its| row(its, valid_total, around));
            let mut out = json!({"view": "rows", "rows": rows.collect::<Vec<_>>(), "find": find});
            if let Some(total) = valid_total {
                out["total_ms"] = json!(total);
                out["timing_ticks"] = json!(waterfall_ticks(total));
            }
            out
        }
        View::Shares { shares } => {
            let long = placed(shares.iter().map(|its| Some(its.value)));
            let shares = shares.iter().zip(long);
            let shares = shares
                .map(|(its, long)| json!({"label": its.label, "says": its.says, "share": long}));
            json!({"view": "shares", "shares": shares.collect::<Vec<_>>()})
        }
        View::Chart {
            label,
            labels,
            series,
            markers,
            unit,
        } => {
            let layout = chart_layout(labels, series, *unit);
            let series: Vec<_> = layout
                .series
                .into_iter()
                .map(|its| {
                    json!({
                        "label": its.label,
                        "tone": its.tone,
                        "points": its.points,
                        "values": its.values,
                    })
                })
                .collect();
            let markers: Vec<_> = markers
                .iter()
                .filter(|marker| marker.at < labels.len())
                .map(|marker| {
                    json!({
                        "at": marker.at,
                        "label": marker.label,
                        "detail": marker.detail,
                    })
                })
                .collect();
            let x_ticks: Vec<_> = layout
                .x_ticks
                .into_iter()
                .map(|tick| {
                    json!({
                        "index": tick.index,
                        "position": tick.position,
                        "label": tick.label,
                    })
                })
                .collect();
            json!({
                "view": "chart",
                "label": label,
                "labels": labels,
                "y_ticks": layout.y_ticks,
                "x_ticks": x_ticks,
                "series": series,
                "markers": markers,
                "last": layout.last,
            })
        }
        View::Markdown { text } => json!({
            "view": "markdown",
            "text": text,
            "blocks": meh_client::markdown::parse(text),
        }),
        View::Graph { .. }
        | View::Html(_)
        | View::Page { .. }
        | View::PullRequest(_)
        | View::PullRequests { .. }
        | View::Terminal { .. } => json!(View::Unknown),
        its => json!(its),
    }
}

fn keeps_as_text(value: &mut Value) {
    match value {
        Value::Array(all) => all.iter_mut().for_each(keeps_as_text),
        Value::Object(all) => {
            let is_copy_field = all.get("view").and_then(Value::as_str) == Some("copy_field");
            for (name, its) in all {
                match name.as_str() {
                    "open" if is_copy_field => {}
                    "open" | "action" | "destination" if !its.is_null() => {
                        *its = json!(text_of(its))
                    }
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
    use meh_client::files::view_files::{CANT_SHOW, MOST, TOO_MANY};
    use meh_client_mock::{Page, pages};
    use meh_link::{
        api::{
            Listed,
            views::{Clicked, Looked, Saw},
        },
        shared::Project,
    };
    use meh_proto::id::{DeviceId, ProfileId, ProjectId};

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
        let index = Index::default();
        super::page(view, &around(view, &index, &BTreeMap::new()), asked)
    }

    fn whole(view: &View) -> Value {
        let index = Index::default();
        super::whole(view, &around(view, &index, &BTreeMap::new()))
    }

    fn thread() -> ThreadId {
        let its = "0000000001YERSQN9J25A00JE5";
        its.parse().expect("an ID")
    }

    fn around<'a>(view: &View, index: &'a Index, tried: &'a BTreeMap<String, u32>) -> Around<'a> {
        let pictures = Pictures {
            thread: thread(),
            as_of: "m",
            tried,
        };
        Around::of(view, index, Some(pictures), None)
    }

    #[test]
    fn a_dialog_has_its_buttons_apart_from_its_view() {
        let url = "https://example.com/a";
        let its = view(json!({"view": "column", "children": [
            {"view": "rows", "rows": [{"title": url, "mono": true, "buttons": [
                {"label": "Copy", "copy": url},
                {"label": "More", "link": "https://example.com/b"},
            ]}]},
            {"view": "buttons", "buttons": [
                {"label": "Unpublish", "action": {"does": "unpublish"}, "confirm": "Sure?"},
                {"label": "Copy link", "copy": url, "primary": true},
            ]},
        ]}));
        let index = Index::default();
        let (body, footer) = dialog(&its, &around(&its, &index, &BTreeMap::new()), "");
        assert_eq!(body["view"], "rows");
        let buttons = &body["rows"][0]["buttons"];
        assert_eq!(buttons[0]["icon"], "copy");
        assert!(buttons[1]["icon"].is_null());
        assert_eq!(footer["apart"]["label"], "Unpublish");
        assert!(footer["apart"]["action"].is_string());
        assert_eq!(footer["buttons"][0]["label"], "Copy link");
        assert_eq!(footer["more"], json!([]));
    }

    #[test]
    fn a_dialogs_sign_in_button_names_who_it_signs_in() {
        let sign_in = json!({"label": "Sign in", "sign_in": true, "primary": true});
        let its = view(json!({"view": "column", "children": [
            {"view": "quiet", "text": "Sign in to publish."},
            {"view": "nothing", "title": "Signed out", "button": sign_in},
            {"view": "buttons", "buttons": [sign_in]},
        ]}));
        let index = Index::default();
        let (body, footer) = dialog(&its, &around(&its, &index, &BTreeMap::new()), "connector:x");
        assert_eq!(body["children"][1]["button"]["sign_in"], "connector:x");
        assert_eq!(footer["buttons"][0]["sign_in"], "connector:x");
        assert!(footer["buttons"][0]["action"].is_null());
    }

    #[test]
    fn a_row_with_the_projects_icon_brings_the_one_of_its_thread() {
        let (mut index, thread) = (Index::default(), thread());
        let row = |icon| {
            View::rows(vec![Row {
                title: "acme/api".to_owned(),
                icon: Some(icon),
                ..Row::default()
            }])
        };
        let sent = |index: &Index, icon| {
            let view = row(icon);
            super::whole(&view, &around(&view, index, &BTreeMap::new()))["rows"][0]["project_icon"]
                .clone()
        };
        assert_eq!(sent(&index, Icon::Project), Value::Null);
        let project = ProjectId::made_at(1);
        let summary = meh_testing::thread_summary("Test", ProfileId::made_at(1), 0);
        let listed = Listed::new(DeviceId::made_at(1), project, summary);
        let named = Project {
            name: "api".to_owned(),
            ..Project::default()
        };
        index.state.projects.insert(project, named);
        index.threads.insert(thread, listed);
        assert!(sent(&index, Icon::Project).is_object());
        assert_eq!(sent(&index, Icon::Folder), Value::Null);
    }

    #[test]
    fn a_phone_is_sent_every_part() {
        for Page {
            name, sees, view, ..
        } in pages()
        {
            let looked = json!({"view": view, "as_of": "", "from": ""});
            let clicked = json!({"did": "done", "now": looked});
            let looked: Looked = serde_json::from_value(looked).expect("a look");
            let clicked: Clicked = serde_json::from_value(clicked).expect("a click");
            for answer in [looked, clicked.now.expect("its look")] {
                let Saw::View(view) = &answer.is else {
                    panic!("{name} failed");
                };
                let sent = whole(view).to_string();
                assert!(!sent.contains(r#""unknown""#), "{name}");
                let missing = sees.iter().find(|words| !sent.contains(words.as_str()));
                assert!(missing.is_none(), "{name}: {missing:?}");
            }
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
        assert_eq!(parts[0]["buttons"][0]["action"], "\"open\"");
        assert_eq!(parts[1], quiet);
        assert_eq!(parts[2]["view"], "unfolds");
        assert_eq!(parts[2]["find"], Value::Null);
        assert_eq!(parts[2]["rows"][0]["open"], "{\"b\":1}");
        assert_eq!(parts[2]["rows"][1]["open"], "7");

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
            View::nothing("Staged"),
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

    fn toy(opens: &[&str]) -> Place {
        Place {
            extension: "own:toy".to_owned(),
            page: None,
            inside: meh_link::api::views::Inside::Thread,
            name: "Toy".to_owned(),
            icon: String::new(),
            picture: None,
            from: String::new(),
            opens: opens.iter().map(|&what| what.to_owned()).collect(),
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
    fn parts_a_phone_doesnt_know_leave_the_rest() {
        let all = view(json!({"view": "column", "children": [
            {"view": "hologram"}, {"view": "text", "text": "Hi"},
        ]}));
        let shown = whole(&all);
        assert_eq!(shown["children"][0], json!({"view": "unknown"}));
        assert_eq!(shown["children"][1]["text"], "Hi");
    }

    #[test]
    fn a_viewable_non_picture_file_opens_in_the_shared_viewer() {
        let index = Index::default();
        let tried = BTreeMap::new();
        let pictures = Pictures {
            thread: ThreadId::made_at(1),
            as_of: "1",
            tried: &tried,
        };
        let glb = View::File {
            path: "assets/pawn.glb".into(),
        };
        let around = Around::of(&glb, &index, Some(pictures), None);
        assert_eq!(
            super::whole(&glb, &around),
            json!({
                "view": "file",
                "thing": "file:assets/pawn.glb",
                "name": "pawn.glb",
            })
        );
    }

    #[test]
    fn stats_chart_tone_and_prompt_serialize_for_phones() {
        let all = view(json!({
            "view": "column",
            "children": [
                {"view": "stats", "stats": [{"label": "Errors", "value": "142", "detail": "+18%", "tone": "bad"}]},
                {
                    "view": "chart",
                    "label": "Latency",
                    "labels": ["00:00", "01:00", "02:00"],
                    "series": [{"label": "p95", "values": [40, null, 80], "tone": "warn"}],
                    "markers": [{"at": 2, "label": "v2", "detail": "Deploy"}],
                    "unit": "ms"
                },
                {"view": "rows", "rows": [{"title": "CALC-4", "tone": "bad", "buttons": [{"label": "Investigate", "prompt": {"text": "Check CALC-4", "source": "acme/api"}, "primary": true}]}]}
            ]
        }));
        let shown = whole(&all);
        assert_eq!(shown["children"][0]["view"], "stats");
        assert_eq!(shown["children"][0]["stats"][0]["tone"], "bad");
        assert_eq!(shown["children"][1]["view"], "chart");
        assert_eq!(
            shown["children"][1]["y_ticks"],
            json!(["0 ms", "50 ms", "100 ms"])
        );
        assert_eq!(
            shown["children"][1]["series"][0]["points"],
            json!([0.4_f32, null, 0.8_f32])
        );
        assert_eq!(
            shown["children"][1]["series"][0]["values"],
            json!(["40 ms", "–", "80 ms"])
        );
        assert_eq!(shown["children"][1]["last"], 2);
        let x_ticks = shown["children"][1]["x_ticks"].as_array().expect("x_ticks");
        assert_eq!(x_ticks.len(), 3);
        assert_eq!(x_ticks[0]["index"], 0);
        assert_eq!(x_ticks[0]["label"], "00:00");
        assert!((x_ticks[0]["position"].as_f64().unwrap() - (1.0 / 6.0)).abs() < 1e-4);
        assert_eq!(x_ticks[1]["index"], 1);
        assert!((x_ticks[1]["position"].as_f64().unwrap() - 0.5).abs() < 1e-4);
        assert_eq!(x_ticks[2]["index"], 2);
        assert!((x_ticks[2]["position"].as_f64().unwrap() - (5.0 / 6.0)).abs() < 1e-4);
        assert_eq!(shown["children"][2]["rows"][0]["tone"], "bad");
        assert_eq!(
            shown["children"][2]["rows"][0]["buttons"][0]["prompt"],
            json!({"text": "Check CALC-4", "source": "acme/api"})
        );
    }

    #[test]
    fn destination_payload_is_stringified_whole_without_corrupting_nested_open_or_action() {
        let all = view(json!({
            "view": "column",
            "children": [
                {
                    "view": "rows",
                    "rows": [{
                        "title": "Trace",
                        "destination": {
                            "page": "traces",
                            "at": {"open": {"id": 1}, "action": {"does": "noop"}}
                        },
                        "buttons": [{
                            "label": "Go",
                            "destination": {
                                "page": "traces",
                                "at": {"open": {"id": 2}}
                            }
                        }]
                    }]
                }
            ]
        }));
        let shown = whole(&all);
        let row_dest = shown["children"][0]["rows"][0]["destination"]
            .as_str()
            .expect("row destination serialized as JSON string");
        let parsed_row: Value = serde_json::from_str(row_dest).unwrap();
        assert_eq!(
            parsed_row,
            json!({"page": "traces", "at": {"open": {"id": 1}, "action": {"does": "noop"}}})
        );
        let btn_dest = shown["children"][0]["rows"][0]["buttons"][0]["destination"]
            .as_str()
            .expect("button destination serialized as JSON string");
        let parsed_btn: Value = serde_json::from_str(btn_dest).unwrap();
        assert_eq!(
            parsed_btn,
            json!({"page": "traces", "at": {"open": {"id": 2}}})
        );
    }

    #[test]
    fn picks_and_waterfall_timing_serialize_for_mobile_clients() {
        let all = view(json!({
            "view": "column",
            "children": [
                {
                    "view": "pick",
                    "label": "Range",
                    "chosen": "7d",
                    "choices": [
                        {"label": "Last 24h", "value": "24h"},
                        {"label": "Last 7d", "value": "7d"},
                        {"label": "Last 14d", "value": "14d"}
                    ]
                },
                {
                    "view": "pick",
                    "label": "Project",
                    "chosen": "a",
                    "choices": [
                        {"label": "a", "value": "a"},
                        {"label": "b", "value": "b"},
                        {"label": "c", "value": "c"},
                        {"label": "d", "value": "d"},
                        {"label": "e", "value": "e"}
                    ]
                },
                {
                    "view": "rows",
                    "total_ms": 1000,
                    "rows": [
                        {"title": "normal", "timing": {"start_ms": 200, "duration_ms": 500}},
                        {"title": "skewed", "timing": {"start_ms": 800, "duration_ms": 500}},
                        {"title": "zero", "timing": {"start_ms": 250, "duration_ms": 0}}
                    ]
                }
            ]
        }));
        let shown = whole(&all);
        assert_eq!(shown["children"][0]["is_segmented"], json!(true));
        assert_eq!(shown["children"][1]["is_segmented"], json!(false));
        let rows = &shown["children"][2];
        assert_eq!(rows["total_ms"], json!(1000.0));
        assert_eq!(
            rows["timing_ticks"],
            json!(["0 ms", "250", "500", "750", "1 s"])
        );
        let normal = &rows["rows"][0]["timing"];
        assert!((normal["left"].as_f64().unwrap() - 0.2).abs() < 1e-6);
        assert!((normal["width"].as_f64().unwrap() - 0.5).abs() < 1e-6);
        let skewed = &rows["rows"][1]["timing"];
        assert!((skewed["left"].as_f64().unwrap() - 0.8).abs() < 1e-6);
        assert!((skewed["width"].as_f64().unwrap() - 0.2).abs() < 1e-6);
        let zero = &rows["rows"][2]["timing"];
        assert!((zero["left"].as_f64().unwrap() - 0.25).abs() < 1e-6);
        assert_eq!(zero["width"].as_f64().unwrap(), 0.0);
    }

    #[test]
    fn copy_field_keeps_open_url_unquoted_and_preserves_button_tones() {
        let all = view(json!({
            "view": "column",
            "children": [
                {"view": "status", "label": "Public · v2", "tone": "good", "detail": "Data included"},
                {"view": "notice", "text": "v3 ready", "tone": "warn"},
                {"view": "copy_field", "value": "https://mehusercontent.com/s/abc", "open": "https://mehusercontent.com/s/abc", "primary": true},
                {"view": "buttons", "buttons": [
                    {"label": "Unpublish", "action": {"does": "unpublish"}, "danger": true},
                    {"label": "New link", "action": {"does": "publish"}, "quiet": true}
                ]}
            ]
        }));
        let shown = whole(&all);
        assert_eq!(shown["children"][0]["view"], json!("status"));
        assert_eq!(shown["children"][1]["view"], json!("notice"));
        assert_eq!(
            shown["children"][2]["open"],
            json!("https://mehusercontent.com/s/abc")
        );
        assert_eq!(shown["children"][3]["buttons"][0]["danger"], json!(true));
        assert_eq!(shown["children"][3]["buttons"][1]["quiet"], json!(true));
    }
}
