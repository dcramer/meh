use super::view_model::Another;
use crate::{
    api::endpoint::endpoint,
    shared::{
        ExtensionRepository, SignInUse, State,
        setting::{CantSet, Setting, has_room},
    },
};
use meh_proto::skills::repository_of;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddRepository {
    pub repository: String,
}

endpoint!(AddRepository: POST "/v2/extensions/repositories" (), Admin => ());

impl Setting for AddRepository {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if state.extension_repositories.contains_key(&self.repository) {
            state.allows_sign_in(&self.repository, SignInUse::Always);
            return Ok(());
        }
        if repository_of(&self.repository).as_ref() != Some(&self.repository) {
            let why = "that isn't a repository on GitHub, such as acme/tools";
            return Err(CantSet::because(why));
        }
        has_room(state.extension_repositories.len(), "repositories")?;
        let its = ExtensionRepository::default();
        let all = &mut state.extension_repositories;
        all.insert(self.repository.clone(), its);
        Ok(())
    }

    fn describe(&self, _: &State) -> String {
        format!("added the repository {}", self.repository)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveRepository {
    pub repository: String,
    #[serde(default)]
    pub extensions: BTreeSet<String>,
}

endpoint!(RemoveRepository: POST "/v2/extensions/repositories/remove" (), Admin => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddFromRepository {
    pub repository: u64,
    pub extension: String,
    pub mark: String,
    pub agrees_to: String,
}

endpoint!(
    AddFromRepository: POST "/v2/extensions/repositories/add" (), Admin => Option<Another>
);
