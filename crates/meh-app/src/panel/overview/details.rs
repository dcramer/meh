use super::{super::render_bars, note, work::Up};
use crate::{
    look::look,
    names::Named as _,
    rows::chevron,
    shell::{At, Shell},
    ui::{self, Ring as _, mono},
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;
use meh_client::{
    usage::{OfThread, OneBelow, of_thread},
    words,
};
use meh_proto::ui::View;

const TURNS_IN_BRIEF: usize = 20;
const TURNS: usize = 60;

fn latest(turns: &[u64], most: usize) -> &[u64] {
    &turns[turns.len().saturating_sub(most)..]
}

impl Shell {
    pub(super) fn render_details(
        &mut self,
        up: &[Up],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let look = look(cx);
        let used = self.side.used.get(&self.side.thread?);
        let used = used.and_then(|used| of_thread(&self.hub.read(cx).index, used));
        let is_open = self.side.shows_details;
        if used.is_none() && self.side.view.is_none() {
            return None;
        }
        let words = match &used {
            Some(used) => div()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(15.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{} tokens", words::tokens(used.tokens))),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(look.quiet)
                        .child(used.about.clone()),
                ),
            None => ui::quiet("Details", cx),
        };
        let turns = used
            .as_ref()
            .filter(|used| !is_open && used.turns.len() > 1);
        let turns = turns.map(|used| render_brief(latest(&used.turns, TURNS_IN_BRIEF), cx));
        let icon = if is_open {
            "chevron-down"
        } else {
            "chevron-up"
        };
        let head = div()
            .id("details")
            .role(Role::Button)
            .named("Details")
            .aria_expanded(is_open)
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(11.))
            .py(px(9.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .child(words)
            .child(div().flex_1())
            .children(turns)
            .child(ui::icon(icon).flex_none().text_color(look.quiet))
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.side.shows_details = !shell.side.shows_details;
                cx.notify();
            }));
        let more = is_open.then(|| self.render_more(used.as_ref(), up, window, cx));
        let card = div()
            .flex()
            .flex_col()
            .flex_none()
            .max_h(relative(0.75))
            .mx(px(8.))
            .mb(px(8.))
            .rounded(px(8.))
            .bg(look.raise)
            .child(head)
            .children(more);
        Some(card.into_any_element())
    }

    fn render_more(
        &mut self,
        used: Option<&OfThread>,
        up: &[Up],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let turns = used.filter(|used| used.turns.len() > 1).map(|used| {
            let turns = latest(&used.turns, TURNS);
            let first = match used.turns.len() - turns.len() {
                0 => "First turn".to_owned(),
                _ => format!("{} back", words::count(turns.len() as u64, "turn")),
            };
            let values: Vec<_> = turns.iter().map(|turn| *turn as f64).collect();
            let say = |at: usize| words::tokens(turns[at]);
            let ends = [first.as_str(), "Latest"];
            render_bars("Tokens per turn", &values, ends, say, &self.holes, cx)
        });
        let billed = used.and_then(|used| used.billed.clone());
        let below = used.filter(|used| !used.below.is_empty()).map(|used| {
            let rows = used.below.iter().enumerate();
            let rows: Vec<_> = rows.map(|(at, it)| render_below(at, it, cx)).collect();
            div()
                .child(ui::label("Subthreads", cx).pb(px(2.)))
                .child(div().mx(px(-8.)).children(rows))
        });
        let facts = self.render_facts(up, window, cx);
        div()
            .id("details-body")
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.side.details_scroll)
            .vertical_scrollbar(&self.side.details_scroll)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .px(px(12.))
                    .pt(px(4.))
                    .pb(px(12.))
                    .children(turns)
                    .children(billed.map(|billed| ui::quiet(billed, cx)))
                    .children(below)
                    .children(facts),
            )
            .into_any_element()
    }

    fn render_facts(
        &mut self,
        up: &[Up],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (rows, code) = match self.side.view.clone()? {
            View::Facts { rows, code } => (rows, code),
            other => return Some(self.render_view(&other, "info".to_owned(), window, cx)),
        };
        let memory = self.memory().filter(|_| up.is_empty()).map(|memory| {
            fact("Memory", cx)
                .child(div().flex_1().child(memory))
                .child(self.render_stop_all(cx))
        });
        let rows = rows.into_iter().map(|(name, value)| {
            let is_code = code.contains(&name);
            let words = if is_code {
                mono(value.clone())
            } else {
                div().child(value.clone())
            };
            let words = words
                .id(SharedString::from(format!("fact-{name}")))
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .tooltip(ui::tip(value.clone(), &self.holes));
            let copy = is_code.then(|| {
                let id = format!("copy-{name}");
                self.copy_icon(id, format!("Copy {}", name.to_lowercase()), value, cx)
            });
            fact(name, cx).child(words).children(copy)
        });
        let rows: Vec<_> = rows.collect();
        let places = self.render_places(cx);
        let facts = div()
            .text_size(px(13.))
            .line_height(px(20.))
            .child(ui::label("This thread", cx).pb(px(2.)))
            .children(rows)
            .children(places)
            .children(memory);
        Some(facts.into_any_element())
    }

    fn render_places(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let Some(listed) = listed else {
            return vec![];
        };
        let (profile, device) = (listed.summary.profile, listed.worker);
        let state = &index.state;
        let profile_name = state.profiles.get(&profile).map(|it| it.name.clone());
        let device_name = state.devices.get(&device).map(|it| it.name.clone());
        vec![
            render_place("Profile", profile_name, At::Profile(profile), cx),
            render_place("Device", device_name, At::Device(device), cx),
        ]
    }
}

