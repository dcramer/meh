use crate::{
    rows::{Row, section},
    shell::Shell,
    ui::{self, Weight},
    ui_inspector, update_ring,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::agents::{self, Act, Behind, OnDevices};
use meh_link::api::updates::{CheckAgent, UpdateAgent, UpdateAgents};
use meh_proto::{id::ProfileId, profile::Harness};

impl Shell {
    pub(super) fn agent_mark(
        &self,
        id: ProfileId,
        of: Harness,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let index = &self.hub.read(cx).index;
        let (shows, words) = agents::mark(index, of, meh_client::now_ms())?;
        let ring = update_ring::draw(shows, 0., format!("agent-ring-{id}"), cx);
        let key = SharedString::from(format!("agent-{id}"));
        Some(update_ring::still(ring, key, words, &self.holes))
    }

    pub(super) fn render_agent(&self, of: Harness, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        if index.state.agent_is_off(of) {
            return None;
        }
        let standing = agents::standing(index, of, meh_client::now_ms())?;
        let is_waiting = self.is_bringing(Some(of), cx);
        let button = standing.act.map(|act| {
            let label = match act {
                Act::Check => "Check now",
                Act::Update => "Update now",
            };
            ui::button("agent", label, Weight::Plain, cx)
                .when(is_waiting, |button| button.opacity(0.5))
                .children(ui_inspector::off(is_waiting))
                .children(ui::working(is_waiting, Weight::Plain, cx))
                .on_click(
                    cx.listener(move |shell, _, _, cx| shell.bring_agent_up_to_date(of, act, cx)),
                )
        });
        let head = Row::new(standing.title).detail(standing.checked);
        let head = match button {
            Some(button) => head.control(button),
            None => head,
        };
        let behind = standing.behind.into_iter().map(|its| {
            let Behind {
                name,
                version,
                words,
                went_wrong,
                ..
            } = its;
            let row = Row::new(name).detail(words).refused(went_wrong);
            row.state(version, cx)
        });
        let rows = [head].into_iter().chain(behind);
        Some(section(of.name(), rows.map(|row| row.render(cx))))
    }

    fn bring_agent_up_to_date(&mut self, of: Harness, act: Act, cx: &mut Context<Self>) {
        if self.is_bringing(None, cx) {
            return;
        }
        match act {
            Act::Check => self.does(CheckAgent { agent: of }, cx),
            Act::Update => self.does(UpdateAgent { agent: of }, cx),
        }
    }

    fn is_bringing(&self, only: Option<Harness>, cx: &App) -> bool {
        let is_it = |agent: Harness| only.is_none_or(|only| only == agent);
        self.is_doing(|its: &CheckAgent| is_it(its.agent), cx)
            || self.is_doing(|its: &UpdateAgent| is_it(its.agent), cx)
    }

    pub(crate) fn update_agents(&self, on: OnDevices, cx: &mut Context<Self>) {
        if !self.is_doing(|_: &UpdateAgents| true, cx) {
            self.does(UpdateAgents { on }, cx);
        }
    }
}
