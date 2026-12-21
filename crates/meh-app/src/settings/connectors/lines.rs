use super::fit::{Act, Entry};
use crate::{
    emblem::{self, emblem},
    look::{button_ground, look},
    motion,
    rows::{Row, needs_you},
    shell::{At, Shell},
    ui::{self, Weight},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::connectors::{self, Row as Connector, Shown};
use meh_link::api::connectors::RemoveConnector;
use meh_link::shared::Whose;
use std::{cell::Cell, rc::Rc};

const ROOM_AROUND: Pixels = px(12.);
const SIDES: f32 = 16.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mine {
    GitHub,
    Connector(Whose),
}

pub struct Pointed {
    at: Mine,
    focus: FocusHandle,
    is_in_view: Rc<Cell<bool>>,
}

impl Shell {
    pub(super) fn stand_at(&mut self, at: Mine, window: &mut Window, cx: &mut Context<Self>) {
        if !self.at.offers_connectors() {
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
        let offers = shown.all_offers().map(|it| (&it.is.name, it.says()));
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
        let clicked = cx.listener(|shell, event: &ClickEvent, window, cx| {
            let its = &shell.fields.connectors;
            let id = its.still.cancels(event.click_count());
            let id = id.filter(|id| {
                let is_there = shell.spots.has(stop(*id), event.position());
                is_there && its.is_signing_in(*id)
            });
            if let Some(id) = id {
                shell.stop_signing_in(id, window, cx);
            }
        });
        let cover = div()
            .id("cover")
            .absolute()
            .inset_0()
            .block_mouse_except_scroll()
            .on_click(clicked)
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
        let icon = self.icon_of(&it, cx);
        let act = self.can_sign_in(&it).then(|| self.sign_in_act(id, cx));
        let take_away = self.can_be_taken_away(&it).then(|| {
            self.take_connector_away(id, &it.name, cx)
                .into_any_element()
        });
        let mine = Mine::Connector(id);
        let standing = self.standing(&it, cx);
        let has_failed = problem.is_some();
        let says = match &standing {
            Some((_, words)) => Some(words.clone()),
            None => it.way_in.in_a_list.map(SharedString::from),
        };
        let described = described(it.leads_to.as_str(), says.clone(), it.only_for.as_deref());
        let entry = Entry {
            icon,
            name: it.name.clone().into(),
            from: None,
            leads_to: it.leads_to,
            only_for: it.only_for,
            mark: standing.map(|(mark, _)| mark),
            words: says,
            has_failed,
            act,
            remove: take_away,
            opens: true,
        };
        let row = self.connector_row(entry, window, cx);
        let row = row.focus(self.focus_of(mine)).opens(
            key("connector"),
            cx.listener(move |shell, _, window, cx| {
                if connectors::row_of(&shell.hub.read(cx).index, id).is_some() {
                    shell.go(At::of(id), window, cx);
                }
            }),
        );
        let row = match self.is_new(id) {
            true => row.arrives(key("new")),
            false => row,
        };
        let row = row
            .render(cx)
            .aria_description(described)
            .children(self.brings_into_view(mine));
        match problem {
            Some(problem) => row.tooltip(ui::tip(problem, &self.holes)),
            None => row,
        }
    }

    pub(super) fn connector_line_of_a_project(
        &self,
        it: Connector,
        who: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = it.id;
        let described = described(it.leads_to.as_str(), Some(who.clone().into()), None);
        let entry = Entry {
            icon: self.icon_of(&it, cx),
            name: it.name.into(),
            from: None,
            leads_to: it.leads_to,
            only_for: None,
            mark: None,
            words: Some(who.into()),
            has_failed: false,
            act: None,
            remove: None,
            opens: true,
        };
        let open = cx.listener(move |shell, _, window, cx| {
            shell.go(At::of(id), window, cx);
        });
        let row = self.connector_row(entry, window, cx);
        let key = SharedString::from(format!("connector-{id}"));
        row.opens(key, open).render(cx).aria_description(described)
    }

    fn icon_of(&self, it: &Connector, cx: &App) -> Div {
        match it.takes_a_token {
            true => emblem::githubs(emblem::IN_A_ROW, cx),
            false => {
                let icon = self.hub.read(cx).icon(it.site.as_ref());
                emblem(icon, emblem::IN_A_ROW, cx)
            }
        }
    }

    pub(super) fn connector_row(&self, entry: Entry, window: &Window, cx: &App) -> Row {
        let name = entry.name.clone();
        let room = self.room_on_a_page(window) - SIDES * 2.;
        let drawn = entry.draw(room, window, cx);
        Row::new(name).two_lines(drawn.who, drawn.ends, drawn.has_chevron)
    }

    pub(super) fn standing(&self, it: &Connector, cx: &App) -> Option<(AnyElement, SharedString)> {
        let its = &self.fields.connectors;
        let key = |what: &str| SharedString::from(format!("{what}-{}", it.id));
        let spinner = || ui::spinner(key("busy"), &look(cx));
        let problem = its.problems_of(it).into_iter().next();
        Some(match (it.wants_sign_in, problem) {
            _ if let Some(words) = its.how_far_it_is(it.id) => (spinner(), words.into()),
            _ if its.is_busy_with(it.id) || it.is_being_tried => (spinner(), "Checking".into()),
            (Some(_), _) if !it.waits_for_you() => return None,
            (Some(why), _) => (needs_you(cx).into_any_element(), why.into()),
            (None, Some(problem)) => {
                let mark = ui::icon("x").text_color(look(cx).failed);
                (mark.into_any_element(), it.briefly(&problem).into())
            }
            (None, None) if self.is_new(it.id) => {
                let tick = ui::icon("check").text_color(look(cx).quiet);
                (motion::pop(tick, key("added"), cx), "Added".into())
            }
            (None, None) => return None,
        })
    }

    pub(super) fn is_new(&self, id: Whose) -> bool {
        let mut new = self.fields.connectors.just_added.iter();
        new.any(|new| Whose::from(new.id) == id)
    }

    fn can_sign_in(&self, it: &Connector) -> bool {
        let is_signing_in = self.fields.connectors.is_signing_in(it.id);
        is_signing_in || (it.wants_sign_in.is_some() && !it.takes_a_token)
    }

    fn can_be_taken_away(&self, it: &Connector) -> bool {
        let its = &self.fields.connectors;
        let waits_or_failed = it.wants_sign_in.is_some() || !its.problems_of(it).is_empty();
        !its.is_busy_with(it.id)
            && !it.is_being_tried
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

    fn sign_in_act(&self, id: Whose, cx: &mut Context<Self>) -> Act {
        let [whole, icon] = [false, true].map(|is_an_icon| {
            let button = self.sign_in_button(id, "Sign in", is_an_icon, cx);
            button.into_any_element()
        });
        Act {
            words: Some(match self.fields.connectors.is_signing_in(id) {
                true => "Cancel",
                false => "Sign in",
            }),
            draw: Box::new(move |is_an_icon| if is_an_icon { icon } else { whole }),
        }
    }

    pub(super) fn sign_in_button(
        &self,
        id: Whose,
        words: &'static str,
        is_an_icon: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_signing_in = self.fields.connectors.is_signing_in(id);
        let (key, words, icon) = match is_signing_in {
            true => (stop(id), "Cancel", "x"),
            false => (format!("sign-in-{id}").into(), words, "log-in"),
        };
        let spot = is_signing_in.then(|| self.spots.record(key.clone().into()));
        let button = match is_an_icon {
            true => ui::icon_button(key, icon, words, &self.holes, cx),
            false => ui::button(key, words, Weight::Plain, cx),
        };
        let ground = button_ground(&look(cx));
        let button = button.relative().children(spot);
        let button = button.when(is_an_icon, |icon| icon.bg(ground));
        button.on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            cx.stop_propagation();
            if event.click_count() > 1 {
                return;
            }
            if is_signing_in {
                return shell.stop_signing_in(id, window, cx);
            }
            shell.fields.connectors.still.signs_in(id);
            shell.sign_in_to_connector(id, window, cx);
            shell.stand_at(Mine::Connector(id), window, cx);
        }))
    }

    fn stop_signing_in(&mut self, id: Whose, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.connectors.signing_in.remove(&id);
        self.stand_at(Mine::Connector(id), window, cx);
    }

    fn take_connector_away(&self, id: Whose, name: &str, cx: &Context<Self>) -> Stateful<Div> {
        let key = SharedString::from(format!("take-away-{id}"));
        ui::icon_button(key, "x", format!("Remove {name}"), &self.holes, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                cx.stop_propagation();
                let beside = shell.beside(id, cx);
                let its = &mut shell.fields.connectors;
                its.just_added.retain(|new| Whose::from(new.id) != id);
                let connector = id.connector();
                let connectors = &shell.hub.read(cx).index.state.connectors;
                if let Some(connector) = connector.filter(|id| connectors.contains_key(id)) {
                    shell.change(RemoveConnector { connector }, cx);
                }
                match beside {
                    Some(beside) => shell.stand_at(beside, window, cx),
                    None => shell.focus_main(window, cx),
                }
            },
        ))
    }

    fn beside(&self, id: Whose, cx: &App) -> Option<Mine> {
        let shown = self.shown_connectors(cx);
        let github = &shown.github;
        let no_tools = [].as_slice();
        let (yours, tools, has_github) = match self.at {
            At::GitHub => (no_tools, &*github.tools, false),
            At::FoundConnectors => (&*shown.yours, no_tools, false),
            At::AddConnector(_) => (&*shown.yours, &*github.tools, false),
            _ => (&*shown.yours, no_tools, github.is_yours),
        };
        let only_new = matches!(self.at, At::FoundConnectors | At::AddConnector(_));
        let is_here = |it: &&Connector| !only_new || self.is_new(it.id);
        let first = has_github.then_some(Mine::GitHub);
        let yours = yours.iter().chain(tools).filter(is_here);
        let yours = yours.map(|it| Mine::Connector(it.id));
        next_to(&first.into_iter().chain(yours).collect::<Vec<_>>(), id)
    }
}

fn stop(id: Whose) -> SharedString {
    format!("stop-{id}").into()
}

pub(super) fn described(
    host: &str,
    says: Option<SharedString>,
    only_for: Option<&str>,
) -> SharedString {
    let only_for = only_for.map(|name| format!("For {name}"));
    let says = says.map(|says| says.to_string());
    let all = [says, only_for, Some(host.to_owned())];
    all.into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(". ")
        .into()
}

fn next_to(all: &[Mine], gone: Whose) -> Option<Mine> {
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
    use meh_proto::id::ConnectorId;
    use std::prelude::v1::test;

    #[test]
    fn after_one_goes_the_keyboard_is_on_a_row_and_never_on_an_add_button() {
        let [before, gone, after] = [1, 2, 3].map(|at| ConnectorId::made_at(at).into());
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
