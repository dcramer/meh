use meh_link::shared::State;
use meh_proto::{id::ProjectId, thread::ThreadTarget};
use serde_json::{Value, json};

pub fn add_coverage(
    listed: &mut Value,
    settings: &State,
    target: ThreadTarget,
    whole_group: bool,
    is_on: impl Fn(ProjectId) -> bool,
) {
    let Some(space) = target.space() else {
        return;
    };
    let (mut on, mut off) = (vec![], vec![]);
    for (id, project) in settings.linked_projects(space) {
        let its = if is_on(id) { &mut on } else { &mut off };
        its.push(project.name_with_repository());
    }
    on.sort();
    off.sort();
    listed["used_in"] = json!({
        "whole_group": whole_group,
        "linked_projects_on": on,
        "linked_projects_off": off,
    });
}
