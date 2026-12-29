use meh_proto::ui::{GraphBox, Row, View};
use std::collections::BTreeMap;

pub(super) fn with_rows_for_graphs(view: View) -> View {
    match view {
        View::Graph { boxes } => View::rows(indented(&boxes)),
        View::Column { children } => View::Column {
            children: children.into_iter().map(with_rows_for_graphs).collect(),
        },
        its => its,
    }
}

fn indented(boxes: &[GraphBox]) -> Vec<Row> {
    let mut known = BTreeMap::new();
    for (at, it) in boxes.iter().enumerate() {
        if let Some(id) = it.id() {
            known.entry(id).or_insert(at);
        }
    }
    let mut below = vec![vec![]; boxes.len()];
    let mut tops = vec![];
    for (at, it) in boxes.iter().enumerate() {
        let above = it.below.as_ref().and_then(|id| known.get(id));
        match above {
            Some(above) => below[*above].push(at),
            None => tops.push(at),
        }
    }
    let mut is_shown = vec![false; boxes.len()];
    let mut rows = vec![];
    for top in tops.into_iter().chain(0..boxes.len()) {
        let mut next = vec![(top, 0)];
        while let Some((at, indent)) = next.pop() {
            if std::mem::replace(&mut is_shown[at], true) {
                continue;
            }
            rows.push(row(&boxes[at], indent));
            next.extend(below[at].iter().rev().map(|at| (*at, indent + 1)));
        }
    }
    rows
}

fn row(it: &GraphBox, indent: u32) -> Row {
    let title = match (it.title.is_empty(), it.thread) {
        (true, Some(_)) => "A thread".to_owned(),
        _ => it.title.clone(),
    };
    Row {
        title,
        detail: it.detail.clone(),
        indent,
        open: it.open.clone().filter(|_| it.thread.is_none()),
        thread: it.thread.map(|thread| thread.to_string()),
        ..Row::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn rows(boxes: Value) -> Vec<(String, u32)> {
        let view = json!({"view": "column", "children": [{"view": "graph", "boxes": boxes}]});
        let View::Column { children } = with_rows_for_graphs(serde_json::from_value(view).unwrap())
        else {
            panic!("not a column")
        };
        let [
            View::Rows {
                rows,
                find: None,
                total_ms: None,
            },
        ] = &children[..]
        else {
            panic!("{children:?}")
        };
        let rows = rows.iter().map(|row| (row.title.clone(), row.indent));
        rows.collect()
    }

    #[test]
    fn a_graph_is_rows_with_what_is_below_each_right_after_it() {
        let shown = rows(json!([
            {"id": "a", "title": "A"}, {"id": "b", "title": "B"},
            {"title": "Below A", "below": "a", "id": "c"}, {"title": "Below that", "below": "c"},
            {"title": "Also below A", "below": "a"}, {"title": "Below nothing", "below": "gone"},
        ]));
        let is = [
            ("A", 0),
            ("Below A", 1),
            ("Below that", 2),
            ("Also below A", 1),
            ("B", 0),
            ("Below nothing", 0),
        ];
        assert_eq!(shown, is.map(|(title, indent)| (title.to_owned(), indent)));
    }

    #[test]
    fn boxes_below_each_other_or_with_one_id_are_all_there_once() {
        let circle = json!([
            {"id": "a", "title": "A", "below": "b"}, {"id": "b", "title": "B", "below": "a"},
            {"id": "c", "title": "C", "below": "c"}, {"id": "c", "title": "Another C"},
        ]);
        let mut titles: Vec<_> = rows(circle).into_iter().map(|(title, _)| title).collect();
        titles.sort();
        assert_eq!(titles, ["A", "Another C", "B", "C"]);
    }

    #[test]
    fn a_row_opens_what_its_box_did() {
        let id = "0000000001YERSQN9J25A00JE5";
        let boxes =
            json!([{"thread": id, "detail": "Waits"}, {"title": "Docs", "open": {"at": 1}}]);
        let view = json!({"view": "graph", "boxes": boxes});
        let View::Rows { rows, .. } = with_rows_for_graphs(serde_json::from_value(view).unwrap())
        else {
            panic!("no rows")
        };
        assert_eq!(
            (rows[0].thread.as_deref(), &*rows[0].detail),
            (Some(id), "Waits")
        );
        assert_eq!((rows[0].title.as_str(), &rows[0].open), ("A thread", &None));
        assert_eq!(
            (rows[1].title.as_str(), &rows[1].open),
            ("Docs", &Some(json!({"at": 1})))
        );
    }
}
