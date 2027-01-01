use super::form::{AutomationForm, FormChanged};
use crate::{
    app_state::AppState,
    cards::CardEvent,
    panel::layout,
    theme::look,
    ui::{self, Unavailable as _, Weight},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    automations, formatting, now_ms,
    query::{LiveQuery, Shows},
};
use meh_link::api::automations::{
    AutomationDetail, AutomationRun, AutomationRunsPage, DeleteAutomation, GetAutomation,
    ListAutomationRuns, RunAutomation, RunStatus, UpdateAutomation, UpdateAutomationPatch,
};
use meh_proto::id::{AutomationId, AutomationRunId, ThreadId};
use std::sync::Arc;

const RUNS_PAGE_LIMIT: usize = 20;

pub enum DetailEvent {
    OpenThread(ThreadId),
    Deleted,
}

pub struct AutomationDetailView {
    hub: Entity<AppState>,
    automation: AutomationId,
    detail_query: LiveQuery<GetAutomation>,
    runs_query: LiveQuery<ListAutomationRuns>,
    include_quiet: bool,
    extra_runs: Vec<AutomationRun>,
    extra_has_more: Option<bool>,
    loading_more: bool,
    runs_gen: usize,
    form: Option<Entity<AutomationForm>>,
    loaded_rev: Option<u64>,
    saving: bool,
    running: bool,
    confirm_delete: bool,
    trouble: Option<String>,
    _watching: Vec<Subscription>,
}

impl EventEmitter<DetailEvent> for AutomationDetailView {}
impl EventEmitter<CardEvent> for AutomationDetailView {}

impl AutomationDetailView {
    pub fn new(
        automation: AutomationId,
        hub: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (detail_query, runs_query) = {
            let board = &hub.read(cx).board;
            let detail = board.shows(GetAutomation { automation });
            let runs = board.shows(ListAutomationRuns {
                automation,
                include_quiet: false,
                before: None,
                limit: Some(RUNS_PAGE_LIMIT),
            });
            (detail, runs)
        };
        let watching = vec![cx.observe_in(&hub, window, |view, _, window, cx| {
            view.sync_form(window, cx);
            cx.notify();
        })];
        let mut view = Self {
            hub,
            automation,
            detail_query,
            runs_query,
            include_quiet: false,
            extra_runs: vec![],
            extra_has_more: None,
            loading_more: false,
            runs_gen: 0,
            form: None,
            loaded_rev: None,
            saving: false,
            running: false,
            confirm_delete: false,
            trouble: None,
            _watching: watching,
        };
        view.sync_form(window, cx);
        view
    }

    pub fn automation_id(&self) -> AutomationId {
        self.automation
    }

    pub fn shown(&mut self) {
        self.detail_query.asks_again();
        self.runs_query.asks_again();
    }

    pub fn hidden(&mut self) {}

    pub fn has_unsaved_edits(&self, cx: &App) -> bool {
        self.current_detail().is_some_and(|detail| {
            let form = self.form.as_ref();
            form.is_some_and(|form| form.read(cx).is_dirty(&detail.definition))
        })
    }

    pub fn asks_again(&self) {
        self.detail_query.asks_again();
        self.runs_query.asks_again();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn form(&self) -> Option<Entity<AutomationForm>> {
        self.form.clone()
    }

    fn current_detail(&self) -> Option<Arc<AutomationDetail>> {
        match self.detail_query.now() {
            Shows::Here { answer, .. } => Some(answer),
            _ => None,
        }
    }

    fn sync_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = self.current_detail() else {
            return;
        };
        let rev = detail.definition_rev;
        if self.loaded_rev == Some(rev) && self.form.is_some() {
            return;
        }
        let is_dirty = self
            .form
            .as_ref()
            .is_some_and(|form| form.read(cx).is_dirty(&detail.definition));
        if is_dirty && self.loaded_rev.is_some() {
            return;
        }
        self.loaded_rev = Some(rev);
        if let Some(form) = &self.form {
            form.update(cx, |f, cx| f.sync_from_detail(&detail, window, cx));
        } else {
            let hub = self.hub.clone();
            let form = cx.new(|cx| AutomationForm::for_edit(&detail, hub, window, cx));
            let sub = cx.subscribe(&form, |view, _, _: &FormChanged, cx| {
                view.trouble = None;
                cx.notify();
            });
            self._watching.push(sub);
            self.form = Some(form);
        }
    }

    fn toggle_quiet(&mut self, cx: &mut Context<Self>) {
        self.include_quiet = !self.include_quiet;
        self.runs_gen = self.runs_gen.wrapping_add(1);
        self.extra_runs.clear();
        self.extra_has_more = None;
        self.loading_more = false;
        self.runs_query.turns_to(ListAutomationRuns {
            automation: self.automation,
            include_quiet: self.include_quiet,
            before: None,
            limit: Some(RUNS_PAGE_LIMIT),
        });
        cx.notify();
    }

