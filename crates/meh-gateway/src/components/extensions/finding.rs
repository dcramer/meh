use super::{
    State,
    catalog::{self, Offer},
    installing::{InstallExtension, InstallOffered, is_there},
    repositories::{self, Catalog, Entry, ISNT_THERE, ToList, trouble},
    view_model::{is_hidden, state_for_agents},
};
use crate::{
    GatewayError, Result, View,
    shared::{
        permissions::{AnyAction, AskedBy, Leads},
        repositories::all_listed,
        space_coverage::add_coverage,
    },
};
use meh_link::{
    api::extensions::Yours,
    legacy_chats::as_project,
    release::Version,
    rpc::RpcError,
    shared::{self, ToolOwner, shares},
    text_sanitize::on_one_line,
};
use meh_proto::{
    extension::{InstalledExtension, Origin, Package, is_own, name_of, own_id},
    skills::repository_of,
    thread::ThreadTarget,
};
use serde::Deserialize;
use serde_json::{Value, json};

const FROM_MEH: &str = "meh";
const MOST_NAMED: usize = 50;
const NAME_ONE: &str =
    "say which one: give its name as extension, the repository it's from, or both";
const CANT_BE_READ: &str =
    "can't be read from here. The person sees why under Settings > Extensions";
const ISNT_A_REPOSITORY: &str = "that isn't a repository on GitHub, such as acme/tools";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionWanted {
    #[serde(default)]
    extension: Option<String>,
    #[serde(default)]
    repository: Option<String>,
}

enum Is {
    On,
    Offered(Box<Offer>),
    InRepository {
        action: InstallExtension,
        package: Option<Box<Package>>,
    },
    Unusable(String),
}

struct Candidate {
    name: String,
    title: String,
    from: String,
    is: Is,
}

fn refused(why: impl Into<String>) -> GatewayError {
    RpcError::from(why.into()).into()
}

fn is_same(one: &str, other: &str) -> bool {
    one.trim().to_lowercase() == other.trim().to_lowercase()
}

impl Candidate {
    fn unusable(entry: &Entry, from: &str, why: &str) -> Self {
        let name = match entry.name.is_empty() {
            true => entry.folder.rsplit('/').next().unwrap_or_default(),
            false => &entry.name,
        };
        Self {
            name: on_one_line(name),
            title: on_one_line(&entry.title),
            from: from.to_owned(),
            is: Is::Unusable(on_one_line(why)),
        }
    }
}

pub(super) fn is_visible(settings: &shared::State, target: ThreadTarget, listed: &str) -> bool {
    let group = settings.group_of(target).cloned().flatten();
    let skills = settings.skills.get(listed);
    settings.extension_repositories.contains_key(listed)
        || skills.is_some_and(|its| shares(&group, &its.group))
}

fn origin_name(state: &State, kept: &InstalledExtension) -> String {
    match (&kept.source, kept.origin()) {
        (Some(source), _) => {
            let mut catalogs = state.catalogs.values();
            let now = catalogs.find(|its| its.id == source.id);
            now.map_or_else(|| source.repository.clone(), |its| its.name.clone())
        }
        (None, Origin::Meh) => FROM_MEH.to_owned(),
        (None, _) => "their own files".to_owned(),
    }
}

fn installed(view: &View, by: AskedBy) -> Vec<Candidate> {
    let settings = &view.index().state;
    let all = settings.extensions.iter();
    let all = all.filter(|(id, _)| settings.has_on(id));
    let all = all.filter(|(id, _)| !is_hidden(settings, by.target, name_of(id)));
    let all = all.map(|(id, kept)| Candidate {
        name: name_of(id).to_owned(),
        title: on_one_line(&kept.name().unwrap_or_default()),
        from: match is_own(id) {
            true => origin_name(view.mine(), kept),
            false => FROM_MEH.to_owned(),
        },
        is: Is::On,
    });
    all.collect()
}

