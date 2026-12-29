use super::{Answer, everyone, projects};
use crate::{cli_error::CliError, local_device::LocalDevice, names, now_ms};
use meh_daemon_common::formatting::{error_string, relative_time};
use meh_link::{
    api::{threads::SearchThreads, worker_rpc},
    placement::NOT_IN_A_PROJECT,
    search::By,
};
use meh_proto::{id::ThreadId, thread::ThreadTarget};
use serde::Serialize;
use std::ops::Not;

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 20;
const PER_DEVICE_CAP: usize = 20;

#[derive(Serialize)]
struct SearchMatch<'a> {
    thread: String,
    title: &'a str,
    when: String,
    at: u64,
    #[serde(skip_serializing_if = "Not::not")]
    from_thread: bool,
    snippet: &'a str,
}

#[derive(Serialize)]
struct SearchReply<'a> {
    matches: Vec<SearchMatch<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    #[serde(skip_serializing_if = "Not::not")]
    truncated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unsearched_devices: Vec<String>,
}

pub async fn search(
    local_device: &LocalDevice,
    own: ThreadId,
    target: ThreadTarget,
    words: String,
    file: Option<String>,
    limit: Option<usize>,
) -> Answer {
    let has_file = file.as_ref().is_some_and(|file| !file.trim().is_empty());
    if !has_file && !words.contains(char::is_alphanumeric) {
        return Err(CliError::usage("give a word or a file to look for"));
    }
    if target.space().is_some() {
        return Err(CliError::refused(NOT_IN_A_PROJECT));
    }
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let search = SearchThreads {
        words,
        project: target.project(),
        chat: target.chat(),
        file,
        knows_spaces: true,
        knows_chats: true,
    };
    let found = local_device.ask(worker_rpc::Search { search }).await?;
    let all = everyone(local_device, own, target).await?.all;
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
    let mut matches: Vec<SearchMatch<'_>> = found
        .hits
        .iter()
        .filter(|hit| hit.thread != own)
        .filter_map(|hit| {
            let thread = all.iter().find(|thread| thread.id == hit.thread)?;
            let best = &hit.best;
            Some(SearchMatch {
                thread: names::name(&all, thread),
                title: &thread.summary().title,
                when: relative_time(best.at_ms, now),
                at: best.seq,
                from_thread: best.by == By::Thread,
                snippet: &best.line,
            })
        })
        .collect();
    let truncated = matches.len() > limit || device_capped;
    matches.truncate(limit);
    let is_own = local_device.worker().target(own).map_err(error_string)? == target;
    let other_project =
        (!is_own && target.project().is_some()).then(|| projects::short_name(local_device, target));
    let devices = local_device.state().devices;
    let unsearched_devices: Vec<String> = found
        .no_answer
        .iter()
        .filter_map(|id| devices.get(id).map(|device| device.name.clone()))
        .collect();
    serde_json::to_string(&SearchReply {
        matches,
        project: other_project,
        truncated,
        unsearched_devices,
    })
    .map_err(error_string)
    .map_err(CliError::from)
}
