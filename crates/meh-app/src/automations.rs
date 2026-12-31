pub mod detail;
pub mod form;
#[cfg(all(test, target_os = "linux"))]
mod tests;

use self::detail::{AutomationDetailView, DetailEvent};
use crate::{
    app_state::AppState,
    settings::page::centred,
    theme::look,
    ui::{
        self, Ring as _, Weight, heading,
        segments::{segment, segments},
    },
    ui_inspector::Named as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{automations, formatting, now_ms};
use meh_link::api::automations::{
    AutomationFinding, AutomationSummary, DismissAutomationFindings, RunAutomation,
    UpdateAutomation, UpdateAutomationPatch,
};
use meh_proto::id::{AutomationId, ThreadId};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlobalTab {
    #[default]
    Inbox,
    Schedules,
}

pub enum AutomationsEvent {
    OpenThread(ThreadId),
    CreateNew,
}

pub struct AutomationsView {
    hub: Entity<AppState>,
    tab: GlobalTab,
    selected: Option<Entity<AutomationDetailView>>,
    detail_watch: Option<Subscription>,
    scroll: ScrollHandle,
    _watching: Vec<Subscription>,
}

impl EventEmitter<AutomationsEvent> for AutomationsView {}

impl AutomationsView {
    pub fn new(hub: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let watching = vec![cx.observe(&hub, |view, _, cx| {
            if let Some(selected) = &view.selected {
                let id = selected.read(cx).automation_id();
                if !view.hub.read(cx).index.automations.contains_key(&id) {
                    view.selected = None;
                }
            }
            cx.notify();
        })];
        Self {
            hub,
            tab: GlobalTab::Inbox,
            selected: None,
            detail_watch: None,
            scroll: ScrollHandle::new(),
            _watching: watching,
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn tab(&self) -> GlobalTab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: GlobalTab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.selected = None;
        self.detail_watch = None;
        cx.notify();
    }

    pub fn select_automation(
        &mut self,
        automation: AutomationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.clone();
        let detail = cx.new(|cx| AutomationDetailView::new(automation, hub, window, cx));
        let sub = cx.subscribe(&detail, |view, _, event: &DetailEvent, cx| match event {
            DetailEvent::OpenThread(tid) => cx.emit(AutomationsEvent::OpenThread(*tid)),
            DetailEvent::Deleted => {
                view.selected = None;
                view.detail_watch = None;
                cx.notify();
            }
        });
        self.detail_watch = Some(sub);
        self.selected = Some(detail);
        cx.notify();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn selected_detail(&self) -> Option<Entity<AutomationDetailView>> {
        self.selected.clone()
    }

    fn dismiss_finding(&mut self, run: meh_proto::id::AutomationRunId, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            hub.does(
                DismissAutomationFindings {
                    runs: vec![run],
                    automation: None,
                },
                cx,
            );
        });
    }

    fn mark_all_reviewed(&mut self, cx: &mut Context<Self>) {
        let runs: Vec<_> = automations::all_findings(&self.hub.read(cx).index)
            .into_iter()
            .map(|f| f.id)
            .collect();
        if runs.is_empty() {
            return;
        }
        self.hub.update(cx, |hub, cx| {
            hub.does(
                DismissAutomationFindings {
                    runs,
                    automation: None,
                },
                cx,
            );
        });
    }

    fn run_now(&mut self, automation: AutomationId, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            hub.does(RunAutomation { automation }, cx);
        });
    }

    fn set_enabled(&mut self, automation: AutomationId, enabled: bool, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            hub.does(
                UpdateAutomation {
                    automation,
                    patch: UpdateAutomationPatch {
                        enabled: Some(enabled),
                        ..UpdateAutomationPatch::default()
                    },
                },
                cx,
            );
        });
    }

    fn render_header(
        &self,
        inbox_count: usize,
        schedules_count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = self.tab;
        let tabs = [
            (GlobalTab::Inbox, format!("Inbox ({inbox_count})")),
            (
                GlobalTab::Schedules,
                format!("Schedules ({schedules_count})"),
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(idx, (which, label))| {
            segment(("auto-global-tab", idx), label, tab == which, cx).on_click(cx.listener(
                move |view, _, _, cx| {
                    view.set_tab(which, cx);
                },
            ))
        });

        let new_btn = ui::button_named(
            "auto-global-new",
            "New automation",
            "+ New",
            Weight::Plain,
            cx,
        )
        .h(px(28.))
        .text_size(ui::text::LABEL)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(AutomationsEvent::CreateNew)));

        let mark_all = (self.tab == GlobalTab::Inbox && inbox_count > 0).then(|| {
            ui::button_named(
                "auto-mark-all-reviewed",
                "Mark all reviewed",
                "Mark all reviewed",
                Weight::Quiet,
                cx,
            )
            .h(px(28.))
            .text_size(ui::text::NOTE)
            .text_color(look(cx).quiet)
            .on_click(cx.listener(|view, _, _, cx| view.mark_all_reviewed(cx)))
        });

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .h(px(76.))
            .pt(px(20.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(heading("Automations"))
                    .child(segments(tabs, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(mark_all)
                    .child(new_btn),
            )
            .into_any_element()
    }

    fn render_inbox(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = now_ms();
        let findings: Vec<(AutomationFinding, String)> = {
            let index = &self.hub.read(cx).index;
            automations::all_findings(index)
                .into_iter()
                .map(|f| (f.clone(), automations::owner_name(index, f.owner)))
                .collect()
        };
        if findings.is_empty() {
            return vec![
                div()
                    .py(px(40.))
                    .flex()
                    .justify_center()
                    .child(ui::quiet("Nothing to review.", cx))
                    .into_any_element(),
            ];
        }
        findings
            .into_iter()
            .enumerate()
            .map(|(idx, (finding, owner))| self.render_finding_card(idx, finding, owner, now, cx))
            .collect()
    }

    fn render_finding_card(
        &self,
        idx: usize,
        finding: AutomationFinding,
        owner: String,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let is_err = finding.status.is_failure()
            || finding.status == meh_link::api::automations::RunStatus::SkippedDrift;
        let dot_color = if is_err { look.failed } else { look.news };
        let when = formatting::age(automations::finding_timestamp_ms(&finding), now);
        let body = automations::finding_body(&finding);
        let run_id = finding.id;
        let auto_id = finding.automation_id;
        let thread_id = finding.thread_id;

        div()
            .id(("auto-inbox-card", idx))
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(14.))
            .py(px(11.))
            .rounded(ui::corner::CARD)
            .bg(look.panel)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .gap(px(7.))
                            .child(div().size(px(7.)).rounded_full().bg(dot_color).flex_none())
                            .child(
                                div()
                                    .text_size(ui::text::NOTE)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(look.text)
                                    .child(owner),
                            )
                            .child(
                                div()
                                    .text_size(ui::text::NOTE)
                                    .text_color(look.quiet)
                                    .truncate()
                                    .child(format!("· {}", finding.automation_name)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(ui::text::NOTE)
                            .text_color(look.quiet)
                            .child(when),
                    ),
            )
            .child(
                div()
                    .text_size(ui::text::LABEL)
                    .line_height(px(19.))
                    .text_color(look.text)
                    .child(body),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pt(px(2.))
                    .when_some(thread_id, |acts, tid| {
                        acts.child(
                            ui::button_named(
                                ("auto-inbox-open", idx),
                                format!("Open run {}", finding.automation_name),
                                "Open run ›",
                                Weight::Plain,
                                cx,
                            )
                            .h(px(26.))
                            .text_size(ui::text::NOTE)
                            .on_click(cx.listener(
                                move |_, _, _, cx| {
                                    cx.emit(AutomationsEvent::OpenThread(tid));
                                },
                            )),
                        )
                    })
                    .child(
                        ui::button_named(
                            ("auto-inbox-edit", idx),
                            format!("Edit {}", finding.automation_name),
                            "Edit",
                            Weight::Quiet,
                            cx,
                        )
                        .h(px(26.))
                        .text_size(ui::text::NOTE)
                        .text_color(look.quiet)
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.select_automation(auto_id, window, cx);
                            },
                        )),
                    )
                    .child(
                        ui::button_named(
                            ("auto-inbox-dismiss", idx),
                            format!("Dismiss {}", finding.automation_name),
                            "Dismiss",
                            Weight::Quiet,
                            cx,
                        )
                        .h(px(26.))
                        .text_size(ui::text::NOTE)
                        .text_color(look.quiet)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.dismiss_finding(run_id, cx);
                        })),
                    ),
            )
            .into_any_element()
    }

    fn render_schedules(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = now_ms();
        type ScheduleRow = (AutomationSummary, String, String);
        let (attention, active, paused): (Vec<ScheduleRow>, Vec<ScheduleRow>, Vec<ScheduleRow>) = {
            let index = &self.hub.read(cx).index;
            let grouped = automations::all_grouped(index);
            let map_item = |a: &AutomationSummary| {
                let owner = automations::owner_name(index, a.owner);
                let profile = automations::format_profile_label(
                    index,
                    a.profile,
                    a.model.as_deref(),
                    a.effort.as_deref(),
                );
                let device = automations::format_device_label(index, &a.on);
                let sub = format!(
                    "{} · {profile} · {device}",
                    automations::describe_cadence(&a.schedule, &a.timezone)
                );
                (a.clone(), owner, sub)
            };
            (
                grouped.needs_attention.into_iter().map(map_item).collect(),
                grouped.active.into_iter().map(map_item).collect(),
                grouped.paused.into_iter().map(map_item).collect(),
            )
        };

        if attention.is_empty() && active.is_empty() && paused.is_empty() {
            return vec![
                div()
                    .py(px(40.))
                    .flex()
                    .justify_center()
                    .child(ui::quiet("No automations scheduled yet.", cx))
                    .into_any_element(),
            ];
        }

        let mut sections = vec![];
        let mut add_group =
            |title: &'static str, items: Vec<(AutomationSummary, String, String)>, prefix: u64| {
                if items.is_empty() {
                    return;
                }
                let cards: Vec<AnyElement> = items
                    .into_iter()
                    .enumerate()
                    .map(|(i, (summary, owner, sub))| {
                        self.render_schedule_card(
                            prefix * 1000 + i as u64,
                            summary,
                            owner,
                            sub,
                            now,
                            cx,
                        )
                    })
                    .collect();
                sections.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(ui::label(title, cx))
                        .children(cards)
                        .into_any_element(),
                );
            };
        add_group("Needs attention", attention, 1);
        add_group("Active", active, 2);
        add_group("Paused", paused, 3);
        sections
    }

    fn render_schedule_card(
        &self,
        key: u64,
        summary: AutomationSummary,
        owner: String,
        subtitle: String,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let attention = automations::needs_attention(&summary);
        let dot_color = if attention {
            look.failed
        } else if summary.enabled {
            look.added
        } else {
            look.faint
        };
        let right_label = if summary.enabled {
            automations::format_next_run(summary.next_run_ms, now, &summary.timezone)
                .unwrap_or_else(|| "Active".to_owned())
        } else if let Some(reason) = summary.paused_reason {
            automations::describe_paused_reason(reason, summary.paused_error.as_deref())
        } else {
            "Paused".to_owned()
        };
        let auto_id = summary.id;
        let enabled = summary.enabled;
        let name = summary.name.clone();

        div()
            .id(("auto-sched-card", key))
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(14.))
            .py(px(11.))
            .rounded(ui::corner::CARD)
            .bg(look.panel)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .gap(px(7.))
                            .child(div().size(px(7.)).rounded_full().bg(dot_color).flex_none())
                            .child(
                                div()
                                    .text_size(ui::text::LABEL)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(look.text)
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(ui::text::NOTE)
                                    .text_color(look.quiet)
                                    .flex_none()
                                    .child(format!("· {owner}")),
                            ),
                    )
                    .child(
                        div()
                            .text_size(ui::text::NOTE)
                            .text_color(if attention { look.failed } else { look.quiet })
                            .flex_none()
                            .child(right_label),
                    ),
            )
            .child(
                div()
                    .text_size(ui::text::NOTE)
                    .text_color(look.quiet)
                    .truncate()
                    .child(subtitle),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pt(px(2.))
                    .when(attention, |acts| {
                        acts.child(
                            ui::button_named(
                                ("auto-sched-fix", key),
                                format!("Fix & Resume {name}"),
                                "Fix & Resume",
                                Weight::Main,
                                cx,
                            )
                            .h(px(26.))
                            .text_size(ui::text::NOTE)
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    view.select_automation(auto_id, window, cx);
                                },
                            )),
                        )
                    })
                    .when(!attention, |acts| {
                        acts.child(
                            ui::button_named(
                                ("auto-sched-run", key),
                                format!("Run now {name}"),
                                "Run now",
                                Weight::Plain,
                                cx,
                            )
                            .h(px(26.))
                            .text_size(ui::text::NOTE)
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.run_now(auto_id, cx);
                                },
                            )),
                        )
                        .child(
                            ui::button_named(
                                ("auto-sched-pause", key),
                                if enabled {
                                    format!("Pause {name}")
                                } else {
                                    format!("Resume {name}")
                                },
                                if enabled { "Pause" } else { "Resume" },
                                Weight::Quiet,
                                cx,
                            )
                            .h(px(26.))
                            .text_size(ui::text::NOTE)
                            .text_color(look.quiet)
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.set_enabled(auto_id, !enabled, cx);
                                },
                            )),
                        )
                    })
                    .child(
                        ui::button_named(
                            ("auto-sched-edit", key),
                            format!("Edit {name}"),
                            "Edit & History",
                            Weight::Quiet,
                            cx,
                        )
                        .h(px(26.))
                        .text_size(ui::text::NOTE)
                        .text_color(look.quiet)
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.select_automation(auto_id, window, cx);
                            },
                        )),
                    ),
            )
            .into_any_element()
    }
}