fn offered_by_meh(view: &View, by: AskedBy) -> Vec<Candidate> {
    let settings = &view.index().state;
    let all = catalog::now(view.mine(), settings, Version::own()).into_iter();
    let open = all.filter(|(offer, yours)| match yours {
        _ if is_hidden(settings, by.target, name_of(&offer.id)) => offer.source.is_none(),
        Yours::Nothing | Yours::Older { .. } => offer.source.is_none(),
        Yours::Own => {
            let others = settings.same_name_from_elsewhere(&offer.id, Origin::Meh);
            offer.source.is_none() && !others.is_empty()
        }
        Yours::Current | Yours::Unknown => false,
    });
    let open = open.map(|(offer, _)| Candidate {
        name: name_of(&offer.id).to_owned(),
        title: on_one_line(&offer.kept.name().unwrap_or_default()),
        from: FROM_MEH.to_owned(),
        is: Is::Offered(Box::new(offer)),
    });
    open.collect()
}

fn offered_by_repository(
    view: &View,
    by: AskedBy,
    catalog: &Catalog,
    offers: &[Offer],
) -> Vec<Candidate> {
    let settings = &view.index().state;
    let mut all = vec![];
    for offer in offers {
        let Some(source) = offer.source.clone().filter(|its| its.id == catalog.id) else {
            continue;
        };
        let name = name_of(&offer.id).to_owned();
        if repositories::yours(settings, offer) == Yours::Current
            && !is_hidden(settings, by.target, &name)
        {
            continue;
        }
        all.push(Candidate {
            title: on_one_line(&offer.kept.name().unwrap_or_default()),
            from: catalog.name.clone(),
            is: Is::InRepository {
                action: InstallExtension {
                    extension: offer.id.clone(),
                    package: offer.mark.clone(),
                    source,
                    has_skills: catalog.had_skills,
                    asked_in: None,
                },
                package: None,
            },
            name,
        });
    }
    all.extend(hidden_and_newer(view, by, catalog));
    all.extend(unusable(&catalog.entries, &catalog.name));
    all
}

fn hidden_and_newer(view: &View, by: AskedBy, catalog: &Catalog) -> Vec<Candidate> {
    let settings = &view.index().state;
    let all = catalog.entries.iter().filter_map(|entry| {
        let extension = own_id(&entry.name);
        let kept = settings.extensions.get(&extension)?;
        let is_it = !entry.mark.is_empty()
            && settings.has_on(&extension)
            && catalog.is_outdated_by(kept, &extension, &entry.mark)
            && is_hidden(settings, by.target, &entry.name);
        let source = kept.source.clone().filter(|_| is_it)?;
        Some(Candidate {
            name: entry.name.clone(),
            title: on_one_line(&kept.name().unwrap_or_default()),
            from: catalog.name.clone(),
            is: Is::InRepository {
                action: InstallExtension {
                    extension,
                    package: kept.mark.clone(),
                    source,
                    has_skills: catalog.had_skills,
                    asked_in: None,
                },
                package: None,
            },
        })
    });
    all.collect()
}

fn unusable<'a>(entries: &'a [Entry], from: &'a str) -> impl Iterator<Item = Candidate> + 'a {
    entries.iter().filter_map(move |entry| {
        let why = entry.unusable.as_ref()?;
        Some(Candidate::unusable(entry, from, why))
    })
}

fn visited(its: ToList) -> Vec<Candidate> {
    let ToList {
        known,
        has_skills,
        entries,
        mut packages,
        refused: _,
    } = its;
    let mut all: Vec<_> = unusable(&entries, &known.name).collect();
    let catalog = Catalog {
        id: known.id,
        name: known.name.clone(),
        commit: known.commit,
        ..Catalog::default()
    };
    for entry in entries {
        let Some(package) = packages.remove(&entry.mark) else {
            continue;
        };
        all.push(Candidate {
            title: on_one_line(&entry.title),
            from: known.name.clone(),
            is: Is::InRepository {
                action: InstallExtension {
                    extension: own_id(&entry.name),
                    package: entry.mark,
                    source: catalog.source(&entry.folder),
                    has_skills,
                    asked_in: None,
                },
                package: Some(Box::new(package)),
            },
            name: entry.name,
        });
    }
    all
}

fn names(all: &[Candidate], with_origin: bool) -> String {
    let named = all.iter().take(MOST_NAMED).map(|its| {
        let from = with_origin.then(|| format!(" from {}", its.from));
        let unusable = matches!(its.is, Is::Unusable(_)).then_some(" (can't be used)");
        let (from, unusable) = (from.unwrap_or_default(), unusable.unwrap_or_default());
        format!("{}{from}{unusable}", its.name)
    });
    let mut named: Vec<_> = named.collect();
    named.sort();
    named.dedup();
    named.join(", ")
}

