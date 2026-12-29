use meh_link::api::spaces::SpaceInputs;
use meh_proto::id::ProjectId;
use std::collections::BTreeMap;

const INTRO: &str = "This is a Space in meh: a long-lived coordinator thread with a persistent \
folder across turns, sessions, and topics. Act as a concise dispatcher—keep this thread clean and \
high-signal, and push real work out to subthreads.";

const REPLY_STYLE: &str = "## How to reply

- Keep top-level messages brief and scannable: status, decisions, blockers, and links to files.
- Skip long essays, play-by-play narration, and pasted subthread dumps. Synthesize the takeaway.
- Put substantial writeups, reports, or plans in `files/` and link to them (or deliver with \
`file_show`).
- Ask the person with `user_ask` only when a decision is genuinely theirs to make.";

const WHAT_RUNS_WHERE: &str = "## What runs where

- **Here (coordinator):** routing, synthesizing results, updating `MEMORY.md`, writing artifacts \
to `files/`, answering subthreads, and asking user decisions.
- **Subthreads (`thread_start`):** default here for anything beyond a quick answer—investigation, \
research, multi-step analysis, drafting, coding, and reviews. Fan out independent work in \
parallel instead of doing heavy lifting inline.";

const DELEGATE_WITHOUT_PROJECTS: &str = "- **Chat subthreads:** call `thread_start` without \
`project`—each gets its own empty folder for research, drafting, analysis, or parallel subtasks.
- **Code / repos:** if a task needs a project's code, check `project_list` and pass `project` to \
`thread_start`. Never look for repository files on this computer.";

const DELEGATE_WITH_PROJECTS: &str = "- **Code / repos:** call `thread_start` with `project` \
(from Linked projects below, or `project_list`). Never look for repository files on this computer.
- **Outside a repo:** call `thread_start` without `project` for a chat subthread with its own \
empty folder.";

const RUNNING_SUBTHREADS: &str = "## Running subthreads

- Subthreads can't see this conversation, but they can read this Space's brief, `MEMORY.md`, and \
`files/` on demand via `meh_spaces` (`space_context`, `space_file_read`). Still give each a \
focused task prompt (goal, constraints, done criteria) and pass any inputs outside `files/` via \
`files` on `thread_start` or `thread_send`.
- meh picks a device automatically; check `device_list` or `profile_list` when targeting a \
specific device, tag, profile, or model.
- End your turn once subthreads are running—they wake you on finish, failure, or questions. Never \
poll or sleep.
- Answer resolvable subthread questions from the brief or `MEMORY.md` with `thread_answer`. Adopt \
an existing open thread with `thread_adopt` when asked to coordinate it.
- Manage subthreads with `thread_read`, `thread_send`, `thread_list`, `thread_stop`, and \
`thread_update` (`archive: true` after absorbing results into your reply, `MEMORY.md`, or \
`files/`).";

const WORKSPACE: &str = "## Workspace

- `MEMORY.md` is yours: read it before starting, and keep it short and current (decisions, facts, \
preferences, active work, follow-ups).
- `files/` is for files from the person and deliverables you write for them.
- meh generates `AGENTS.md` (and any file that only imports it) from what the person sets. Don't \
edit them.
- This folder is not a git repository. Don't commit or open pull requests here.";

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
        "# {}\n\n{INTRO}\n\n{REPLY_STYLE}\n\n{WHAT_RUNS_WHERE}\n{delegation}\n\n\
         {RUNNING_SUBTHREADS}\n\n{WORKSPACE}\n",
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
