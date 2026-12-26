use super::{Side, code, surface::Seen};
use crate::{
    look::{MONO, look},
    names::{self, Named as _},
    shell::Shell,
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    find::is_many,
    query::Shows,
    views::{FILE, unfolding_rows},
    words,
};
use meh_link::{
    api::views::{LookAtPanel, Looked, Saw},
    find,
};
use meh_proto::ui::{Row, View};
use serde_json::Value;
use std::sync::Arc;

const MOST_UNFOLDED: usize = 64;
const FILTER_LABEL: &str = "Filter files";

fn collect_unfolding<'a>(view: &'a View, out: &mut Vec<&'a Row>) {
    match view {
        View::Column { children } => {
            for child in children {
                collect_unfolding(child, out);
            }
        }
        other => {
            if let Some(rows) = unfolding_rows(other) {
                out.extend(rows);
            }
        }
    }
}

fn looked_in(now: &Shows<Looked>) -> Option<&Arc<Looked>> {
    match now {
        Shows::Here { answer, .. } | Shows::Before { answer, .. } => Some(answer),
        Shows::NotYet { .. } | Shows::Not { .. } => None,
    }
}

impl Side {
    pub(super) fn reset_unfolded(&mut self) {
        self.unfolded.clear();
        self.unfolded_initialized = false;
        self.unfolded_views = Default::default();
        self.diff_limit.clear();
    }

    pub(super) fn toggle_unfolded(&mut self, open: Value) {
        if let Some(at) = self.unfolded.iter().position(|it| it == &open) {
            self.unfolded.remove(at);
        } else {
            self.unfolded.push(open);
            if self.unfolded.len() > MOST_UNFOLDED {
                self.unfolded.remove(0);
            }
        }
    }

    pub(super) fn diff_limit_for(&self, key: &str) -> usize {
        self.diff_limit
            .get(key)
            .copied()
            .unwrap_or(code::INITIAL_LINES)
    }

    pub(super) fn show_more_diff_lines(&mut self, key: String) {
        let next = self.diff_limit_for(&key).saturating_add(code::LINE_CHUNK);
        self.diff_limit.insert(key, next);
    }
}

impl Shell {
    pub(super) fn follow_unfolded(&mut self, cx: &mut Context<Self>) {
        let Some((thread, panel)) = self.side.thread.zip(self.side.tool()) else {
            self.side
                .unfolded_views
                .are(&self.hub.read(cx).board, None::<LookAtPanel>);
            return;
        };
        if !self.is_side_open() || !self.side.looking.is_null() || self.side.around.search.is_some()
        {
            self.side
                .unfolded_views
                .are(&self.hub.read(cx).board, None::<LookAtPanel>);
            return;
        }
        let opens: Vec<Value> = match self.side.view() {
            Some(view) => {
                let mut rows = Vec::new();
                collect_unfolding(view, &mut rows);
                rows.into_iter()
                    .filter_map(|row| row.open.clone())
                    .collect()
            }
            None => Vec::new(),
        };
        if opens.is_empty() {
            self.side
                .unfolded_views
                .are(&self.hub.read(cx).board, None::<LookAtPanel>);
            return;
        }
        self.side.unfolded.retain(|it| opens.contains(it));
        if !self.side.unfolded_initialized {
            if let Some(first) = opens.first() {
                self.side.unfolded.push(first.clone());
            }
            self.side.unfolded_initialized = true;
        }
        let queries = self
            .side
            .unfolded
            .iter()
            .take(MOST_UNFOLDED)
            .map(|open| LookAtPanel {
                thread,
                panel: panel.clone(),
                at: Some(open.clone()),
                page_hash: None,
            });
        self.side
            .unfolded_views
            .are(&self.hub.read(cx).board, queries);
    }

