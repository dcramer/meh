use super::{
    State,
    databases::validate_migrations,
    finding::is_visible,
    repositories::{self, Catalog, ISNT_THERE, SkillsListing, ToList, skills_listing},
    storage::{CHANGED, add, keep, refused, remove_same_name_from_elsewhere, turn_on},
    store,
    view_model::{
        ApprovalOutcome, NEEDS_SIGN_IN, approval_digest, display_name, has_it_there,
        install_prompt, is_hidden, offered_prompt, whats_missing,
    },
};
use crate::{
    Result, Step, View,
    shared::{
        github::{KnownRepository, github_id},
        permissions::{
            Approval, AskedBy, GuardedAction, HEARS_OF_IT, Look, Moot, Outcome, Prompt, asked_by,
            asked_ms, package_of_a_request,
        },
        repositories as shared_repositories,
    },
};
use meh_link::{
    api::{
        Scope,
        extensions::{AddExtension, AddFromRepository, ExtensionFrom},
        permissions::{AwaitedAuth, Question},
    },
    shared::{self, SignInUse, ToolOwner},
};
use meh_proto::{
    extension::{GitSource, InstalledExtension, Origin, Package, name_of},
    formatting::capital,
    id::ProjectId,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

const ISNT_OFFERED: &str = "meh doesn't offer that any more";
const CANT_BE_USED: &str = "this meh can't use it. It may need an update";
const IS_ANOTHER: &str = "another repository may have that name now";
const NOT_USED_THERE: &str = "The one you have isn't used in the project this was asked in. This doesn't change that. You can, under Settings > Extensions.";
const HAVE_IT: &str = "you have it already";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallExtension {
    pub extension: String,
    pub package: String,
    pub source: GitSource,
    #[serde(default)]
    pub has_skills: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_in: Option<ProjectId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallOffered {
    pub extension: String,
    pub package: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_in: Option<ProjectId>,
}

#[derive(Debug)]
pub struct CheckedPackage {
    mark: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ToInstall {
    Now(InstallExtension),
    IsThere,
    Another,
}

fn has_it(settings: &shared::State, extension: &str, package: &str, origin: Origin) -> bool {
    let kept = settings.extensions.get(extension);
    let is_it = |kept: &InstalledExtension| kept.mark == package && kept.origin() == origin;
    settings.has_on(extension) && kept.is_some_and(is_it)
}

fn is_hidden_there(settings: &shared::State, asked_in: Option<ProjectId>, extension: &str) -> bool {
    asked_in.is_some_and(|project| {
        let target = settings.resolve_target(project);
        is_hidden(settings, target, name_of(extension))
    })
}

fn have_it(settings: &shared::State, extension: &str) -> Moot {
    let kept = settings.extensions.get(extension);
    Moot::Done(Outcome {
        says: HAVE_IT.to_owned(),
        renews_agent: kept.is_some_and(InstalledExtension::brings_tools),
        awaits: None,
    })
}

pub fn to_install(
    state: &State,
    settings: &shared::State,
    asked: &AddFromRepository,
) -> Result<ToInstall> {
    let AddFromRepository {
        repository,
        extension,
        mark,
        agrees_to,
    } = asked;
    if has_it(settings, extension, mark, Origin::Repository(*repository)) {
        return Ok(ToInstall::IsThere);
    }
    let has_skills = repositories::has_skills(state, *repository);
    let offers = repositories::offers(state, settings).into_iter();
    let mut its = offers.filter(|its| its.id == *extension);
    let its = its.find_map(|its| Some((its.mark, its.source.filter(|its| its.id == *repository)?)));
    let (package, source) = its.ok_or_else(|| refused(ISNT_THERE))?;
    if package != *mark || approval_digest(settings, extension, mark) != *agrees_to {
        return Ok(ToInstall::Another);
    }
    Ok(ToInstall::Now(InstallExtension {
        extension: extension.clone(),
        package,
        source,
        has_skills,
        asked_in: None,
    }))
}

fn is_on(step: &Step, extension: &str, name: &str, by: Option<AskedBy>) -> Outcome {
    let kept = step.settings().extensions.get(extension);
    let missing = whats_missing(step.index(), step.settings(), extension, by);
    let has_it = by.is_none_or(|by| has_it_there(step.index(), step.settings(), by, extension));
    let renews_agent = has_it && kept.is_some_and(InstalledExtension::brings_tools);
    let whose = extension.parse().ok().map(ToolOwner::Extension);
    let awaits = whose
        .filter(|_| renews_agent && missing == Some(NEEDS_SIGN_IN))
        .map(|whose| (whose, AwaitedAuth::SignIn));
    Outcome {
        says: match missing {
            Some(missing) if awaits.is_some() => {
                format!("{name} is on, but {missing}. {HEARS_OF_IT}")
            }
            Some(missing) => format!("{name} is on, but {missing}"),
            None => format!("{name} is on"),
        },
        renews_agent,
        awaits,
    }
}

pub fn is_there(view: &View, by: AskedBy, extension: &str, says: String) -> Outcome {
    let index = view.index();
    let settings = &index.state;
    let kept = settings.extensions.get(extension);
    let renews_agent = has_it_there(index, settings, by, extension)
        && kept.is_some_and(InstalledExtension::brings_tools);
    let missing = whats_missing(index, settings, extension, Some(by));
    let whose = extension.parse().ok().map(ToolOwner::Extension);
    let awaits = whose
        .filter(|_| renews_agent && missing == Some(NEEDS_SIGN_IN))
        .map(|whose| (whose, AwaitedAuth::SignIn));
    Outcome {
        says: match awaits {
            Some(_) => format!("{says} {HEARS_OF_IT}"),
            None => says,
        },
        renews_agent,
        awaits,
    }
}

struct Verbs {
    does: &'static str,
    doing: &'static str,
    did: &'static str,
}

impl Verbs {
    fn of(question: &Question, is_hidden: bool) -> Self {
        let (does, doing, did) = match &*question.button {
            _ if is_hidden => ("add", "Adding", "added"),
            "Update" => ("update", "Updating", "updated"),
            "Replace" => ("replace", "Replacing", "replaced"),
            _ => ("add", "Adding", "added"),
        };
        Self { does, doing, did }
    }

    fn prompt(&self, name: &str, from: &str, question: Question, basis: String) -> Prompt {
        let Self { does, doing, did } = self;
        let title = capital(does);
        Prompt {
            title: format!("{title} {name} from {from}"),
            doing: format!("{doing} {name}"),
            done: format!("You {did} {name} from {from}"),
            declined: format!("You didn't {does} {name}"),
            basis,
            question,
        }
    }
}

impl InstallExtension {
    fn origin(&self) -> Origin {
        Origin::Repository(self.source.id)
    }

    fn repository(&self) -> String {
        self.source.repository.to_ascii_lowercase()
    }

    fn as_listed(
        &self,
        state: &State,
        settings: &shared::State,
        known: Option<&KnownRepository>,
    ) -> Option<Self> {
        let mut all = state.catalogs.values();
        if all.any(|its| its.id == self.source.id) {
            return Some(self.clone());
        }
        let mut same = self.of_that_name(state);
        let same = same.find(|(_, its)| {
            shared_repositories::is_same_content(
                self.source.id,
                &self.source.commit,
                its.id,
                &its.commit,
            )
        });
        let mut its = self.clone();
        if let Some((_, same)) = same {
            its.source.id = same.id;
            return Some(its);
        }
        if self.of_that_name(state).next().is_none()
            && let Some(known) = known
            && (known.github_id.is_some() && known.github_id == github_id(self.source.id)
                || shared_repositories::is_same_content(
                    self.source.id,
                    &self.source.commit,
                    known.id,
                    &known.commit,
                ))
        {
            its.source.id = known.id;
            return Some(its);
        }
        let is_visible = |listed: &String| {
            let target = self.asked_in.map(|its| settings.resolve_target(its));
            target.is_none_or(|target| is_visible(settings, target, listed))
        };
        let repository = self.repository();
        let mut others = self.of_that_name(state);
        let has_another = others.any(|(listed, _)| is_visible(listed))
            || (known.is_some() && is_visible(&repository));
        (!has_another).then_some(its)
    }

    fn of_that_name<'a>(
        &self,
        state: &'a State,
    ) -> impl Iterator<Item = (&'a String, &'a Catalog)> {
        let repository = self.repository();
        let all = state.catalogs.iter();
        all.filter_map(move |(listed, its)| {
            let is_it = *listed == repository || its.name.eq_ignore_ascii_case(&repository);
            is_it.then_some((listed, &**its))
        })
    }

    fn is_beside_another(&self, state: &State, settings: &shared::State) -> bool {
        let repository = self.repository();
        let has_only_skills_listed = settings.skills.contains_key(&repository)
            && !settings.extension_repositories.contains_key(&repository);
        let mut listed = self.listed_as(state);
        listed.next().is_none()
            && (has_only_skills_listed || self.of_that_name(state).next().is_some())
    }

    fn listed_as<'a>(&self, state: &'a State) -> impl Iterator<Item = &'a String> {
        let id = self.source.id;
        let named = state.catalogs.iter().filter(move |(_, its)| its.id == id);
        named.map(|(name, _)| name)
    }

    fn is_listed(&self, state: &State, settings: &shared::State) -> bool {
        let all = &settings.extension_repositories;
        let mut listed_as = self.listed_as(state);
        all.contains_key(&self.repository()) || listed_as.any(|its| all.contains_key(its))
    }

    fn skills_listing(
        &self,
        state: &State,
        settings: &shared::State,
    ) -> std::result::Result<Option<SkillsListing>, Moot> {
        if self.is_listed(state, settings) || self.is_beside_another(state, settings) {
            return Ok(None);
        }
        skills_listing(state, settings, &self.repository(), self.asked_in)
    }

    fn basis(
        &self,
        state: &State,
        settings: &shared::State,
        skills: Option<&SkillsListing>,
    ) -> String {
        let has = approval_digest(settings, &self.extension, &self.package);
        let named = self.listed_as(state);
        let listed = named.map(|name| {
            let for_extensions = settings.extension_repositories.contains_key(name);
            (name, for_extensions)
        });
        let listed: Vec<_> = listed.collect();
        let is_beside_another = self.is_beside_another(state, settings);
        let is_listed = self.is_listed(state, settings);
        match skills.and_then(|its| its.group.as_ref()) {
            Some(group) => json!((has, listed, is_listed, is_beside_another, group)),
            None => json!((has, listed, is_listed, is_beside_another)),
        }
        .to_string()
    }

    fn listing(
        &self,
        state: &State,
        settings: &shared::State,
        skills: Option<&SkillsListing>,
    ) -> Option<String> {
        if self.is_listed(state, settings) {
            return None;
        }
        let repository = &self.source.repository;
        if self.is_beside_another(state, settings) {
            return Some(format!(
                "Your repositories have one called {repository} already, and this may be another, \
                 so it isn't added and no updates are found."
            ));
        }
        let adds = format!("Also adds {repository} to your repositories, so updates are found.");
        let whose = skills.map(SkillsListing::whose);
        let is_for_a_group = skills.is_some_and(|its| its.group.is_some());
        Some(match whose {
            Some(whose) if self.has_skills => {
                format!("{adds} Its skills are listed too {whose}, all off.")
            }
            Some(whose) if is_for_a_group => {
                format!("{adds} If it gets skills, they're listed {whose}, all off.")
            }
            _ => adds,
        })
    }

    pub fn package_in_request(&self, view: &View) -> Result<Option<Package>> {
        view.read(|db| package_of_a_request(db, &self.package))
    }
}

