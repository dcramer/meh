use crate::{
    Result, Step, View,
    components::{
        extensions::{ExtensionWanted, Found, ToList, list_repository, skills_listing},
        skills::{SkillsRead, group_of},
    },
    shared::{
        error,
        github::{KnownRepository, Visit, Visited},
        permissions::{
            AnyAction, Approval, AskedBy, GuardedAction, Leads, Look, Moot, NamesRepository,
            Outcome, Prompt,
        },
        repositories,
    },
};
use meh_link::{
    api::{Scope, permissions::Question},
    legacy_chats::as_project,
    rpc::RpcError,
    shared::{SignInUse, State, shares},
    text_sanitize::on_one_line,
};
use meh_proto::id::ProjectId;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;

const LONGEST_WITH_SKILLS: Duration = Duration::from_secs(45);
const ASKED_BEFORE_AN_UPDATE: &str = "meh was updated since it was asked. Ask again";
const PROJECT_IS_GONE: &str = "the project it was asked in is gone";
const MAY_BE_ANOTHER: &str = "another repository may have that name now than the one in their extensions, so nothing was added. If it's the right one, they can add it under Settings > Skills, or sign in to GitHub in meh with an account that can see it";
const MAY_BE_ANOTHER_EXTENSION: &str = "another repository may have that name now than the one in their extensions, so nothing was updated. If it's the right one, they can remove it and add it again under Settings > Extensions";
const NEEDS_A_SIGN_IN: &str = "It can't be seen without a sign-in, so it's private or it isn't there. meh would use what git on the gateway's computer has, or GitHub's sign-in in meh.";
const ISNT_SEEN: &str = "It can't be read from here, neither with git on the gateway's computer nor with GitHub's sign-in in meh, so nothing was added. The name may be wrong or an old one, or an account that can see it has to sign in to GitHub under Settings > Extensions";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookForRepository {
    pub repository: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_in: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub for_skills: bool,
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
        asked_in: as_project(by.target).project(),
        for_skills: false,
    });
    let reads = async |visited: Visited| ToList::read(&visited).await;
    let which = (&*repository, &asks_next);
    let found = look.read_public_repository(by.thread, which, reads).await?;
    match found {
        Some(found) => look.view(|view| wanted.choose(view, by, (&repository, found))),
        None => Ok(Leads::Asks(asks_next)),
    }
}

pub enum Looked {
    AtBoth(Visit<RepositoryRead>),
    AtSkills(Visit<(KnownRepository, Option<SkillsRead>)>),
    HasItElsewhere,
}

fn only_says(says: String) -> Outcome {
    Outcome {
        says,
        renews_agent: false,
        awaits: None,
    }
}