fn listed_as(view: &View, by: AskedBy, repository: &str) -> Option<String> {
    let settings = &view.index().state;
    let mut listed = all_listed(settings);
    listed.retain(|its| is_visible(settings, by.target, its));
    let catalogs = &view.mine::<State>().catalogs;
    let is_it = |its: &&&String| {
        let now = catalogs.get(**its).map(|catalog| &catalog.name);
        its.eq_ignore_ascii_case(repository)
            || now.is_some_and(|now| now.eq_ignore_ascii_case(repository))
    };
    listed.iter().find(is_it).map(|its| (*its).clone())
}

fn in_listed(view: &View, by: AskedBy, listed: &str) -> Result<Vec<Candidate>> {
    let Some(catalog) = view.mine::<State>().catalogs.get(listed) else {
        return Err(refused(match trouble(&view.index().work, listed) {
            Some(_) => format!("{listed} {CANT_BE_READ}"),
            None => format!("meh is still reading {listed}. Try again in a minute"),
        }));
    };
    let offers = repositories::offers(view.mine(), &view.index().state);
    let mut all = installed(view, by);
    all.retain(|its| its.from.eq_ignore_ascii_case(&catalog.name));
    without_updated(&mut all, offered_by_repository(view, by, catalog, &offers));
    Ok(all)
}

fn without_updated(installed: &mut Vec<Candidate>, mut offered: Vec<Candidate>) {
    offered.retain(|its| {
        let is_it = |on: &Candidate| on.name == its.name && on.from == its.from;
        !matches!(its.is, Is::Unusable(_)) || !installed.iter().any(is_it)
    });
    installed.retain(|on| {
        let mut offered = offered.iter();
        !offered.any(|its| its.name == on.name && its.from == on.from)
    });
    installed.extend(offered);
}

fn everywhere(view: &View, by: AskedBy) -> Vec<Candidate> {
    let mut all = installed(view, by);
    without_updated(&mut all, offered_by_meh(view, by));
    let offers = repositories::offers(view.mine(), &view.index().state);
    let catalogs = view.mine::<State>().catalogs.iter();
    let visible = catalogs.filter(|(listed, _)| is_visible(&view.index().state, by.target, listed));
    for (_, catalog) in visible {
        without_updated(&mut all, offered_by_repository(view, by, catalog, &offers));
    }
    all
}

fn leads_to(view: &View, by: AskedBy, its: Candidate) -> Result<Leads> {
    let Candidate { name, from, is, .. } = its;
    let action = match is {
        Is::Unusable(why) => {
            return Err(refused(format!("{name} from {from} can't be used: {why}")));
        }
        Is::On => {
            let ids = view.index().state.extensions.keys();
            let mut ids = ids.filter(|id| view.index().state.has_on(id) && name_of(id) == name);
            let id = ids.next().map_or(name.as_str(), String::as_str);
            let state = state_for_agents(view.index(), by, id);
            let says = format!("There's nothing to install: {name} from {from} is {state}.");
            return Ok(Leads::IsDone(is_there(view, by, id, says)));
        }
        Is::Offered(offer) => AnyAction::new(&InstallOffered {
            extension: offer.id,
            package: offer.mark,
            asked_in: as_project(by.target).project(),
        }),
        Is::InRepository { action, package } => {
            let action = InstallExtension {
                asked_in: as_project(by.target).project(),
                ..action
            };
            let kept = package.map(|its| *its);
            let kept = kept.or_else(|| super::full_package(view, &action.package));
            let kept = kept.ok_or_else(|| refused(ISNT_THERE))?;
            AnyAction::new(&action).with_package(kept)
        }
    };
    Ok(Leads::Asks(action))
}

