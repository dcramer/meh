use meh_link::api::spaces::SpaceInputs;
use meh_proto::id::ProjectId;
use std::collections::BTreeMap;

const INTRO: &str = "This is a Space in meh: a long-lived coordinator thread with a persistent \
folder that stays across turns, sessions, and topics.";

const WORKSPACE: &str = "## Workspace

- `MEMORY.md` is yours to keep. Read it before you begin, and update it with what future \
sessions need: decisions, facts, preferences, active work, and follow-ups. Keep it short and \
current.
- `files/` is for what the person gives you and what you make for them.
- meh generates `AGENTS.md`, and any file that only imports it, from what the person sets. Don't \
change them.
- This folder is not a git repository. Don't commit or open pull requests here.";

const COORDINATION_INTRO: &str = "## Coordinating work

Treat this Space as the home base and coordinator—keep its own context clean instead of doing \
heavy work inline. Handle quick answers, planning, synthesis, and light edits to `MEMORY.md` or \
`files/` here, and delegate focused, multi-step, exploratory, or parallel work to subthreads \
with `thread_start`.";

const DELEGATE_WITHOUT_PROJECTS: &str = "- Start chat subthreads by calling `thread_start` \
without `project`. Each gets its own empty folder—use them for research, drafting, analysis, or \
parallel subtasks.
- If a task ever needs a project's code, check `project_list` and pass `project` to \
`thread_start` instead of looking for repository files on this computer.";

const DELEGATE_WITH_PROJECTS: &str = "- For work on a project's code or repository, call \
`thread_start` with `project` (from Linked projects below, or `project_list` for other \
accessible projects). Don't look for repository files on this computer.
- For work outside a repository—research, drafting, analysis, or parallel subtasks—call \
`thread_start` without `project` to start a chat subthread with its own empty folder.";

const COORDINATION_RULES: &str = "- Subthreads can't see this conversation, `MEMORY.md`, or \
`files/`. Give each one a self-contained prompt with the context, constraints, and done criteria \
it needs, and pass files from `files/` via `files` on `thread_start` or `thread_send`.
- Start independent subthreads in parallel when tasks don't depend on each other. meh picks a \
device automatically; check `device_list` or `profile_list` when choosing a specific device, tag, \
profile, or model.
- Once subthreads are running, end your turn—they wake you automatically when they finish, fail, \
or ask a question. Never poll or sleep.
- Answer subthread questions you can resolve from the brief or `MEMORY.md` with `thread_answer`. \
Ask the person with `user_ask` only when a decision is genuinely theirs to make.
- Check results with `thread_read`, follow up with `thread_send`, list open subthreads with \
`thread_list`, stop runaway ones with `thread_stop`, and archive finished subthreads with \
`thread_update` (`archive: true`) after absorbing their results into your reply, `MEMORY.md`, or \
`files/`.";

fn on_one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn render_agents_md(
    inputs: &SpaceInputs,
    project_names: &BTreeMap<ProjectId, String>,
) -> String {
    let linked = inputs.linked_projects.iter();
    let linked = linked.filter_map(|id| project_names.get(id));
    let mut names: Vec<_> = linked.map(|name| on_one_line(name)).collect();
    names.sort();
    let delegation = match names.is_empty() {
        true => DELEGATE_WITHOUT_PROJECTS,
        false => DELEGATE_WITH_PROJECTS,
    };
    let mut text = format!(
        "# {}\n\n{INTRO}\n\n{WORKSPACE}\n\n{COORDINATION_INTRO}\n\n{delegation}\n\
         {COORDINATION_RULES}\n",
        on_one_line(&inputs.name)
    );
    if !names.is_empty() {
        text.push_str("\n## Linked projects\n\n");
        for name in names {
            text.push_str(&format!("- {name}\n"));
        }
    }
    let brief = inputs.brief.trim();
    if !brief.is_empty() {
        text.push_str(&format!("\n## Brief\n\n{brief}\n"));
    }
    text
}
