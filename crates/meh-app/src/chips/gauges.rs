use crate::{
    logos,
    settings::meters::bar,
    shell::{At, Shell},
    theme::look,
    ui::{self, rows::chevron},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::tabs::Pane;
use meh_client::{
    compose, devices, formatting,
    limits::{self, LOW},
    load, usage,
};
use meh_link::{
    api::devices::DeviceState,
    system_load::{ResourcePressure, SystemLoad},
};
use meh_proto::id::{DeviceId, ProfileId};

struct Gauge {
    name: String,
    about: String,
    percent: Option<f64>,
    says: String,
    is_short: bool,
}

fn gauges_of(load: &SystemLoad, its: &DeviceState) -> [Gauge; 3] {
    let gauge = |what, name: &str, about, percent: u8| Gauge {
        name: name.into(),
        about,
        percent: Some(percent.into()),
        says: format!("{percent}%"),
        is_short: its.is_short_of(what),
    };
    let left = |size: String| format!("{size} left");
    let (memory, disk) = (load.memory.percent_used(), load.disk.percent_used());
    let cores = formatting::count(load.cores.into(), "core");
    [
        gauge(ResourcePressure::Cpu, "CPU", cores, load.cpu_percent),
        gauge(
            ResourcePressure::Memory,
            "Memory",
            left(load.memory_left()),
            memory,
        ),
        gauge(ResourcePressure::Disk, "Disk", left(load.disk_left()), disk),
    ]
}

impl From<limits::Window> for Gauge {
    fn from(window: limits::Window) -> Self {
        Self {
            name: window.name,
            about: window.resets,
            percent: window.left,
            says: window
                .left
                .map_or_else(String::new, |left| format!("{left:.0}% left")),
            is_short: window.left.is_some_and(|left| left < LOW),
        }
    }
}

impl Gauge {
    fn render(self, cx: &App) -> AnyElement {
        let look = look(cx);
        let level = if self.is_short { look.text } else { look.quiet };
        let known = [&self.name, &self.says, &self.about].map(String::as_str);
        let known = known.into_iter().filter(|words| !words.is_empty());
        let label = known.collect::<Vec<_>>().join(", ");
        let words = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_none().child(self.name.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(ui::text::NOTE)
                    .text_color(look.quiet)
                    .child(self.about),
            )
            .child(div().flex_none().child(self.says));
        div()
            .id(SharedString::from(self.name))
            .role(Role::Meter)
            .aria_label(label)
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(words)
            .children(
                self.percent
                    .map(|percent| bar((percent / 100.) as f32, level, cx)),
            )
            .into_any_element()
    }
}

impl Shell {
    pub fn render_device_glance(&self, pane: Pane, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.device(pane, cx)?;
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let name = compose::name(index, id);
        let load = index.loads.get(&id);
        let its = index.device(id);
        let about = match load {
            _ if !its.is_online() => devices::in_a_word(its.is).to_owned(),
            Some(load) => load::agents_running(index, id, load),
            None => String::new(),
        };
        let gauges = load.map(|load| gauges_of(load, &its)).into_iter().flatten();
        let gauges = gauges.map(|gauge| gauge.render(cx)).collect();
        let icon = ui::icon(logos::device(hub, id))
            .size(ui::AGENT)
            .text_color(look(cx).code);
        let head = render_head(icon, name, about, At::Device(id), cx);
        Some(glance(head, gauges))
    }

    pub fn render_profile_glance(
        &self,
        pane: Pane,
        has_choices: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let look = look(cx);
        let id: ProfileId = self.profile(pane, cx)?;
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let profile = index.state.profiles.get(&id)?;
        if let (At::New(Some(project)), Some(on)) =
            (self.at_in(pane), &self.composer_in(pane).start().on)
            && !compose::is_signed_in_at(index, project, id, on)
        {
            return None;
        }
        let now = meh_client::now_ms();
        let past = self.usage_to_pick_by();
        let past = past.as_deref();
        let readings = past.and_then(|past| past.readings.get(&id));
        let limits = limits::limits(index, id, readings.map_or(&[], Vec::as_slice), now);
        if has_choices && limits.windows.is_empty() {
            return None;
        }
        let spent = past.and_then(|past| usage::spent(index, &past.used, id, now));
        let about = limits.windows.is_empty().then_some(limits.about);
        let notes = [limits.pace, spent.map(|spent| format!("{spent}.")), about];
        let notes = notes.into_iter().flatten().map(|note| {
            div()
                .text_size(ui::text::NOTE)
                .line_height(relative(1.45))
                .text_color(look.quiet)
                .child(note)
                .into_any_element()
        });
        let gauges = limits.windows.into_iter().map(Gauge::from);
        let gauges = gauges.map(|gauge| gauge.render(cx));
        let rows = gauges.chain(notes).collect();
        let name = profile.name.clone();
        let head = match has_choices {
            true => ui::label(format!("{name}'s limits"), cx)
                .px(px(9.))
                .pt(px(6.))
                .truncate()
                .into_any_element(),
            false => {
                let account = formatting::account(&index.state, profile.harness, &profile.account);
                let icon = ui::agent(profile.harness, &look);
                render_head(icon, name, account, At::Profile(id), cx)
            }
        };
        Some(glance(head, rows))
    }

    pub fn device(&self, pane: Pane, cx: &App) -> Option<DeviceId> {
        let At::Thread(thread) = self.at_in(pane) else {
            return None;
        };
        let index = &self.hub.read(cx).index;
        let worker = index.threads.get(&thread)?.worker;
        index.state.devices.contains_key(&worker).then_some(worker)
    }
}

fn glance(head: AnyElement, rows: Vec<AnyElement>) -> AnyElement {
    let has_rows = !rows.is_empty();
    let rows = has_rows.then(|| {
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(9.))
            .pt(px(8.))
            .pb(px(9.))
            .children(rows)
    });
    div()
        .flex()
        .flex_col()
        .child(head)
        .children(rows)
        .into_any_element()
}

