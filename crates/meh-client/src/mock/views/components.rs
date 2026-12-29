use super::looked;
use meh_link::api::{Index, views::Looked};
use meh_proto::ui::{Around, Row, View};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::LazyLock;

const SET: &str = include_str!("../../../../meh-extensions/parts.json");
pub(super) const EVERY_PART: &str = "own:every-part";

#[derive(Deserialize)]
struct Kept {
    page: String,
    has: Vec<Example>,
}

#[derive(Deserialize)]
struct Example {
    state: String,
    sees: Vec<String>,
    #[serde(default)]
    has_room: Vec<String>,
    #[serde(default)]
    in_one_line: Vec<String>,
    #[serde(default)]
    around: Around,
    view: View,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub name: String,
    pub sees: Vec<String>,
    pub has_room: Vec<String>,
    pub in_one_line: Vec<String>,
    pub around: Around,
    pub view: View,
}

impl From<Kept> for Page {
    fn from(Kept { page, mut has }: Kept) -> Self {
        let sees = has.iter().flat_map(|its| its.sees.clone()).collect();
        let has_room = has.iter().flat_map(|its| its.has_room.clone()).collect();
        let in_one_line = has.iter().flat_map(|its| its.in_one_line.clone());
        let in_one_line = in_one_line.collect();
        let (around, view) = match has.len() {
            1 => {
                let its = has.remove(0);
                (its.around, its.view)
            }
            _ => {
                let its = |Example { state, view, .. }| [View::Quiet { text: state }, view];
                let children = has.into_iter().flat_map(its).collect();
                (Around::default(), View::Column { children })
            }
        };
        Self {
            name: page,
            sees,
            has_room,
            in_one_line,
            around,
            view,
        }
    }
}

static PAGES: LazyLock<Vec<Page>> = LazyLock::new(|| {
    let kept: Vec<Kept> = serde_json::from_str(SET).expect("the set of examples");
    kept.into_iter().map(Page::from).collect()
});

pub fn pages() -> &'static [Page] {
    &PAGES
}

pub fn adds(index: &mut Index) {
    let manifest = json!({"name": "every-part", "extensions": {"tools.meh": {
        "api": 16, "panel": {"name": "Every part", "icon": "puzzle"},
    }}});
    super::keeps(index, EVERY_PART, &manifest);
}

pub(super) fn look(at: &Value, from: String) -> Looked {
    if at["part"] == "large-diff" {
        return looked(large_diff(), Around::default(), from);
    }
    let page = PAGES.iter().find(|page| at["part"] == page.name);
    let (view, around) = match page {
        Some(page) => (page.view.clone(), page.around.clone()),
        None if at.is_null() => (list(), Around::default()),
        None => (View::nothing("It leads here"), Around::default()),
    };
    looked(view, around, from)
}

fn large_diff() -> View {
    let mut text = String::from("@@ -1,5000 +1,5000 @@ pub fn huge()\n");
    for i in 0..5000 {
        text.push_str(&format!("-    let old_{i} = value({i});\n"));
        text.push_str(&format!("+    let new_{i} = value({i});\n"));
    }
    View::Diff {
        path: "src/large.rs".to_owned(),
        text,
    }
}

fn list() -> View {
    let rows = PAGES.iter().map(|page| Row {
        title: page.name.clone(),
        open: Some(json!({"part": page.name})),
        ..Row::default()
    });
    let children = vec![View::rows(rows.collect())];
    View::Column { children }
}
