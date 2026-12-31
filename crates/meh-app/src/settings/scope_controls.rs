use crate::{
    shell::Shell,
    ui::{self, rows::Row},
};
use gpui_kit::*;
use meh_client::picker::Choice;
use meh_link::{
    api::settings::Change,
    shared::{ProjectScope, ToolOwner},
};
use meh_proto::id::ProjectId;

impl Shell {
    pub(super) fn used_in_row(
        &self,
        whose: ToolOwner,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let select = self.select_where_its_used("used-in", whose, cx)?;
        Some(Row::new("Used in").control(select).render(cx))
    }

    pub(super) fn select_where_its_used(
        &self,
        key: &'static str,
        whose: ToolOwner,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let used_in = self.hub.read(cx).index.state.used_in(whose)?.clone();
        let then =
            move |shell: &mut Self, from, used_in, _: &mut Window, cx: &mut Context<Self>| {
                let change = Change::UseIn {
                    whose,
                    from,
                    used_in,
                };
                shell.change(change, cx);
            };
        Some(self.select_used_in(key, used_in, then, cx))
    }

    pub fn select_used_in(
        &self,
        key: &'static str,
        now: ProjectScope,
        then: impl Fn(&mut Self, ProjectScope, ProjectScope, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let now = Choice::UsedIn(now);
        let words = now.words(&self.hub.read(cx).index);
        let then =
            move |shell: &mut Self, from, to, window: &mut Window, cx: &mut Context<Self>| {
                if let (Choice::UsedIn(from), Choice::UsedIn(to)) = (from, to) {
                    then(shell, from, to, window, cx);
                }
            };
        self.select_from(key, "Used in", words, now, then, cx)
    }

    pub(super) fn use_in_project(
        &mut self,
        whose: ToolOwner,
        project: ProjectId,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        self.change(Change::UseInProject { whose, project, on }, cx);
    }

    pub(super) fn switch_in_project(
        &self,
        whose: ToolOwner,
        project: ProjectId,
        name: String,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = SharedString::from(format!("{whose}-in-{project}"));
        ui::switch(key, name, on, cx).on_click(cx.listener(move |shell, _, _, cx| {
            cx.stop_propagation();
            shell.use_in_project(whose, project, !on, cx);
        }))
    }
}
