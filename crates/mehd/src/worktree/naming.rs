use super::{Result, Worktree, checked_out, git, has_commits, one_at_a_time, own_branch};
use std::path::Path;

const LONGEST: usize = 40;

pub fn slug(title: &str) -> String {
    words(title).unwrap_or_else(|| "thread".to_owned())
}

fn words(title: &str) -> Option<String> {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= LONGEST {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    (!out.is_empty()).then(|| out.to_owned())
}

pub(super) fn numbered(slug: &str) -> impl Iterator<Item = String> {
    (1_u32..).map(move |n| match n {
        1 => slug.to_owned(),
        n => format!("{slug}-{n}"),
    })
}

fn is_numbered(name: &str, slug: &str) -> bool {
    let rest = name.strip_prefix(slug);
    rest.is_some_and(|rest| {
        let number = rest.strip_prefix('-').map(str::parse::<u32>);
        rest.is_empty() || matches!(number, Some(Ok(2..)))
    })
}

pub(super) fn is_taken(repo: &Path, name: &str) -> Result<bool> {
    let branch = format!("refs/heads/meh/{name}");
    Ok(is_there(repo, &[&branch])? || was_put_away(repo, name)?)
}

fn was_put_away(repo: &Path, name: &str) -> Result<bool> {
    let [kept, uncommitted] = ["meh", "meh-uncommitted"].map(|of| format!("refs/{of}/{name}"));
    is_there(repo, &[&kept, &uncommitted])
}

fn is_there(repo: &Path, refs: &[&str]) -> Result<bool> {
    let ask = ["for-each-ref", "--count=1", "--format=%(refname)"];
    Ok(!git(repo, ask.iter().chain(refs))?.is_empty())
}

fn is_pushed(repo: &Path, branch: &str) -> Result<bool> {
    let own = format!("refs/heads/{branch}");
    let follows = git(repo, ["for-each-ref", "--format=%(upstream)", &own])?;
    let there = format!("refs/remotes/*/{branch}");
    Ok(!follows.is_empty() || is_there(repo, &[&there])?)
}

pub fn name_branch(repo: &Path, tree: &Worktree, title: &str) -> Result<Option<String>> {
    let Some(slug) = words(title) else {
        return Ok(None);
    };
    one_at_a_time(repo, || rename(repo, tree, &slug))
}

fn rename(repo: &Path, tree: &Worktree, slug: &str) -> Result<Option<String>> {
    let Some(now) = checked_out(tree)? else {
        return Ok(None);
    };
    let Some(name) = now.strip_prefix("meh/") else {
        return Ok(None);
    };
    let has_that_name = is_numbered(name, slug);
    if now != tree.branch {
        let was_renamed = has_that_name && !is_there(repo, &[&own_branch(tree)])?;
        return Ok(was_renamed.then_some(now));
    }
    let is_known = has_commits(tree)? || is_pushed(repo, &now)? || was_put_away(repo, name)?;
    if has_that_name || is_known {
        return Ok(None);
    }
    for name in numbered(slug) {
        if !is_taken(repo, &name)? {
            let to = format!("meh/{name}");
            git(repo, ["branch", "-m", "--", &now, &to])?;
            return Ok(Some(to));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
