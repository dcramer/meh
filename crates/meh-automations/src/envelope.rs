use crate::{
    schedule::{
        default_min_interval_ms, describe_active_hours, describe_schedule,
        is_local_in_active_hours, schedule_cadence_floor_ms,
    },
    validation::{
        validate_active_hours, validate_min_interval, validate_name, validate_prompt,
        validate_schedule, validate_timezone,
    },
};
use meh_link::{
    api::automations::{
        ActiveHours, ApprovedEnvelope, AutomationApprovalEdit, AutomationDefinition,
        AutomationFieldDiff, AutomationSchedule, CreateAutomationInput, CreatedBy, PausedReason,
        UpdateAutomationPatch,
    },
    shared::ToolOwner,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheck {
    Autonomous(AutomationDefinition),
    NeedsApproval {
        proposed: AutomationDefinition,
        reasons: Vec<String>,
        changes: Vec<AutomationFieldDiff>,
    },
}

pub fn is_active_hours_subset(
    candidate: Option<&ActiveHours>,
    envelope: Option<&ActiveHours>,
) -> bool {
    let Some(env) = envelope else {
        return true;
    };
    let Some(cand) = candidate else {
        return false;
    };
    for day in 1..=7 {
        for minute in 0..1440 {
            if is_local_in_active_hours(cand, day, minute)
                && !is_local_in_active_hours(env, day, minute)
            {
                return false;
            }
        }
    }
    true
}

pub fn build_definition_from_create(
    input: &CreateAutomationInput,
    created_by: CreatedBy,
    now_ms: u64,
) -> Result<AutomationDefinition, String> {
    let name = validate_name(&input.name)?;
    let prompt = validate_prompt(&input.prompt)?;
    validate_schedule(&input.schedule)?;
    if let Some(hours) = &input.active_hours {
        validate_active_hours(hours)?;
    }
    let timezone = validate_timezone(input.timezone.as_deref().unwrap_or("UTC"))?;
    let min_interval_ms = match input.min_interval_ms {
        Some(ms) => validate_min_interval(ms)?,
        None => default_min_interval_ms(&input.schedule, &timezone, now_ms)?,
    };

    let envelope = ApprovedEnvelope {
        min_interval_ms,
        active_hours: input.active_hours.clone(),
        timezone,
        profile: input.profile,
        model: input.model.clone(),
        effort: input.effort.clone(),
        on: input.on.clone(),
        target_project: input.target_project,
        allow_pay_per_use: input.allow_pay_per_use,
        report_mode: input.report_mode,
    };

    let paused_reason = (!input.enabled).then_some(PausedReason::User);

    Ok(AutomationDefinition {
        name,
        prompt,
        schedule: input.schedule.clone(),
        active_hours: input.active_hours.clone(),
        envelope,
        created_by,
        enabled: input.enabled,
        paused_reason,
        paused_error: None,
    })
}

fn min_interval_after(
    was: &AutomationSchedule,
    now: &AutomationDefinition,
    now_ms: u64,
) -> Result<u64, String> {
    if was.is_event() && now.schedule.is_event() {
        return Ok(now.envelope.min_interval_ms);
    }
    default_min_interval_ms(&now.schedule, &now.envelope.timezone, now_ms)
}

pub fn apply_approval_edit(
    base: &AutomationDefinition,
    edit: &AutomationApprovalEdit,
    now_ms: u64,
) -> Result<AutomationDefinition, String> {
    let mut def = base.clone();
    if let Some(name) = &edit.name {
        def.name = validate_name(name)?;
    }
    if let Some(prompt) = &edit.prompt {
        def.prompt = validate_prompt(prompt)?;
    }
    if let Some(schedule) = &edit.schedule {
        validate_schedule(schedule)?;
        def.schedule = schedule.clone();
    }
    if let Some(hours) = &edit.active_hours {
        if let Some(h) = hours {
            validate_active_hours(h)?;
        }
        def.active_hours = hours.clone();
        def.envelope.active_hours = hours.clone();
    }
    if let Some(tz) = &edit.timezone {
        def.envelope.timezone = validate_timezone(tz)?;
    }
    if let Some(min_ms) = edit.min_interval_ms {
        def.envelope.min_interval_ms = validate_min_interval(min_ms)?;
    } else if edit.schedule.is_some() {
        def.envelope.min_interval_ms = min_interval_after(&base.schedule, &def, now_ms)?;
    }
    if let Some(profile) = edit.profile {
        def.envelope.profile = profile;
    }
    if let Some(model) = &edit.model {
        def.envelope.model = model.clone();
    }
    if let Some(effort) = &edit.effort {
        def.envelope.effort = effort.clone();
    }
    if let Some(on) = &edit.on {
        def.envelope.on = on.clone();
    }
    if let Some(target_project) = edit.target_project {
        def.envelope.target_project = target_project;
    }
    if let Some(allow_ppu) = edit.allow_pay_per_use {
        def.envelope.allow_pay_per_use = allow_ppu;
    }
    if let Some(report_mode) = edit.report_mode {
        def.envelope.report_mode = report_mode;
    }
    if let Some(enabled) = edit.enabled {
        def.enabled = enabled;
        def.paused_reason = (!enabled).then_some(PausedReason::User);
        if enabled {
            def.paused_error = None;
        }
    }
    Ok(def)
}

pub fn apply_user_update(
    existing: &AutomationDefinition,
    patch: &UpdateAutomationPatch,
    now_ms: u64,
) -> Result<AutomationDefinition, String> {
    let mut def = existing.clone();
    if let Some(name) = &patch.name {
        def.name = validate_name(name)?;
    }
    if let Some(prompt) = &patch.prompt {
        def.prompt = validate_prompt(prompt)?;
    }
    if let Some(schedule) = &patch.schedule {
        validate_schedule(schedule)?;
        def.schedule = schedule.clone();
    }
    if let Some(hours) = &patch.active_hours {
        if let Some(h) = hours {
            validate_active_hours(h)?;
        }
        def.active_hours = hours.clone();
        def.envelope.active_hours = hours.clone();
    }
    if let Some(tz) = &patch.timezone {
        def.envelope.timezone = validate_timezone(tz)?;
    }
    if let Some(min_ms) = patch.min_interval_ms {
        def.envelope.min_interval_ms = validate_min_interval(min_ms)?;
    } else if patch.schedule.is_some() {
        def.envelope.min_interval_ms = min_interval_after(&existing.schedule, &def, now_ms)?;
    }
    if let Some(profile) = patch.profile {
        def.envelope.profile = profile;
    }
    if let Some(model) = &patch.model {
        def.envelope.model = model.clone();
    }
    if let Some(effort) = &patch.effort {
        def.envelope.effort = effort.clone();
    }
    if let Some(on) = &patch.on {
        def.envelope.on = on.clone();
    }
    if let Some(target_project) = patch.target_project {
        def.envelope.target_project = target_project;
    }
    if let Some(allow_ppu) = patch.allow_pay_per_use {
        def.envelope.allow_pay_per_use = allow_ppu;
    }
    if let Some(report_mode) = patch.report_mode {
        def.envelope.report_mode = report_mode;
    }
    if patch.complete {
        def.enabled = false;
        def.paused_reason = Some(PausedReason::Completed);
        def.paused_error = None;
    } else if let Some(enabled) = patch.enabled {
        def.enabled = enabled;
        if enabled {
            def.paused_reason = None;
            def.paused_error = None;
        } else {
            def.paused_reason = Some(PausedReason::User);
        }
    }
    Ok(def)
}

pub fn classify_agent_update(
    existing: &AutomationDefinition,
    patch: &UpdateAutomationPatch,
    now_ms: u64,
    owner_name: impl Fn(ToolOwner) -> String,
) -> Result<UpdateCheck, String> {
    let mut proposed = existing.clone();
    let mut reasons = Vec::new();
    let mut changes = Vec::new();

    if let Some(name) = &patch.name {
        let name = validate_name(name)?;
        if name != existing.name {
            changes.push(AutomationFieldDiff {
                field: "name".to_owned(),
                before: existing.name.clone(),
                after: name.clone(),
            });
            proposed.name = name;
        }
    }

    if let Some(prompt) = &patch.prompt {
        let prompt = validate_prompt(prompt)?;
        if prompt != existing.prompt {
            reasons.push("changes the prompt".to_owned());
            changes.push(AutomationFieldDiff {
                field: "prompt".to_owned(),
                before: existing.prompt.clone(),
                after: prompt.clone(),
            });
            proposed.prompt = prompt;
        }
    }

    if let Some(tz) = &patch.timezone {
        let tz = validate_timezone(tz)?;
        if tz != existing.envelope.timezone {
            reasons.push("changes the timezone".to_owned());
            changes.push(AutomationFieldDiff {
                field: "timezone".to_owned(),
                before: existing.envelope.timezone.clone(),
                after: tz.clone(),
            });
            proposed.envelope.timezone = tz;
        }
    }

    if let Some(min_ms) = patch.min_interval_ms {
        let min_ms = validate_min_interval(min_ms)?;
        if min_ms < existing.envelope.min_interval_ms {
            reasons.push("lowers the minimum run interval below the approved envelope".to_owned());
            changes.push(AutomationFieldDiff {
                field: "min_interval_ms".to_owned(),
                before: existing.envelope.min_interval_ms.to_string(),
                after: min_ms.to_string(),
            });
            proposed.envelope.min_interval_ms = min_ms;
        } else if min_ms > existing.envelope.min_interval_ms {
            changes.push(AutomationFieldDiff {
                field: "min_interval_ms".to_owned(),
                before: existing.envelope.min_interval_ms.to_string(),
                after: min_ms.to_string(),
            });
            proposed.envelope.min_interval_ms = min_ms;
        }
    }

    if let Some(schedule) = &patch.schedule {
        validate_schedule(schedule)?;
        if *schedule != existing.schedule {
            match (&existing.schedule, schedule) {
                (was, AutomationSchedule::Event { .. }) => {
                    reasons.push(
                        match was.is_event() {
                            true => "changes the event that starts it",
                            false => "starts when an event happens instead of on a schedule",
                        }
                        .to_owned(),
                    );
                }
                (AutomationSchedule::Event { .. }, _) => {
                    reasons.push("runs on a schedule instead of when an event happens".to_owned());
                    let floor =
                        default_min_interval_ms(schedule, &proposed.envelope.timezone, now_ms)?;
                    if patch.min_interval_ms.is_none() {
                        proposed.envelope.min_interval_ms = floor;
                    }
                }
                (
                    AutomationSchedule::Once { at_ms: old_at },
                    AutomationSchedule::Once { at_ms: new_at },
                ) => {
                    if new_at < old_at {
                        reasons.push("moves one-shot schedule earlier than approved".to_owned());
                    }
                }
                (_, AutomationSchedule::Once { .. }) => {
                    reasons.push("switches schedule to a one-shot run".to_owned());
                    if patch.min_interval_ms.is_none() {
                        let timezone = &proposed.envelope.timezone;
                        proposed.envelope.min_interval_ms =
                            default_min_interval_ms(schedule, timezone, now_ms)?;
                    }
                }
                _ => {
                    let floor =
                        schedule_cadence_floor_ms(schedule, &proposed.envelope.timezone, now_ms)?;
                    if let Some(gap) = floor {
                        if gap < meh_link::api::automations::MIN_INTERVAL_MS {
                            return Err(format!(
                                "cron schedule runs more often than the {} ms (5-minute) minimum interval",
                                meh_link::api::automations::MIN_INTERVAL_MS
                            ));
                        }
                        if gap < proposed.envelope.min_interval_ms {
                            reasons.push(
                                "schedules runs faster than the approved minimum interval"
                                    .to_owned(),
                            );
                            let before_min = proposed.envelope.min_interval_ms;
                            proposed.envelope.min_interval_ms = gap;
                            changes.push(AutomationFieldDiff {
                                field: "min_interval_ms".to_owned(),
                                before: before_min.to_string(),
                                after: gap.to_string(),
                            });
                        }
                    }
                }
            }
            changes.push(AutomationFieldDiff {
                field: "schedule".to_owned(),
                before: describe_schedule(&existing.schedule, &owner_name),
                after: describe_schedule(schedule, &owner_name),
            });
            proposed.schedule = schedule.clone();
        }
    }

    if let Some(hours) = &patch.active_hours {
        if let Some(h) = hours {
            validate_active_hours(h)?;
        }
        if *hours != existing.active_hours {
            if !is_active_hours_subset(hours.as_ref(), existing.envelope.active_hours.as_ref()) {
                reasons.push("widens active hours outside the approved window".to_owned());
                proposed.envelope.active_hours = hours.clone();
            }
            changes.push(AutomationFieldDiff {
                field: "active_hours".to_owned(),
                before: describe_active_hours(existing.active_hours.as_ref()),
                after: describe_active_hours(hours.as_ref()),
            });
            proposed.active_hours = hours.clone();
        }
    }

    if let Some(target_project) = patch.target_project
        && target_project != existing.envelope.target_project
    {
        reasons.push("changes the target project".to_owned());
        changes.push(AutomationFieldDiff {
            field: "target_project".to_owned(),
            before: existing
                .envelope
                .target_project
                .map_or_else(|| "none".to_owned(), |id| id.to_string()),
            after: target_project.map_or_else(|| "none".to_owned(), |id| id.to_string()),
        });
        proposed.envelope.target_project = target_project;
    }

    if let Some(profile) = patch.profile
        && profile != existing.envelope.profile
    {
        reasons.push("changes the profile".to_owned());
        changes.push(AutomationFieldDiff {
            field: "profile".to_owned(),
            before: existing
                .envelope
                .profile
                .map_or_else(|| "auto".to_owned(), |id| id.to_string()),
            after: profile.map_or_else(|| "auto".to_owned(), |id| id.to_string()),
        });
        proposed.envelope.profile = profile;
    }

    if let Some(model) = &patch.model
        && *model != existing.envelope.model
    {
        reasons.push("changes the model".to_owned());
        changes.push(AutomationFieldDiff {
            field: "model".to_owned(),
            before: existing
                .envelope
                .model
                .clone()
                .unwrap_or_else(|| "default".to_owned()),
            after: model.clone().unwrap_or_else(|| "default".to_owned()),
        });
        proposed.envelope.model = model.clone();
    }

    if let Some(effort) = &patch.effort
        && *effort != existing.envelope.effort
    {
        reasons.push("changes the reasoning effort".to_owned());
        changes.push(AutomationFieldDiff {
            field: "effort".to_owned(),
            before: existing
                .envelope
                .effort
                .clone()
                .unwrap_or_else(|| "default".to_owned()),
            after: effort.clone().unwrap_or_else(|| "default".to_owned()),
        });
        proposed.envelope.effort = effort.clone();
    }

    if let Some(on) = &patch.on
        && *on != existing.envelope.on
    {
        reasons.push("changes where the automation runs".to_owned());
        changes.push(AutomationFieldDiff {
            field: "on".to_owned(),
            before: serde_json::to_string(&existing.envelope.on).unwrap_or_default(),
            after: serde_json::to_string(on).unwrap_or_default(),
        });
        proposed.envelope.on = on.clone();
    }

    if let Some(allow_ppu) = patch.allow_pay_per_use
        && allow_ppu != existing.envelope.allow_pay_per_use
    {
        if allow_ppu {
            reasons.push("enables pay-per-use profiles".to_owned());
        }
        changes.push(AutomationFieldDiff {
            field: "allow_pay_per_use".to_owned(),
            before: existing.envelope.allow_pay_per_use.to_string(),
            after: allow_ppu.to_string(),
        });
        proposed.envelope.allow_pay_per_use = allow_ppu;
    }

    if let Some(report_mode) = patch.report_mode
        && report_mode != existing.envelope.report_mode
    {
        reasons.push("changes the report mode".to_owned());
        changes.push(AutomationFieldDiff {
            field: "report_mode".to_owned(),
            before: format!("{:?}", existing.envelope.report_mode),
            after: format!("{report_mode:?}"),
        });
        proposed.envelope.report_mode = report_mode;
    }

    if patch.complete {
        proposed.enabled = false;
        proposed.paused_reason = Some(PausedReason::Completed);
        proposed.paused_error = None;
    } else if let Some(enabled) = patch.enabled
        && enabled != existing.enabled
    {
        if enabled {
            if existing.paused_reason != Some(PausedReason::Agent) {
                reasons.push("re-enables a paused automation".to_owned());
            }
            proposed.enabled = true;
            proposed.paused_reason = None;
            proposed.paused_error = None;
        } else {
            proposed.enabled = false;
            proposed.paused_reason = Some(PausedReason::Agent);
        }
        changes.push(AutomationFieldDiff {
            field: "enabled".to_owned(),
            before: existing.enabled.to_string(),
            after: enabled.to_string(),
        });
    }

    if reasons.is_empty() {
        Ok(UpdateCheck::Autonomous(proposed))
    } else {
        Ok(UpdateCheck::NeedsApproval {
            proposed,
            reasons,
            changes,
        })
    }
}
