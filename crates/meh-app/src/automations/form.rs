use crate::{
    app_state::AppState,
    theme::look,
    ui::{self, Compact as _, Outlined as _},
    ui_inspector,
};
use gpui_kit::{
    component::input::{InputEvent, InputState, Textarea, TextareaState},
    prelude::FluentBuilder as _,
    *,
};
use meh_client::{
    automations::{
        self, AutomationDraft, COMMON_TIMEZONES, DAY_MS, EFFORT_CHOICES, HOUR_MS, INTERVAL_PRESETS,
        MIN_INTERVAL_PRESETS, MINUTE_MS,
    },
    query::{LiveQuery, Shows},
};
use meh_link::api::automations::{
    ActiveHours, AutomationApprovalEdit, AutomationDefinition, AutomationDetail,
    AutomationFieldDiff, AutomationQuestion, AutomationQuestionKind, AutomationSchedule,
    CreateAutomationInput, ListAutomationEvents, ReportMode, UpdateAutomationPatch,
};
use meh_proto::thread::ThreadTarget;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenPicker {
    Owner,
    Profile,
    Model,
    Effort,
    Device,
    Target,
    Schedule,
    ActiveHours,
    Timezone,
    MinInterval,
    ReportMode,
}

#[derive(Clone)]
pub enum FormMode {
    Approval { question: Box<AutomationQuestion> },
    Create { allow_owner_pick: bool },
    Edit { has_saved_state: bool },
}

pub struct FormChanged;

pub struct AutomationForm {
    hub: Entity<AppState>,
    mode: FormMode,
    owner: ThreadTarget,
    draft: AutomationDraft,
    name_input: Entity<InputState>,
    prompt_input: Entity<TextareaState>,
    cron_input: Entity<InputState>,
    tz_input: Entity<InputState>,
    arguments_input: Entity<InputState>,
    events: Option<LiveQuery<ListAutomationEvents>>,
    options_open: bool,
    open_picker: Option<OpenPicker>,
    _watching: Vec<Subscription>,
}

impl EventEmitter<FormChanged> for AutomationForm {}

fn schedule_cron_default(schedule: &AutomationSchedule) -> String {
    match schedule {
        AutomationSchedule::Cron { expr } => expr.clone(),
        _ => "0 9 * * 1-5".to_owned(),
    }
}

fn humanize_diff_field(field: &str) -> &str {
    match field {
        "name" => "Name",
        "prompt" => "Prompt",
        "schedule" => "Schedule",
        "active_hours" => "Active hours",
        "timezone" => "Timezone",
        "min_interval_ms" => "Fastest self-pace",
        "profile" => "Profile",
        "model" => "Model",
        "effort" => "Effort",
        "on" => "Device",
        "target_project" => "Run in",
        "allow_pay_per_use" => "Pay-per-use",
        "report_mode" => "Reporting",
        "enabled" => "Enabled",
        other => other,
    }
}

impl AutomationForm {
    pub fn for_approval(
        question: Box<AutomationQuestion>,
        hub: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = question.owner;
        let draft = AutomationDraft::from_question(&question);
        Self::new(
            FormMode::Approval { question },
            owner,
            draft,
            hub,
            window,
            cx,
        )
    }

    pub fn for_create(
        owner: ThreadTarget,
        allow_owner_pick: bool,
        hub: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = AutomationDraft::new_for_owner(&hub.read(cx).index, owner);
        Self::new(
            FormMode::Create { allow_owner_pick },
            owner,
            draft,
            hub,
            window,
            cx,
        )
    }

    pub fn for_edit(
        detail: &AutomationDetail,
        hub: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = AutomationDraft::from_detail(detail);
        let has_saved_state = detail.progress.state_json.is_some();
        Self::new(
            FormMode::Edit { has_saved_state },
            detail.owner,
            draft,
            hub,
            window,
            cx,
        )
    }

