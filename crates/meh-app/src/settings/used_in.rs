use crate::{
    groups::Grouped,
    over::Line,
    rows::{Row, section_with},
    shell::Shell,
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_link::{
    api::settings::Change,
    place,
    shared::{Whose, Within, shares},
};
use meh_proto::id::ProjectId;

const PICK: &str = "used-in";

impl Shell {
    pub(super) fn render_used_in(
        &self,
        whose: Whose,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = &self.hub.read(cx).index.state;
        let used_in = state.used_in(whose)?;
        let (all, chats) = (used_in.projects, used_in.chats);
        let differ = state
            .real_projects()
            .filter(|(id, its)| shares(&its.group, &used_in.group) && used_in.differs_in(**id));
        let differ = by_name(differ.map(|(id, its)| (*id, its.name.clone())).collect());
        let has_groups = !place::groups(state).is_empty();
        let group = whose.connector().filter(|_| has_groups);
        let has_more = !self.projects_as_usual(whose, cx).is_empty();

        let group = group.map(|id| self.group_row(Grouped::Connector(id), cx));
        let chats = self.within_row(whose, Within::Chats, "Chats", chats, cx);
        let projects = self.within_row(whose, Within::Projects, "All projects", all, cx);
        let differ = differ.into_iter();
        let differ = differ.map(|(id, name)| self.differing_row(whose, id, name, all, cx));
        let differ: Vec<_> = differ.collect();
        let rows = group.into_iter().chain([chats, projects]).chain(differ);
        let words = if all {
            "Exclude project"
        } else {
            "Add project"
        };
        let pick = has_more.then(|| {
            ui::button(PICK, words, Weight::Plain, cx)
                .relative()
                .child(self.spots.record(PICK.into()))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.show_projects_as_usual(whose, window, cx);
                }))
        });
        Some(section_with("Used in", div().children(pick), rows))
    }

    pub(super) fn use_within(
        &mut self,
        whose: Whose,
        within: Within,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        self.change(Change::UsedIn { whose, within, on }, cx);
    }

    pub(super) fn switch_within(
        &self,
        whose: Whose,
        within: Within,
        name: String,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = match within {
            Within::Chats => format!("{whose}-in-chats"),
            Within::Projects => format!("{whose}-in-projects"),
            Within::Project(project) => format!("{whose}-in-{project}"),
        };
        ui::switch(SharedString::from(key), name, on, cx).on_click(cx.listener(
            move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.use_within(whose, within, !on, cx);
            },
        ))
    }

    fn within_row(
        &self,
        whose: Whose,
        within: Within,
        name: &'static str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let switch = self.switch_within(whose, within, name.to_owned(), on, cx);
        Row::new(name).control(switch).render(cx)
    }

    fn differing_row(
        &self,
        whose: Whose,
        project: ProjectId,
        name: String,
        all: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let does = match all {
            true => format!("Turn on again in {name}"),
            false => format!("Remove {name}"),
        };
        let key = SharedString::from(format!("as-usual-{project}"));
        let undo = ui::icon_button(key, "x", does, &self.holes, cx).on_click(cx.listener(
            move |shell, _, _, cx| shell.use_within(whose, Within::Project(project), all, cx),
        ));
        Row::new(name)
            .icon("folder", cx)
            .state(if all { "Off" } else { "On" }, cx)
            .control(undo)
            .render(cx)
    }

    fn projects_as_usual(&self, whose: Whose, cx: &App) -> Vec<(ProjectId, String)> {
        let state = &self.hub.read(cx).index.state;
        let Some(used_in) = state.used_in(whose) else {
            return vec![];
        };
        let all = state.real_projects();
        let all =
            all.filter(|(id, its)| shares(&its.group, &used_in.group) && !used_in.differs_in(**id));
        by_name(all.map(|(id, its)| (*id, its.name.clone())).collect())
    }

    fn show_projects_as_usual(
        &mut self,
        whose: Whose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.hub.read(cx).index.state;
        let Some(on) = state.used_in(whose).map(|its| !its.projects) else {
            return;
        };
        let lines = self.projects_as_usual(whose, cx).into_iter();
        let lines = lines.map(|(project, name)| {
            Line::new(name, move |shell, _, cx| {
                shell.use_within(whose, Within::Project(project), on, cx);
            })
        });
        let (at, lines) = (self.spots.menu(PICK), lines.collect());
        self.show_menu_of("projects", at, lines, window, cx);
    }
}

fn by_name(mut all: Vec<(ProjectId, String)>) -> Vec<(ProjectId, String)> {
    all.sort_by_key(|(_, name)| name.to_lowercase());
    all
}