fn chooses(
    view: &View,
    by: AskedBy,
    mut all: Vec<Candidate>,
    (extension, repository): (Option<&str>, Option<&str>),
) -> Result<Leads> {
    let Some(extension) = extension else {
        let from = repository.unwrap_or(FROM_MEH);
        return match all.len() {
            0 => Err(refused(format!("{from} has no extensions for meh"))),
            1 => leads_to(view, by, all.remove(0)),
            _ => Ok(Leads::Answers(format!(
                "{from} has several: {}. Call this again with the name of the one they asked for as \
                 extension. If what they wrote doesn't say which, ask them.",
                names(&all, false)
            ))),
        };
    };
    let has_the_name = all.iter().any(|its| is_same(&its.name, extension));
    let is_it = |its: &Candidate| match has_the_name {
        true => is_same(&its.name, extension),
        false => is_same(&its.title, extension),
    };
    if !all.iter().any(is_it) {
        let there = match all.is_empty() {
            true => String::new(),
            false => format!(". There's {}", names(&all, repository.is_none())),
        };
        return Err(refused(match repository {
            Some(from) => format!("{from} has no extension of that name{there}"),
            None => format!(
                "there's none of that name in what meh has and their repositories. If it's in \
                 another repository, give that too, such as acme/tools{there}"
            ),
        }));
    }
    all.retain(is_it);
    let is_unusable = |its: &Candidate| matches!(its.is, Is::Unusable(_));
    if all.iter().all(is_unusable) {
        return leads_to(view, by, all.remove(0));
    }
    all.retain(|its| !is_unusable(its));
    match all.len() {
        1 => leads_to(view, by, all.remove(0)),
        _ => Ok(Leads::Answers(format!(
            "There are several: {}. Ask the person which one, and call this again with its \
             repository. One that's from meh is under Settings > Extensions.",
            names(&all, true)
        ))),
    }
}

pub enum Found {
    Leads(Leads),
    IsntListed(String),
}

impl ExtensionWanted {
    fn extension(&self) -> Option<&str> {
        let its = self.extension.as_deref();
        its.filter(|its| !its.trim().is_empty())
    }

    pub fn find(&self, view: &View, by: AskedBy) -> Result<Found> {
        let extension = self.extension();
        let repository = self.repository.as_deref();
        let Some(repository) = repository.filter(|its| !its.trim().is_empty()) else {
            let extension = Some(extension.ok_or_else(|| refused(NAME_ONE))?);
            let leads = chooses(view, by, everywhere(view, by), (extension, None));
            return leads.map(Found::Leads);
        };
        let repository = repository_of(repository).ok_or_else(|| refused(ISNT_A_REPOSITORY))?;
        let Some(listed) = listed_as(view, by, &repository) else {
            return Ok(Found::IsntListed(repository));
        };
        let all = in_listed(view, by, &listed)?;
        chooses(view, by, all, (extension, Some(&repository))).map(Found::Leads)
    }

    pub fn choose(
        &self,
        view: &View,
        by: AskedBy,
        (repository, found): (&str, ToList),
    ) -> Result<Leads> {
        if let Some(why) = &found.refused {
            return Err(refused(why.clone()));
        }
        let which = (self.extension(), Some(repository));
        chooses(view, by, visited(found), which)
    }
}

pub fn listed_for_agents(view: &View, by: AskedBy) -> Vec<Value> {
    let all = everywhere(view, by).into_iter();
    let all = all.map(|its| {
        let Candidate { name, from, is, .. } = its;
        let settings = &view.index().state;
        let on = settings.extensions.iter();
        let on = on.filter(|(id, _)| settings.has_on(id) && name_of(id) == name);
        let on = on.filter(|_| !is_hidden(settings, by.target, &name));
        let mut on = on.filter(|(id, kept)| match is_own(id) {
            true => origin_name(view.mine(), kept) == from,
            false => from == FROM_MEH,
        });
        let id = on.next().map(|(id, _)| id);
        let on = id.map(|id| state_for_agents(view.index(), by, id));
        let state = match (is, on) {
            (Is::Unusable(why), None) => format!("can't be used: {why}"),
            (Is::Unusable(_) | Is::On, Some(on)) => on,
            (_, Some(on)) => format!("{on}, and there's an update"),
            (_, None) => "offered".to_owned(),
        };
        let mut listed = json!({"name": name, "from": from, "state": state});
        if let Some(id) = id {
            let owner = id.parse().ok().map(ToolOwner::Extension);
            let used_in = owner.and_then(|owner| settings.used_in(owner));
            let group = settings.group_of(by.target).and_then(Option::as_ref);
            let whole_group = used_in.is_none_or(|its| its.has_projects_in(group));
            add_coverage(&mut listed, settings, by.target, whole_group, |project| {
                settings.uses(project, id)
            });
        }
        listed
    });
    let mut all: Vec<_> = all.collect();
    all.sort_by_key(ToString::to_string);
    all.dedup();
    all
}