    fn new(
        mode: FormMode,
        owner: ThreadTarget,
        draft: AutomationDraft,
        hub: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name_val = draft.name.clone();
        let prompt_val = draft.prompt.clone();
        let cron_val = schedule_cron_default(&draft.schedule);
        let tz_val = draft.timezone.clone();

        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Hourly Sentry & PR health check")
                .default_value(name_val)
        });
        let prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("What should this automation check and when should it report?")
                .auto_grow(3, 8)
                .default_value(prompt_val)
        });
        let cron_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("0 9 * * 1-5")
                .default_value(cron_val)
        });
        let tz_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("America/Los_Angeles")
                .default_value(tz_val)
        });

        let arguments = automations::event_arguments(&draft.schedule).unwrap_or_default();
        let arguments_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("{\"project\": \"web\"}")
                .default_value(arguments)
        });

        let watching = vec![
            cx.observe(&hub, |_, _, cx| cx.notify()),
            cx.subscribe_in(&name_input, window, |form, field, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    form.draft.name = field.read(cx).value().to_string();
                    cx.emit(FormChanged);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&prompt_input, window, |form, field, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    form.draft.prompt = field.read(cx).value().to_string();
                    cx.emit(FormChanged);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&cron_input, window, |form, field, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let expr = field.read(cx).value().trim().to_owned();
                    form.draft.schedule = AutomationSchedule::Cron { expr };
                    cx.emit(FormChanged);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&arguments_input, window, |form, field, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let typed = field.read(cx).value().to_string();
                    form.draft.set_event_arguments(&typed);
                    cx.emit(FormChanged);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&tz_input, window, |form, field, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    form.draft.timezone = field.read(cx).value().trim().to_owned();
                    cx.emit(FormChanged);
                    cx.notify();
                }
            }),
        ];

        Self {
            hub,
            mode,
            owner,
            draft,
            name_input,
            prompt_input,
            cron_input,
            tz_input,
            arguments_input,
            events: None,
            options_open: false,
            open_picker: None,
            _watching: watching,
        }
    }

    pub fn sync_from_detail(
        &mut self,
        detail: &AutomationDetail,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.owner = detail.owner;
        self.mode = FormMode::Edit {
            has_saved_state: detail.progress.state_json.is_some(),
        };
        self.draft = AutomationDraft::from_detail(detail);
        let name = self.draft.name.clone();
        let prompt = self.draft.prompt.clone();
        let cron = schedule_cron_default(&self.draft.schedule);
        let tz = self.draft.timezone.clone();
        let arguments = automations::event_arguments(&self.draft.schedule).unwrap_or_default();
        self.arguments_input
            .update(cx, |f, cx| f.set_value(arguments, window, cx));
        self.name_input
            .update(cx, |f, cx| f.set_value(name, window, cx));
        self.prompt_input
            .update(cx, |f, cx| f.set_value(prompt, window, cx));
        self.cron_input
            .update(cx, |f, cx| f.set_value(cron, window, cx));
        self.tz_input
            .update(cx, |f, cx| f.set_value(tz, window, cx));
        self.open_picker = None;
        cx.notify();
    }

    pub fn focus_name(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.name_input
            .update(cx, |field, cx| field.focus(window, cx));
    }

    pub fn draft(&self) -> &AutomationDraft {
        &self.draft
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn is_options_open(&self) -> bool {
        self.options_open
    }

    pub fn set_options_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.options_open = open;
        if !open {
            self.open_picker = None;
        }
        cx.notify();
    }

    pub fn is_dirty(&self, original: &AutomationDefinition) -> bool {
        self.draft.is_dirty(original)
    }

    pub fn to_create_input(&self) -> Result<CreateAutomationInput, String> {
        self.draft.to_create_input(self.owner)
    }

    pub fn to_approval_edit(&self) -> Result<Option<AutomationApprovalEdit>, String> {
        match &self.mode {
            FormMode::Approval { question } => self.draft.to_approval_edit(question),
            _ => Err("not an approval form".to_owned()),
        }
    }

    pub fn to_update_patch(
        &self,
        original: &AutomationDefinition,
    ) -> Result<Option<UpdateAutomationPatch>, String> {
        self.draft.to_update_patch(original)
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn set_test_values(
        &mut self,
        name: Option<&str>,
        prompt: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(name) = name {
            self.draft.name = name.to_owned();
            self.name_input
                .update(cx, |f, cx| f.set_value(name.to_owned(), window, cx));
        }
        if let Some(prompt) = prompt {
            self.draft.prompt = prompt.to_owned();
            self.prompt_input
                .update(cx, |f, cx| f.set_value(prompt.to_owned(), window, cx));
        }
        cx.emit(FormChanged);
        cx.notify();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn set_test_schedule(&mut self, schedule: AutomationSchedule, cx: &mut Context<Self>) {
        self.draft.schedule = schedule;
        cx.emit(FormChanged);
        cx.notify();
    }

    fn toggle_picker(&mut self, picker: OpenPicker, cx: &mut Context<Self>) {
        self.open_picker = (self.open_picker != Some(picker)).then_some(picker);
        if self.open_picker == Some(OpenPicker::Schedule) {
            let asked = ListAutomationEvents {
                owner: self.owner,
                target_project: self.draft.target_project,
            };
            self.events = Some(self.hub.read(cx).board.shows(asked));
        }
        cx.notify();
    }

    fn event_options(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.events.as_ref().map(LiveQuery::now);
        let listed = shown.as_ref().and_then(Shows::answer).cloned();
        let all = listed.iter().flat_map(|all| all.iter()).enumerate();
        all.map(|(at, event)| {
            let selected = matches!(
                &self.draft.schedule,
                AutomationSchedule::Event { whose, name, .. }
                    if *whose == event.whose && *name == event.name
            );
            let (whose, name) = (event.whose, event.name.clone());
            self.render_picker_option(
                ("auto-sched-event", at),
                format!("When {name} happens in {}", event.connector),
                selected,
                move |form, window, cx| {
                    if !selected {
                        let input = &form.arguments_input;
                        input.update(cx, |f, cx| f.set_value("", window, cx));
                    }
                    let schedule = AutomationSchedule::Event {
                        whose,
                        name: name.clone(),
                        arguments: serde_json::Value::Null,
                    };
                    form.update_draft(
                        |d| {
                            if !selected {
                                d.set_schedule(schedule);
                            }
                        },
                        cx,
                    );
                },
                cx,
            )
        })
        .collect()
    }

    fn render_typed_row(
        &self,
        label: &'static str,
        name: &'static str,
        input: &Entity<InputState>,
        cx: &App,
    ) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .px(px(12.))
            .py(px(6.))
            .child(
                div()
                    .flex_none()
                    .text_size(ui::text::NOTE)
                    .text_color(look(cx).quiet)
                    .child(label),
            )
            .child(
                div()
                    .w(px(160.))
                    .child(ui_inspector::field(name, ui::input(input).aria_label(name))),
            )
            .into_any_element()
    }

    fn update_draft(&mut self, change: impl FnOnce(&mut AutomationDraft), cx: &mut Context<Self>) {
        change(&mut self.draft);
        self.open_picker = None;
        cx.emit(FormChanged);
        cx.notify();
    }

    fn render_update_reasons(
        &self,
        reasons: &[String],
        changes: &[AutomationFieldDiff],
        cx: &App,
    ) -> Option<AnyElement> {
        if reasons.is_empty() && changes.is_empty() {
            return None;
        }
        let look = look(cx);
        let items: Vec<AnyElement> = reasons
            .iter()
            .map(|r| {
                div()
                    .text_size(ui::text::NOTE)
                    .line_height(px(17.))
                    .text_color(look.needs_you)
                    .child(format!("• {r}"))
                    .into_any_element()
            })
            .chain(changes.iter().map(|diff| {
                let label = humanize_diff_field(&diff.field);
                div()
                    .text_size(ui::text::NOTE)
                    .line_height(px(17.))
                    .text_color(look.quiet)
                    .child(format!("{label}: {} → {}", diff.before, diff.after))
                    .into_any_element()
            }))
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .px(px(11.))
                .py(px(8.))
                .rounded(ui::corner::CARD)
                .bg(look.raise_2)
                .child(
                    div()
                        .text_size(ui::text::NOTE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(look.quiet)
                        .child("Why this needs approval"),
                )
                .children(items)
                .into_any_element(),
        )
    }

    fn render_kv_row(
        &self,
        id: &'static str,
        label: &'static str,
        value: String,
        picker: OpenPicker,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let is_open = self.open_picker == Some(picker);
        ui::highlighted_row(div().id(id), format!("{label}: {value}"), is_open, &look)
            .text_color(look.text)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .min_h(px(34.))
            .px(px(12.))
            .py(px(6.))
            .child(
                div()
                    .flex_none()
                    .text_size(ui::text::NOTE)
                    .text_color(look.quiet)
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(ui::text::LABEL)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(look.text)
                            .child(value),
                    )
                    .child(
                        ui::icon(if is_open {
                            "chevron-up"
                        } else {
                            "chevron-down"
                        })
                        .size(px(13.))
                        .text_color(look.quiet),
                    ),
            )
            .on_click(cx.listener(move |form, _, _, cx| form.toggle_picker(picker, cx)))
            .into_any_element()
    }

    fn render_picker_list(&self, rows: Vec<AnyElement>, cx: &App) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .mx(px(6.))
            .mb(px(6.))
            .p(px(4.))
            .rounded(ui::corner::CONTROL)
            .bg(look(cx).raise)
            .children(rows)
            .into_any_element()
    }

    fn render_picker_option(
        &self,
        id: impl Into<ElementId>,
        label: String,
        selected: bool,
        on_pick: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        ui::highlighted_row(div().id(id.into()), label.clone(), selected, &look)
            .text_color(if selected { look.text } else { look.quiet })
            .role(Role::MenuItem)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .min_h(px(28.))
            .px(px(8.))
            .rounded(ui::corner::CONTROL)
            .text_size(ui::text::LABEL)
            .child(div().min_w_0().truncate().child(label))
            .children(selected.then(|| ui::icon("check").size(px(13.)).text_color(look.text)))
            .on_click(cx.listener(move |form, _, window, cx| on_pick(form, window, cx)))
            .into_any_element()
    }

    fn render_core_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let index = &self.hub.read(cx).index;
        let linked = automations::linked_projects_for_owner(index, self.owner);
        let allow_owner_pick = matches!(
            self.mode,
            FormMode::Create {
                allow_owner_pick: true
            }
        );

        let profile_label = automations::format_profile_label(
            index,
            self.draft.profile,
            self.draft.model.as_deref(),
            self.draft.effort.as_deref(),
        );
        let device_label = automations::format_device_label(index, &self.draft.on);
        let target_label =
            automations::format_target_label(index, self.owner, self.draft.target_project);

        let profile_choices = automations::profile_choices(index);
        let device_choices = automations::device_choices(index);
        let model_choices = self
            .draft
            .profile
            .map(|p| automations::models_for_profile(index, p))
            .unwrap_or_default();
        let owner_choices = if allow_owner_pick {
            automations::available_owners(index)
        } else {
            vec![]
        };
        let owner_label = automations::owner_name(index, self.owner);

        let mut children: Vec<AnyElement> = vec![];
        let push_sep = |list: &mut Vec<AnyElement>| {
            if !list.is_empty() {
                list.push(
                    div()
                        .h(px(1.))
                        .bg(look.line)
                        .opacity(0.45)
                        .into_any_element(),
                );
            }
        };

        if allow_owner_pick && owner_choices.len() > 1 {
            children.push(self.render_kv_row(
                "auto-owner",
                "In",
                owner_label,
                OpenPicker::Owner,
                cx,
            ));
            if self.open_picker == Some(OpenPicker::Owner) {
                let opts = owner_choices
                    .into_iter()
                    .enumerate()
                    .map(|(i, (target, name))| {
                        let selected = target == self.owner;
                        self.render_picker_option(
                            ("auto-owner-opt", i),
                            name,
                            selected,
                            move |form, _, cx| {
                                form.owner = target;
                                let linked_now = automations::linked_projects_for_owner(
                                    &form.hub.read(cx).index,
                                    target,
                                );
                                form.draft.target_project = linked_now.first().map(|(id, _)| *id);
                                form.open_picker = None;
                                cx.emit(FormChanged);
                                cx.notify();
                            },
                            cx,
                        )
                    })
                    .collect();
                children.push(self.render_picker_list(opts, cx));
            }
        }

        push_sep(&mut children);
        children.push(self.render_kv_row(
            "auto-profile",
            "Profile",
            profile_label,
            OpenPicker::Profile,
            cx,
        ));
        if self.open_picker == Some(OpenPicker::Profile) {
            let mut opts: Vec<AnyElement> = profile_choices
                .into_iter()
                .enumerate()
                .map(|(i, (pid, label))| {
                    let selected = self.draft.profile == pid;
                    self.render_picker_option(
                        ("auto-profile-opt", i),
                        label,
                        selected,
                        move |form, _, cx| {
                            form.update_draft(
                                |d| {
                                    if d.profile != pid {
                                        d.profile = pid;
                                        d.model = None;
                                        d.effort = None;
                                    }
                                },
                                cx,
                            );
                        },
                        cx,
                    )
                })
                .collect();
            if let Some(pid) = self.draft.profile {
                let model_val = self
                    .draft
                    .model
                    .clone()
                    .unwrap_or_else(|| "Default".to_owned());
                let effort_val = self
                    .draft
                    .effort
                    .clone()
                    .unwrap_or_else(|| "Default".to_owned());
                let _ = pid;
                opts.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(6.))
                        .pt(px(4.))
                        .pb(px(2.))
                        .when(
                            model_choices.len() > 1 || self.draft.model.is_some(),
                            |row| {
                                row.child(
                                    ui::button_named(
                                        "auto-pick-model",
                                        "Choose model",
                                        format!("Model: {model_val}"),
                                        ui::Weight::Plain,
                                        cx,
                                    )
                                    .h(px(24.))
                                    .text_size(ui::text::NOTE)
                                    .on_click(cx.listener(
                                        |form, _, _, cx| {
                                            form.open_picker = Some(OpenPicker::Model);
                                            cx.notify();
                                        },
                                    )),
                                )
                            },
                        )
                        .child(
                            ui::button_named(
                                "auto-pick-effort",
                                "Choose effort",
                                format!("Effort: {effort_val}"),
                                ui::Weight::Plain,
                                cx,
                            )
                            .h(px(24.))
                            .text_size(ui::text::NOTE)
                            .on_click(cx.listener(|form, _, _, cx| {
                                form.open_picker = Some(OpenPicker::Effort);
                                cx.notify();
                            })),
                        )
                        .into_any_element(),
                );
            }
            children.push(self.render_picker_list(opts, cx));
        } else if self.open_picker == Some(OpenPicker::Model) {
            let opts = model_choices
                .into_iter()
                .enumerate()
                .map(|(i, (mid, label))| {
                    let selected = self.draft.model == mid;
                    self.render_picker_option(
                        ("auto-model-opt", i),
                        label,
                        selected,
                        move |form, _, cx| {
                            let mid = mid.clone();
                            form.update_draft(|d| d.model = mid, cx);
                        },
                        cx,
                    )
                })
                .collect();
            children.push(self.render_picker_list(opts, cx));
        } else if self.open_picker == Some(OpenPicker::Effort) {
            let opts = EFFORT_CHOICES
                .into_iter()
                .enumerate()
                .map(|(i, (eff, label))| {
                    let selected = self.draft.effort.as_deref() == eff;
                    self.render_picker_option(
                        ("auto-effort-opt", i),
                        label.to_owned(),
                        selected,
                        move |form, _, cx| {
                            form.update_draft(|d| d.effort = eff.map(str::to_owned), cx);
                        },
                        cx,
                    )
                })
                .collect();
            children.push(self.render_picker_list(opts, cx));
        }

        push_sep(&mut children);
        children.push(self.render_kv_row(
            "auto-device",
            "Device",
            device_label,
            OpenPicker::Device,
            cx,
        ));
        if self.open_picker == Some(OpenPicker::Device) {
            let opts = device_choices
                .into_iter()
                .enumerate()
                .map(|(i, (where_opt, label))| {
                    let selected = self.draft.on == where_opt;
                    self.render_picker_option(
                        ("auto-device-opt", i),
                        label,
                        selected,
                        move |form, _, cx| {
                            let w = where_opt.clone();
                            form.update_draft(|d| d.on = w, cx);
                        },
                        cx,
                    )
                })
                .collect();
            children.push(self.render_picker_list(opts, cx));
        }

        if !linked.is_empty() {
            push_sep(&mut children);
            children.push(self.render_kv_row(
                "auto-target",
                "Run in",
                target_label,
                OpenPicker::Target,
                cx,
            ));
            if self.open_picker == Some(OpenPicker::Target) {
                let mut opts: Vec<AnyElement> = linked
                    .into_iter()
                    .enumerate()
                    .map(|(i, (pid, name))| {
                        let selected = self.draft.target_project == Some(pid);
                        self.render_picker_option(
                            ("auto-target-proj", i),
                            format!("{name} (worktree)"),
                            selected,
                            move |form, _, cx| {
                                form.update_draft(|d| d.target_project = Some(pid), cx);
                            },
                            cx,
                        )
                    })
                    .collect();
                opts.push(self.render_picker_option(
                    "auto-target-chat",
                    "Space chat (no repo)".to_owned(),
                    self.draft.target_project.is_none(),
                    |form, _, cx| {
                        form.update_draft(|d| d.target_project = None, cx);
                    },
                    cx,
                ));
                children.push(self.render_picker_list(opts, cx));
            }
        }

        div()
            .flex()
            .flex_col()
            .rounded(ui::corner::CARD)
            .outlined(&look)
            .overflow_hidden()
            .children(children)
            .into_any_element()
    }

    fn render_advanced_options(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let cadence = automations::describe_cadence(
            &self.hub.read(cx).index.state,
            &self.draft.schedule,
            &self.draft.timezone,
        );
        let hours_label = self
            .draft
            .active_hours
            .as_ref()
            .map(|h| automations::describe_active_hours(h, &self.draft.timezone))
            .unwrap_or_else(|| "All day".to_owned());
        let min_label =
            automations::describe_min_interval(self.draft.min_interval_ms, &self.draft.schedule);
        let report_label = match self.draft.report_mode {
            ReportMode::QuietUnlessFindings => "Quiet unless notable",
            ReportMode::AlwaysReport => "Always post summary",
            ReportMode::Unknown => "Custom",
        };
        let is_cron = matches!(self.draft.schedule, AutomationSchedule::Cron { .. });
        let is_event = self.draft.schedule.is_event();
        let is_once = matches!(self.draft.schedule, AutomationSchedule::Once { .. });

        let mut children: Vec<AnyElement> = vec![];
        let push_sep = |list: &mut Vec<AnyElement>| {
            list.push(
                div()
                    .h(px(1.))
                    .bg(look.line)
                    .opacity(0.45)
                    .into_any_element(),
            );
        };

        children.push(self.render_kv_row(
            "auto-schedule",
            if is_event { "Starts" } else { "Schedule" },
            cadence,
            OpenPicker::Schedule,
            cx,
        ));
        if self.open_picker == Some(OpenPicker::Schedule) {
            let mut opts: Vec<AnyElement> = INTERVAL_PRESETS
                .into_iter()
                .enumerate()
                .map(|(i, (ms, label))| {
                    let selected =
                        self.draft.schedule == AutomationSchedule::Interval { every_ms: ms };
                    self.render_picker_option(
                        ("auto-sched-int", i),
                        label.to_owned(),
                        selected,
                        move |form, _, cx| {
                            form.update_draft(
                                |d| d.set_schedule(AutomationSchedule::Interval { every_ms: ms }),
                                cx,
                            );
                        },
                        cx,
                    )
                })
                .collect();
            for (idx, (expr, label)) in [
                ("0 9 * * 1-5", "Weekdays 9:00 AM"),
                ("0 9 * * *", "Daily 9:00 AM"),
            ]
            .into_iter()
            .enumerate()
            {
                let selected = matches!(&self.draft.schedule, AutomationSchedule::Cron { expr: e } if e == expr);
                opts.push(self.render_picker_option(
                    ("auto-sched-cron-preset", idx),
                    label.to_owned(),
                    selected,
                    move |form, window, cx| {
                        form.cron_input
                            .update(cx, |f, cx| f.set_value(expr.to_owned(), window, cx));
                        form.update_draft(
                            |d| {
                                d.set_schedule(AutomationSchedule::Cron {
                                    expr: expr.to_owned(),
                                });
                            },
                            cx,
                        );
                    },
                    cx,
                ));
            }
            opts.push(self.render_picker_option(
                "auto-sched-custom-cron",
                "Custom cron…".to_owned(),
                is_cron,
                |form, _, cx| {
                    let expr = form.cron_input.read(cx).value().trim().to_owned();
                    let expr = if expr.is_empty() {
                        "0 9 * * 1-5".to_owned()
                    } else {
                        expr
                    };
                    form.update_draft(|d| d.set_schedule(AutomationSchedule::Cron { expr }), cx);
                },
                cx,
            ));
            opts.push(self.render_picker_option(
                "auto-sched-once",
                "Once (in 1 hour)".to_owned(),
                is_once,
                |form, _, cx| {
                    let at_ms = meh_client::now_ms().saturating_add(HOUR_MS);
                    form.update_draft(|d| d.set_schedule(AutomationSchedule::Once { at_ms }), cx);
                },
                cx,
            ));
            opts.extend(self.event_options(cx));
            children.push(self.render_picker_list(opts, cx));
        }

        if is_event {
            children.push(self.render_typed_row(
                "Only",
                "Event arguments",
                &self.arguments_input,
                cx,
            ));
        }
        if is_cron {
            children.push(self.render_typed_row(
                "Cron (5-field)",
                "Cron expression",
                &self.cron_input,
                cx,
            ));
        }

        push_sep(&mut children);
        children.push(self.render_kv_row(
            "auto-tz",
            "Timezone",
            self.draft.timezone.clone(),
            OpenPicker::Timezone,
            cx,
        ));
        if self.open_picker == Some(OpenPicker::Timezone) {
            let mut opts: Vec<AnyElement> = COMMON_TIMEZONES
                .into_iter()
                .enumerate()
                .map(|(i, tz)| {
                    let selected = self.draft.timezone == tz;
                    self.render_picker_option(
                        ("auto-tz-opt", i),
                        tz.to_owned(),
                        selected,
                        move |form, window, cx| {
                            form.tz_input
                                .update(cx, |f, cx| f.set_value(tz.to_owned(), window, cx));
                            form.update_draft(|d| d.timezone = tz.to_owned(), cx);
                        },
                        cx,
                    )
                })
                .collect();
            opts.push(
                div()
                    .px(px(6.))
                    .py(px(4.))
                    .child(ui_inspector::field(
                        "IANA timezone",
                        ui::input(&self.tz_input).aria_label("IANA timezone"),
                    ))
                    .into_any_element(),
            );
            children.push(self.render_picker_list(opts, cx));
        }

        push_sep(&mut children);
        children.push(self.render_kv_row(
            "auto-hours",
            "Active hours",
            hours_label,
            OpenPicker::ActiveHours,
            cx,
        ));
        if self.open_picker == Some(OpenPicker::ActiveHours) {
            let presets: [(&str, Option<ActiveHours>); 4] = [
                ("All day (no quiet hours)", None),
                (
                    "Weekdays · 8am–8pm",
                    Some(ActiveHours {
                        start_minute: 8 * 60,
                        end_minute: 20 * 60,
                        days: (1..=5).collect(),
                    }),
                ),
                (
                    "Weekdays · 9am–5pm",
                    Some(ActiveHours {
                        start_minute: 9 * 60,
                        end_minute: 17 * 60,
                        days: (1..=5).collect(),
                    }),
                ),
                (
                    "Daily · 8am–10pm",
                    Some(ActiveHours {
                        start_minute: 8 * 60,
                        end_minute: 22 * 60,
                        days: BTreeSet::new(),
                    }),
                ),
            ];
            let opts = presets
                .into_iter()
                .enumerate()
                .map(|(i, (label, hours))| {
                    let selected = self.draft.active_hours == hours;
                    self.render_picker_option(
                        ("auto-hours-opt", i),
                        label.to_owned(),
                        selected,
                        move |form, _, cx| {
                            let h = hours.clone();
                            form.update_draft(|d| d.active_hours = h, cx);
                        },
                        cx,
                    )
                })
                .collect();
            children.push(self.render_picker_list(opts, cx));
        }

        push_sep(&mut children);
        children.push(self.render_kv_row(
            "auto-min-interval",
            if is_event {
                "At most every"
            } else {
                "Fastest self-pace"
            },
            min_label,
            OpenPicker::MinInterval,
            cx,
        ));
        if self.open_picker == Some(OpenPicker::MinInterval) {
            let fixed_ms = match self.draft.schedule {
                AutomationSchedule::Interval { every_ms } => every_ms,
                _ => DAY_MS,
            };
            let mut opts: Vec<AnyElement> = MIN_INTERVAL_PRESETS
                .into_iter()
                .enumerate()
                .map(|(i, (ms, label))| {
                    let selected = self.draft.min_interval_ms == ms;
                    self.render_picker_option(
                        ("auto-min-opt", i),
                        label.to_owned(),
                        selected,
                        move |form, _, cx| {
                            form.update_draft(|d| d.min_interval_ms = ms, cx);
                        },
                        cx,
                    )
                })
                .collect();
            if !is_event {
                opts.push(self.render_picker_option(
                    "auto-min-fixed",
                    "Fixed (no speed-up)".to_owned(),
                    self.draft.min_interval_ms >= fixed_ms && fixed_ms >= 5 * MINUTE_MS,
                    move |form, _, cx| {
                        form.update_draft(|d| d.min_interval_ms = fixed_ms.max(5 * MINUTE_MS), cx);
                    },
                    cx,
                ));
            }
            children.push(self.render_picker_list(opts, cx));
        }

        push_sep(&mut children);
        children.push(self.render_kv_row(
            "auto-report-mode",
            "Reporting",
            report_label.to_owned(),
            OpenPicker::ReportMode,
            cx,
        ));
        if self.open_picker == Some(OpenPicker::ReportMode) {
            let opts = [
                (ReportMode::QuietUnlessFindings, "Quiet unless notable"),
                (ReportMode::AlwaysReport, "Always post summary"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (mode, label))| {
                let selected = self.draft.report_mode == mode;
                self.render_picker_option(
                    ("auto-report-opt", i),
                    label.to_owned(),
                    selected,
                    move |form, _, cx| {
                        form.update_draft(|d| d.report_mode = mode, cx);
                    },
                    cx,
                )
            })
            .collect();
            children.push(self.render_picker_list(opts, cx));
        }

        if let FormMode::Edit {
            has_saved_state, ..
        } = self.mode
        {
            push_sep(&mut children);
            let state_control: AnyElement = if self.draft.clear_state {
                ui::button_named(
                    "auto-keep-state",
                    "Keep saved state",
                    "Will clear on save · Undo",
                    ui::Weight::Quiet,
                    cx,
                )
                .h(px(24.))
                .text_size(ui::text::NOTE)
                .text_color(look.needs_you)
                .on_click(cx.listener(|form, _, _, cx| {
                    form.update_draft(|d| d.clear_state = false, cx);
                }))
                .into_any_element()
            } else if has_saved_state {
                ui::button_named(
                    "auto-clear-state",
                    "Clear cursor",
                    "Clear cursor",
                    ui::Weight::Plain,
                    cx,
                )
                .h(px(24.))
                .text_size(ui::text::NOTE)
                .on_click(cx.listener(|form, _, _, cx| {
                    form.update_draft(|d| d.clear_state = true, cx);
                }))
                .into_any_element()
            } else {
                div()
                    .text_size(ui::text::NOTE)
                    .text_color(look.faint)
                    .child("None")
                    .into_any_element()
            };
            children.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(px(34.))
                    .px(px(12.))
                    .py(px(6.))
                    .child(
                        div()
                            .text_size(ui::text::NOTE)
                            .text_color(look.quiet)
                            .child("Saved state"),
                    )
                    .child(state_control)
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .rounded(ui::corner::CARD)
            .outlined(&look)
            .overflow_hidden()
            .children(children)
            .into_any_element()
    }
}

