use super::{code, numbers, pick::Pick, typed::Typed};
use crate::{
    look::{Look, look},
    names::{self, Named as _},
    rows::{self, group, panel},
    shell::{At, Shell},
    ui::{self, Ring as _, Weight, mono},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::words;
use meh_proto::{
    id::ThreadId,
    ui::{Button, Does, Icon, Row, View},
};
use serde_json::Value;

impl Shell {
    pub fn render_view(
        &mut self,
        view: &View,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        match view {
            View::Column { children } => {
                let children = self.render_each(children, &key, window, cx);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .children(children)
                    .into_any_element()
            }
            View::Heading { text } => ui::label(text.clone(), cx).pt(px(6.)).into_any_element(),
            View::Text { text } => div()
                .text_size(ui::CONTROL)
                .line_height(relative(1.5))
                .child(text.clone())
                .into_any_element(),
            View::Markdown { text } => markdown(text, &key, cx),
            View::Quiet { text } => ui::quiet(text.clone(), cx)
                .line_height(relative(1.5))
                .into_any_element(),
            View::Facts { rows, code } => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .text_size(ui::CONTROL)
                .children(rows.iter().map(|(name, value)| {
                    let value = if code.contains(name) {
                        mono(value.clone())
                    } else {
                        div().child(value.clone())
                    };
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_none()
                                .w(px(64.))
                                .text_color(look.quiet)
                                .child(name.clone()),
                        )
                        .child(value.flex_1().min_w_0())
                }))
                .into_any_element(),
            View::Rows { rows, find } => {
                let field = find
                    .as_ref()
                    .map(|find| self.find_field(&key, find, window, cx));
                let words = field.as_ref().map(|field| field.read(cx).value());
                let words = words.unwrap_or_default();
                let found = rows.iter().enumerate();
                let found = found.filter(|(_, row)| has_words(row, &words));
                let keyed = found.map(|(at, row)| (row, format!("{key}.{at}")));
                let is_told = |row: &Row| !row.trend.is_empty() || !row.says.is_empty();
                let found: Vec<_> = match rows.iter().any(is_told) {
                    true => {
                        let opens = rows.iter().any(|row| self.leads_to(row, cx).to.is_some());
                        let rows =
                            keyed.map(|(row, key)| self.render_told_row(row, &key, opens, cx));
                        let rows: Vec<_> = rows.collect();
                        (!rows.is_empty())
                            .then(|| group(rows))
                            .into_iter()
                            .collect()
                    }
                    false => keyed
                        .map(|(row, key)| self.render_view_row(row, key, cx))
                        .collect(),
                };
                let none = found.is_empty() && !words.is_empty();
                div()
                    .flex()
                    .flex_col()
                    .children(field.zip(find.clone()).map(|(field, name)| {
                        let input = ui::input(&field).cleanable().aria_label(name.clone());
                        div().pb(px(8.)).child(names::field(name, input))
                    }))
                    .children(found)
                    .when(none, |rows| rows.child(ui::quiet("Nothing matches.", cx)))
                    .into_any_element()
            }
            View::Graph { boxes } => self.render_graph(boxes, &key, window, cx),
            View::Diff { path, text } => code::diff(path, text, &key, &look),
            View::Code {
                path, text, line, ..
            } => {
                let line = line.map(|line| {
                    let shown = Some(&self.side.line).filter(|it| it.is_at(path, line));
                    (line, shown.map(|it| (it, &self.side.scroll)))
                });
                let name = path.rsplit('/').next();
                let last = self.side.around.trail.last();
                let is_said_above = last.is_some_and(|step| Some(step.label.as_str()) == name);
                let path = (!is_said_above).then_some(path.as_str());
                code::code(path, text, line, &key, &look)
            }
            View::Buttons { buttons } => div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .children(buttons.iter().enumerate().map(|(at, button)| {
                    let key = format!("{key}.{at}");
                    match Typed::asked_by(button) {
                        Some(typed) => {
                            let its = self.render_typed(typed, &key, window, cx);
                            its.into_any_element()
                        }
                        None => self.render_view_button(button, key, cx).into_any_element(),
                    }
                }))
                .into_any_element(),
            View::Input {
                placeholder,
                button,
                action,
            } => {
                let typed = Typed::comment(placeholder, button, action);
                let its = self.render_typed(typed, &key, window, cx);
                its.into_any_element()
            }
            View::Pick { .. } => {
                let pick = Pick::of(view).map(|pick| self.render_pick(pick, key, cx));
                group(pick)
            }
            View::Bars {
                label,
                values,
                first,
                last,
            } => {
                let say = |at: usize| words::tokens(values[at].max(0.) as u64);
                numbers::bars(label, values, [first, last], say, &self.holes, cx)
            }
            View::Meter { label, percent } => {
                numbers::meter(format!("{:?}.{key}", self.at), label, *percent, cx)
            }
            View::Shares { shares } => numbers::shares(shares, cx),
            View::Table { head, rows } => numbers::table(head, rows, cx),
            View::Nothing {
                title,
                text,
                button,
            } => nothing(title, text, cx)
                .children(button.as_ref().map(|button| {
                    let key = format!("{key}.button");
                    div()
                        .pt(px(8.))
                        .child(self.render_view_button(button, key, cx))
                }))
                .into_any_element(),
            View::Page { .. } => ui::quiet("Nothing is running.", cx).into_any_element(),
            View::Terminal { .. } | View::PullRequest(_) | View::PullRequests { .. } => {
                div().into_any_element()
            }
            View::File { path } => self.render_file(path, cx),
            View::Unknown => ui::quiet("Update meh to see this.", cx).into_any_element(),
        }
    }

    pub fn render_view_in_rows(
        &mut self,
        view: &View,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        if let View::Column { children } = view {
            let children = children.iter().enumerate();
            let rows = children.flat_map(|(at, child)| {
                self.render_view_in_rows(child, format!("{key}.{at}"), window, cx)
            });
            return rows.collect();
        }
        if let Some(row) = self.render_as_a_row(view, &key, window, cx) {
            return vec![row];
        }
        let its = self.render_view(view, key.clone(), window, cx);
        vec![row_of(its, &key, cx)]
    }

    fn render_as_a_row(
        &mut self,
        view: &View,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if let Some(pick) = Pick::of(view) {
            return Some(self.render_pick(pick, key.to_owned(), cx));
        }
        let View::Buttons { buttons } = view else {
            return None;
        };
        let asks = matches!(&buttons[..], [Button { ask: Some(_), .. }]);
        asks.then(|| {
            let its = self.render_view(view, key.to_owned(), window, cx);
            row_of(its, key, cx)
        })
    }

    fn render_each(
        &mut self,
        children: &[View],
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = vec![];
        let mut rows = vec![];
        for (at, child) in children.iter().enumerate() {
            let key = format!("{key}.{at}");
            if let Some(row) = self.render_as_a_row(child, &key, window, cx) {
                rows.push(row);
                continue;
            }
            if !rows.is_empty() {
                parts.push(group(std::mem::take(&mut rows)));
            }
            parts.push(self.render_view(child, key, window, cx));
        }
        parts.extend((!rows.is_empty()).then(|| group(rows)));
        parts
    }

    pub(super) fn find_field(
        &mut self,
        key: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let key = format!("find-{key}");
        if let Some(field) = self.inputs_in_view().get(&key) {
            return field.clone();
        }
        let placeholder = placeholder.to_owned();
        let field = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        cx.subscribe_in(&field, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        self.inputs_in_view().insert(key, field.clone());
        field
    }

    pub(super) fn render_view_button(
        &self,
        button: &Button,
        key: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let weight = if button.primary {
            Weight::Main
        } else {
            Weight::Plain
        };
        let (does, confirm, label) = (
            button.does.clone(),
            button.confirm.clone(),
            button.label.clone(),
        );
        let clicked = self.view_now();
        ui::button(
            SharedString::from(format!("does-{key}")),
            label.clone(),
            weight,
            cx,
        )
        .when(self.waits_in_view(cx), |button| button.opacity(0.6))
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            match (&does, &confirm) {
                (Does::Link(url), _) => shell.open_link(url, window, cx),
                (Does::Action(_), _) if shell.waits_in_view(cx) => {}
                (Does::Action(action), confirm) => {
                    let (action, confirm) = (action.clone(), confirm.as_deref());
                    shell.acts_once_sure(action, confirm, &label, &clicked, window, cx);
                }
            }
        }))
    }

    fn leads_to(&self, row: &Row, cx: &App) -> Leads {
        let index = &self.hub.read(cx).index;
        let thread = row.thread.as_ref().and_then(|id| id.parse().ok());
        let listed = thread.and_then(|id| Some((id, index.threads.get(&id)?)));
        let mark = row.thread.as_ref().map(|_| {
            let mark = listed.map(|(_, its)| {
                let status = &its.status;
                ui::mark(status.is, status.moves(), &look(cx), cx)
            });
            let place = div().flex().flex_none().justify_center().w(ui::MARK);
            place.children(mark).into_any_element()
        });
        Leads {
            title: listed.map_or_else(|| row.title.clone(), |(_, its)| its.summary.title.clone()),
            mark: mark.or_else(|| row.icon.map(|icon| icon_of(icon, &look(cx)))),
            to: match (listed, row.open.clone()) {
                (Some((thread, _)), _) => Some(To::Thread(thread)),
                (None, open) => open.map(To::View),
            },
        }
    }

    fn follow(&self, to: To, cx: &mut Context<Self>) -> rows::Open {
        let clicked = self.view_now();
        let follow = cx.listener(move |shell, _, window, cx| match &to {
            To::Thread(thread) => shell.go(At::Thread(*thread), window, cx),
            To::View(open) => shell.look_at(open.clone(), &clicked, window, cx),
        });
        Box::new(follow)
    }

    fn render_told_row(
        &self,
        row: &Row,
        key: &str,
        others_open: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Leads { title, mark, to } = self.leads_to(row, cx);
        let is_here = matches!(to, Some(To::Thread(_)));
        let (state, icon) = match row.thread {
            Some(_) => (mark.filter(|_| is_here), None),
            None => (None, mark),
        };
        let buttons = self.buttons_of_row(row, key, cx);
        let trend =
            (!row.trend.is_empty()).then(|| numbers::trend(&row.trend, key, &self.holes, cx));
        let says = (!row.says.is_empty()).then(|| numbers::number(row.says.clone()).flex_none());
        let its = rows::Row::new(title)
            .detail(row.detail.clone())
            .below(
                row.body
                    .clone()
                    .map(|body| ui::quiet(body, cx).into_any_element()),
            )
            .below(buttons.map(IntoElement::into_any_element))
            .show_some(state)
            .show_some(trend)
            .show_some(says)
            .a_thing()
            .others_open(others_open);
        let its = match icon {
            Some(icon) => its.lead(icon),
            None => its,
        };
        match to {
            Some(to) => {
                let open = self.follow(to, cx);
                its.opens(SharedString::from(format!("row-{key}")), open)
            }
            None => its,
        }
        .render(cx)
    }

    fn buttons_of_row(&self, row: &Row, key: &str, cx: &mut Context<Self>) -> Option<Div> {
        (!row.buttons.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .pt(px(4.))
                .pb(px(8.))
                .children(row.buttons.iter().enumerate().map(|(at, button)| {
                    self.render_view_button(button, format!("{key}.b{at}"), cx)
                }))
        })
    }

    fn render_view_row(&self, row: &Row, key: String, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let Leads {
            title: name,
            mark: icon,
            to,
        } = self.leads_to(row, cx);
        let title = if row.mono {
            mono(name.clone())
        } else {
            div().text_size(ui::CONTROL).child(name.clone())
        };
        let is_a_place = row.mono && !row.detail.is_empty();
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(28.))
            .children(icon)
            .child(match is_a_place {
                true => title.flex_none().max_w(relative(0.6)).truncate(),
                false => title.flex_1().min_w_0().truncate(),
            })
            .when(!row.detail.is_empty(), |head| {
                head.child(
                    div()
                        .map(|detail| match is_a_place {
                            true => detail.flex_1().min_w_0().text_right().truncate(),
                            false => detail.flex_none(),
                        })
                        .text_color(look.faint)
                        .text_size(px(12.))
                        .child(row.detail.clone()),
                )
            })
            .when_some(row.counts, |head, (added, removed)| {
                head.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(6.))
                        .font_family(crate::look::MONO)
                        .text_size(px(12.))
                        .child(div().text_color(look.added).child(format!("+{added}")))
                        .child(div().text_color(look.removed).child(format!("−{removed}"))),
                )
            });
        let buttons = self.buttons_of_row(row, &key, cx);
        let body = row.body.clone().map(|body| {
            div()
                .pb(px(6.))
                .pl(px(22.))
                .text_size(ui::CONTROL)
                .text_color(look.quiet)
                .line_height(relative(1.5))
                .child(body)
        });
        let is_marked = self.side.is_marked(row.open.as_ref());
        let into_view = is_marked.then(|| self.side.brings_marked_into_view());
        let line = div()
            .id(SharedString::from(format!("row-{key}")))
            .relative()
            .when(is_marked, |line| line.bg(look.raise_2))
            .children(into_view.flatten())
            .pl(px(row.indent as f32 * 16.))
            .rounded(px(6.))
            .child(head)
            .children(body)
            .children(buttons);
        match to {
            Some(to) => line
                .role(Role::Button)
                .named(name)
                .tab_index(0)
                .mx(px(-8.))
                .px(px(7.))
                .cursor_pointer()
                .hover(|style| style.bg(look.raise_2))
                .ring(look.focus)
                .on_click(self.follow(to, cx))
                .into_any_element(),
            None => line.into_any_element(),
        }
    }
}

