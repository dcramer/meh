use super::joined;
use crate::{
    shell::Shell,
    ui::{
        self,
        rows::{Head, Row, group, section},
    },
    ui_inspector,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::devices;
use meh_link::{
    api::{devices::DeviceState, members::TurnScope},
    release::{self, BuildNumber},
    shared::Device,
};
use meh_proto::id::DeviceId;

impl Shell {
    pub(super) fn render_client(
        &self,
        id: DeviceId,
        device: &Device,
        its: &DeviceState,
        more: Option<Stateful<Div>>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let is_own = id == hub.device;
        let can_edit_scopes = devices::can_change_scopes(&hub.index, hub.device, id);
        let suspended = self.suspended(id, cx);
        let kind = devices::client_kind_label(device.kind);
        let is_known = hub.index.apps.contains_key(&id) && suspended.is_none();
        let seen = is_known.then(|| devices::seen(its, meh_client::now_ms()));
        let about = if is_own {
            "This app".to_owned()
        } else {
            joined(&[kind.to_owned(), seen.unwrap_or_default()])
        };
        let app_info = hub.index.apps.get(&id).cloned();
        let client_switches = devices::client_switches(&hub.index, id);
        let head = Head::new(device.name.clone())
            .below(self.at, &cx.weak_entity(), cx)
            .about(ui::quiet(about, cx));
        let head = match more {
            Some(more) => head.action(more),
            None => head,
        };
        let asks = self.asks_here(cx).into_iter().filter(|it| it.device == id);
        let mut waiting: Vec<_> = asks.map(|it| self.ask_row(it, cx)).collect();
        waiting.extend(suspended.map(|why| self.suspended_row(id, why, cx)));
        let switches: Vec<_> = client_switches
            .into_iter()
            .map(|item| {
                let switch = ui::switch(item.title, item.title, item.on, cx)
                    .when(!can_edit_scopes, |switch| {
                        switch
                            .opacity(0.5)
                            .cursor_default()
                            .children(ui_inspector::off(true))
                    })
                    .when(can_edit_scopes, |switch| {
                        switch.on_click(cx.listener(move |shell, _, _, cx| {
                            let turned = TurnScope {
                                device: id,
                                scope: item.scope,
                                on: !item.on,
                            };
                            shell.change(turned, cx)
                        }))
                    });
                Row::new(item.title)
                    .detail(item.detail)
                    .control(switch)
                    .render(cx)
            })
            .collect();
        let mut details = vec![];
        let system = app_info
            .as_ref()
            .map(|info| info.system.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| is_own.then_some(std::env::consts::OS));
        if let Some(system) = system {
            details.push(
                Row::new("System")
                    .state(devices::system_name(system).to_owned(), cx)
                    .render(cx),
            );
        }
        let (release, build) = match (is_own, app_info.as_ref()) {
            (true, _) => (release::VERSION, Some(BuildNumber::own())),
            (false, Some(info)) => (info.release.as_str(), info.number),
            (false, None) => ("", None),
        };
        if !release.is_empty() {
            details.push(
                Row::new("Version")
                    .state(release::title_and_build(release, build), cx)
                    .render(cx),
            );
        }
        let mut content = vec![head.render()];
        content.extend((!waiting.is_empty()).then(|| group(waiting)));
        if !switches.is_empty() {
            let section = section("Permissions", switches);
            if is_own {
                content.push(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(section)
                        .child(ui::quiet("Change these permissions on another device.", cx))
                        .into_any_element(),
                );
            } else {
                content.push(section);
            }
        }
        content.extend((!details.is_empty()).then(|| section("Details", details)));
        content
    }
}
