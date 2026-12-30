use super::{
    Worktree, branch_ref, checked_out, checked_out_branch_ref, has_commits, saved_head_ref,
    synced_home_ref, uncommitted_snapshot_ref,
};
use crate::{
    git::{Result, git},
    repository::one_at_a_time,
};
use std::path::Path;

const LONGEST: usize = 40;
const ID: usize = 7;
const LONGEST_WORDS: usize = LONGEST - ID - 1;

pub fn slug(title: &str) -> String {
    let mut slug = words(title).unwrap_or_else(|| "thread".to_owned());
    slug.truncate(LONGEST);
    slug.truncate(slug.trim_end_matches('-').len());
    slug
}

fn words(title: &str) -> Option<String> {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    (!out.is_empty()).then(|| out.to_owned())
}

fn first_words(title: &str) -> Option<String> {
    let mut words = words(title)?;
    if words.len() > LONGEST_WORDS {
        let end = words[..=LONGEST_WORDS].rfind('-');
        words.truncate(end.unwrap_or(LONGEST_WORDS));
    }
    Some(words)
}

pub(super) fn new_names(title: &str) -> impl Iterator<Item = String> {
    let words = first_words(title).unwrap_or_else(|| "thread".to_owned());
    std::iter::repeat_with(move || {
        let id = rand::random::<u32>() >> (u32::BITS as usize - 4 * ID);
        format!("{id:0ID$x}-{words}")
    })
}

fn id_in(name: &str) -> Option<&str> {
    let (id, _) = name.split_once('-')?;
    let is_hex = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    (id.len() == ID && id.bytes().all(is_hex)).then_some(id)
}

pub(super) fn is_taken(repo: &Path, name: &str) -> Result<bool> {
    let branch = branch_ref(&format!("meh/{name}"));
    Ok(is_there(repo, &[&branch, &synced_home_ref(name)])? || has_saved_refs(repo, name)?)
}

fn has_saved_refs(repo: &Path, name: &str) -> Result<bool> {
    is_there(
        repo,
        &[
            &saved_head_ref(name),
            &uncommitted_snapshot_ref(name),
            &checked_out_branch_ref(name),
        ],
    )
}

fn is_there(repo: &Path, refs: &[&str]) -> Result<bool> {
    let ask = ["for-each-ref", "--count=1", "--format=%(refname)"];
    Ok(!git(repo, ask.iter().chain(refs))?.is_empty())
}

fn is_pushed(repo: &Path, branch: &str) -> Result<bool> {
    let own = branch_ref(branch);
    let follows = git(repo, ["for-each-ref", "--format=%(upstream)", &own])?;
    let there = format!("refs/remotes/*/{branch}");
    Ok(!follows.is_empty() || is_there(repo, &[&there])?)
}

fn named(branch: &str, title: &str) -> Option<String> {
    let id = branch.strip_prefix("meh/").and_then(id_in)?;
    Some(format!("meh/{id}-{}", first_words(title)?))
}

pub fn name_branch(repo: &Path, tree: &Worktree, title: &str) -> Result<Option<String>> {
    let Some(to) = named(&tree.branch, title) else {
        return Ok(None);
    };
    one_at_a_time(repo, || rename(repo, tree, to))
}

fn rename(repo: &Path, tree: &Worktree, to: String) -> Result<Option<String>> {
    let Some(now) = checked_out(tree)? else {
        return Ok(None);
    };
    if now != tree.branch {
        let was_renamed = now == to && !is_there(repo, &[&branch_ref(&tree.branch)])?;
        return Ok(was_renamed.then_some(now));
    }
    let is_known = has_commits(tree)? || is_pushed(repo, &now)? || has_saved_refs(repo, &now)?;
    if now == to || is_known {
        return Ok(None);
    }
    git(repo, ["branch", "-m", "--", &now, &to])?;
    Ok(Some(to))
}

pub fn is_named_after(title: &str, was: &str, now: &str) -> bool {
    named(was, title).is_some_and(|named| named == now)
}

pub fn available_branch_name(repo: &Path, now: &str, title: &str) -> Result<Option<String>> {
    let Some(to) = named(now, title) else {
        return Ok(None);
    };
    let is_known = is_pushed(repo, now)? || has_saved_refs(repo, now)?;
    Ok((to != now && !is_known).then_some(to))
}

#[cfg(test)]
mod tests;
