use crate::{
    emblem::{self, emblem},
    look::look,
    motion,
    rows::{Row, needs_you},
    shell::{At, Shell},
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::{
    connectors::{Row as Connector, Shown},
    sidebar::Page,
};
use meh_link::shared::Op;
use meh_proto::id::ConnectorId;
use std::{cell::Cell, rc::Rc};

const ROOM_AROUND: Pixels = px(12.);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mine {
    GitHub,
    Connector(ConnectorId),
}

pub struct Pointed {
    at: Mine,
    focus: FocusHandle,
    is_in_view: Rc<Cell<bool>>,
}

impl Shell {
    pub(super) fn stand_at(&mut self, at: Mine, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.at, At::Settings(Page::Connectors) | At::GitHub) {
            return cx.notify();
        }
        let focus = cx.focus_handle().tab_stop(true).tab_index(0);
        focus.focus(window, cx);
        self.fields.connectors.pointed = Some(Pointed {
            at,
            focus,
            is_in_view: Rc::default(),
        });
        cx.notify();
    }

    pub(super) fn focus_of(&self, it: Mine) -> Option<FocusHandle> {
        let pointed = self.fields.connectors.pointed.as_ref();
        let pointed = pointed.filter(|pointed| pointed.at == it)?;
        Some(pointed.focus.clone())
    }

    pub(super) fn cover(
        &mut self,
        shown: &Shown,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let its = &self.fields.connectors;
        let github = &shown.github;
        let yours = github.tools.iter().chain(&shown.yours).map(|it| {
            let buttons = (its.is_signing_in(it.id), self.can_sign_in(it));
            (it.id, buttons, self.can_be_taken_away(it))
        });
        let offers = shown.offers.iter().chain(&github.offers);
        let offers = offers.map(|it| (&it.name, &it.about));
        let drawn = (
            github.is_yours,
            github.needs_you,
            yours.collect::<Vec<_>>(),
            offers.collect::<Vec<_>>(),
        );
        let still = &mut self.fields.connectors.still;
        still.drew(&drawn, window.mouse_position());
        if !still.is_waiting() || window.last_input_was_touch() {
            return None;
        }
        let moved = cx.listener(|shell, event: &MouseMoveEvent, _, cx| {
            if shell.fields.connectors.still.moved(event.position) {
                cx.notify();
            }
        });
        let scrolled = cx.listener(|shell, _: &ScrollEvent, _, cx| {
            shell.fields.connectors.still.scrolled();
            cx.notify();
        });
        let cover = div()
            .id("cover")
            .absolute()
            .inset_0()
            .block_mouse_except_scroll()
            .on_mouse_move(moved)
            .on_scroll(scrolled);
        Some(cover.into_any_element())
    }

    pub(super) fn render_connector_line(
        &self,
        it: Connector,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = it.id;
        let key = |what: &str| SharedString::from(format!("{what}-{id}"));
        let problem = self.fields.connectors.problems_of(&it).into_iter().next();
        let icon = match it.takes_a_token {
            true => emblem::githubs(emblem::IN_A_ROW, cx),
            false => emblem(None, emblem::IN_A_ROW, cx),
        };
        let row = Row::new(it.name.clone()).two_lines();
        let row = row.lead(icon).detail(it.leads_to.clone());
        let signs_in = self.can_sign_in(&it);
        let sign_in = signs_in.then(|| self.connector_sign_in(id, cx));
        let take_away = self
            .can_be_taken_away(&it)
            .then(|| self.take_connector_away(id, &it.name, cx));
        let mine = Mine::Connector(id);
        let is_brief = signs_in && !self.has_room_for_two(window);
        let standing = self.standing(&it, cx);
        let says = standing.as_ref().map(|(_, words)| words.clone());
        let row = row
            .show_some(it.group.map(|group| ui::tag(group, true, cx)))
            .show_some(standing.map(|it| said_beside_its_mark(it, is_brief, cx)))
            .show_some(sign_in)
            .show_some(take_away)
            .focus(self.focus_of(mine))
            .opens(
                key("connector"),
                cx.listener(move |shell, _, window, cx| {
                    if shell.hub.read(cx).index.state.connectors.contains_key(&id) {
                        shell.go(At::Connector(id), window, cx);
                    }
                }),
            );
        let row = match self.is_new(id) {
            true => row.arrives(key("new")),
            false => row,
        };
        let row = row
            .render(cx)
            .aria_description(described(&it.leads_to, says))
            .children(self.brings_into_view(mine));
        match problem {
            Some(problem) => row.tooltip(ui::tip(problem, &self.holes)),
            None => row,
        }
    }

    pub(super) fn standing(&self, it: &Connector, cx: &App) -> Option<(AnyElement, SharedString)> {
        let its = &self.fields.connectors;
        let key = |what: &str| SharedString::from(format!("{what}-{}", it.id));
        let spinner = || ui::spinner(key("busy"), &look(cx));
        let problem = its.problems_of(it).into_iter().next();
        Some(match (it.wants_sign_in, problem) {
            _ if let Some(words) = its.how_far_it_is(it.id) => (spinner(), words.into()),
            _ if its.is_busy_with(it.id) => (spinner(), "Checking".into()),
            (Some(why), _) => (needs_you(cx).into_any_element(), why.into()),
            (None, Some(problem)) => {
                let mark = ui::icon("x").text_color(look(cx).failed);
                (mark.into_any_element(), problem.into())
            }
            (None, None) if self.is_new(it.id) => {
                let tick = ui::icon("check").text_color(look(cx).quiet);
                (motion::pop(tick, key("added"), cx), "Added".into())
            }
            (None, None) => return None,
        })
    }

    fn is_new(&self, id: ConnectorId) -> bool {
        let mut new = self.fields.connectors.just_added.iter();
        new.any(|(new, _)| *new == id)
    }

    fn can_sign_in(&self, it: &Connector) -> bool {
        let is_signing_in = self.fields.connectors.is_signing_in(it.id);
        is_signing_in || (it.wants_sign_in.is_some() && !it.takes_a_token)
    }

    fn can_be_taken_away(&self, it: &Connector) -> bool {
        let its = &self.fields.connectors;
        let waits_or_failed = it.wants_sign_in.is_some() || !its.problems_of(it).is_empty();
        !its.is_busy_with(it.id)
            && (it.was_never_signed_in || (self.is_new(it.id) && waits_or_failed))
    }

    pub(super) fn brings_into_view(&self, it: Mine) -> Option<impl IntoElement> {
        let pointed = self.fields.connectors.pointed.as_ref();
        let pointed = pointed.filter(|pointed| pointed.at == it && !pointed.is_in_view.get())?;
        let is_in_view = pointed.is_in_view.clone();
        let scroll = self.fields.scroll.clone();
        let look = move |row: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            is_in_view.set(true);
            let by = out_of_view(row, scroll.bounds());
            if by != px(0.) {
                scroll.set_offset(scroll.offset() + point(px(0.), by));
                window.on_next_frame(|window, _| window.refresh());
            }
        };
        Some(canvas(look, |_, (), _, _| {}).absolute().inset_0())
    }

    pub fn connector_sign_in(&self, id: ConnectorId, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = |what: &str| SharedString::from(format!("{what}-{id}"));
        let on_a_lit_row = look(cx).raise_3;
        let stands_out = |button: Stateful<Div>| button.bg(on_a_lit_row);
        if self.fields.connectors.is_signing_in(id) {
            return stands_out(ui::button(key("stop"), "Cancel", Weight::Plain, cx)).on_click(
                cx.listener(move |shell, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if event.click_count() > 1 {
                        return;
                    }
                    shell.fields.connectors.signing_in.remove(&id);
                    shell.stand_at(Mine::Connector(id), window, cx);
                }),
            );
        }
        stands_out(ui::button(key("sign-in"), "Sign in", Weight::Plain, cx)).on_click(cx.listener(
            move |shell, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if event.click_count() > 1 {
                    return;
                }
                shell.sign_in_to_connector(id, window, cx);
                shell.stand_at(Mine::Connector(id), window, cx);
            },
        ))
    }

    fn take_connector_away(
        &self,
        id: ConnectorId,
        name: &str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let key = SharedString::from(format!("take-away-{id}"));
        ui::icon_button(key, "x", format!("Remove {name}"), &self.holes, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                cx.stop_propagation();
                let beside = shell.beside(id, cx);
                let its = &mut shell.fields.connectors;
                its.just_added.retain(|(new, _)| *new != id);
                if shell.hub.read(cx).index.state.connectors.contains_key(&id) {
                    shell.change(Op::ConnectorGone { id }, cx);
                }
                match beside {
                    Some(beside) => shell.stand_at(beside, window, cx),
                    None => shell.focus_main(window, cx),
                }
            },
        ))
    }

    fn beside(&self, id: ConnectorId, cx: &App) -> Option<Mine> {
        let shown = self.shown_connectors(cx);
        let github = &shown.github;
        let on_githubs_page = self.at != At::Settings(Page::Connectors);
        let yours = if on_githubs_page {
            &github.tools
        } else {
            &shown.yours
        };
        let first = (github.is_yours && !on_githubs_page).then_some(Mine::GitHub);
        let yours = yours.iter().map(|it| Mine::Connector(it.id));
        next_to(&first.into_iter().chain(yours).collect::<Vec<_>>(), id)
    }
}

