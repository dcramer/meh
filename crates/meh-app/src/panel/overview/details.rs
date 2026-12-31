use super::{super::charts::bars, note, tasks::Up};
use crate::{
    chart_marks, icon_tiles,
    rows::chevron,
    shell::{At, Shell},
    theme::look,
    ui::{self, Ring as _, mono},
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    formatting, now_ms,
    outbox::is_starting,
    query::{LiveQuery, Shows},
    space_icon, spaces,
    usage::{OfThread, OneBelow, Waited, of_thread},
};
use meh_link::api::{SpaceSummary, usage::SpentOn};
use meh_proto::{id::SpaceId, ui::View};

const TURNS: usize = 60;
const SLICES_IN_BRIEF: u64 = 66;
const SLICES: u64 = 200;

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
        let hub = self.hub.read(cx);
        let used = self.side.used.all().next().map(LiveQuery::now);
        let used = used.as_ref().and_then(Shows::here);
        let now = hub.board.cut_off_since_ms().unwrap_or_else(now_ms);
        let used = used.and_then(|used| of_thread(&hub.index, used, now));
        let is_open = self.kept.details_open;
        let is_a_space = self.space_shown(cx).is_some();
        if used.is_none() && self.side.info_view.is_none() && !is_a_space {
            return None;
        }
        let words = match &used {
            Some(used) => {
                let time = used.time.as_ref().map(|time| time.says.clone());
                let mut lines = time.into_iter().chain(used.tokens.clone());
                let first = lines.next().unwrap_or_default();
                div()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(ui::text::BODY)
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(first),
                    )
                    .children(lines.next().map(|second| {
                        div()
                            .truncate()
                            .text_size(ui::text::NOTE)
                            .line_height(px(18.))
                            .text_color(look.quiet)
                            .child(second)
                    }))
            }
            None => ui::quiet("Details", cx),
        };
        let waited = used
            .as_ref()
            .and_then(|used| used.time.as_ref()?.waited.as_ref());
        let strip = waited.filter(|_| !is_open).map(|waited| {
            let slices = timeline_slices(waited, SLICES_IN_BRIEF, cx);
            strip(slices.colours, Vec::<Div>::new(), cx)
                .flex_none()
                .w(px(132.))
                .h(px(12.))
        });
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
            .rounded(ui::corner::CARD)
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .child(words)
            .child(div().flex_1())
            .children(strip)
            .child(ui::icon(icon).flex_none().text_color(look.quiet))
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.keep(cx, |kept| kept.details_open = !kept.details_open);
            }));
        let more = is_open.then(|| self.render_more(used.as_ref(), up, window, cx));
        let card = div()
            .flex()
            .flex_col()
            .flex_none()
            .max_h(relative(0.75))
            .mx(px(8.))
            .mb(px(8.))
            .rounded(ui::corner::CARD)
            .bg(look.ink)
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
        let waited = used.and_then(|used| used.time.as_ref()?.waited.as_ref());
        let waited = waited.map(|waited| self.render_waited(waited, cx));
        let turns = used.filter(|used| used.turns.len() > 1).map(|used| {
            let turns = latest(&used.turns, TURNS);
            let first = match used.turns.len() - turns.len() {
                0 => "First turn".to_owned(),
                _ => format!("{} back", formatting::count(turns.len() as u64, "turn")),
            };
            let values: Vec<_> = turns.iter().map(|turn| *turn as f64).collect();
            let say = |at: usize| formatting::tokens(turns[at]);
            let ends = [first.as_str(), "Latest"];
            bars("Tokens per turn", &values, ends, say, &self.holes, cx)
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
        ui::vertical_scroll(
            "details-body",
            &self.side.details_scroll,
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .px(px(12.))
                .pt(px(4.))
                .pb(px(12.))
                .children(waited)
                .children(turns)
                .children(billed.map(|billed| ui::quiet(billed, cx)))
                .children(below)
                .children(facts),
        )
        .into_any_element()
    }

    fn render_waited(&self, waited: &Waited, cx: &mut Context<Self>) -> AnyElement {
        let built = timeline_slices(waited, SLICES, cx);
        let slices = built
            .hits
            .into_iter()
            .enumerate()
            .map(|(at, (slice, says))| slice.id(("slice", at)).tooltip(ui::tip(says, &self.holes)));
        let ends = waited.ends.iter().cloned();
        let ends = ends.map(|end| ui::quiet(end, cx).text_size(ui::text::NOTE));
        let rows = waited.rows.iter().enumerate().map(|(at, (name, time))| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .min_h(px(26.))
                .when(at > 0, |row| row.text_color(look(cx).quiet))
                .child(*name)
                .child(time.clone())
        });
        div()
            .text_size(ui::text::CONTROL)
            .line_height(px(20.))
            .child(strip(built.colours, slices, cx).h(px(20.)))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .pt(px(6.))
                    .pb(px(8.))
                    .children(ends),
            )
            .children(rows)
            .into_any_element()
    }

    fn render_facts(
        &mut self,
        up: &[Up],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let space = self.space_shown(cx);
        let info = self.side.info_view().cloned();
        if info.is_none() && space.is_none() {
            return None;
        }
        let (rows, code) = match info {
            None => Default::default(),
            Some(View::Facts { rows, code }) => (rows, code),
            Some(other) => {
                return Some(self.render_view(&other, "info".to_owned(), window, cx));
            }
        };
        let memory = self.memory().filter(|_| up.is_empty());
        let memory = memory.map(|memory| fact("Memory", cx).child(memory));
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
        let of_space = space.map(|(id, its)| self.render_space_facts(id, &its, cx));
        let title = match of_space.is_some() {
            true => "This space",
            false => "This thread",
        };
        let facts = div()
            .text_size(ui::text::CONTROL)
            .line_height(px(20.))
            .child(ui::label(title, cx).pb(px(2.)))
            .children(rows)
            .children(of_space.into_iter().flatten())
            .children(places)
            .children(memory);
        Some(facts.into_any_element())
    }

    fn render_space_facts(
        &self,
        id: SpaceId,
        its: &SpaceSummary,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let names = spaces::linked_names(&hub.index, its);
        let icon = space_icon::of(&hub.index.spaces, id);
        let icon = icon.map(|icon| icon_tiles::space_tile(&icon, px(16.), hub, cx));
        let projects = (!names.is_empty()).then(|| {
            let names = div().flex_1().min_w_0().truncate().child(names.join(", "));
            fact("Projects", cx).child(names).into_any_element()
        });
        let icon = icon.map(|icon| fact("Icon", cx).child(icon).into_any_element());
        projects.into_iter().chain(icon).collect()
    }

    fn render_places(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let Some(listed) = listed else {
            return vec![];
        };
        let (profile, device) = (listed.summary.profile, listed.worker);
        let state = &index.state;
        let has_a_profile = !is_starting(listed) || state.profiles.contains_key(&profile);
        let profile_name = state.profiles.get(&profile).map(|it| it.name.clone());
        let device_name = state.devices.get(&device).map(|it| it.name.clone());
        let profile =
            has_a_profile.then(|| render_place("Profile", profile_name, At::Profile(profile), cx));
        let device = render_place("Device", device_name, At::Device(device), cx);
        profile.into_iter().chain([device]).collect()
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
        .rounded(ui::corner::CONTROL)
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(chevron(cx).flex_none())
        .on_click(cx.listener(move |shell, _, window, cx| shell.go(at, window, cx)))
        .into_any_element()
}