fn render_head(
    icon: Svg,
    name: String,
    about: String,
    at: At,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let look = look(cx);
    div()
        .id("settings")
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(32.))
        .px(px(8.))
        .rounded(ui::corner::CONTROL)
        .map(|row| ui::pressable_row(row, format!("{name}'s settings"), &look))
        .role(Role::Link)
        .child(icon.flex_none())
        .child(
            div()
                .flex_none()
                .max_w(px(160.))
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(name),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(ui::text::NOTE)
                .text_color(look.quiet)
                .child(about),
        )
        .child(chevron(cx).flex_none())
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.dismiss(window, cx);
            shell.go(at, window, cx);
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::system_load::Capacity;
    use std::prelude::v1::test;

    #[test]
    fn a_bar_and_its_number_say_the_same() {
        let room = |left_bytes, all_bytes| Capacity {
            left_bytes,
            all_bytes,
        };
        let load = SystemLoad {
            cores: 16,
            cpu_percent: 98,
            average: 41.2,
            memory: room(16 << 30, 64 << 30),
            disk: room(395_000_000_000, 1_000_000_000_000),
            most_turns: 16,
        };
        let its = DeviceState {
            short_of: vec![ResourcePressure::Cpu],
            ..DeviceState::default()
        };
        let said = gauges_of(&load, &its).map(|it| (it.about, it.percent, it.says, it.is_short));
        let row = |about: &str, percent, says: &str, is_short| {
            (about.to_owned(), Some(percent), says.to_owned(), is_short)
        };
        assert_eq!(
            said,
            [
                row("16 cores", 98., "98%", true),
                row("16 GB left", 75., "75%", false),
                row("395 GB left", 60., "60%", false),
            ]
        );
    }
}
