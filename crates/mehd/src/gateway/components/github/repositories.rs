use super::{Found, Look, State, Wanted, asks, found};
use crate::{
    gateway::{
        Gateway, Result, View,
        shared::{
            access::Caller,
            github::GitHub,
            trouble::{Result as Asked, Trouble},
        },
    },
    now_ms,
};
use meh_link::{
    api::{
        GitHubRepository,
        github::GetRepositories,
        work::{Key, Kind},
    },
    build::hex,
};
use meh_proto::{known::Known, words::read_time};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;

const PAGES: usize = 5;
const A_PAGE: usize = 100;

const QUERY: &str = "query($first: Int!, $after: String) { viewer { repositories(
    first: $first, after: $after, orderBy: {field: PUSHED_AT, direction: DESC},
    affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER],
    ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER]
) { totalCount nodes { nameWithOwner url pushedAt isArchived } pageInfo { hasNextPage endCursor } } } }";

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Listed {
    known: Known<Vec<GitHubRepository>>,
    mark: String,
    look: u64,
}

pub async fn get_repositories(
    gateway: Gateway,
    _: Caller,
    asked: GetRepositories,
) -> Result<Known<Vec<GitHubRepository>>> {
    let at_most = Duration::from_secs(asked.at_most);
    let (who, wanted) = gateway.with(|core| {
        let view = core.view();
        let who = whose(&view).ok_or_else(|| view.github().why_not());
        (who, Wanted::since(&view, at_most, now_ms()))
    });
    let who = who?;
    let find = |view: &mut View| {
        if whose(view).as_ref() != Some(&who) {
            return Err(view.github().why_not().into());
        }
        let now = now_ms();
        let listed = view.mine::<State>().repositories.as_ref();
        let listed = listed.filter(|its| wanted.is_met_by(&its.known, its.look, now));
        if let Some(listed) = listed {
            return Ok(Found::There(listed.known.clone()));
        }
        let key = Key::new(Kind::Repositories, "");
        asks(view, key, looks(gateway.clone()))
    };
    found(&gateway, find).await
}

pub fn listed(view: &View) -> Option<Vec<GitHubRepository>> {
    let its = view.mine::<State>().repositories.as_ref()?;
    Some(its.known.is.clone())
}

fn whose(view: &View) -> Option<String> {
    let github = &view.index().github;
    github.who.clone().filter(|_| !github.is_over)
}

async fn looks(gateway: Gateway) -> Asked<()> {
    let (github, look) = gateway.with(|core| {
        let mut view = core.view();
        (view.github().clone(), Look::begins(&mut view, now_ms()))
    });
    let first = match page(&github, None).await {
        Ok(first) => first,
        Err(trouble) => return failed(&gateway, &look, trouble),
    };
    let mark = hex(Sha256::new_with_prefix(first.to_string()));
    let is_same = gateway.with(|core| {
        let mut view = core.view();
        let listed = view.mine_mut::<State>().repositories.as_mut();
        let Some(listed) = listed.filter(|its| its.mark == mark && its.look < look.number) else {
            return false;
        };
        (listed.known.as_of_ms, listed.known.trouble) = (look.asked_ms, None);
        listed.look = look.number;
        true
    });
    if is_same {
        return Ok(());
    }
    let is = match all(&github, first).await {
        Ok(is) => is,
        Err(trouble) => return failed(&gateway, &look, trouble),
    };
    gateway.with(|core| {
        let mut view = core.view();
        if !look.counts(&view) {
            return Err(view.github().why_not());
        }
        view.mine_mut::<State>().repositories = Some(Listed {
            known: Known {
                is,
                as_of_ms: look.asked_ms,
                trouble: None,
            },
            mark,
            look: look.number,
        });
        Ok(())
    })
}

fn failed(gateway: &Gateway, look: &Look, trouble: Trouble) -> Asked<()> {
    gateway.with(|core| {
        let mut view = core.view();
        if !look.counts(&view) {
            return Err(view.github().why_not());
        }
        let Some(listed) = &mut view.mine_mut::<State>().repositories else {
            return Err(trouble);
        };
        listed.known.trouble = Some(trouble.to_string());
        listed.look = look.number;
        Ok(())
    })
}

async fn page(github: &GitHub, after: Option<&str>) -> Asked<Value> {
    let variables = json!({"first": A_PAGE, "after": after});
    let (mut said, errors) = github.ask(QUERY, variables).await?;
    let mut viewer = said["viewer"].take();
    if !viewer.is_object() {
        let why = errors.first().and_then(|error| error["message"].as_str());
        let why = why.unwrap_or("GitHub didn't say what's yours");
        return Err(Trouble::Refused(why.to_owned()));
    }
    Ok(viewer["repositories"].take())
}

async fn all(github: &GitHub, first: Value) -> Asked<Vec<GitHubRepository>> {
    let (mut found, mut page) = (vec![], first);
    for number in 1..=PAGES {
        let nodes = page["nodes"].as_array().into_iter().flatten();
        found.extend(nodes.filter_map(repository));
        let info = &page["pageInfo"];
        let Some(after) = info["endCursor"].as_str().map(str::to_owned) else {
            break;
        };
        if info["hasNextPage"] != true || number == PAGES {
            break;
        }
        page = self::page(github, Some(&after)).await?;
    }
    Ok(found)
}

fn repository(node: &Value) -> Option<GitHubRepository> {
    if node["isArchived"] == true {
        return None;
    }
    Some(GitHubRepository {
        name: node["nameWithOwner"].as_str()?.to_owned(),
        remote: format!("{}.git", node["url"].as_str()?),
        pushed_ms: node["pushedAt"].as_str().and_then(read_time).unwrap_or(0),
    })
}