pub(super) fn said_beside_its_mark(
    (mark, words): (AnyElement, SharedString),
    is_brief: bool,
    cx: &App,
) -> Div {
    let words = (!is_brief).then(|| ui::quiet(words, cx).min_w_0().truncate());
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(div().flex_none().child(mark))
        .children(words)
}

pub(super) fn described(host: &str, says: Option<SharedString>) -> SharedString {
    let says = says.map(|says| format!("{says}. {host}"));
    says.unwrap_or_else(|| host.to_owned()).into()
}

fn next_to(all: &[Mine], gone: ConnectorId) -> Option<Mine> {
    let at = all.iter().position(|it| *it == Mine::Connector(gone))?;
    all.get(at + 1).or(all[..at].last()).copied()
}

fn out_of_view(row: Bounds<Pixels>, view: Bounds<Pixels>) -> Pixels {
    let above = view.top() + ROOM_AROUND - row.top();
    let below = row.bottom() + ROOM_AROUND - view.bottom();
    if above > px(0.) {
        above
    } else if below > px(0.) {
        -below
    } else {
        px(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn after_one_goes_the_keyboard_is_on_a_row_and_never_on_an_add_button() {
        let [before, gone, after] = [1, 2, 3].map(ConnectorId::made_at);
        let next = |all: &[Mine]| next_to(all, gone);
        let [first, second, third] = [before, gone, after].map(Mine::Connector);
        assert_eq!(next(&[first, second, third]), Some(third));
        assert_eq!(next(&[first, second]), Some(first));
        assert_eq!(next(&[Mine::GitHub, second]), Some(Mine::GitHub));
        assert_eq!(next(&[second]), None);
    }

    #[test]
    fn a_page_scrolls_only_as_far_as_it_has_to() {
        let area = |top: f32, height: f32| {
            let corner = point(px(0.), px(top));
            Bounds::new(corner, size(px(700.), px(height)))
        };
        let view = area(50., 500.);
        assert_eq!(out_of_view(area(200., 36.), view), px(0.));
        assert_eq!(out_of_view(area(-150., 36.), view), px(212.));
        assert_eq!(out_of_view(area(600., 36.), view), px(-98.));
    }
}