    pub(super) fn render_unfolding_files(
        &mut self,
        rows: &[Row],
        find: Option<&str>,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let filter_label = find
            .map(str::to_owned)
            .or_else(|| is_many(rows.len()).then(|| FILTER_LABEL.to_owned()));
        let field = filter_label
            .as_deref()
            .map(|label| self.find_field(key, label, window, cx));
        let words = field
            .as_ref()
            .map(|field| field.read(cx).value())
            .unwrap_or_default();

        let (total_added, total_removed) = rows.iter().fold((0_u64, 0_u64), |sum, row| {
            let (added, removed) = row.counts.unwrap_or_default();
            (sum.0 + u64::from(added), sum.1 + u64::from(removed))
        });

        let matching: Vec<(usize, &Row)> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| words.is_empty() || find::score(&words, &row.title, "").is_some())
            .collect();

        let all_opens: Vec<Value> = rows
            .iter()
            .filter_map(|row| row.open.clone())
            .take(MOST_UNFOLDED)
            .collect();
        let all_open = !all_opens.is_empty()
            && all_opens
                .iter()
                .all(|open| self.side.unfolded.contains(open));

        let wrap = !self.side.diff_nowrap;
        let can_open_file = self.that_opens(FILE, cx).is_some();

        let summary = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.))
            .child(
                div()
                    .text_color(look.quiet)
                    .child(words::count(rows.len() as u64, "file")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_family(MONO)
                    .font_features(ui::even_digits())
                    .child(
                        div()
                            .text_color(look.added)
                            .child(format!("+{total_added}")),
                    )
                    .child(
                        div()
                            .text_color(look.removed)
                            .child(format!("−{total_removed}")),
                    ),
            )
            .child(div().flex_1())
            .child(code::tool_pill(
                SharedString::from(format!("wrap-{key}")),
                "Wrap",
                "Wrap",
                wrap,
                &look,
                cx.listener(|shell, _, _, cx| {
                    shell.side.diff_nowrap = !shell.side.diff_nowrap;
                    cx.notify();
                }),
            ))
            .when(all_opens.len() > 1, |bar| {
                let label = if all_open {
                    "Collapse all"
                } else {
                    "Expand all"
                };
                let targets = all_opens.clone();
                bar.child(code::tool_pill(
                    SharedString::from(format!("toggle-all-{key}")),
                    label,
                    label,
                    false,
                    &look,
                    cx.listener(move |shell, _, _, cx| {
                        if all_open {
                            shell.side.unfolded.retain(|it| !targets.contains(it));
                        } else {
                            for target in &targets {
                                if !shell.side.unfolded.contains(target) {
                                    shell.side.unfolded.push(target.clone());
                                }
                            }
                            if shell.side.unfolded.len() > MOST_UNFOLDED {
                                let drop_count = shell.side.unfolded.len() - MOST_UNFOLDED;
                                shell.side.unfolded.drain(0..drop_count);
                            }
                        }
                        shell.follow_unfolded(cx);
                        cx.notify();
                    }),
                ))
            });

        let (thread, panel) = (self.side.thread, self.side.tool());
        let cards: Vec<AnyElement> = matching
            .iter()
            .map(|(at, row)| {
                let card_key = format!("{key}.{at}");
                let open = row.open.clone();
                let is_open = open
                    .as_ref()
                    .is_some_and(|open| self.side.unfolded.contains(open));
                let open_for_toggle = open.clone();
                let on_toggle: code::ClickHandler =
                    Box::new(cx.listener(move |shell, _, _, cx| {
                        if let Some(open) = open_for_toggle.clone() {
                            shell.side.toggle_unfolded(open);
                            shell.follow_unfolded(cx);
                            cx.notify();
                        }
                    }));
                let open_file_path = row.title.clone();
                let on_open_file = (is_open && can_open_file).then(|| -> code::ClickHandler {
                    Box::new(cx.listener(move |shell, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(thread) = shell.side.thread {
                            shell.open_file(thread, open_file_path.clone(), window, cx);
                        }
                    }))
                });
                let head = code::file_card_header(
                    code::FileHeader {
                        id: SharedString::from(format!("file-head-{card_key}")),
                        path: &row.title,
                        counts: row.counts,
                        unfolded: Some(is_open),
                        wrap: None,
                        on_open_file,
                        on_toggle: Some(on_toggle),
                        holes: &self.holes,
                    },
                    &look,
                );
                let body = is_open.then(|| {
                    let target = UnfoldedTarget {
                        thread,
                        panel: panel.as_deref(),
                        open: open.as_ref(),
                        fallback_path: &row.title,
                        card_key: &card_key,
                    };
                    self.render_unfolded_body(target, window, cx)
                });
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(look.panel)
                    .child(head)
                    .children(body)
                    .into_any_element()
            })
            .collect();

        let none = cards.is_empty() && !words.is_empty();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(field.zip(filter_label).map(|(field, name)| {
                let input = ui::input(&field).cleanable().aria_label(name.clone());
                names::field(name, input)
            }))
            .child(summary)
            .children(cards)
            .when(none, |list| list.child(ui::quiet("Nothing matches.", cx)))
            .into_any_element()
    }

    fn render_unfolded_body(
        &mut self,
        target: UnfoldedTarget<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let UnfoldedTarget {
            thread,
            panel,
            open,
            fallback_path,
            card_key,
        } = target;
        let look = look(cx);
        let (Some(thread), Some(panel), Some(open)) = (thread, panel, open) else {
            return div().into_any_element();
        };
        let query = LookAtPanel {
            thread,
            panel: panel.to_owned(),
            at: Some(open.clone()),
            page_hash: None,
        };
        let now = self.side.unfolded_views.now(&query);
        if let Some(looked) = looked_in(&now) {
            match &looked.is {
                Saw::View(view) => match view.as_ref() {
                    View::Diff { path, text } => {
                        let expand_key = card_key.to_owned();
                        let limit = self.side.diff_limit_for(&expand_key);
                        let wrap = !self.side.diff_nowrap;
                        let on_show_more: code::ClickHandler =
                            Box::new(cx.listener(move |shell, _, _, cx| {
                                shell.side.show_more_diff_lines(expand_key.clone());
                                cx.notify();
                            }));
                        return code::diff_body(
                            code::DiffBody {
                                path: if path.is_empty() { fallback_path } else { path },
                                text,
                                key: card_key,
                                wrap,
                                limit,
                                on_show_more,
                                holes: &self.holes,
                            },
                            &look,
                        );
                    }
                    other => {
                        let other = other.clone();
                        let nested = Seen {
                            from: looked.from.clone(),
                            at: Some(open.clone()),
                        };
                        let previous = self.side.unfolded_seen.replace(nested);
                        let rendered =
                            self.render_view(&other, format!("{card_key}.view"), window, cx);
                        self.side.unfolded_seen = previous;
                        return div().p(px(12.)).child(rendered).into_any_element();
                    }
                },
                Saw::Failed(why) => {
                    return self.render_unfolded_error(card_key, why, cx);
                }
            }
        }
        match now {
            Shows::Not { why } => self.render_unfolded_error(card_key, &why, cx),
            Shows::NotYet { is_slow: true } => div()
                .px(px(12.))
                .py(px(10.))
                .text_size(ui::CONTROL)
                .text_color(look.quiet)
                .child(ui::busy("Loading", cx))
                .into_any_element(),
            _ => div().h(px(36.)).into_any_element(),
        }
    }

    fn render_unfolded_error(
        &self,
        card_key: &str,
        why: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(10.))
            .text_size(ui::CONTROL)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(look.quiet)
                    .child(ui::sentence(why)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("retry-{card_key}")))
                    .role(Role::Button)
                    .named("Try again")
                    .tab_index(0)
                    .cursor_pointer()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(look.text)
                    .bg(look.raise)
                    .hover(|s| s.bg(look.raise_2))
                    .ring(look.focus)
                    .child("Try again")
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.side.unfolded_views.asks_again();
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

struct UnfoldedTarget<'a> {
    thread: Option<meh_proto::id::ThreadId>,
    panel: Option<&'a str>,
    open: Option<&'a Value>,
    fallback_path: &'a str,
    card_key: &'a str,
}
