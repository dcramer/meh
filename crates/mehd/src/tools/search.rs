use super::{Answer, everyone, everyone_in_group, projects, thread_identifier};
use crate::{cli_error::CliError, local_device::LocalDevice, now_ms};
use meh_daemon_common::formatting::{error_string, relative_time};
use meh_link::{
    api::{
        threads::{SearchThreads, TargetKind},
        worker_rpc,
    },
    search::By,
};
use meh_proto::{id::ThreadId, thread::ThreadTarget};
use serde::{Deserialize, Serialize};
use std::ops::Not;

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 20;
const PER_DEVICE_CAP: usize = 20;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum SearchScope {
    Project,
    Chats,
    Spaces,
    All,
}

impl SearchScope {
    fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Chats => "chats",
            Self::Spaces => "spaces",
            Self::All => "all",
        }
    }
}

#[derive(Serialize)]
struct SearchMatch<'a> {
    thread: String,
    title: &'a str,
    when: String,
    at: u64,
    #[serde(skip_serializing_if = "Not::not")]
    from_thread: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    space: Option<String>,
    #[serde(skip_serializing_if = "Not::not")]
    chat: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<&'a str>,
    snippet: &'a str,
}

#[derive(Serialize)]
struct SearchReply<'a> {
    matches: Vec<SearchMatch<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    space: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<&'static str>,
    #[serde(skip_serializing_if = "Not::not")]
    truncated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unsearched_devices: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Look {
    #[serde(default)]
    pub words: String,
    pub file: Option<String>,
    pub scope: Option<SearchScope>,
    pub limit: Option<usize>,
}

fn search_scope_matches_target(scope: SearchScope, target: ThreadTarget) -> bool {
    match scope {
        SearchScope::Project => target.project().is_some(),
        SearchScope::Chats => target.is_chat(),
        SearchScope::Spaces => target.space().is_some(),
        SearchScope::All => false,
    }
}