impl GuardedAction for InstallExtension {
    const NAME: &'static str = "extension_install";
    const SCOPES: &'static [Scope] = &[Scope::Admin];
    type Prepared = CheckedPackage;

    fn subject(&self) -> String {
        format!("{} {}", self.repository(), self.extension)
    }

    fn is_same(&self, other: &Self) -> bool {
        let mut other = other.clone();
        if github_id(self.source.id).is_none() || github_id(other.source.id).is_none() {
            other.source.id = self.source.id;
        }
        *self == other
    }

    fn prompt(&self, view: &View) -> Result<std::result::Result<Prompt, Moot>> {
        let (state, settings) = (view.mine::<State>(), &view.index().state);
        let known = shared_repositories::known_as(view, &self.repository())?;
        let Some(its) = self.as_listed(state, settings, known.as_ref()) else {
            return Ok(Err(Moot::Gone(IS_ANOTHER.to_owned())));
        };
        let is_hidden = is_hidden_there(settings, its.asked_in, &its.extension);
        let is_there = has_it(settings, &its.extension, &its.package, its.origin());
        if is_there && !is_hidden {
            return Ok(Err(have_it(settings, &its.extension)));
        }
        let skills = match its.skills_listing(state, settings) {
            Ok(skills) => skills,
            Err(moot) => return Ok(Err(moot)),
        };
        let asks = install_prompt(view, &its)?;
        let Some((name, mut question)) = asks else {
            let is_there = its.package_in_request(view)?.is_some();
            return Ok(Err(Moot::Gone(
                if is_there { CANT_BE_USED } else { ISNT_THERE }.to_owned(),
            )));
        };
        if is_hidden && !is_there {
            question.text = format!("{} {NOT_USED_THERE}", question.text);
        }
        if !is_there
            && let Some(listing) = its.listing(state, settings, skills.as_ref())
            && let Some(source) = &mut question.source
        {
            source.detail = format!("{}. {listing}", source.detail);
        }
        let basis = its.basis(state, settings, skills.as_ref());
        Ok(Ok(Verbs::of(&question, is_hidden).prompt(
            &name,
            &its.source.repository,
            question,
            basis,
        )))
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<CheckedPackage> {
        let mark = approval.action().package.clone();
        let kept = look.package_of_a_request(&mark)?;
        let migrations = kept.map(|its| its.migrations).or_else(|| {
            look.data::<State, _>(|packages| {
                let loaded = packages.get(&mark);
                loaded.map(|loaded| loaded.migrations.clone())
            })
        });
        let migrations = migrations.ok_or_else(|| refused(ISNT_THERE))?;
        if !migrations.is_empty() {
            meh_telemetry::blocking(move || validate_migrations(&migrations))
                .await
                .map_err(|why| refused(&why.to_string()))?
                .map_err(|why| refused(&why))?;
        }
        Ok(CheckedPackage { mark })
    }

    fn apply(
        step: &mut Step,
        approval: Approval<Self>,
        checked: CheckedPackage,
    ) -> Result<Outcome> {
        let by = asked_by(step, &approval)?;
        let asked_ms = asked_ms(step, &approval)?;
        let action = approval.into_action();
        let known = shared_repositories::known_in(step.tx(), &action.repository())?;
        let action = action.as_listed(step.mine(), step.settings(), known.as_ref());
        let action = action.ok_or_else(|| refused(IS_ANOTHER))?;
        if checked.mark != action.package {
            return Err(refused(CHANGED));
        }
        let package = match package_of_a_request(step.tx(), &action.package)? {
            Some(package) => Some(package),
            None => store::package(step.tx(), &action.package)?,
        };
        let package = package.filter(|package| package.mark() == action.package);
        let package = package.ok_or_else(|| refused(ISNT_THERE))?;
        let name = display_name(
            &action.extension,
            &InstalledExtension::without_files(&package),
        );
        if has_it(
            step.settings(),
            &action.extension,
            &action.package,
            action.origin(),
        ) {
            return Ok(is_on(step, &action.extension, &name, by));
        }
        list_its_repository(step, &action, &package)?;
        let origin = action.origin();
        let InstallExtension {
            extension, source, ..
        } = action;
        if let Some(asked_ms) = asked_ms {
            repositories::is_installed(step, (source.id, &extension), asked_ms)?;
        }
        remove_same_name_from_elsewhere(step, &extension, origin)?;
        keep(step, extension.clone(), package, Some(source))?;
        turn_on(step, &extension)?;
        Ok(is_on(step, &extension, &name, by))
    }
}

fn list_its_repository(
    step: &mut Step,
    action: &InstallExtension,
    package: &Package,
) -> Result<()> {
    if action.is_beside_another(step.mine(), step.settings()) {
        return Ok(());
    }
    let listed_as: Vec<_> = action.listed_as(step.mine()).cloned().collect();
    if listed_as.is_empty() {
        let its = ToList::with_one(&action.source, action.has_skills, package)?;
        let with = (SignInUse::Never, action.asked_in);
        if !repositories::list(step, &action.repository(), with, its)? {
            return Err(refused(IS_ANOTHER));
        }
        return Ok(());
    }
    if action.is_listed(step.mine(), step.settings()) {
        return Ok(());
    }
    for repository in listed_as {
        let sign_in = step.settings().sign_in_use(&repository);
        shared_repositories::list_extensions(step, &repository, sign_in, false)?;
    }
    Ok(())
}

impl GuardedAction for InstallOffered {
    const NAME: &'static str = "extension_install_offered";
    const SCOPES: &'static [Scope] = &[Scope::Admin];
    type Prepared = ();

