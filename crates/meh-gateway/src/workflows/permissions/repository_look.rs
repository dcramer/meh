use crate::{
    Result, Step, View,
    components::{
        extensions::{ExtensionWanted, Found, ToList, list_repository, skills_listing},
        skills::SkillsRead,
    },
    shared::{
        error,
        github::{Visit, Visited},
        permissions::{
            AnyAction, Approval, AskedBy, GuardedAction, Leads, Look, Moot, NamesRepository,
            Outcome, Prompt,
        },
    },
};
use meh_link::{
    api::{Scope, permissions::Question},
    shared::SignInUse,
    text_sanitize::on_one_line,
};
use meh_proto::id::ProjectId;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;

const LONGEST_WITH_SKILLS: Duration = Duration::from_secs(45);
const ASKED_BEFORE_AN_UPDATE: &str = "meh was updated since it was asked. Ask again";
const ISNT_SEEN: &str = "It can't be read from here, neither with git on the gateway's computer nor with GitHub's sign-in in meh, so nothing was added. The name may be wrong or an old one, or an account that can see it has to sign in to GitHub under Settings > Extensions";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookForRepository {
    pub repository: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_in: Option<ProjectId>,
}

impl NamesRepository for LookForRepository {
    fn repository(&self) -> &str {
        &self.repository
    }
}

pub struct RepositoryRead {
    pub(super) extensions: ToList,
    pub(super) skills: Option<SkillsRead>,
}

pub(super) async fn read_both(
    look: &Look,
    repository: &str,
    visited: Visited,
) -> error::Result<RepositoryRead> {
    let extensions = ToList::read(&visited).await?;
    let left = LONGEST_WITH_SKILLS.saturating_sub(visited.began.elapsed());
    let skills = match extensions.has_skills && !left.is_zero() {
        true => {
            let reads = SkillsRead::of(look, repository, &visited);
            timeout(left, reads).await.ok().flatten()
        }
        false => None,
    };
    Ok(RepositoryRead { extensions, skills })
}

pub async fn install(look: Look, by: AskedBy, wanted: ExtensionWanted) -> Result<Leads> {
    let repository = match look.view(|view| wanted.find(view, by))? {
        Found::Leads(leads) => return Ok(leads),
        Found::IsntListed(repository) => repository,
    };
    let asks_next = AnyAction::new(&LookForRepository {
        repository: repository.clone(),
        asked_in: Some(by.project),
    });
    let reads = async |visited: Visited| ToList::read(&visited).await;
    let which = (&*repository, &asks_next);
    let found = look.read_public_repository(by.thread, which, reads).await?;
    match found {
        Some(found) => look.view(|view| wanted.choose(view, by, (&repository, found))),
        None => Ok(Leads::Asks(asks_next)),
    }
}

impl GuardedAction for LookForRepository {
    const NAME: &'static str = "repository_look";
    const SCOPES: &'static [Scope] = &[Scope::Admin];
    type Prepared = Visit<RepositoryRead>;

    fn subject(&self) -> String {
        self.repository.clone()
    }

    fn prompt(&self, view: &View) -> std::result::Result<Prompt, Moot> {
        let Self {
            repository,
            asked_in,
        } = self;
        let settings = &view.index().state;
        let is_listed = settings.extension_repositories.contains_key(repository);
        if is_listed && settings.sign_in_use(repository) != SignInUse::Never {
            return Err(Moot::Done(Outcome {
                says: format!("their repositories have {repository} already"),
                renews_agent: false,
                awaits: None,
            }));
        }
        let asked_in = asked_in.ok_or_else(|| Moot::Gone(ASKED_BEFORE_AN_UPDATE.to_owned()))?;
        let listing = skills_listing(view.mine(), settings, repository, Some(asked_in))?;
        let skills = listing.as_ref().map_or_else(String::new, |its| {
            format!(" Its skills are listed too {}, all off.", its.whose())
        });
        Ok(Prompt {
            title: format!("Look for {repository} with your git sign-in"),
            doing: format!("Looking for {repository}"),
            done: format!("You let meh look for {repository}"),
            declined: format!("You didn't let meh look for {repository}"),
            question: Question {
                title: format!("Look for {repository}?"),
                text: format!(
                    "It can't be seen without a sign-in, so it's private or it isn't there. meh \
                     would use what git on the gateway's computer has, or GitHub's sign-in in \
                     meh. If it's there, it joins your repositories, and the agent learns which \
                     extensions it has.{skills}"
                ),
                button: "Look".to_owned(),
                ..Question::default()
            },
            basis: json!(listing).to_string(),
        })
    }

    async fn why_not(_: &Look, approval: &Approval<Self>) -> Result<Option<String>> {
        let is_older = approval.action().asked_in.is_none();
        Ok(is_older.then(|| ASKED_BEFORE_AN_UPDATE.to_owned()))
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<Visit<RepositoryRead>> {
        let repository = &approval.action().repository;
        let reads = async |visited| read_both(look, repository, visited).await;
        look.read_repository_with_sign_in(approval, reads).await
    }

    fn apply(
        step: &mut Step,
        approval: Approval<Self>,
        found: Visit<RepositoryRead>,
    ) -> Result<Outcome> {
        let Self {
            repository,
            asked_in,
        } = approval.into_action();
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
        let RepositoryRead { extensions, skills } = found;
        let (usable, unusable) = (extensions.names(true), extensions.names(false));
        let refused = extensions.refused.clone();
        let with = (SignInUse::ForThisName, asked_in);
        list_repository(step, &repository, with, extensions)?;
        if let Some(skills) = skills {
            skills.keep(step)?;
        }
        let mut has = match usable.is_empty() {
            true if refused.is_some() => {
                let why = on_one_line(&refused.unwrap_or_default());
                format!("Its extensions can't be used: {why}")
            }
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
