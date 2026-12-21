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
    agents::{self, Act, Behind},
    words,
};
use meh_link::api::updates::{CheckAgent, UpdateAgent};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
};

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
            Act::Update => self.ask_to_update(of, None, window, cx),
        }
    }

    pub(crate) fn update_agent(
        &mut self,
        of: Harness,
        only_on: Option<Vec<DeviceId>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fields.asked_agent = Some(of);
        self.ask_to_update(of, only_on, window, cx);
        cx.notify();
    }

    fn ask_to_update(
        &mut self,
        of: Harness,
        only_on: Option<Vec<DeviceId>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else {
            self.fields.asked_agent = None;
            return;
        };
        let asked = link.ask(UpdateAgent { agent: of, only_on });
        self.ask_either(asked, window, cx, move |shell, updated, _, cx| {
            shell.fields.asked_agent = None;
            let problems = match updated {
                Ok(problems) => problems,
                Err(why) => {
                    return shell.failed(format!("Couldn't update {}", of.name()), &why, cx);
                }
            };
            let hub = shell.hub.read(cx);
            let names: Vec<_> = problems.keys().map(|id| hub.device_name(*id)).collect();
            if let Some(why) = problems.values().next() {
                let what = format!("Couldn't update {} on {}", of.name(), words::all(&names));
                shell.failed(what, why, cx);
            }
        });
    }
}
