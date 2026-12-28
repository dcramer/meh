use super::{Answer, projects, saved_call};
use crate::{
    formatting::error_string,
    local_device::LocalDevice,
    now_ms,
    problem::Problem,
    worker::{
        offers::{MOST_SUGGESTIONS, MayOffer},
        plans::advanced,
    },
};
use meh_proto::{
    event::{EventKind, Offer, OtherProject, PlanItem, PlanStatus, Suggestion, SuggestionEnd},
    id::{SuggestionId, ThreadId},
};
use serde::Deserialize;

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
struct Step {
    content: String,
    status: Status,
}

#[derive(Debug, Deserialize)]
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
pub struct Stale {
    title: String,
}

fn filled(text: &str, name: &str) -> Result<String, Problem> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Problem::usage(format!("{name} is empty")));
    }
    Ok(text.to_owned())
}

fn whole(items: Vec<Step>) -> Result<Vec<PlanItem>, Problem> {
    if items.is_empty() || items.len() > MOST_STEPS {
        let why = format!("a plan has 1 to {MOST_STEPS} steps");
        return Err(Problem::usage(why));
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

fn moved_on(mut steps: Vec<PlanItem>, update: &Update) -> Result<Vec<PlanItem>, Problem> {
    let all = steps.len();
    if all == 0 {
        return Err(Problem::usage("there's no plan yet: send items"));
    }
    if !update.advance && update.done.is_empty() && update.start.is_none() {
        return Err(Problem::usage("send items, advance, done or start"));
    }
    let numbers = update.done.iter().chain(&update.start);
    if numbers.into_iter().any(|step| !(1..=all).contains(step)) {
        let why = format!("the plan has {all} steps, counted from 1. Nothing changed");
        return Err(Problem::usage(why));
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

fn standing(steps: &[PlanItem]) -> String {
    let doing: Vec<_> = (1..)
        .zip(steps)
        .filter(|(_, step)| step.status == PlanStatus::Doing)
        .map(|(at, _)| at.to_string())
        .collect();
    let all = steps.len();
    match doing.as_slice() {
        [] if steps.iter().all(|step| step.status == PlanStatus::Done) => {
            "Every step is done.".to_owned()
        }
        [] => "No step is in progress.".to_owned(),
        [one] => format!("Step {one} of {all} is in progress."),
        many => format!(
            "Steps {} of {all} are in progress. Keep one.",
            many.join(", ")
        ),
    }
}

pub async fn update(
    local_device: &LocalDevice,
    thread: ThreadId,
    mut update: Update,
    call_id: Option<&str>,
) -> Answer {
    let worker = local_device.worker();
    let mut hint = "";
    let items = match update.items.take() {
        Some(items) => {
            let items = whole(items)?;
            if update.scope == Some(Scope::NewTask)
                && !worker.is_chat(thread)
                && worker.may_offer(thread).map_err(error_string)? == MayOffer::Yes
            {
                let why = "a new task starts with a question, not a plan: the person decides \
                           if it gets a thread of its own";
                return Err(Problem::refused(why)
                    .hint("thread_suggest with ask: true, and then end your turn"));
            }
            if update.scope.is_none() {
                hint = " Send scope with the next whole plan.";
            }
            items
        }
        None => moved_on(worker.plan(thread).map_err(error_string)?, &update)?,
    };
    let said = standing(&items);
    let reply = format!("{said}{hint}");
    let plan = EventKind::Plan { items };
    worker
        .record_tool(thread, plan, saved_call(call_id, &reply))
        .await
        .map_err(error_string)?;
    Ok(reply)
}

fn not_asked(why: &str, project: Option<&OtherProject>) -> String {
    match project {
        Some(OtherProject { name, .. }) => format!(
            "{why} It belongs in {name}, so don't do it here: call thread_suggest with the same \
             project and ask: false."
        ),
        None => format!(
            "{why} Do the task here: plan_update with the scope new_task, and then the work."
        ),
    }
}

async fn ask_before_starting(
    local_device: &LocalDevice,
    thread: ThreadId,
    offer: Offer,
    call_id: Option<&str>,
) -> Answer {
    let worker = local_device.worker();
    if worker.is_chat(thread) && offer.project.is_none() {
        return Err(Problem::refused("a chat can be about anything. Do it here"));
    }
    let why_not = match worker.may_offer(thread).map_err(error_string)? {
        MayOffer::NobodyAsked => Some("Not asked, because no person started this turn."),
        MayOffer::Settled => Some("Not asked again: the person already answered."),
        MayOffer::Yes => None,
    };
    if let Some(why_not) = why_not {
        return Ok(not_asked(why_not, offer.project.as_ref()));
    }
    let reply = "Asked. Don't start the task. End your turn now, without repeating the question. \
                 If they choose to do it here, that comes as a message."
        .to_owned();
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
    let why = filled(noticed.why.as_deref().unwrap_or_default(), "why")?;
    let open = worker.suggestions(thread).map_err(error_string)?;
    let same = open
        .iter()
        .find(|its| its.title.eq_ignore_ascii_case(&title));
    if let Some(same) = same {
        let place = |its: &Option<OtherProject>| its.as_ref().map(|its| its.id);
        if place(&same.project) != place(&project) {
            let why = "you suggested something with that title for another project";
            return Err(Problem::refused(why).hint("a title that says which project it's for"));
        }
        if same.subthread != noticed.subthread {
            let why = "you suggested something with that title as another kind of thread";
            return Err(Problem::refused(why)
                .hint("a distinct title, or thread_unsuggest the old one first"));
        }
        return Ok("You suggested that already, and it's still there. Carry on.".to_owned());
    }
    if worker
        .suggested_in_this_turn(thread)
        .map_err(error_string)?
        >= MOST_SUGGESTIONS
    {
        let why = format!("{MOST_SUGGESTIONS} suggestions in a turn are the most there can be");
        return Err(Problem::refused(why).hint("mentioning it in your answer"));
    }
    let reply =
        "Suggested. Nothing starts until the person says so. Don't wait for it, and carry on."
            .to_owned();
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
        return Err(Problem::from(why));
    };
    let end = SuggestionEnd::Withdrawn;
    let reply = "Taken back.".to_owned();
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

    fn after(update: Value) -> Result<String, String> {
        let steps = moved_on(plan(), &read(update));
        steps
            .map(|steps| standing(&steps))
            .map_err(|problem| problem.text)
    }

    #[test]
    fn what_belongs_in_another_project_is_never_sent_back_to_this_one() {
        assert!(not_asked("Not asked.", None).contains("Do the task here"));
        let web = OtherProject {
            id: ProjectId::made_at(1),
            name: "web".into(),
        };
        let said = not_asked("Not asked.", Some(&web));
        assert!(
            said.contains("don't do it here: call thread_suggest") && said.contains("ask: false"),
            "{said}"
        );
    }

    #[test]
    fn a_plan_moves_on_by_number_or_by_one() {
        let second = Ok("Step 2 of 3 is in progress.".to_owned());
        assert_eq!(after(json!({"advance": true})), second);
        assert_eq!(after(json!({"done": [1], "start": 2})), second);
        let done = after(json!({"done": [1, 2, 3]}));
        assert_eq!(done.unwrap(), "Every step is done.");
        let two = after(json!({"start": 3})).unwrap();
        assert_eq!(two, "Steps 1, 3 of 3 are in progress. Keep one.");
    }

    #[test]
    fn a_step_that_isnt_there_changes_nothing() {
        for update in [json!({"done": [4]}), json!({"start": 0}), json!({})] {
            assert!(after(update.clone()).is_err(), "{update}");
        }
        assert!(moved_on(vec![], &read(json!({"advance": true}))).is_err());
        assert!(whole(vec![]).is_err());
    }
}