    fn subject(&self) -> String {
        self.extension.clone()
    }

    fn prompt(&self, view: &View) -> Result<std::result::Result<Prompt, Moot>> {
        let settings = &view.index().state;
        let is_hidden = is_hidden_there(settings, self.asked_in, &self.extension);
        let is_there = has_it(settings, &self.extension, &self.package, Origin::Meh);
        if is_there && !is_hidden {
            return Ok(Err(have_it(settings, &self.extension)));
        }
        let asks = offered_prompt(view, &self.extension, &self.package);
        let Some((name, mut question)) = asks else {
            return Ok(Err(Moot::Gone(ISNT_OFFERED.to_owned())));
        };
        if is_hidden && !is_there {
            question.text = format!("{} {NOT_USED_THERE}", question.text);
        }
        let basis = approval_digest(settings, &self.extension, &self.package);
        Ok(Ok(
            Verbs::of(&question, is_hidden).prompt(&name, "meh", question, basis)
        ))
    }

    async fn prepare(_: &Look, _: &Approval<Self>) -> Result<()> {
        Ok(())
    }

    fn apply(step: &mut Step, approval: Approval<Self>, (): ()) -> Result<Outcome> {
        let by = asked_by(step, &approval)?;
        let Self {
            extension, package, ..
        } = approval.into_action();
        let agrees_to = Some(approval_digest(step.settings(), &extension, &package));
        let from = ExtensionFrom::Offer {
            extension: extension.clone(),
            mark: package,
        };
        match add(step, AddExtension { from, agrees_to })? {
            ApprovalOutcome::Stale => Err(refused(CHANGED)),
            ApprovalOutcome::Accepted => {
                let kept = step.settings().extensions.get(&extension);
                let name = kept.map_or(extension.clone(), |its| display_name(&extension, its));
                Ok(is_on(step, &extension, &name, by))
            }
        }
    }
}