fn strip(
    colours: Vec<chart_marks::TimelineSlice>,
    slices: impl IntoIterator<Item = impl IntoElement>,
    cx: &App,
) -> Div {
    div()
        .relative()
        .child(
            chart_marks::timeline(colours, look(cx).quiet)
                .absolute()
                .inset_0(),
        )
        .child(div().absolute().inset_0().flex().children(slices))
}

struct TimelineSlices {
    colours: Vec<chart_marks::TimelineSlice>,
    hits: Vec<(Div, String)>,
}

fn timeline_slices(waited: &Waited, most: u64, cx: &App) -> TimelineSlices {
    let look = look(cx);
    let slices = waited.slices(most);
    let mut colours = Vec::with_capacity(slices.len());
    let mut hits = Vec::with_capacity(slices.len());
    for slice in slices {
        let (colour, priority) = match slice.spent {
            _ if slice.needs_you => (look.needs_you, 2),
            SpentOn::Work => (look.quiet, 1),
            SpentOn::You | SpentOn::Waiting => (look.quiet, 0),
        };
        colours.push(chart_marks::TimelineSlice {
            share: slice.share,
            colour,
            priority,
        });
        hits.push((div().h_full().w(relative(slice.share)), slice.says));
    }
    TimelineSlices { colours, hits }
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
        .rounded(ui::corner::CONTROL)
        .ring(look.focus)
        .text_size(ui::text::CONTROL)
        .child(div().flex_1().min_w_0().truncate().child(it.title.clone()))
        .child(note(formatting::tokens(it.tokens), &look));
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