impl Render for AutomationForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let schedule_summary = self.draft.schedule_summary(&self.hub.read(cx).index.state);
        let event_notes = self.draft.schedule.is_event().then(|| {
            let limit = automations::describe_event_limit(self.draft.min_interval_ms);
            let only = automations::event_arguments(&self.draft.schedule);
            [Some(limit), only.map(|only| format!("Only {only}"))]
        });
        let event_notes = event_notes.into_iter().flatten().flatten();
        let event_notes: Vec<_> = event_notes
            .map(|note| {
                div()
                    .text_size(ui::text::NOTE)
                    .line_height(px(17.))
                    .text_color(look.quiet)
                    .child(note)
            })
            .collect();
        let (connector_note, is_warn) = {
            let index = &self.hub.read(cx).index;
            automations::connector_note(index, self.owner, self.draft.target_project)
        };

        let update_reasons = match &self.mode {
            FormMode::Approval { question } => match &question.kind {
                AutomationQuestionKind::Update {
                    reasons, changes, ..
                } => self.render_update_reasons(reasons, changes, cx),
                _ => None,
            },
            _ => None,
        };

        let name_field = ui_inspector::field(
            "Automation name",
            ui::input(&self.name_input).aria_label("Automation name"),
        );
        let prompt_field = ui_inspector::field(
            "Automation prompt",
            Textarea::new(&self.prompt_input)
                .bordered(false)
                .text_size(ui::text::LABEL)
                .bg(look.raise_2)
                .aria_label("Automation prompt"),
        );

        let disclosure_label = match self.mode {
            FormMode::Edit { .. } => "Schedule, pacing & state",
            _ => "Schedule & pacing options",
        };
        let disclosure_icon = if self.options_open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        let disclosure = ui::button_with_icon(
            "auto-options-toggle",
            disclosure_icon,
            disclosure_label,
            disclosure_label,
            ui::Weight::Subtle,
            cx,
        )
        .compact_hangs_left()
        .aria_expanded(self.options_open)
        .on_click(cx.listener(|form, _, _, cx| {
            form.set_options_open(!form.options_open, cx);
        }));

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(ui::text::NOTE)
                    .line_height(px(17.))
                    .text_color(look.quiet)
                    .child(schedule_summary),
            )
            .children(event_notes)
            .children(update_reasons)
            .child(name_field)
            .child(prompt_field)
            .child(self.render_core_rows(cx))
            .child(
                div()
                    .text_size(ui::text::NOTE)
                    .line_height(px(17.))
                    .text_color(if is_warn { look.needs_you } else { look.quiet })
                    .child(connector_note),
            )
            .child(disclosure)
            .when(self.options_open, |el| {
                el.child(self.render_advanced_options(cx))
            })
    }
}
