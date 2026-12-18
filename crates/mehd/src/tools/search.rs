use super::{Answer, everyone, from_the_gateways_words};
use crate::{
    desk::Desk,
    names, now_ms,
    problem::Problem,
    words::{say, when},
};
use meh_link::{
    api::Ask,
    search::{Search, Searched},
};
use meh_proto::id::ThreadId;

pub async fn search(desk: &Desk, own: ThreadId, words: String, file: Option<String>) -> Answer {
    let has_file = file.as_ref().is_some_and(|file| !file.trim().is_empty());
    if !has_file && !words.contains(char::is_alphanumeric) {
        return Err(Problem::usage("give a word or a file to look for"));
    }
    let project = desk.worker().project(own).map_err(say)?;
    let search = Search {
        words,
        project: Some(project),
        file,
    };
    let found = desk.ask(Ask::Search { search }).await;
    let found: Searched =
        serde_json::from_value(found.map_err(from_the_gateways_words)?).map_err(say)?;
    let all = everyone(desk, own).await?;
    let hits = found.hits.iter().filter(|hit| hit.thread != own);
    let mut lines: Vec<_> = hits
        .filter_map(|hit| {
            let thread = all.iter().find(|thread| thread.id == hit.thread)?;
            let (name, title) = (names::name(&all, thread), &thread.summary().title);
            let (when, at, line) = (when(hit.at_ms, now_ms()), hit.seq, &hit.line);
            Some(format!("{name} \"{title}\", {when}, at {at}: {line}"))
        })
        .collect();
    if lines.is_empty() {
        lines.push("Nothing found.".to_owned());
    }
    let devices = desk.state().devices;
    let silent = found.no_answer.iter().filter_map(|id| devices.get(id));
    let silent: Vec<_> = silent.map(|device| device.name.as_str()).collect();
    if !silent.is_empty() {
        lines.push(format!(
            "Not searched, as they're offline or didn't answer: {}",
            silent.join(", ")
        ));
    }
    Ok(lines.join("\n"))
}
