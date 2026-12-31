use super::host::{Clicked, ViewHost};
use crate::{
    overlays::{Line, Sits},
    rows::Row,
    shell::Shell,
    theme::look,
    ui::{self, Ring as _},
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::views::{SelectAction, SelectControl};
use serde_json::Value;

const SEGMENT_PAD_X: f32 = 10.;
const SEGMENT_CHAR_WIDTH: f32 = 12.5;
const SEGMENT_GAP: f32 = 2.;
const SEGMENT_RAIL_PAD: f32 = 4.;
const SEGMENT_SPINNER_EXTRA: f32 = 22.;

pub(crate) fn estimated_segmented_width(its: &SelectControl) -> f32 {
    let count = its.choices.len();
    if count == 0 {
        return 0.;
    }
    let segments: f32 = its
        .choices
        .iter()
        .map(|choice| choice.label.chars().count() as f32 * SEGMENT_CHAR_WIDTH + SEGMENT_PAD_X * 2.)
        .sum();
    segments
        + SEGMENT_GAP * (count.saturating_sub(1) as f32)
        + SEGMENT_RAIL_PAD
        + SEGMENT_SPINNER_EXTRA
}

pub(crate) fn render_pick<H: ViewHost>(
    host: &H,
    its: SelectControl,
    key: String,
    cx: &App,
) -> Stateful<Div> {
    let row = Row::new(its.label.clone()).detail(its.detail.clone().unwrap_or_default());
    row.control(render_select(host, its, key, cx))
        .render(cx)
        .when(host.on_panel_ground(), |row| row.bg(look(cx).ink))
}

pub(crate) fn render_select<H: ViewHost>(
    host: &H,
    its: SelectControl,
    key: String,
    cx: &App,
) -> Stateful<Div> {
    let picked = host.picked_in_view(&key);
    let is_slow = picked.is_some() && host.is_slow_in_view();
    let chosen = picked.unwrap_or(its.chosen.as_ref()).cloned();
    let words = its.says(chosen.as_ref());
    let id = SharedString::from(format!("pick-{key}"));
    let label = its.label.clone();
    let clicked = host.view_now();
    let waiting = is_slow.then(|| ui::spinner(&look(cx)));
    let spots = host.spots();
    let waits = host.waits_in_view(cx);
    let open = host.on_pick_menu(id.clone(), its, key, chosen, clicked);
    ui::select(id, waiting, words.clone(), &spots, cx)
        .aria_label(format!("{label}: {words}"))
        .when(waits, |select| select.opacity(0.6))
        .on_click(move |event, window, cx| open(event, window, cx))
}

impl Shell {
    pub fn render_segmented_pick(
        &self,
        its: SelectControl,
        key: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let active_picked = self.active_picked_in_view(&key);
        let is_slow = active_picked.is_some() && self.is_slow_in_view();
        let chosen = active_picked.unwrap_or(its.chosen.as_ref()).cloned();
        let confirmed = its.chosen.clone();
        let has_failed = self.has_failed_in_view();
        let clicked = self.view_now();
        let blocked = self.waits_for_action_in_view(cx);
        let segments: Vec<_> = its
            .choices
            .iter()
            .enumerate()
            .map(|(index, choice)| {
                let is_active = chosen.as_ref() == Some(&choice.value);
                let is_confirmed = confirmed.as_ref() == Some(&choice.value);
                let has_inflight = active_picked.is_some();
                let show_spinner = is_active && is_slow;
                let value = Some(choice.value.clone());
                let then = SelectAction::Opens(Some(choice.value.clone()));
                let key = key.clone();
                let clicked = clicked.clone();
                let label = choice.label.clone();
                let id = SharedString::from(format!("pick-{key}.seg-{index}"));
                div()
                    .id(id)
                    .role(Role::Button)
                    .named(label.clone())
                    .aria_label(format!("{}: {label}", its.label))
                    .tab_index(0)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(24.))
                    .px(px(SEGMENT_PAD_X))
                    .rounded(ui::corner::CONTROL)
                    .text_size(ui::text::CONTROL)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .ring(look.focus)
                    .when(is_active, |seg| {
                        seg.bg(look.raise_2)
                            .text_color(look.text)
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(!is_active, |seg| {
                        seg.text_color(look.quiet)
                            .hover(|style| style.text_color(look.text).bg(look.hover))
                    })
                    .child(label)
                    .when(show_spinner, |seg| seg.child(ui::spinner(&look)))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        if shell.waits_for_action_in_view(cx) {
                            return;
                        }
                        if should_skip_segment_click(
                            is_active,
                            is_confirmed,
                            has_inflight,
                            has_failed,
                        ) {
                            return;
                        }
                        shell.picks(value.clone(), then.clone(), &key, &clicked, window, cx);
                    }))
            })
            .collect();
        div()
            .id(SharedString::from(format!("pick-{key}")))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(SEGMENT_GAP))
            .h(px(28.))
            .p(px(2.))
            .rounded(ui::corner::CARD)
            .bg(look.raise)
            .when(blocked, |rail| rail.opacity(0.6))
            .children(segments)
    }

    pub fn render_select(
        &self,
        its: SelectControl,
        key: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_nav = its.does.is_none();
        let picked = if is_nav {
            self.active_picked_in_view(&key)
        } else {
            self.picked_in_view(&key)
        };
        let is_slow = picked.is_some() && self.is_slow_in_view();
        let chosen = picked.unwrap_or(its.chosen.as_ref()).cloned();
        let words = its.says(chosen.as_ref());
        let id = SharedString::from(format!("pick-{key}"));
        let label = its.label.clone();
        let clicked = self.view_now();
        let waiting = is_slow.then(|| ui::spinner(&look(cx)));
        let blocked = if is_nav {
            self.waits_for_action_in_view(cx)
        } else {
            self.waits_in_view(cx)
        };
        ui::select(id.clone(), waiting, words.clone(), &self.spots, cx)
            .aria_label(format!("{label}: {words}"))
            .when(blocked, |select| select.opacity(0.6))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let blocked = if is_nav {
                    shell.waits_for_action_in_view(cx)
                } else {
                    shell.waits_in_view(cx)
                };
                if blocked {
                    return;
                }
                let lines = its.lines(chosen.as_ref()).into_iter().map(|line| {
                    let (key, clicked) = (key.clone(), clicked.clone());
                    let (value, then) = (line.value, line.then);
                    Line {
                        on: line.is_on,
                        icon: line.icon,
                        sits: match line.icon {
                            Some(_) => Sits::First,
                            None => Sits::default(),
                        },
                        ..Line::new(line.label, move |shell, window, cx| {
                            let (value, then) = (value.clone(), then.clone());
                            shell.picks(value, then, &key, &clicked, window, cx);
                        })
                    }
                });
                let at = shell.spots.menu_from_the_left(id.clone());
                shell.show_menu_of("", at, lines.collect(), window, cx);
            }))
    }

    pub(super) fn picks(
        &mut self,
        value: Option<Value>,
        then: SelectAction,
        key: &str,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.at.draws_in_an_account() {
            self.shows_as_picked(key, value, cx);
        } else if matches!(self.at, crate::shell::At::Extension(..))
            && let SelectAction::Opens(at) = then
        {
            self.look_in_page_picked(at.unwrap_or_default(), key, value, window, cx);
            return;
        }
        match then {
            SelectAction::Does(action) => self.acts(action, None, clicked, window, cx),
            SelectAction::Opens(at) => drop(self.look_at(at, clicked, window, cx)),
        }
    }
}

