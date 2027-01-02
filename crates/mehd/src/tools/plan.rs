use super::{Answer, projects, saved_call};
use crate::{
    cli_error::CliError,
    local_device::LocalDevice,
    now_ms,
    worker::{
        plans::advanced,
        suggestions::{MOST_SUGGESTIONS, MayOffer},
    },
};
use meh_daemon_common::formatting::error_string;
use meh_proto::{
    event::{EventKind, Offer, OtherProject, PlanItem, PlanStatus, Suggestion, SuggestionEnd},
    id::{SuggestionId, ThreadId},
};
use serde::{Deserialize, Serialize};

const MOST_STEPS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Scope {
    FirstTask,
    Continuation,
    NewTask,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Pending,
    InProgress,
    Completed,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    content: String,
    status: Status,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Update {
    items: Option<Vec<Step>>,
    scope: Option<Scope>,
    #[serde(default)]
    advance: bool,
    #[serde(default)]
    done: Vec<usize>,
    start: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suggested {
    title: String,
    prompt: String,
    why: Option<String>,
    project: Option<String>,
    #[serde(default)]
    subthread: bool,
    #[serde(default)]
    ask: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stale {
    title: String,
}

#[derive(Serialize)]
struct PlanReply<'a> {
    total: usize,
    in_progress: Vec<usize>,
    completed: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    all_done: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<&'a str>,
}

fn filled(text: &str, name: &str) -> Result<String, CliError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(CliError::usage(format!("{name} is empty")));
    }
    Ok(text.to_owned())
}

fn whole(items: Vec<Step>) -> Result<Vec<PlanItem>, CliError> {
    if items.is_empty() || items.len() > MOST_STEPS {
        let why = format!("a plan has 1 to {MOST_STEPS} steps");
        return Err(CliError::usage(why));
    }
    let item = |step: Step| {
        Ok(PlanItem {
            text: filled(&step.content, "a step's content")?,
            status: match step.status {
                Status::Pending => PlanStatus::Pending,
                Status::InProgress => PlanStatus::Doing,
                Status::Completed => PlanStatus::Done,
            },
        })
    };
    items.into_iter().map(item).collect()
}

fn moved_on(mut steps: Vec<PlanItem>, update: &Update) -> Result<Vec<PlanItem>, CliError> {
    let all = steps.len();
    if all == 0 {
        return Err(CliError::usage("there's no plan yet: send items"));
    }
    if !update.advance && update.done.is_empty() && update.start.is_none() {
        return Err(CliError::usage("send items, advance, done, or start"));
    }
    if update.advance && (!update.done.is_empty() || update.start.is_some()) {
        return Err(CliError::usage("don't combine advance with done or start"));
    }
    if let Some(start) = update.start
        && update.done.contains(&start)
    {
        return Err(CliError::usage(
            "don't mark the same step in both done and start",
        ));
    }
    let numbers = update.done.iter().chain(&update.start);
    if numbers.into_iter().any(|step| !(1..=all).contains(step)) {
        let why = format!("the plan has {all} steps, counted from 1. Nothing changed");
        return Err(CliError::usage(why));
    }
    for step in &update.done {
        steps[step - 1].status = PlanStatus::Done;
    }
    if let Some(step) = update.start {
        steps[step - 1].status = PlanStatus::Doing;
    }
    Ok(if update.advance {
        advanced(steps)
    } else {
        steps
    })
}

fn standing(steps: &[PlanItem], hint: Option<&str>) -> String {
    let in_progress: Vec<usize> = (1..)
        .zip(steps)
        .filter(|(_, step)| step.status == PlanStatus::Doing)
        .map(|(at, _)| at)
        .collect();
    let completed = steps
        .iter()
        .filter(|step| step.status == PlanStatus::Done)
        .count();
    let all_done = completed == steps.len();
    let warning = (in_progress.len() > 1).then_some("keep one step in_progress");
    serde_json::to_string(&PlanReply {
        total: steps.len(),
        in_progress,
        completed,
        all_done,
        warning,
        hint,
    })
    .unwrap_or_default()
}

