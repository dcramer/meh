use super::{LOOKS_WITHIN, Worktree};
use crate::git::{Result, git_within};
use meh_link::api::usage::Made;
use serde::{Deserialize, Serialize};

const MOST_ENTRIES: usize = 2000;
const A_SECOND_MS: u64 = 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MadeSince {
    pub made: Option<Made>,
    pub upto: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counted {
    pub upto: Option<String>,
    pub since_ms: u64,
}

pub fn made_since(tree: &Worktree, counted: &Counted, until_ms: Option<u64>) -> Result<MadeSince> {
    let most = format!("--max-count={MOST_ENTRIES}");
    let log = [
        "log",
        "--walk-reflogs",
        "--no-show-signature",
        "--date=raw",
        &most,
        "--format=%H %gd %gs",
        "HEAD",
        "--",
    ];
    let log = ask(tree, &log)?;
    let is_whole = (1..MOST_ENTRIES).contains(&log.lines().count());
    let is_later = |line: &&str| until_ms.is_some_and(|until| at_ms(line) >= until);
    let log: Vec<_> = log.lines().skip_while(is_later).collect();
    let upto = counted.upto.as_deref();
    let last = log.iter().position(|line| Some(*line) == upto);
    let last = last.or_else(|| {
        let is_old = |line: &&str| at_ms(line) + A_SECOND_MS <= counted.since_ms;
        let last = log.iter().position(is_old);
        last.or_else(|| is_whole.then_some(log.len()))
    });
    let made = last.map(|last| lines(tree, &commits(&log[..last])));
    let newest = log.first().map(|line| (*line).to_owned());
    Ok(MadeSince {
        made: made.transpose()?,
        upto: newest.or_else(|| counted.upto.clone()),
    })
}

fn at_ms(line: &str) -> u64 {
    let at = line.split_once("@{").map_or("", |(_, at)| at);
    let seconds = at
        .split_once(' ')
        .and_then(|(seconds, _)| seconds.parse().ok());
    seconds.unwrap_or(0_u64).saturating_mul(A_SECOND_MS)
}

fn ask(tree: &Worktree, args: &[&str]) -> Result<String> {
    let said = git_within(LOOKS_WITHIN, &tree.path, args, None)?;
    Ok(String::from_utf8_lossy(&said).into_owned())
}

fn commits<'a>(newest_first: &[&'a str]) -> Vec<&'a str> {
    let mut made = vec![];
    for line in newest_first.iter().rev() {
        let Some((commit, how)) = line.split_once(' ') else {
            continue;
        };
        let how = how.split_once("} ").map_or("", |(_, how)| how);
        if how.starts_with("commit: ") || how.starts_with("commit (initial): ") {
            made.push(commit);
        } else if how.starts_with("commit (amend): ")
            && let Some(last) = made.last_mut()
        {
            *last = commit;
        }
    }
    made
}

fn lines(tree: &Worktree, commits: &[&str]) -> Result<Made> {
    let mut made = Made {
        commits: commits.len() as u64,
        ..Made::default()
    };
    if commits.is_empty() {
        return Ok(made);
    }
    let show = ["show", "--numstat", "--no-show-signature", "--format="];
    let numbers = ask(tree, &[&show, commits, &["--"]].concat())?;
    for line in numbers.lines() {
        let mut each = line.split('\t').map(|it| it.parse().unwrap_or(0));
        made.added += each.next().unwrap_or(0);
        made.removed += each.next().unwrap_or(0);
    }
    Ok(made)
}

#[cfg(test)]
mod tests;
