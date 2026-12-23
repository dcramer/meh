use crate::{
    asks,
    connectors::{self, Skill},
    extensions,
    provider_keys::provider_icon,
    sign_ins,
    skills::{self, Repository},
    words,
};
use meh_link::{
    api::{
        Index,
        sign_ins::SignInTo,
        todos::{Todo, What},
    },
    concern::Concern,
    habitat::HabitatKind,
    place,
    shared::{SourceMark, Whose},
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Logo {
    Agent(Harness),
    Extension(String),
    Site(Option<String>),
    Device(DeviceId),
    Devices,
    Extensions,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub key: String,
    pub whats: Vec<What>,
    pub logo: Logo,
    pub words: String,
    pub button: &'static str,
}

impl Row {
    pub fn can_wait(&self) -> bool {
        self.whats.iter().all(|what| what.can_wait())
    }

    pub fn devices(&self) -> Vec<DeviceId> {
        let all = self.whats.iter().filter_map(|what| match what {
            What::Device { device, .. } => Some(*device),
            What::FailedUpdate { failed_update } => Some(*failed_update),
            What::FailedAgent { failed_on, .. } => Some(*failed_on),
            What::SignIn(SignInTo::Profile { on, .. }) => *on,
            What::SignIn(SignInTo::Connector { .. })
            | What::Extension { .. }
            | What::Skills { .. }
            | What::WantedSkills { .. }
            | What::RepositorySkills { .. } => None,
        });
        all.collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    CopiedKey,
    Strange,
    Joined,
    Profile(ProfileId),
    Connector(Whose),
    FailedUpdate,
    FailedAgent(Harness),
    Outdated,
    Extension,
    Skills,
    WantedSkills(SourceMark),
    RepositorySkills,
}

impl Kind {
    fn of(what: What) -> Self {
        match what {
            What::Device { about, .. } => match about {
                Concern::CopiedKey => Self::CopiedKey,
                Concern::Unknown => Self::Strange,
                Concern::Joined => Self::Joined,
                Concern::Outdated => Self::Outdated,
            },
            What::SignIn(SignInTo::Profile { profile, .. }) => Self::Profile(profile),
            What::SignIn(SignInTo::Connector { connector }) => Self::Connector(connector),
            What::FailedUpdate { .. } => Self::FailedUpdate,
            What::FailedAgent { agent, .. } => Self::FailedAgent(agent),
            What::Extension { .. } => Self::Extension,
            What::Skills { .. } => Self::Skills,
            What::WantedSkills { wanted_from } => Self::WantedSkills(wanted_from),
            What::RepositorySkills { .. } => Self::RepositorySkills,
        }
    }

    fn key(self) -> String {
        match self {
            Self::CopiedKey => "copied-key".to_owned(),
            Self::Strange => "strange".to_owned(),
            Self::Joined => "joined".to_owned(),
            Self::Profile(profile) => format!("profile-{profile}"),
            Self::Connector(connector) => format!("connector-{connector}"),
            Self::FailedUpdate => "failed-update".to_owned(),
            Self::FailedAgent(agent) => format!("failed-{}", agent.slug()),
            Self::Outdated => "outdated".to_owned(),
            Self::Extension => "extension".to_owned(),
            Self::Skills => "skills".to_owned(),
            Self::WantedSkills(from) => format!("wanted-skills-{}", String::from(from)),
            Self::RepositorySkills => "repository-skills".to_owned(),
        }
    }
}

fn of_devices(about: Concern, devices: &[DeviceId], names: &[String]) -> (Logo, String) {
    let logo = match (about, devices) {
        (Concern::CopiedKey | Concern::Unknown, _) => Logo::Warning,
        (_, [only]) => Logo::Device(*only),
        _ => Logo::Devices,
    };
    (logo, asks::line(asks::About::Concern(about), names))
}

fn of_updates(devices: &[DeviceId], names: &[String]) -> (Logo, String) {
    match (devices, names) {
        ([only], [name]) => (Logo::Device(*only), format!("{name} didn't update")),
        _ => {
            let devices = words::count(names.len() as u64, "device");
            (Logo::Devices, format!("{devices} didn't update"))
        }
    }
}

fn of_agent(index: &Index, agent: Harness, devices: &[DeviceId]) -> (Logo, String) {
    let who = match devices {
        [only] => index.state.device_name(*only),
        several => words::count(several.len() as u64, "device"),
    };
    let words = format!("{who} didn't update {}", agent.name());
    (Logo::Agent(agent), words)
}

pub fn can_update_agent(index: &Index, agent: Harness, devices: &[DeviceId]) -> Vec<DeviceId> {
    let can = |id: &DeviceId| {
        let device = index.device(*id);
        device.agent(agent).is_some_and(|its| its.can_update)
    };
    devices.iter().copied().filter(can).collect()
}

pub fn signed_out(index: &Index, profile: ProfileId, on: &[DeviceId]) -> Option<String> {
    let its = index.state.profiles.get(&profile)?;
    if sign_ins::has_key(&its.account) {
        return Some(format!("{}'s key stopped working", its.name));
    }
    let lacks_one_for_sandboxes = |on| index.sign_in_lacks(on, profile) == HabitatKind::Sandbox;
    let is = match !on.is_empty() && on.iter().all(|on| lacks_one_for_sandboxes(*on)) {
        true => "isn't signed in for sandboxes",
        false => "is signed out",
    };
    Some(format!("{} {is}", its.name))
}

fn of_profile(index: &Index, profile: ProfileId, on: &[DeviceId]) -> Option<(Logo, String)> {
    let its = index.state.profiles.get(&profile)?;
    let words = signed_out(index, profile, on)?;
    if sign_ins::has_key(&its.account) {
        let logo = match its.account.provider() {
            Some(provider) => Logo::Extension(provider_icon(&index.state, provider)),
            None => Logo::Agent(its.harness),
        };
        return Some((logo, words));
    }
    let mut could = index.workers.keys();
    let has_others = could.any(|id| !on.contains(id) && place::could_run(index, *id, profile));
    let place = match on {
        [only] if has_others => format!(" on {}", index.state.device_name(*only)),
        [] | [_] => String::new(),
        several => format!(" on {}", words::count(several.len() as u64, "device")),
    };
    Some((Logo::Agent(its.harness), format!("{words}{place}")))
}

pub(crate) fn logo_of(index: &Index, connector: Whose) -> Option<(String, Logo)> {
    let its = connectors::row_of(index, connector)?;
    let logo = match connector {
        Whose::Extension(id) => Logo::Extension(extensions::icon_of(&index.state, id)),
        Whose::Connector(_) => Logo::Site(its.site),
    };
    Some((its.name, logo))
}

fn of_extensions(index: &Index, whats: &[What]) -> (Logo, String) {
    match whats {
        [What::Extension { extension }] => {
            let name = index.state.extension_name(extension.as_str());
            let logo = Logo::Extension(extensions::icon_of(&index.state, *extension));
            (logo, format!("{name} isn't set up"))
        }
        several => {
            let extensions = words::count(several.len() as u64, "extension");
            (Logo::Extensions, format!("{extensions} aren't set up"))
        }
    }
}

fn of_skills(index: &Index, whats: &[What]) -> Option<(Logo, String)> {
    let connectors = whats.iter().filter_map(|what| match what {
        What::Skills { skills_of } => connectors::row_of(index, *skills_of),
        _ => None,
    });
    let all: Vec<_> = connectors.collect();
    let have_changed = |its: &connectors::Row| {
        let changed = its.skills.all.iter();
        let changed = changed.filter(|skill: &&Skill| skill.is.has_changed || skill.has_newer);
        changed.count()
    };
    let many: usize = all.iter().map(have_changed).sum();
    let skills = words::count(many as u64, "skill");
    let words = match &all[..] {
        [] => return None,
        [only] => format!("{skills} from {} changed", only.name),
        _ => format!("{skills} changed"),
    };
    (many > 0).then_some((Logo::Extensions, words))
}

pub fn changed_repositories(index: &Index) -> Vec<Repository> {
    let mut all = skills::repositories(index);
    all.retain(|its| index.skills_to_review(&its.repository).next().is_some());
    all
}

fn of_repositories(index: &Index) -> Option<(Logo, String)> {
    let all = changed_repositories(index);
    let many = all.iter();
    let many: usize = many
        .map(|its| index.skills_to_review(&its.repository).count())
        .sum();
    let skills = words::count(many as u64, "skill");
    let words = match &all[..] {
        [] => return None,
        [only] => format!("{skills} changed in {}", only.name),
        several => {
            format!("{skills} changed in {} repositories", several.len())
        }
    };
    Some((Logo::Extensions, words))
}

pub fn can_update(index: &Index, devices: &[DeviceId]) -> Vec<DeviceId> {
    let can = |id: &DeviceId| index.update_of(*id).is_some_and(|its| its.can.is_some());
    devices.iter().copied().filter(can).collect()
}

fn row(index: &Index, own: DeviceId, kind: Kind, whats: Vec<What>) -> Option<Row> {
    let mut row = Row {
        key: kind.key(),
        whats,
        logo: Logo::Warning,
        words: String::new(),
        button: "Review",
    };
    let (devices, is_one) = (row.devices(), row.whats.len() == 1);
    let names = devices.iter().map(|id| match *id == own {
        true => "This app".to_owned(),
        false => index.state.device_name(*id),
    });
    let names: Vec<_> = names.collect();
    let can_update = !can_update(index, &devices).is_empty();
    let of = |about| Some(of_devices(about, &devices, &names));
    let (said, button) = match kind {
        Kind::CopiedKey => (of(Concern::CopiedKey), "Review"),
        Kind::Strange => (of(Concern::Unknown), "Review"),
        Kind::Joined => (of(Concern::Joined), "Review"),
        Kind::Profile(profile) => {
            let its = index.state.profiles.get(&profile)?;
            (
                of_profile(index, profile, &devices),
                sign_ins::button(&its.account),
            )
        }
        Kind::Connector(connector) => {
            let its = logo_of(index, connector);
            let said = its.map(|(name, logo)| (logo, format!("{name} needs a sign-in")));
            (said, "Sign in")
        }
        Kind::FailedUpdate if can_update => (Some(of_updates(&devices, &names)), "Try again"),
        Kind::FailedUpdate => (Some(of_updates(&devices, &names)), "Review"),
        Kind::FailedAgent(agent) => {
            let button = match can_update_agent(index, agent, &devices).is_empty() {
                true => "Review",
                false => "Try again",
            };
            (Some(of_agent(index, agent, &devices)), button)
        }
        Kind::Outdated if !can_update => (of(Concern::Outdated), "Review"),
        Kind::Outdated if is_one => (of(Concern::Outdated), "Update"),
        Kind::Outdated => (of(Concern::Outdated), "Update all"),
        Kind::Extension if is_one => (Some(of_extensions(index, &row.whats)), "Set up"),
        Kind::Extension => (Some(of_extensions(index, &row.whats)), "Review"),
        Kind::Skills => (of_skills(index, &row.whats), "Review"),
        Kind::WantedSkills(from) => {
            let its = skills::wanted(index, from);
            (its.map(|its| (its.logo, its.words)), "Review")
        }
        Kind::RepositorySkills => (of_repositories(index), "Review"),
    };
    ((row.logo, row.words), row.button) = (said?, button);
    Some(row)
}

fn open(index: &Index, own: DeviceId) -> Vec<&Todo> {
    let is_its_own = |what: What| matches!(what, What::Device { device, .. } if device == own);
    let all = index.todos.iter();
    let mut all: Vec<_> = all.filter(|its| !its.is_put_off).collect();
    if index.questions.iter().any(|its| its.device == own) {
        all.retain(|its| !matches!(its.what, What::Device { .. }) || is_its_own(its.what));
    }
    all.retain(|its| !is_its_own(its.what) || Kind::of(its.what) != Kind::Joined);
    all
}

pub fn rows(index: &Index, own: DeviceId) -> Vec<Row> {
    let mut kinds = BTreeMap::<_, Vec<_>>::new();
    for its in open(index, own) {
        let kind = match Kind::of(its.what) {
            Kind::Profile(id) => {
                let mut same = index.state.with_the_same_key(id);
                Kind::Profile(same.pop_first().unwrap_or(id))
            }
            kind => kind,
        };
        kinds.entry(kind).or_default().push(its.what);
    }
    let rows = kinds.into_iter();
    rows.filter_map(|(kind, whats)| row(index, own, kind, whats))
        .collect()
}

pub fn newest_ms(index: &Index, own: DeviceId) -> Option<u64> {
    open(index, own).iter().map(|its| its.since_ms).max()
}

#[cfg(test)]
mod tests;
