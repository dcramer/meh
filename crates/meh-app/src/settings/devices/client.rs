use super::joined;
use crate::{
    rows::{Head, Row, group, section},
    shell::Shell,
    theme::{button_ground, look},
    ui,
};
use gpui_kit::*;
use meh_client::devices;
use meh_link::{
    api::{Scope, devices::DeviceState, members::TurnScope},
    pairing::DeviceKind,
    shared::Device,
};
use meh_proto::id::DeviceId;

fn words(scope: Scope) -> Option<(&'static str, &'static str)> {
    match scope {
        Scope::Operate => Some((
            "Start and answer threads",
            "Its agents can do what you can, unless they're in a sandbox",
        )),
        Scope::Manage => Some((
            "Manage accounts and skills",
            "Profiles, sign-ins, and which skills are on",
        )),
        Scope::Admin => Some((
            "Change devices and settings",
            "Also connectors and extensions. It can let in others that may do everything",
        )),
        Scope::Read
        | Scope::Work
        | Scope::App
        | Scope::Install
        | Scope::Member
        | Scope::Ticket
        | Scope::Anyone => None,
    }
}

impl Shell {
    pub(super) fn render_client(
        &self,
        id: DeviceId,
        device: &Device,
        its: &DeviceState,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let suspended = self.suspended(id, cx);
        let kind = match device.kind {
            DeviceKind::Script => "Script",
            _ => "Phone",
        };
        let is_known = self.hub.read(cx).index.apps.contains_key(&id) && suspended.is_none();
        let seen = is_known.then(|| devices::seen(its, meh_client::now_ms()));
        let about = joined(&[kind.to_owned(), seen.unwrap_or_default()]);
        let more = ui::more("device", &self.spots, &self.holes, cx)
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("device");
                shell.show_device_menu(id, at, window, cx)
            }));
        let head = Head::new(device.name.clone())
            .below(self.at, &cx.weak_entity(), cx)
            .about(ui::quiet(about, cx))
            .action(more);
        let asks = self.asks_here(cx).into_iter().filter(|it| it.device == id);
        let mut waiting: Vec<_> = asks.map(|it| self.ask_row(it, cx)).collect();
        waiting.extend(suspended.map(|why| self.suspended_row(id, why, cx)));
        let switches = its.switches.iter().filter_map(|(&scope, &on)| {
            let (name, detail) = words(scope)?;
            let switch =
                ui::switch(name, name, on, cx).on_click(cx.listener(move |shell, _, _, cx| {
                    let turned = TurnScope {
                        device: id,
                        scope,
                        on: !on,
                    };
                    shell.change(turned, cx)
                }));
            Some(Row::new(name).detail(detail).control(switch).render(cx))
        });
        let switches: Vec<_> = switches.collect();
        let mut content = vec![head.render()];
        content.extend((!waiting.is_empty()).then(|| group(waiting)));
        content.extend((!switches.is_empty()).then(|| section("What it may do", switches)));
        content
    }
}
