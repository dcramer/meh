use meh_proto::profile::Harness;
use std::{
    fs,
    path::{Path, PathBuf},
};

const BY_SESSION: [&str; 5] = ["file-history", "session-env", "tasks", "todos", "debug"];

pub fn forget(harness: Harness, folder: &Path, session: &str) {
    if !is_whole(session) {
        return;
    }
    for path in files(harness, folder, session) {
        let gone = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(error) = gone {
            tracing::warn!("exception.message" = %error, "couldn't delete a session's file");
        }
    }
}

fn is_whole(session: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_hexdigit() || c == '-';
    session.len() == 36 && session.chars().all(is_plain)
}

fn files(harness: Harness, folder: &Path, session: &str) -> Vec<PathBuf> {
    match harness {
        Harness::ClaudeCode => {
            let starts = |path: &PathBuf| name(path).starts_with(session);
            let projects = inside(&folder.join("projects"));
            let own = BY_SESSION.map(|kind| folder.join(kind));
            let all = projects.into_iter().chain(own);
            all.flat_map(|folder| inside(&folder))
                .filter(starts)
                .collect()
        }
        Harness::Codex => {
            let ends = |path: &PathBuf| {
                let name = name(path);
                name.starts_with("rollout-") && name.contains(session)
            };
            let years = inside(&folder.join("sessions"));
            let days = years
                .iter()
                .flat_map(|year| inside(year))
                .flat_map(|month| inside(&month));
            let archived = folder.join("archived_sessions");
            days.chain([archived])
                .flat_map(|day| inside(&day))
                .filter(ends)
                .collect()
        }
        Harness::Antigravity => {
            let its = |path: &PathBuf| name(path).starts_with(session);
            let kinds = ["conversations", "brain"];
            let kinds = kinds.map(|kind| folder.join("antigravity-cli").join(kind));
            let all = kinds.iter().flat_map(|kind| inside(kind));
            all.filter(its).collect()
        }
    }
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn inside(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|entry| entry.path()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "019da681-1ae0-76b0-9d70-bf5ca4ed5d74";
    const OTHER: &str = "019d9c14-2b09-7e83-af9d-ee0eebf26090";

    fn write(folder: &Path, path: &str) {
        let path = folder.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "{}").unwrap();
    }

    fn left(folder: &Path) -> Vec<String> {
        let mut found = vec![];
        let mut folders = vec![folder.to_owned()];
        while let Some(at) = folders.pop() {
            for path in inside(&at) {
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let path = path.strip_prefix(folder).unwrap();
                    found.push(path.display().to_string());
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn only_that_sessions_files_go() {
        let name = format!("meh-sessions-{}", crate::desk::new_thread());
        let folder = std::env::temp_dir().join(name);
        for id in [OWN, OTHER] {
            for path in [
                format!("projects/-home-dana-api/{id}.jsonl"),
                format!("projects/-home-dana-api/{id}/subagents/one.jsonl"),
                format!("file-history/{id}/a@v1"),
                format!("sessions/2026/04/19/rollout-2026-04-19T09-09-32-{id}.jsonl"),
                format!("antigravity-cli/conversations/{id}.db"),
                format!("antigravity-cli/brain/{id}/plan.md"),
            ] {
                write(&folder, &path);
            }
        }
        write(&folder, "history.jsonl");
        forget(Harness::ClaudeCode, &folder, "019d");
        assert_eq!(left(&folder).len(), 13);
        forget(Harness::ClaudeCode, &folder, OWN);
        forget(Harness::Codex, &folder, OWN);
        forget(Harness::Antigravity, &folder, OWN);
        let left = left(&folder);
        assert_eq!(left.len(), 7, "{left:?}");
        assert!(left.iter().all(|path| !path.contains(OWN)), "{left:?}");
        fs::remove_dir_all(folder).unwrap();
    }
}