pub(super) async fn search(
    local_device: &LocalDevice,
    own: ThreadId,
    target: ThreadTarget,
    explicit_project: bool,
    asked: Look,
) -> Answer {
    let Look {
        words,
        file,
        scope,
        limit,
    } = asked;
    let has_file = file.as_ref().is_some_and(|file| !file.trim().is_empty());
    if !has_file && !words.contains(char::is_alphanumeric) {
        return Err(CliError::usage("give a word or a file to look for"));
    }
    if explicit_project && scope.is_some_and(|scope| !search_scope_matches_target(scope, target)) {
        return Err(CliError::usage("don't combine project with that scope"));
    }
    let own_target = local_device.worker().target(own).map_err(error_string)?;
    let state = local_device.state();
    let effective_scope = if explicit_project {
        SearchScope::Project
    } else {
        scope.unwrap_or_else(|| match own_target.space().is_some() {
            true => SearchScope::All,
            false => SearchScope::Project,
        })
    };
    if !explicit_project
        && effective_scope != SearchScope::Project
        && !(own_target.is_chat() && effective_scope == SearchScope::Chats)
    {
        projects::own_that_reaches_others(local_device, own)?;
    }
    let reply_empty = |scope_label: Option<&'static str>| {
        serde_json::to_string(&SearchReply {
            matches: vec![],
            project: None,
            space: None,
            scope: scope_label,
            truncated: false,
            unsearched_devices: vec![],
        })
        .map_err(error_string)
        .map_err(CliError::from)
    };
    let (search, in_group_of, single_target, top_scope) = if explicit_project {
        let search = SearchThreads {
            words,
            project: target.project(),
            chat: target.chat(),
            space: target.space(),
            kind: None,
            file,
            knows_spaces: state.advanced.spaces || target.space().is_some(),
            knows_chats: true,
        };
        let top_scope = (target.is_chat() && target != own_target).then_some("chats");
        (search, None, Some(target), top_scope)
    } else {
        match effective_scope {
            SearchScope::Project => {
                if own_target.space().is_some() {
                    return Err(CliError::refused("a space has no project of its own")
                        .hint("pass project, or use scope chats, spaces, or all"));
                }
                let search = SearchThreads {
                    words,
                    project: own_target.project(),
                    chat: own_target.chat(),
                    space: None,
                    kind: None,
                    file,
                    knows_spaces: state.advanced.spaces,
                    knows_chats: true,
                };
                (search, None, Some(own_target), None)
            }
            SearchScope::Chats => {
                let chats = projects::chats_in_group(local_device, own_target);
                match chats.as_slice() {
                    [] => return reply_empty(Some("chats")),
                    [chat] => {
                        let chat_target = ThreadTarget::Chat(*chat);
                        let search = SearchThreads {
                            words,
                            project: None,
                            chat: Some(*chat),
                            space: None,
                            kind: None,
                            file,
                            knows_spaces: state.advanced.spaces,
                            knows_chats: true,
                        };
                        (search, None, Some(chat_target), Some("chats"))
                    }
                    _ => {
                        let search = SearchThreads {
                            words,
                            project: None,
                            chat: None,
                            space: None,
                            kind: Some(TargetKind::Chat),
                            file,
                            knows_spaces: state.advanced.spaces,
                            knows_chats: true,
                        };
                        (search, Some(own_target), None, Some("chats"))
                    }
                }
            }
            SearchScope::Spaces => {
                if !state.advanced.spaces {
                    return reply_empty(Some("spaces"));
                }
                let search = SearchThreads {
                    words,
                    project: None,
                    chat: None,
                    space: None,
                    kind: Some(TargetKind::Space),
                    file,
                    knows_spaces: true,
                    knows_chats: true,
                };
                (search, Some(own_target), None, Some("spaces"))
            }
            SearchScope::All => {
                let search = SearchThreads {
                    words,
                    project: None,
                    chat: None,
                    space: None,
                    kind: None,
                    file,
                    knows_spaces: state.advanced.spaces,
                    knows_chats: true,
                };
                (search, Some(own_target), None, Some("all"))
            }
        }
    };
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let found = local_device
        .ask(worker_rpc::Search {
            search,
            in_group_of,
        })
        .await?;
    let all = match single_target {
        Some(only) => everyone(local_device, own, only).await?.all,
        None => everyone_in_group(local_device, own, own_target).await?.all,
    };
    let mut hits_per_device = std::collections::BTreeMap::<meh_proto::id::DeviceId, usize>::new();
    for hit in &found.hits {
        if let Some(thread) = all.iter().find(|thread| thread.id == hit.thread) {
            *hits_per_device.entry(thread.listed.worker).or_default() += 1;
        }
    }
    let device_capped = hits_per_device
        .values()
        .any(|&count| count >= PER_DEVICE_CAP);
    let now = now_ms();
    let show_item_target = single_target.is_none();
    let mut matches: Vec<SearchMatch<'_>> = found
        .hits
        .iter()
        .filter(|hit| hit.thread != own)
        .filter_map(|hit| {
            let thread = all.iter().find(|thread| thread.id == hit.thread)?;
            let best = &hit.best;
            let (project, space, chat) = if show_item_target
                || single_target.is_some_and(|only| thread.listed.target != only)
            {
                match projects::label(local_device, thread.listed.target) {
                    projects::TargetLabel::Project(name) => (Some(name), None, false),
                    projects::TargetLabel::Space(name) => (None, Some(name), false),
                    projects::TargetLabel::Chat => (None, None, true),
                }
            } else {
                (None, None, false)
            };
            Some(SearchMatch {
                thread: thread_identifier(own_target, &all, thread),
                title: &thread.summary().title,
                when: relative_time(best.at_ms, now),
                at: best.seq,
                from_thread: best.by == By::Thread,
                project,
                space,
                chat,
                device: (thread.listed.worker != local_device.own())
                    .then_some(thread.computer.as_str()),
                snippet: &best.line,
            })
        })
        .collect();
    let truncated = matches.len() > limit || device_capped;
    matches.truncate(limit);
    let (top_project, top_space) = match single_target.filter(|only| *only != own_target) {
        Some(other) => match projects::label(local_device, other) {
            projects::TargetLabel::Project(name) => (Some(name), None),
            projects::TargetLabel::Space(name) => (None, Some(name)),
            projects::TargetLabel::Chat => (None, None),
        },
        None => (None, None),
    };
    let top_scope = top_scope
        .or_else(|| (effective_scope != SearchScope::Project).then_some(effective_scope.as_str()));
    let devices = local_device.state().devices;
    let unsearched_devices: Vec<String> = found
        .no_answer
        .iter()
        .filter_map(|id| devices.get(id).map(|device| device.name.clone()))
        .collect();
    serde_json::to_string(&SearchReply {
        matches,
        project: top_project,
        space: top_space,
        scope: top_scope,
        truncated,
        unsearched_devices,
    })
    .map_err(error_string)
    .map_err(CliError::from)
}