impl LookForRepository {
    fn skills_group<'a>(&self, settings: &'a State) -> Option<Option<&'a String>> {
        let its = settings.skills.get(&self.repository)?;
        Some(its.group.as_ref())
    }

    fn asks_for_skills(&self, settings: &State) -> std::result::Result<Prompt, Moot> {
        let repository = &self.repository;
        let target = self.asked_in.map(|its| settings.resolve_target(its));
        let target_group = target
            .and_then(|its| settings.group_of(its))
            .ok_or_else(|| Moot::Gone(PROJECT_IS_GONE.to_owned()))?;
        let target_name = target
            .and_then(|its| settings.target_name(its))
            .unwrap_or_default();
        let its_group = self.skills_group(settings);
        let title = format!("Look for {repository} with your git sign-in");
        let declined = format!("You didn't let meh look for {repository}");
        let basis = json!(["skills", target_group, its_group]).to_string();
        let Some(group) = its_group else {
            let whose = group_of(target_group.as_ref());
            return Ok(Prompt {
                title,
                doing: format!("Looking for {repository}"),
                done: format!("You let meh look for {repository}"),
                declined,
                question: Question {
                    title: format!("Look for {repository}?"),
                    text: format!(
                        "{NEEDS_A_SIGN_IN} If it's there, it joins your skills, for {whose}, all \
                         off, and the agent learns their names."
                    ),
                    button: "Look".to_owned(),
                    ..Question::default()
                },
                basis,
                ..Prompt::default()
            });
        };
        if shares(target_group, &group.cloned()) {
            return Err(Moot::Done(only_says(format!(
                "{repository} is one of their skill sources already. Ask for skills_add again"
            ))));
        }
        let (whose, project) = (group_of(group), on_one_line(&target_name));
        Ok(Prompt {
            title,
            doing: format!("Saying that you have {repository}"),
            done: format!("You said that you have {repository}"),
            declined,
            question: Question {
                title: format!("Say that you have {repository}?"),
                text: format!(
                    "You have it already, for {whose}. {project}, where this was asked, doesn't \
                     get its skills. Nothing changes: the agent only learns that you have it."
                ),
                button: "Say it".to_owned(),
                ..Question::default()
            },
            basis,
            ..Prompt::default()
        })
    }

    fn cant_replace_extension(settings: &State, repository: &str) -> Outcome {
        let says = match settings.extension_repositories.contains_key(repository) {
            true => MAY_BE_ANOTHER_EXTENSION,
            false => ISNT_SEEN,
        };
        only_says(says.to_owned())
    }

    fn keeps_skills(
        self,
        step: &mut Step,
        found: Visit<(KnownRepository, Option<SkillsRead>)>,
    ) -> Result<Outcome> {
        let repository = &self.repository;
        let (known, skills) = match found {
            Visit::Read(read) => read,
            Visit::MayBeAnother => return Ok(only_says(MAY_BE_ANOTHER.to_owned())),
            Visit::IsntSeen | Visit::Moved(_) => return Ok(only_says(ISNT_SEEN.to_owned())),
        };
        if let Some(why) = skills.as_ref().and_then(SkillsRead::refused) {
            return Ok(only_says(format!(
                "{repository} is there, but {}, so nothing was added",
                on_one_line(why)
            )));
        }
        let group = self
            .asked_in
            .map(|its| step.settings().resolve_target(its))
            .and_then(|its| step.settings().group_of(its).cloned())
            .ok_or_else(|| RpcError::from(PROJECT_IS_GONE))?;
        if repositories::may_be_another(step.tx(), repository, &known)? {
            return Ok(only_says(MAY_BE_ANOTHER.to_owned()));
        }
        repositories::list_skills(step, repository, group, SignInUse::ForThisName, true)?;
        repositories::keep_access(step, repository, &known)?;
        let names = skills.as_ref().map(SkillsRead::names);
        let is_kept = skills.map_or(Ok(false), |its| its.keep(step))?;
        let Some(names) = names.filter(|_| is_kept) else {
            return Ok(only_says(format!(
                "{repository} is one of their skill sources now, but its skills couldn't be read \
                 yet. Ask for skills_add again in a minute"
            )));
        };
        Ok(only_says(format!(
            "{repository} is one of their skill sources now, with all of its skills off. It has \
             {names}. Ask for skills_add again with the ones they want"
        )))
    }
}

impl GuardedAction for LookForRepository {
    const NAME: &'static str = "repository_look";
    const SCOPES: &'static [Scope] = &[Scope::Admin];
    type Prepared = Looked;

    fn subject(&self) -> String {
        self.repository.clone()
    }

