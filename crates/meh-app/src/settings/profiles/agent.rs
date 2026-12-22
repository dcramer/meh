use crate::{
    names,
    rows::{Row, section},
    shell::Shell,
    ui::{self, Weight},
    update_ring,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    agents::{self, Act, Behind, OnDevices},
    words,
};
use meh_link::api::updates::{AgentNotAsked, CheckAgent, UpdateAgent, UpdateAgents};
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
        let is_waiting = self.fields.asked_agent == Some(of);
        let button = standing.act.map(|act| {
            let label = match act {
                Act::Check => "Check now",
                Act::Update => "Update now",
            };
            ui::button("agent", label, Weight::Plain, cx)
                .when(is_waiting, |button| button.opacity(0.5))
                .children(names::off(is_waiting))
                .children(ui::working(is_waiting, Weight::Plain, cx))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.bring_agent_up_to_date(of, act, window, cx)
                }))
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

    fn bring_agent_up_to_date(
        &mut self,
        of: Harness,
        act: Act,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx).filter(|_| self.fields.asked_agent.is_none()) else {
            return;
        };
        self.fields.asked_agent = Some(of);
        cx.notify();
        match act {
            Act::Check => self.ask_either(
                link.ask(CheckAgent { agent: of }),
                window,
                cx,
                move |shell, checked, _, cx| {
                    shell.fields.asked_agent = None;
                    if let Err(why) = checked {
                        shell.failed("Couldn't check for updates", &why, cx);
                    }
                },
            ),
            Act::Update => self.ask_either(
                link.ask(UpdateAgent { agent: of }),
                window,
                cx,
                move |shell, updated, _, cx| {
                    shell.fields.asked_agent = None;
                    let not_asked = updated.map(|problems| {
                        let problems = problems.into_iter();
                        let of_one = problems.map(|(device, why)| AgentNotAsked {
                            agent: of,
                            device,
                            why,
                        });
                        of_one.collect()
                    });
                    shell.werent_asked(not_asked, cx);
                },
            ),
        }
    }

    pub(crate) fn update_agents(
        &mut self,
        on: OnDevices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx).filter(|_| !self.fields.asked_agents) else {
            return;
        };
        self.fields.asked_agents = true;
        cx.notify();
        let asked = link.ask(UpdateAgents { on });
        self.ask_either(asked, window, cx, |shell, not_asked, _, cx| {
            shell.fields.asked_agents = false;
            shell.werent_asked(not_asked, cx);
        });
    }

    fn werent_asked(
        &mut self,
        not_asked: Result<Vec<AgentNotAsked>, String>,
        cx: &mut Context<Self>,
    ) {
        let not_asked = match not_asked {
            Ok(not_asked) => not_asked,
            Err(why) => return self.failed("Couldn't update your agents", &why, cx),
        };
        let Some(first) = not_asked.first() else {
            return;
        };
        let hub = self.hub.read(cx);
        let its = not_asked.iter().filter(|its| its.agent == first.agent);
        let names: Vec<_> = its.map(|its| hub.device_name(its.device)).collect();
        let what = format!(
            "Couldn't update {} on {}",
            first.agent.name(),
            words::all(&names)
        );
        self.failed(what, &first.why, cx);
    }
}