pub async fn update(
    local_device: &LocalDevice,
    thread: ThreadId,
    mut update: Update,
    call_id: Option<&str>,
) -> Answer {
    let worker = local_device.worker();
    let mut hint = None;
    let items = match update.items.take() {
        Some(items) => {
            if update.advance || !update.done.is_empty() || update.start.is_some() {
                return Err(CliError::usage(
                    "don't combine items with advance, done, or start",
                ));
            }
            let items = whole(items)?;
            if update.scope == Some(Scope::NewTask)
                && !worker.is_chat(thread)
                && !worker.is_space(thread)
                && worker.may_offer(thread).map_err(error_string)? == MayOffer::Yes
            {
                let why = "a new task starts with a question, not a plan: the person decides \
                           if it gets a thread of its own";
                return Err(CliError::refused(why)
                    .hint("thread_suggest with ask: true, and then end your turn"));
            }
            if update.scope.is_none() {
                hint = Some("send scope with the next whole plan");
            }
            items
        }
        None => moved_on(worker.plan(thread).map_err(error_string)?, &update)?,
    };
    let reply = standing(&items, hint);
    let plan = EventKind::Plan { items };
    worker
        .record_tool(thread, plan, saved_call(call_id, &reply))
        .await
        .map_err(error_string)?;
    Ok(reply)
}

fn not_asked(why: &str, project: Option<&OtherProject>) -> String {
    match project {
        Some(OtherProject { name, .. }) => serde_json::json!({
            "offered": false,
            "reason": why,
            "project": name,
            "next": "thread_suggest",
            "note": format!(
                "Belongs in {name}; don't do it here—call thread_suggest with the same project \
                 and ask: false."
            ),
        })
        .to_string(),
        None => serde_json::json!({
            "offered": false,
            "reason": why,
            "next": "do_here",
            "note": "Do the task here: call plan_update with scope new_task, then proceed.",
        })
        .to_string(),
    }
}

async fn ask_before_starting(
    local_device: &LocalDevice,
    thread: ThreadId,
    offer: Offer,
    call_id: Option<&str>,
) -> Answer {
    let worker = local_device.worker();
    if worker.is_space(thread) {
        let why = "a space can be about anything. Do it here";
        return Err(CliError::refused(why).hint("thread_start, to delegate work to a subthread"));
    }
    if worker.is_chat(thread) && offer.project.is_none() {
        return Err(CliError::refused(
            "a chat can be about anything. Do it here",
        ));
    }
    let why_not = match worker.may_offer(thread).map_err(error_string)? {
        MayOffer::NobodyAsked => Some("no person started this turn"),
        MayOffer::Settled => Some("the person already answered"),
        MayOffer::Yes => None,
    };
    if let Some(why_not) = why_not {
        return Ok(not_asked(why_not, offer.project.as_ref()));
    }
    let reply = serde_json::json!({
        "offered": true,
        "next": "end_turn",
        "note": "Don't start the task; end your turn without repeating the question. If they \
                 choose to do it here, it arrives as a message.",
    })
    .to_string();
    worker
        .offer_tool(thread, offer, saved_call(call_id, &reply))
        .await
        .map_err(error_string)?;
    Ok(reply)
}

pub async fn suggest(
    local_device: &LocalDevice,
    thread: ThreadId,
    noticed: Suggested,
    call_id: Option<&str>,
) -> Answer {
    let title = filled(&noticed.title, "title")?;
    let prompt = filled(&noticed.prompt, "prompt")?;
    let project = projects::other(local_device, thread, noticed.project.as_deref()).await?;
    if noticed.ask {
        let offer = Offer {
            title,
            prompt,
            project,
            subthread: noticed.subthread,
        };
        return ask_before_starting(local_device, thread, offer, call_id).await;
    }
    let worker = local_device.worker();
    let its_own = worker.target(thread).map_err(error_string)?;
    if its_own.space().is_some() && project.is_none() {
        local_device.until_ready().await?;
        if local_device.state().chat_for(its_own).is_none() {
            return Err(CliError::refused(
                "this space has no chat room yet, so pass a project or update the gateway",
            )
            .hint("project_list, to see projects"));
        }
    }
    let why = filled(noticed.why.as_deref().unwrap_or_default(), "why")?;
    let open = worker.suggestions(thread).map_err(error_string)?;
    let same = open
        .iter()
        .find(|its| its.title.eq_ignore_ascii_case(&title));
    if let Some(same) = same {
        let place = |its: &Option<OtherProject>| its.as_ref().map(|its| its.id);
        if place(&same.project) != place(&project) {
            let why = "you suggested something with that title for another project";
            return Err(CliError::refused(why).hint("a title that says which project it's for"));
        }
        if same.subthread != noticed.subthread {
            let why = "you suggested something with that title as another kind of thread";
            return Err(CliError::refused(why)
                .hint("a distinct title, or thread_unsuggest the old one first"));
        }
        return Ok(serde_json::json!({
            "suggested": false,
            "already_open": true,
            "title": same.title,
        })
        .to_string());
    }
    if worker
        .suggested_in_this_turn(thread)
        .map_err(error_string)?
        >= MOST_SUGGESTIONS
    {
        let why = format!("{MOST_SUGGESTIONS} suggestions in a turn are the most there can be");
        return Err(CliError::refused(why).hint("mentioning it in your answer"));
    }
    let mut reply = serde_json::json!({
        "suggested": true,
        "title": title,
    });
    if let Some(project) = &project {
        reply["project"] = serde_json::json!(project.name);
    }
    let reply = reply.to_string();
    let suggestion = Suggestion {
        id: SuggestionId::made_at(now_ms()),
        title,
        why,
        prompt,
        project,
        subthread: noticed.subthread,
    };
    let suggested = worker
        .suggest_tool(thread, suggestion, saved_call(call_id, &reply))
        .await;
    suggested.map_err(error_string)?;
    Ok(reply)
}

