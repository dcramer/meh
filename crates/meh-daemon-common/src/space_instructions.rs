use meh_link::api::spaces::SpaceInputs;
use meh_proto::id::ProjectId;
use std::collections::BTreeMap;

const HOW_IT_WORKS: &str = "This is a Space in meh: one long-lived thread with a folder of its \
own, which stays between turns and sessions.

- `MEMORY.md` is yours to keep. Read it before you begin, and write down what a later session \
needs: decisions, facts, preferences and open work. Keep it short and current.
- `files/` is for what the person gives you and what you make for them.
- meh writes `AGENTS.md`, and any file that only points to it, from what the person sets. Don't \
change them.
- This folder is no git repository. Work on a project's code belongs in a thread of that project: \
find it with `project_list`, and start one with `thread_start` and its `project`.";

fn on_one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn render_agents_md(
    inputs: &SpaceInputs,
    project_names: &BTreeMap<ProjectId, String>,
) -> String {
    let mut text = format!("# {}\n\n{HOW_IT_WORKS}\n", on_one_line(&inputs.name));
    let linked = inputs.linked_projects.iter();
    let linked = linked.filter_map(|id| project_names.get(id));
    let mut names: Vec<_> = linked.map(|name| on_one_line(name)).collect();
    names.sort();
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