    fn load_more_runs(&mut self, before: AutomationRunId, cx: &mut Context<Self>) {
        if self.loading_more {
            return;
        }
        let Some(link) = self.hub.read(cx).link.clone() else {
            return;
        };
        self.loading_more = true;
        let asked = ListAutomationRuns {
            automation: self.automation,
            include_quiet: self.include_quiet,
            before: Some(before),
            limit: Some(RUNS_PAGE_LIMIT),
        };
        let runs_epoch = self.runs_gen;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let res = link.ask(asked).await;
            let _ = view.update(cx, |view, cx| {
                if view.runs_gen != runs_epoch {
                    return;
                }
                view.loading_more = false;
                match res {
                    Ok(page) => {
                        view.extra_runs.extend(page.runs);
                        view.extra_has_more = Some(page.has_more);
                    }
                    Err(err) => {
                        view.trouble = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = self.current_detail() else {
            return;
        };
        let Some(form) = self.form.clone() else {
            return;
        };
        let submitted_draft = form.read(cx).draft().clone();
        let patch = match form.read(cx).to_update_patch(&detail.definition) {
            Ok(Some(patch)) => patch,
            Ok(None) => return,
            Err(why) => {
                self.trouble = Some(why);
                cx.notify();
                return;
            }
        };
        self.saving = true;
        self.trouble = None;
        cx.notify();
        let doing = self.hub.update(cx, |hub, cx| {
            hub.does(
                UpdateAutomation {
                    automation: self.automation,
                    patch,
                },
                cx,
            )
        });
        cx.spawn_in(window, async move |view, cx| {
            let ended = doing.ended().await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.saving = false;
                match ended {
                    Some(Ok(updated)) => {
                        view.loaded_rev = Some(updated.definition_rev);
                        if let Some(form) = &view.form
                            && form.read(cx).draft() == &submitted_draft
                        {
                            form.update(cx, |f, cx| f.sync_from_detail(&updated, window, cx));
                        }
                        view.detail_query.asks_again();
                    }
                    Some(Err(err)) => {
                        view.trouble = Some(err.words());
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_pause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = self.current_detail() else {
            return;
        };
        let next_enabled = !detail.definition.enabled;
        let patch = UpdateAutomationPatch {
            enabled: Some(next_enabled),
            ..UpdateAutomationPatch::default()
        };
        self.saving = true;
        self.trouble = None;
        cx.notify();
        let doing = self.hub.update(cx, |hub, cx| {
            hub.does(
                UpdateAutomation {
                    automation: self.automation,
                    patch,
                },
                cx,
            )
        });
        cx.spawn_in(window, async move |view, cx| {
            let ended = doing.ended().await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.saving = false;
                match ended {
                    Some(Ok(updated)) => {
                        view.loaded_rev = Some(updated.definition_rev);
                        let is_dirty = view
                            .form
                            .as_ref()
                            .is_some_and(|f| f.read(cx).is_dirty(&detail.definition));
                        if !is_dirty && let Some(form) = &view.form {
                            form.update(cx, |f, cx| f.sync_from_detail(&updated, window, cx));
                        }
                    }
                    Some(Err(err)) => view.trouble = Some(err.words()),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn run_now(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.running = true;
        self.trouble = None;
        cx.notify();
        let doing = self.hub.update(cx, |hub, cx| {
            hub.does(
                RunAutomation {
                    automation: self.automation,
                },
                cx,
            )
        });
        cx.spawn(async move |view, cx| {
            let ended = doing.ended().await;
            let _ = view.update(cx, |view, cx| {
                view.running = false;
                match ended {
                    Some(Ok(_)) => {
                        view.runs_gen = view.runs_gen.wrapping_add(1);
                        view.loading_more = false;
                        view.extra_runs.clear();
                        view.extra_has_more = None;
                        view.runs_query.asks_again();
                        view.detail_query.asks_again();
                    }
                    Some(Err(err)) => view.trouble = Some(err.words()),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn delete_automation(&mut self, cx: &mut Context<Self>) {
        self.confirm_delete = false;
        self.trouble = None;
        let automation = self.automation;
        let doing = self
            .hub
            .update(cx, |hub, cx| hub.does(DeleteAutomation { automation }, cx));
        cx.spawn(async move |view, cx| {
            let ended = doing.ended().await;
            let _ = view.update(cx, |view, cx| match ended {
                Some(Ok(_)) => {
                    cx.emit(DetailEvent::Deleted);
                    cx.emit(CardEvent::CloseAutomation(automation));
                }
                Some(Err(err)) => {
                    view.trouble = Some(err.words());
                    cx.notify();
                }
                None => {}
            });
        })
        .detach();
    }

    fn render_status_bar(&self, detail: &AutomationDetail, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let d = &detail.definition;
        let summary = self
            .hub
            .read(cx)
            .index
            .automations
            .get(&self.automation)
            .cloned();
        let attention = summary.as_ref().is_some_and(automations::needs_attention);
        let dot_color = if attention {
            look.failed
        } else if d.enabled {
            look.added
        } else {
            look.faint
        };
        let status_text = if d.enabled {
            automations::format_next_run(detail.next_run_ms, now_ms(), &d.envelope.timezone)
                .map(|t| format!("Next run {t}"))
                .unwrap_or_else(|| "Active".to_owned())
        } else if let Some(reason) = d.paused_reason {
            automations::describe_paused_reason(reason, d.paused_error.as_deref())
        } else {
            "Paused".to_owned()
        };

        let is_dirty = self
            .form
            .as_ref()
            .is_some_and(|f| f.read(cx).is_dirty(&detail.definition));
        let pause_label = if d.enabled { "Pause" } else { "Resume" };

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(div().size(px(7.)).rounded_full().bg(dot_color).flex_none())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(ui::text::NOTE)
                            .text_color(if attention { look.failed } else { look.quiet })
                            .child(status_text),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        ui::button_named("auto-run-now", "Run now", "Run now", Weight::Plain, cx)
                            .h(px(28.))
                            .text_size(ui::text::LABEL)
                            .unavailable(self.running, Weight::Plain, cx)
                            .children(ui::working(self.running, cx))
                            .on_click(cx.listener(|view, _, _, cx| view.run_now(cx))),
                    )
                    .child(
                        ui::button_named(
                            "auto-toggle-pause",
                            pause_label,
                            pause_label,
                            Weight::Plain,
                            cx,
                        )
                        .h(px(28.))
                        .text_size(ui::text::LABEL)
                        .on_click(cx.listener(|view, _, window, cx| view.toggle_pause(window, cx))),
                    )
                    .when(is_dirty, |row| {
                        row.child(
                            ui::button_named("auto-save", "Save", "Save", Weight::Main, cx)
                                .h(px(28.))
                                .text_size(ui::text::LABEL)
                                .unavailable(self.saving, Weight::Main, cx)
                                .children(ui::working(self.saving, cx))
                                .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                        )
                    })
                    .child(div().flex_1())
                    .when(self.confirm_delete, |row| {
                        row.child(
                            ui::button_named(
                                "auto-delete-cancel",
                                "Cancel delete",
                                "Cancel",
                                Weight::Quiet,
                                cx,
                            )
                            .h(px(28.))
                            .text_size(ui::text::NOTE)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.confirm_delete = false;
                                cx.notify();
                            })),
                        )
                        .child(
                            ui::button_named(
                                "auto-delete-confirm",
                                "Confirm delete",
                                "Delete?",
                                Weight::Plain,
                                cx,
                            )
                            .h(px(28.))
                            .text_size(ui::text::NOTE)
                            .text_color(look.failed)
                            .on_click(cx.listener(|view, _, _, cx| view.delete_automation(cx))),
                        )
                    })
                    .when(!self.confirm_delete, |row| {
                        row.child(
                            ui::button_named("auto-delete", "Delete", "Delete", Weight::Quiet, cx)
                                .h(px(28.))
                                .text_size(ui::text::NOTE)
                                .text_color(look.failed)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.confirm_delete = true;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_run_history(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let now = now_ms();
        let (first_runs, first_has_more, loading, error) = match self.runs_query.now() {
            Shows::Here { answer, .. } => {
                let AutomationRunsPage { runs, has_more } = (*answer).clone();
                (runs, has_more, false, None)
            }
            Shows::Not { why } => (vec![], false, false, Some(why)),
            Shows::NotYet { is_slow } | Shows::Before { is_slow, .. } => {
                (vec![], false, is_slow, None)
            }
        };

        let mut all_runs = first_runs;
        for extra in &self.extra_runs {
            if !all_runs.iter().any(|r| r.id == extra.id) {
                all_runs.push(extra.clone());
            }
        }
        let has_more = self.extra_has_more.unwrap_or(first_has_more);
        let last_id = all_runs.last().map(|r| r.id);

        let toggle_label = if self.include_quiet {
            "Hide quiet"
        } else {
            "Show quiet"
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(ui::label("Run history", cx))
            .child(
                ui::button_named(
                    "auto-show-quiet",
                    toggle_label,
                    toggle_label,
                    Weight::Quiet,
                    cx,
                )
                .h(px(24.))
                .px(px(8.))
                .text_size(ui::text::NOTE)
                .text_color(look.quiet)
                .on_click(cx.listener(|view, _, _, cx| view.toggle_quiet(cx))),
            );

        let body: Vec<AnyElement> = if let Some(err) = error {
            vec![ui::quiet(err, cx).into_any_element()]
        } else if loading && all_runs.is_empty() {
            vec![ui::quiet("Loading runs…", cx).into_any_element()]
        } else if all_runs.is_empty() {
            let msg = if self.include_quiet {
                "No runs yet."
            } else {
                "No notable runs yet."
            };
            vec![ui::quiet(msg, cx).into_any_element()]
        } else {
            all_runs
                .into_iter()
                .enumerate()
                .map(|(idx, run)| self.render_run_row(idx, run, now, cx))
                .collect()
        };

        let load_more = has_more.then(|| {
            last_id.map(|before| {
                ui::button_named(
                    "auto-load-more-runs",
                    "Load older runs",
                    "Load older runs",
                    Weight::Plain,
                    cx,
                )
                .h(px(28.))
                .text_size(ui::text::NOTE)
                .unavailable(self.loading_more, Weight::Plain, cx)
                .children(ui::working(self.loading_more, cx))
                .on_click(cx.listener(move |view, _, _, cx| view.load_more_runs(before, cx)))
                .into_any_element()
            })
        });

        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .pt(px(8.))
            .child(header)
            .child(div().flex().flex_col().gap(px(4.)).children(body))
            .children(load_more.flatten())
            .into_any_element()
    }

    fn render_run_row(
        &self,
        idx: usize,
        run: AutomationRun,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let status_label = automations::describe_run_status(run.status);
        let dot_color = match run.status {
            RunStatus::Reported => look.news,
            RunStatus::Failed
            | RunStatus::TimedOut
            | RunStatus::NoReport
            | RunStatus::SkippedDrift => look.failed,
            RunStatus::Running | RunStatus::Starting => look.needs_you,
            _ => look.faint,
        };
        let ts = run
            .finished_at_ms
            .or(run.started_at_ms)
            .unwrap_or(run.scheduled_for_ms);
        let when = formatting::age(ts, now);
        let text = run
            .summary
            .as_deref()
            .or(run.error.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let thread_id = run.thread_id;

        div()
            .id(("auto-run-row", idx))
            .when(thread_id.is_some(), |row| {
                ui::pressable_row(row, format!("Open run: {status_label} {when}"), &look)
            })
            .flex()
            .flex_col()
            .gap(px(3.))
            .px(px(10.))
            .py(px(8.))
            .rounded(ui::corner::CARD)
            .bg(look.raise)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().size(px(6.)).rounded_full().bg(dot_color).flex_none())
                            .child(
                                div()
                                    .text_size(ui::text::NOTE)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(look.text)
                                    .child(status_label),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(ui::text::NOTE)
                                    .text_color(look.quiet)
                                    .child(when),
                            )
                            .when(thread_id.is_some(), |el| {
                                el.child(
                                    ui::icon("chevron-right")
                                        .size(px(12.))
                                        .text_color(look.faint),
                                )
                            }),
                    ),
            )
            .children(text.map(|t| {
                div()
                    .text_size(ui::text::NOTE)
                    .line_height(px(17.))
                    .text_color(look.quiet)
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(2)
                    .child(t)
            }))
            .when_some(thread_id, |row, tid| {
                row.on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(DetailEvent::OpenThread(tid));
                    cx.emit(CardEvent::OpenThread(tid));
                }))
            })
            .into_any_element()
    }
}

impl Render for AutomationDetailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !automations::is_enabled(&self.hub.read(cx).index) {
            return div()
                .p(px(16.))
                .child(ui::quiet(
                    "Automations are turned off in Settings → Advanced.",
                    cx,
                ))
                .into_any_element();
        }
        self.sync_form(window, cx);
        let detail = match self.detail_query.now() {
            Shows::Here { answer, .. } => Some(answer),
            Shows::Not { why } => {
                return div()
                    .p(px(16.))
                    .child(ui::quiet(why, cx))
                    .into_any_element();
            }
            Shows::NotYet { is_slow } | Shows::Before { is_slow, .. } => {
                return div()
                    .p(px(16.))
                    .children(is_slow.then(|| ui::quiet("Loading automation…", cx)))
                    .into_any_element();
            }
        };
        let Some(detail) = detail else {
            return div().into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .gap(px(layout::SECTION_GAP))
            .child(self.render_status_bar(&detail, cx))
            .children(self.trouble.as_deref().map(|why| ui::trouble_line(why, cx)))
            .children(self.form.clone())
            .child(self.render_run_history(cx))
            .into_any_element()
    }
}