impl Render for AutomationsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let (inbox_count, schedules_count, is_enabled) = {
            let index = &self.hub.read(cx).index;
            let enabled = automations::is_enabled(index);
            let findings = automations::all_findings(index).len();
            let grouped = automations::all_grouped(index).total();
            (findings, grouped, enabled)
        };

        if !is_enabled {
            let content = centred(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .pt(px(20.))
                    .child(heading("Automations"))
                    .child(ui::quiet(
                        "Automations are turned off. Turn them on in Settings → Advanced.",
                        cx,
                    )),
            );
            return div().size_full().child(content).into_any_element();
        }

        if let Some(detail) = &self.selected {
            let id = detail.read(cx).automation_id();
            let title = self
                .hub
                .read(cx)
                .index
                .automations
                .get(&id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "Automation".to_owned());
            let back = div()
                .id("auto-detail-back")
                .role(Role::Button)
                .named("Back to automations")
                .tab_index(0)
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .text_size(ui::text::LABEL)
                .text_color(look.quiet)
                .hover(move |s| s.text_color(look.text))
                .ring(look.focus)
                .child(
                    ui::icon("chevron-left")
                        .size(px(14.))
                        .text_color(look.quiet),
                )
                .child("Automations")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.selected = None;
                    cx.notify();
                }));
            let content = centred(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .pb(px(32.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .pt(px(20.))
                            .child(back)
                            .child(heading(title)),
                    )
                    .child(detail.clone()),
            );
            return ui::vertical_scroll("automations-detail-scroll", &self.scroll, content)
                .size_full()
                .into_any_element();
        }

        let mut parts = vec![self.render_header(inbox_count, schedules_count, cx)];
        match self.tab {
            GlobalTab::Inbox => parts.extend(self.render_inbox(cx)),
            GlobalTab::Schedules => parts.extend(self.render_schedules(cx)),
        }
        let content = centred(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .pb(px(32.))
                .children(parts),
        );
        ui::vertical_scroll("automations-scroll", &self.scroll, content)
            .size_full()
            .into_any_element()
    }
}