enum To {
    Thread(ThreadId),
    View(Value),
}

struct Leads {
    title: String,
    mark: Option<AnyElement>,
    to: Option<To>,
}

fn icon_of(icon: Icon, look: &Look) -> AnyElement {
    let (name, colour) = match icon {
        Icon::Folder => ("folder", look.quiet),
        Icon::File => ("file", look.faint),
        Icon::Passed => ("check", look.quiet),
        Icon::Failed => ("x", look.failed),
        Icon::Running => ("loader-circle", look.quiet),
        Icon::Skipped => ("minus", look.faint),
        Icon::Person => ("user", look.quiet),
        Icon::Unknown => ("puzzle", look.faint),
    };
    let icon = ui::icon(name).size(px(14.)).text_color(colour);
    icon.into_any_element()
}

fn has_words(row: &Row, words: &str) -> bool {
    let text = format!("{} {}", row.title, row.detail).to_lowercase();
    words
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

fn row_of(its: AnyElement, key: &str, cx: &App) -> Stateful<Div> {
    let id = SharedString::from(format!("row-{key}"));
    let its = div().flex_1().min_w_0().child(its);
    panel(cx).min_h(px(52.)).id(id).child(its)
}

pub(super) fn nothing(title: &str, text: &str, cx: &App) -> Div {
    div()
        .pt(px(48.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.to_owned()),
        )
        .child(ui::quiet(text.to_owned(), cx).text_center())
}

pub(super) fn markdown(text: &str, key: &str, cx: &mut Context<Shell>) -> AnyElement {
    let shell = cx.weak_entity();
    let id = SharedString::from(format!("text-{key}"));
    let follow = move |url: &str, window: &mut Window, cx: &mut App| {
        let _ = shell.update(cx, |shell, cx| shell.open_link(url, window, cx));
    };
    let under_code = Some(look(cx).raise_2);
    ui::markdown(id, text.to_owned(), |_| ui::CONTROL, under_code, cx, follow)
}