    fn prompt(&self, view: &View) -> Result<std::result::Result<Prompt, Moot>> {
        let Self {
            repository,
            asked_in,
            for_skills,
        } = self;
        let settings = &view.index().state;
        if *for_skills {
            return Ok(self.asks_for_skills(settings));
        }
        let is_listed = settings.extension_repositories.contains_key(repository);
        if is_listed && settings.sign_in_use(repository) != SignInUse::Never {
            return Ok(Err(Moot::Done(Outcome {
                says: format!("their repositories have {repository} already"),
                renews_agent: false,
                awaits: None,
            })));
        }
        let Some(asked_in) = asked_in else {
            return Ok(Err(Moot::Gone(ASKED_BEFORE_AN_UPDATE.to_owned())));
        };
        let listing = match skills_listing(view.mine(), settings, repository, Some(*asked_in)) {
            Ok(listing) => listing,
            Err(moot) => return Ok(Err(moot)),
        };
        let skills = listing.as_ref().map_or_else(String::new, |its| {
            format!(" Its skills are listed too {}, all off.", its.whose())
        });
        Ok(Ok(Prompt {
            title: format!("Look for {repository} with your git sign-in"),
            doing: format!("Looking for {repository}"),
            done: format!("You let meh look for {repository}"),
            declined: format!("You didn't let meh look for {repository}"),
            question: Question {
                title: format!("Look for {repository}?"),
                text: format!(
                    "{NEEDS_A_SIGN_IN} If it's there, it joins your repositories, and the agent learns which \
                     extensions it has.{skills}"
                ),
                button: "Look".to_owned(),
                ..Question::default()
            },
            basis: json!(listing).to_string(),
            ..Prompt::default()
        }))
    }

    async fn why_not(_: &Look, approval: &Approval<Self>) -> Result<Option<String>> {
        let is_older = approval.action().asked_in.is_none();
        Ok(is_older.then(|| ASKED_BEFORE_AN_UPDATE.to_owned()))
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<Looked> {
        let action = approval.action();
        let repository = &action.repository;
        let (is_listed, before) = look.as_approved(approval, |view| {
            let is_listed = action.skills_group(&view.index().state).is_some();
            (is_listed, repositories::known_as(view, repository))
        })?;
        let before = before?.filter(|its| its.name.eq_ignore_ascii_case(repository));
        let before = before.unwrap_or_default();
        if action.for_skills {
            if is_listed {
                return Ok(Looked::HasItElsewhere);
            }
            let reads = async |visited: Visited| {
                let left = LONGEST_WITH_SKILLS.saturating_sub(visited.began.elapsed());
                let reads = SkillsRead::of(look, repository, &visited);
                let skills = timeout(left, reads).await.ok().flatten();
                Ok((visited.known.clone(), skills))
            };
            let read = look.read_repository_with_sign_in(approval, before, reads);
            let read = read.await?;
            return Ok(Looked::AtSkills(read));
        }
        let reads = async |visited| read_both(look, repository, visited).await;
        let read = look.read_repository_with_sign_in(approval, before, reads);
        let read = read.await?;
        Ok(Looked::AtBoth(read))
    }

    fn apply(step: &mut Step, approval: Approval<Self>, looked: Looked) -> Result<Outcome> {
        let action = approval.into_action();
        if let Looked::AtBoth(Visit::Moved(to)) | Looked::AtSkills(Visit::Moved(to)) = &looked {
            let (repository, to) = (&action.repository, on_one_line(to));
            step.log_anyway(format!("didn't add {repository}, which leads to {to} now"));
        }
        let found = match looked {
            Looked::AtBoth(found) => found,
            Looked::AtSkills(found) => return action.keeps_skills(step, found),
            Looked::HasItElsewhere => {
                return Ok(only_says(format!(
                    "they have {} already, but it's not used in this project, so its skills \
                     can't be turned on from here. They can change that under Settings > Skills",
                    action.repository
                )));
            }
        };
        let Self {
            repository,
            asked_in,
            ..
        } = action;
        let Visit::Read(found) = found else {
            return Ok(match found {
                Visit::MayBeAnother => Self::cant_replace_extension(step.settings(), &repository),
                _ => only_says(ISNT_SEEN.to_owned()),
            });
        };
        let RepositoryRead { extensions, skills } = found;
        let (usable, unusable) = (extensions.names(true), extensions.names(false));
        let refused = extensions.refused.clone();
        let with = (SignInUse::ForThisName, asked_in);
        if !list_repository(step, &repository, with, extensions)? {
            return Ok(Self::cant_replace_extension(step.settings(), &repository));
        }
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