pub async fn unsuggest(
    local_device: &LocalDevice,
    thread: ThreadId,
    stale: Stale,
    call_id: Option<&str>,
) -> Answer {
    let worker = local_device.worker();
    let open = worker.suggestions(thread).map_err(error_string)?;
    let title = stale.title.trim();
    let its = open
        .iter()
        .find(|its| its.title.eq_ignore_ascii_case(title));
    let Some(its) = its else {
        let why = format!("no suggestion called \"{title}\" is open. It may have been started");
        return Err(CliError::from(why));
    };
    let end = SuggestionEnd::Withdrawn;
    let reply = serde_json::json!({
        "withdrawn": true,
        "title": its.title,
    })
    .to_string();
    let ended = worker
        .end_suggestion_tool(thread, its.id, end, saved_call(call_id, &reply))
        .await;
    ended.map_err(error_string)?;
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::ProjectId;
    use serde_json::{Value, json};

    fn read(update: Value) -> Update {
        serde_json::from_value(update).unwrap()
    }

    fn plan() -> Vec<PlanItem> {
        let items = json!({"items": [
            {"content": "Read it", "status": "in_progress"},
            {"content": "Fix it", "status": "pending"},
            {"content": "Test it", "status": "pending"},
        ]});
        whole(read(items).items.unwrap()).unwrap()
    }

    fn after(update: Value) -> Result<Value, String> {
        let steps = moved_on(plan(), &read(update));
        steps
            .map(|steps| serde_json::from_str(&standing(&steps, None)).unwrap())
            .map_err(|problem| problem.text)
    }

    #[test]
    fn what_belongs_in_another_project_is_never_sent_back_to_this_one() {
        let here: Value = serde_json::from_str(&not_asked("already answered", None)).unwrap();
        assert_eq!(here["offered"], false);
        assert_eq!(here["next"], "do_here");
        let web = OtherProject {
            id: ProjectId::made_at(1),
            name: "web".into(),
        };
        let said: Value = serde_json::from_str(&not_asked("already answered", Some(&web))).unwrap();
        assert_eq!(said["offered"], false);
        assert_eq!(said["project"], "web");
        assert_eq!(said["next"], "thread_suggest");
        assert!(said["note"].as_str().unwrap().contains("ask: false"));
    }

    #[test]
    fn a_plan_moves_on_by_number_or_by_one() {
        let second = Ok(json!({"total": 3, "in_progress": [2], "completed": 1}));
        assert_eq!(after(json!({"advance": true})), second);
        assert_eq!(after(json!({"done": [1], "start": 2})), second);
        let done = after(json!({"done": [1, 2, 3]})).unwrap();
        assert_eq!(
            done,
            json!({"total": 3, "in_progress": [], "completed": 3, "all_done": true})
        );
        let two = after(json!({"start": 3})).unwrap();
        assert_eq!(
            two,
            json!({
                "total": 3,
                "in_progress": [1, 3],
                "completed": 0,
                "warning": "keep one step in_progress",
            })
        );
    }

    #[test]
    fn a_step_that_isnt_there_or_conflicting_fields_change_nothing() {
        for update in [
            json!({"done": [4]}),
            json!({"start": 0}),
            json!({}),
            json!({"advance": true, "start": 2}),
            json!({"advance": true, "done": [1]}),
            json!({"done": [2], "start": 2}),
        ] {
            assert!(after(update.clone()).is_err(), "{update}");
        }
        assert!(moved_on(vec![], &read(json!({"advance": true}))).is_err());
        assert!(whole(vec![]).is_err());
    }
}
