use super::{
    Gateway, Result as Answer,
    github::GitHub,
    kept::{Kept, Result, Source, Trouble},
};
use meh_link::{api::GitHubRepository, build::hex};
use meh_proto::{id::DeviceId, known::Known, words::read_time};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Duration};

pub type Repositories = Kept<OfAccount>;

const PAGES: usize = 5;
const A_PAGE: usize = 100;
const SIGNED_OUT: Trouble = Trouble::SignedOut("GitHub");

const QUERY: &str = "query($first: Int!, $after: String) { viewer { repositories(
    first: $first, after: $after, orderBy: {field: PUSHED_AT, direction: DESC},
    affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER],
    ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER]
) { totalCount nodes { nameWithOwner url pushedAt isArchived } pageInfo { hasNextPage endCursor } } } }";

pub struct OfAccount(GitHub);

impl OfAccount {
    pub fn on(github: GitHub) -> Repositories {
        Kept::new(Self(github), BTreeMap::new(), |_, _| {})
    }

    async fn page(&self, after: Option<&str>) -> Result<Value> {
        let variables = json!({"first": A_PAGE, "after": after});
        let (mut said, errors) = self.0.ask(QUERY, variables).await?;
        let mut viewer = said["viewer"].take();
        if !viewer.is_object() {
            let why = errors.first().and_then(|error| error["message"].as_str());
            let why = why.unwrap_or("GitHub didn't say what's yours");
            return Err(Trouble::Refused(why.to_owned()));
        }
        Ok(viewer["repositories"].take())
    }

    async fn all(&self) -> Result<Vec<GitHubRepository>> {
        let mut all = vec![];
        let mut after = None;
        for _ in 0..PAGES {
            let page = self.page(after.as_deref()).await?;
            let nodes = page["nodes"].as_array().into_iter().flatten();
            all.extend(nodes.filter_map(repository));
            let info = &page["pageInfo"];
            after = info["endCursor"].as_str().map(str::to_owned);
            if info["hasNextPage"] != true || after.is_none() {
                break;
            }
        }
        Ok(all)
    }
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

impl Source for OfAccount {
    type Key = String;
    type Value = Vec<GitHubRepository>;

    async fn peek(&self, accounts: &[String]) -> Result<BTreeMap<String, Result<String>>> {
        let mut marks = BTreeMap::new();
        for who in accounts {
            let first = self.page(None).await;
            let mark = first.map(|page| hex(Sha256::new_with_prefix(page.to_string())));
            marks.insert(who.clone(), mark);
        }
        Ok(marks)
    }

    async fn read(
        &self,
        accounts: &[String],
    ) -> Result<BTreeMap<String, Result<Vec<GitHubRepository>>>> {
        let mut found = BTreeMap::new();
        for who in accounts {
            found.insert(who.clone(), self.all().await);
        }
        Ok(found)
    }
}

impl Gateway {
    pub async fn repositories(
        &self,
        device: DeviceId,
        at_most: Duration,
    ) -> Answer<Known<Vec<GitHubRepository>>> {
        let who = {
            let core = self.core();
            core.only_clients(device, "list your repositories")?;
            let github = core.index.github.clone();
            github.who.filter(|_| !github.is_over)
        };
        let who = who.ok_or(SIGNED_OUT)?;
        let listed = self.0.repositories.get(&who, at_most).await;
        let core = self.core();
        let now = &core.index.github.who;
        if *now != Some(who) {
            self.0
                .repositories
                .keep_only(&now.iter().cloned().collect());
            return Err(SIGNED_OUT.into());
        }
        Ok(listed?)
    }
}