pub(crate) fn should_skip_segment_click(
    is_active: bool,
    is_confirmed: bool,
    has_inflight: bool,
    has_failed: bool,
) -> bool {
    is_active && is_confirmed && !has_inflight && !has_failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::ui::Choice;
    use serde_json::json;
    use std::prelude::v1::test;

    #[test]
    fn failed_state_allows_reclicking_confirmed_segment_to_recover() {
        assert!(should_skip_segment_click(true, true, false, false));
        assert!(!should_skip_segment_click(true, true, false, true));
        assert!(!should_skip_segment_click(true, true, true, false));
        assert!(!should_skip_segment_click(false, false, false, false));
    }

    #[test]
    fn conservative_segmented_width_falls_back_for_wide_labels_on_compact_windows() {
        let choice = |label: &str, value: &str| Choice {
            label: label.to_owned(),
            value: json!(value),
        };
        let long_four = SelectControl {
            label: "Scope".into(),
            choices: vec![
                choice("EighteenCharLabel1", "1"),
                choice("EighteenCharLabel2", "2"),
                choice("EighteenCharLabel3", "3"),
                choice("EighteenCharLabel4", "4"),
            ],
            chosen: Some(json!("1")),
            does: None,
            none: None,
            create: None,
            detail: None,
        };
        let compact_window_room = 700.0 - 48.0;
        assert!(estimated_segmented_width(&long_four) > compact_window_room);

        let short_four = SelectControl {
            label: "Range".into(),
            choices: vec![
                choice("Last 24h", "24h"),
                choice("Last 7d", "7d"),
                choice("Last 14d", "14d"),
                choice("Last 30d", "30d"),
            ],
            chosen: Some(json!("7d")),
            does: None,
            none: None,
            create: None,
            detail: None,
        };
        assert!(estimated_segmented_width(&short_four) < compact_window_room);
    }
}
