use super::GitHub;
use crate::gateway::shared::trouble::{Result, Trouble};
use meh_proto::skills::repository_of;
use serde_json::Value;

const JSON: &str = "application/vnd.github+json";
const ONLY_THE_COMMIT: &str = "application/vnd.github.sha";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub id: u64,
    pub name: String,
    pub commit: String,
    pub is_private: bool,
}

fn is_a_commit(text: &str) -> bool {
    text.len() >= 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn unreachable(_: reqwest::Error) -> Trouble {
    Trouble::Unreachable("GitHub")
}

impl GitHub {
    pub async fn head(&self, repository: &str) -> Result<Head> {
        if repository_of(repository) != Some(repository.to_ascii_lowercase()) {
            return Err(Trouble::Refused("that isn't a GitHub repository".into()));
        }
        let ask = self.rest(&format!("/repos/{repository}"));
        let said = self.answered(ask.header("accept", JSON)).await?;
        let said = said.bytes().await.map_err(unreachable)?;
        let said: Value =
            serde_json::from_slice(&said).map_err(|_| Trouble::Unreachable("GitHub"))?;
        let name = said["full_name"].as_str().unwrap_or(repository);
        let branch = said["default_branch"].as_str().unwrap_or("HEAD");
        Ok(Head {
            id: said["id"].as_u64().unwrap_or_default(),
            name: name.to_owned(),
            commit: self.newest_commit(repository, branch).await?,
            is_private: said["private"] != false,
        })
    }

    pub async fn newest_commit(&self, repository: &str, branch: &str) -> Result<String> {
        let branch: String = url::form_urlencoded::byte_serialize(branch.as_bytes()).collect();
        let ask = self.rest(&format!("/repos/{repository}/commits/{branch}"));
        let commit = self.answered(ask.header("accept", ONLY_THE_COMMIT)).await?;
        let commit = commit.text().await.map_err(unreachable)?;
        match is_a_commit(&commit) {
            true => Ok(commit),
            false => Err(Trouble::Refused("GitHub didn't say what's newest".into())),
        }
    }
}
