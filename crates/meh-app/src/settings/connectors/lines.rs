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
use meh_client::{
    connectors::{self, InAProject, Row as Connector, Shown},
    extensions::icon_of,
};
use meh_link::api::connectors::RemoveConnector;
use meh_link::shared::{Whose, Within};
use meh_proto::id::ProjectId;
use std::{cell::Cell, rc::Rc};

const ROOM_AROUND: Pixels = px(12.);
const SIDES: f32 = 16.;

pub struct Pointed {
    at: Whose,
    focus: FocusHandle,
    is_in_view: Rc<Cell<bool>>,
}

impl Shell {
    pub(super) fn stand_at(&mut self, at: Whose, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn focus_of(&self, it: Whose) -> Option<FocusHandle> {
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
        let yours = shown.yours.iter().map(|it| {
            let buttons = (its.is_signing_in(it.id), self.can_sign_in(it));
            (it.id, buttons, self.can_be_taken_away(it))
        });
        let offers = shown.all_offers().map(|it| (&it.is.name, it.says()));
        let drawn = (yours.collect::<Vec<_>>(), offers.collect::<Vec<_>>());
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
        let changed = it
            .skills
            .changed()
            .filter(|_| !has_other_trouble(&it, problem.as_deref()));
        let act = match (self.can_sign_in(&it), changed) {
            (true, _) => Some(self.sign_in_act(id, cx)),
            (false, changed) => changed.map(|its| self.review_act(&its.first, cx)),
        };
        let take_away = self.can_be_taken_away(&it).then(|| {
            self.take_connector_away(id, &it.name, cx)
                .into_any_element()
        });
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
        let row = row.focus(self.focus_of(id)).opens(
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
            .children(self.brings_into_view(id));
        match problem {
            Some(problem) => row.tooltip(ui::tip(problem, &self.holes)),
            None => row,
        }
    }

    pub(in crate::settings) fn connector_line_of_a_project(
        &self,
        it: InAProject,
        project: ProjectId,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let whose = it.whose;
        let row = connectors::row_of(&self.hub.read(cx).index, whose);
        let standing = row
            .filter(|_| it.is_on)
            .and_then(|row| self.standing(&row, cx));
        let (mark, words) = standing.unzip();
        let described = described(it.leads_to.as_str(), words.clone(), None);
        let within = Within::Project(project);
        let switch = self.switch_within(whose, within, it.name.clone(), it.is_on, cx);
        let entry = Entry {
            mark,
            words,
            act: Some(Act::just(switch)),
            opens: true,
            ..self.entry_of(it, cx)
        };
        let open = cx.listener(move |shell, _, window, cx| {
            shell.go(At::of(whose), window, cx);
        });
        let row = self.connector_row(entry, window, cx);
        let key = SharedString::from(format!("connector-{whose}"));
        row.opens(key, open).render(cx).aria_description(described)
    }

    pub(super) fn line_of_one_to_add(
        &self,
        it: InAProject,
        project: ProjectId,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let whose = it.whose;
        let key = SharedString::from(format!("use-{whose}"));
        let does = format!("Add {}", it.name);
        let add = ui::icon_button(key, "plus", does, &self.holes, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                shell.use_within(whose, Within::Project(project), true, cx);
                shell.go(At::Project(project), window, cx);
            },
        ));
        let entry = Entry {
            act: Some(Act::just(add)),
            ..self.entry_of(it, cx)
        };
        self.connector_row(entry, window, cx).render(cx)
    }

    fn entry_of(&self, it: InAProject, cx: &App) -> Entry {
        let icon = match it.whose {
            Whose::Connector(_) => {
                let icon = self.hub.read(cx).icon(it.site.as_ref());
                emblem(icon, emblem::IN_A_ROW, cx)
            }
            Whose::Extension(id) => {
                let glyph = icon_of(&self.hub.read(cx).index.state, id);
                emblem::tile(&glyph, emblem::IN_A_ROW, cx)
            }
        };
        Entry {
            icon,
            name: it.name.into(),
            from: None,
            leads_to: it.leads_to,
            only_for: None,
            mark: None,
            words: None,
            has_failed: false,
            act: None,
            remove: None,
            opens: false,
        }
    }

    fn icon_of(&self, it: &Connector, cx: &App) -> Div {
        let icon = self.hub.read(cx).icon(it.site.as_ref());
        emblem(icon, emblem::IN_A_ROW, cx)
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
        let spinner = || ui::spinner(&look(cx));
        let problem = its.problems_of(it).into_iter().next();
        Some(match (it.wants_sign_in, problem) {
            _ if let Some(words) = its.how_far_it_is(it.id) => (spinner(), words.into()),
            _ if its.is_busy_with(it.id) || it.is_being_tried => (spinner(), "Checking".into()),
            (Some(_), _) if !it.waits_for_a_sign_in() => return None,
            (Some(why), _) => (needs_you(cx).into_any_element(), why.into()),
            (None, Some(problem)) => {
                let mark = ui::icon("x").text_color(look(cx).failed);
                (mark.into_any_element(), it.briefly(&problem).into())
            }
            (None, None) if let Some(changed) = it.skills.changed() => {
                (needs_you(cx).into_any_element(), changed.words.into())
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
        is_signing_in || it.wants_sign_in.is_some()
    }

    fn can_be_taken_away(&self, it: &Connector) -> bool {
        let its = &self.fields.connectors;
        let waits_or_failed = it.wants_sign_in.is_some() || !its.problems_of(it).is_empty();
        !its.is_busy_with(it.id)
            && !it.is_being_tried
            && (it.was_never_signed_in || (self.is_new(it.id) && waits_or_failed))
    }

    pub(super) fn brings_into_view(&self, it: Whose) -> Option<impl IntoElement> {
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

    pub(in crate::settings) fn sign_in_button(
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
            shell.stand_at(id, window, cx);
        }))
    }

    fn stop_signing_in(&mut self, id: Whose, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_waiting_for(id, cx);
        self.stand_at(id, window, cx);
    }

    pub fn stop_waiting_for(&mut self, id: Whose, cx: &mut Context<Self>) {
        self.fields.connectors.signing_in.remove(&id);
        cx.notify();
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

    fn beside(&self, id: Whose, cx: &App) -> Option<Whose> {
        let shown = self.shown_connectors(cx);
        let only_new = matches!(self.at, At::FoundConnectors | At::AddConnector(_));
        let is_here = |it: &&Connector| !only_new || self.is_new(it.id);
        let yours = shown.yours.iter().filter(is_here).map(|it| it.id);
        next_to(&yours.collect::<Vec<_>>(), id)
    }
}

fn has_other_trouble(it: &Connector, problem: Option<&str>) -> bool {
    it.wants_sign_in.is_some() || it.is_being_tried || problem.is_some()
}

fn stop(id: Whose) -> SharedString {
    format!("stop-{id}").into()
}

fn described(host: &str, says: Option<SharedString>, only_for: Option<&str>) -> SharedString {
    let only_for = only_for.map(str::to_owned);
    let says = says.map(|says| says.to_string());
    let all = [says, only_for, Some(host.to_owned())];
    all.into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(". ")
        .into()
}

fn next_to(all: &[Whose], gone: Whose) -> Option<Whose> {
    let at = all.iter().position(|it| *it == gone)?;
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
        let next = |all: &[Whose]| next_to(all, gone);
        assert_eq!(next(&[before, gone, after]), Some(after));
        assert_eq!(next(&[before, gone]), Some(before));
        assert_eq!(next(&[gone]), None);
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
