use super::{Level, Line};
use crate::{
    chart_marks,
    settings::warnings::Tone,
    shell::Shell,
    theme::{look, mix},
    ui,
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub const WIDTH: Pixels = px(304.);
const AGENTS: Pixels = px(44.);
const CPU: Pixels = px(44.);
const CPU_GAP: Pixels = px(4.);
const BAR_HEIGHT: Pixels = px(4.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceStatus {
    Online,
    Offline,
    Updating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceLoad {
    pub running: usize,
    pub most_turns: u32,
    pub cpu_percent: u8,
    pub cpu_short: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRow {
    pub load: Option<DeviceLoad>,
    pub status: DeviceStatus,
    pub warning: Option<Tone>,
    pub is_old: bool,
}

impl Shell {
    pub(super) fn render_device_heading(&self, cx: &App) -> AnyElement {
        let look = look(cx);
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(9.))
            .pt(px(4.))
            .pb(px(4.))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(look.quiet)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .child("Devices"),
            )
            .child(
                div()
                    .flex_none()
                    .w(AGENTS)
                    .whitespace_nowrap()
                    .text_right()
                    .child("Agents"),
            )
            .child(
                div()
                    .flex_none()
                    .w(CPU)
                    .ml(CPU_GAP)
                    .whitespace_nowrap()
                    .child("CPU"),
            )
            .into_any_element()
    }

    pub(super) fn render_device_row(
        &self,
        at: usize,
        line: &Line,
        device: &DeviceRow,
        chosen: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let offline = device.status == DeviceStatus::Offline;
        let icon_color = if offline { look.faint } else { look.quiet };
        let name_color = if offline { look.faint } else { look.text };
        let lead = line.icon.map(|name| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(18.))
                .h(px(22.))
                .child(ui::icon(name).size(px(15.)).text_color(icon_color))
        });
        let warning = device.warning.map(|tone| {
            ui::icon(meh_client::icons::WARNING)
                .size(px(13.))
                .text_color(tone.colour(&look))
                .flex_none()
        });
        let name = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(5.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(name_color)
                    .child(line.title.clone()),
            )
            .children(warning);
        let metrics = match device.status {
            DeviceStatus::Offline => Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .child(
                        ui::icon(meh_client::icons::OFFLINE)
                            .size(px(14.))
                            .text_color(look.faint),
                    )
                    .into_any_element(),
            ),
            DeviceStatus::Updating => Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .child(
                        ui::icon(meh_client::icons::UPDATING)
                            .size(px(14.))
                            .text_color(look.quiet),
                    )
                    .into_any_element(),
            ),
            DeviceStatus::Online => device.load.map(|load| {
                let agents = if load.running == 0 {
                    div()
                        .text_color(look.faint)
                        .child(format!("0/{}", load.most_turns))
                } else {
                    div()
                        .flex()
                        .items_baseline()
                        .justify_end()
                        .child(div().text_color(look.text).child(load.running.to_string()))
                        .child(
                            div()
                                .text_color(look.quiet)
                                .child(format!("/{}", load.most_turns)),
                        )
                };
                let agents = div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .w(AGENTS)
                    .text_size(px(12.))
                    .font_features(ui::even_digits())
                    .child(agents);
                let is_short = load.cpu_short && !device.is_old;
                let fill = if is_short { look.text } else { look.quiet };
                let track = if chosen {
                    mix(look.raise_3, look.text, 0.14)
                } else {
                    look.raise_3
                };
                let share = f32::from(load.cpu_percent) / 100.;
                let cpu = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .w(CPU)
                    .ml(CPU_GAP)
                    .child(
                        div()
                            .w_full()
                            .h(BAR_HEIGHT)
                            .rounded(px(2.))
                            .overflow_hidden()
                            .child(chart_marks::meter_static(share, fill, track, 1)),
                    );
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .when(device.is_old, |row| row.opacity(ui::OLD))
                    .child(agents)
                    .child(cpu)
                    .into_any_element()
            }),
        };
        let run = line.then.clone();
        ui::item(("line", at), chosen, cx)
            .named(line.title.clone())
            .relative()
            .flex_none()
            .min_h(px(34.))
            .when(!line.about.is_empty(), |row| {
                row.aria_description(line.about.clone())
                    .tooltip(ui::tip_in_list(line.about.clone(), &self.holes))
            })
            .children(lead)
            .child(name)
            .children(metrics)
            .on_mouse_move(cx.listener(move |shell, event: &MouseMoveEvent, _, cx| {
                shell.point_at(Level::List, at, event.position.x, cx)
            }))
            .on_hover(cx.listener(move |shell, on: &bool, _, _| {
                if !on {
                    shell.point_away(at);
                }
            }))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if let Some(run) = &run {
                    shell.take(run, window, cx);
                }
            }))
            .into_any_element()
    }

    pub(super) fn render_device_footer(
        &self,
        lines: &[Line],
        above_count: usize,
        has_rows: bool,
        chosen: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = look(cx);
        let actions: Vec<_> = lines
            .iter()
            .enumerate()
            .skip(above_count)
            .filter(|(_, line)| line.can_be_chosen())
            .collect();
        if actions.is_empty() {
            return vec![];
        }
        let mut items = Vec::new();
        if has_rows {
            items.push(
                div()
                    .flex_none()
                    .h(px(1.))
                    .mx(px(4.))
                    .my(px(5.))
                    .bg(look.line)
                    .into_any_element(),
            );
        }
        let buttons = actions.into_iter().enumerate().map(|(pos, (at, line))| {
            let is_chosen = at == chosen;
            let icon_only = pos > 0;
            let icon_color = if is_chosen {
                look.text
            } else if icon_only {
                look.quiet
            } else {
                look.faint
            };
            let text_color = if is_chosen { look.text } else { look.quiet };
            let run = line.then.clone();
            let base = ui::item(("line", at), is_chosen, cx)
                .named(line.title.clone())
                .min_h(px(30.))
                .when(icon_only, |btn| {
                    btn.flex_none()
                        .w(px(30.))
                        .h(px(30.))
                        .px_0()
                        .justify_center()
                        .tooltip(ui::tip_in_list(line.title.clone(), &self.holes))
                })
                .when(!icon_only, |btn| btn.flex_1().min_w_0())
                .children(line.icon.map(|name| {
                    let icon = ui::icon(name).size(px(15.)).text_color(icon_color);
                    if icon_only {
                        icon.into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(18.))
                            .h(px(22.))
                            .child(icon)
                            .into_any_element()
                    }
                }))
                .when(!icon_only, |btn| {
                    btn.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(text_color)
                            .child(line.title.clone()),
                    )
                })
                .on_mouse_move(cx.listener(move |shell, event: &MouseMoveEvent, _, cx| {
                    shell.point_at(Level::List, at, event.position.x, cx)
                }))
                .on_hover(cx.listener(move |shell, on: &bool, _, _| {
                    if !on {
                        shell.point_away(at);
                    }
                }))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    if let Some(run) = &run {
                        shell.take(run, window, cx);
                    }
                }));
            base.into_any_element()
        });
        items.push(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(buttons)
                .into_any_element(),
        );
        items
    }
}