fn fact(name: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(26.))
        .child(
            div()
                .flex_none()
                .w(px(64.))
                .text_color(look(cx).quiet)
                .child(name.into()),
        )
}

fn render_place(
    what: &'static str,
    name: Option<String>,
    at: At,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let look = look(cx);
    let Some(name) = name else {
        return fact(what, cx).child("Removed").into_any_element();
    };
    fact(what, cx)
        .id(what)
        .role(Role::Link)
        .named(format!("{what}: {name}"))
        .tab_index(0)
        .mx(px(-8.))
        .px(px(7.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(chevron(cx).flex_none())
        .on_click(cx.listener(move |shell, _, window, cx| shell.go(at, window, cx)))
        .into_any_element()
}

fn render_brief(turns: &[u64], cx: &App) -> AnyElement {
    let look = look(cx);
    let most = turns.iter().copied().max().unwrap_or(0).max(1);
    let last = turns.len().saturating_sub(1);
    let bars = turns.iter().enumerate().map(|(at, turn)| {
        let colour = if at == last { look.quiet } else { look.bar };
        div()
            .flex_1()
            .max_w(px(24.))
            .h(relative((*turn as f32 / most as f32).max(0.06)))
            .rounded_t(px(2.))
            .bg(colour)
    });
    div()
        .flex()
        .items_end()
        .justify_end()
        .gap(px(3.))
        .w(px(132.))
        .h(px(34.))
        .children(bars)
        .into_any_element()
}

fn render_below(at: usize, it: &OneBelow, cx: &mut Context<Shell>) -> AnyElement {
    let look = look(cx);
    let row = div()
        .id(("below", at))
        .flex()
        .items_center()
        .gap(px(12.))
        .h(px(28.))
        .px(px(7.))
        .rounded(px(6.))
        .ring(look.focus)
        .text_size(px(13.))
        .child(div().flex_1().min_w_0().truncate().child(it.title.clone()))
        .child(note(words::tokens(it.tokens), &look));
    let Some(thread) = it.thread else {
        return row.text_color(look.quiet).into_any_element();
    };
    row.role(Role::Button)
        .named(it.title.clone())
        .tab_index(0)
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.go(At::Thread(thread), window, cx);
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_long_thread_shows_its_latest_turns() {
        assert_eq!(latest(&[1, 2, 3], 2), [2, 3]);
        assert_eq!(latest(&[1], 2), [1]);
        assert_eq!(latest(&[], 2), [0; 0]);
    }
}
