use super::repositories::{
    self, ToList,
    reading::{RunsSql, read},
};
use crate::gateway::{
    Result, Step, View,
    shared::{
        github::{KnownRepository, Visit, Visited},
        permissions::{Approval, GuardedAction, Look, Moot, NamesRepository, Outcome, Prompt},
    },
};
use meh_link::{
    api::{Scope, permissions::Question},
    seen::on_one_line,
    shared::SignInUse,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const ISNT_SEEN: &str = "It can't be read from here, neither with git on the gateway's computer nor with GitHub's sign-in in meh, so nothing was added. The name may be wrong or an old one, or an account that can see it has to sign in to GitHub under Settings > Extensions";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookForRepository {
    pub repository: String,
}

impl NamesRepository for LookForRepository {
    fn repository(&self) -> &str {
        &self.repository
    }
}

pub async fn read_for_agents(
    Visited { known, clone }: Visited,
) -> crate::gateway::shared::error::Result<ToList> {
    let KnownRepository { name, commit, .. } = &known;
    let reading = read(&clone, (name, commit), RunsSql::Never).await?;
    Ok(ToList {
        known,
        has_skills: reading.has_skills,
        entries: reading.entries,
        packages: reading.packages,
    })
}

impl GuardedAction for LookForRepository {
    const NAME: &'static str = "repository_look";
    const SCOPES: &'static [Scope] = &[Scope::Admin];
    type Prepared = Visit<ToList>;

    fn subject(&self) -> String {
        self.repository.clone()
    }

    fn prompt(&self, view: &View) -> std::result::Result<Prompt, Moot> {
        let Self { repository } = self;
        let settings = &view.index().state;
        let is_listed = settings.extension_repositories.contains_key(repository);
        if is_listed && settings.sign_in_use(repository) != SignInUse::Never {
            return Err(Moot::Done(Outcome {
                says: format!("their repositories have {repository} already"),
                renews_agent: false,
                awaits: None,
            }));
        }
        Ok(Prompt {
            title: format!("Look for {repository} with your git sign-in"),
            doing: format!("Looking for {repository}"),
            done: format!("You let meh look for {repository}"),
            declined: format!("You didn't let meh look for {repository}"),
            question: Question {
                title: format!("Look for {repository}?"),
                text: "It can't be seen without a sign-in, so it's private or it isn't there. meh \
                       would use what git on the gateway's computer has, or GitHub's sign-in in \
                       meh. If it's there, it joins your repositories, its skills are listed too, \
                       all off, and the agent learns which extensions it has."
                    .to_owned(),
                button: "Look".to_owned(),
                ..Question::default()
            },
            basis: String::new(),
        })
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<Visit<ToList>> {
        look.read_repository_with_sign_in(approval, read_for_agents)
            .await
    }

    fn apply(step: &mut Step, approval: Approval<Self>, found: Visit<ToList>) -> Result<Outcome> {
        let Self { repository } = approval.into_action();
        if let Visit::Moved(to) = &found {
            let to = on_one_line(to);
            step.log_anyway(format!("didn't add {repository}, which leads to {to} now"));
        }
        let Visit::Read(found) = found else {
            return Ok(Outcome {
                says: ISNT_SEEN.to_owned(),
                renews_agent: false,
                awaits: None,
            });
        };
        let names = |is_usable: bool| {
            let all = found.entries.iter().filter(|its| !its.name.is_empty());
            let all = all.filter(|its| its.unusable.is_none() == is_usable);
            let names: BTreeSet<_> = all.map(|its| on_one_line(&its.name)).collect();
            names.into_iter().collect::<Vec<_>>().join(", ")
        };
        let (usable, unusable) = (names(true), names(false));
        repositories::list(step, &repository, SignInUse::ForThisName, found)?;
        let mut has = match usable.is_empty() {
            true => "It has no extensions that can be installed".to_owned(),
            false => format!(
                "Its extensions: {usable}. To install one, ask for extension_install again, with \
                 its name and this repository"
            ),
        };
        if !unusable.is_empty() {
            has = format!("{has}. What it also has, {unusable}, can't be used");
        }
        Ok(Outcome {
            says: format!("now {repository} is in their repositories. {has}"),
            renews_agent: false,
            awaits: None,
        })
    }
}