pub(crate) fn join_about(parts: impl IntoIterator<Item = String>) -> String {
    parts
        .into_iter()
        .map(|part| part.trim_end_matches('.').to_owned())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlays::{Line, below, only_likely};
    use std::prelude::v1::test;

    #[test]
    fn tooltip_trims_trailing_periods_and_empty_parts() {
        let about = join_about([
            "atlas".to_owned(),
            "It'll try again within a day.".to_owned(),
            String::new(),
            "2 of 16 agents running".to_owned(),
            "42% CPU".to_owned(),
        ]);
        assert_eq!(
            about,
            "atlas · It'll try again within a day · 2 of 16 agents running · 42% CPU"
        );
    }

    #[test]
    fn offline_devices_stay_in_long_device_lists() {
        let row = |name: &str, status| Line {
            device: Some(DeviceRow {
                load: None,
                status,
                warning: None,
                is_old: false,
            }),
            ..Line::new(name, |_, _, _| {})
        };
        let mut lines = vec![
            row("gateway", DeviceStatus::Online),
            row("laptop", DeviceStatus::Offline),
            row("workstation", DeviceStatus::Online),
        ];
        for i in 0..7 {
            lines.push(row(&format!("node-{i}"), DeviceStatus::Offline));
        }
        let lines = below(
            lines,
            [
                Line::new("All devices", |_, _, _| {}),
                Line::new("Add a device", |_, _, _| {}),
            ],
        );
        let kept = only_likely(lines);
        let titles: Vec<_> = kept.iter().map(|line| line.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "gateway",
                "laptop",
                "workstation",
                "node-0",
                "node-1",
                "",
                "All devices",
                "Add a device",
            ]
        );
    }
}
