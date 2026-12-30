use crate::{
    connectors, device_alerts, extensions, formatting, provider_keys::provider_icon, sign_ins,
    skills,
};
use meh_link::{
    api::{
        Index,
        sign_ins::SignInTo,
        todos::{Todo, What},
    },
    habitat::HabitatKind,
    placement,
    shared::{SkillOrigin, SourceHash, ToolOwner},
    trust_alert::TrustAlert,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
};
use std::collections::BTreeMap;

const REPOSITORY: &str = "book-open";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Logo {
    Agent(Harness),
    Extension(String),
    Site(Option<String>),
    Device(DeviceId),
    Devices,
    Extensions,
    Key,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub key: String,
    pub whats: Vec<What>,
    pub logo: Logo,
    pub words: String,
    pub button: &'static str,
    pub isnt_installed: bool,
}

impl Row {
    pub fn can_wait(&self) -> bool {
        self.whats.iter().all(|what| what.can_wait())
    }

    pub fn copied_key(&self) -> Option<DeviceId> {
        match self.whats[..] {
            [
                What::Device {
                    device,
                    about: TrustAlert::CopiedKey,
                },
            ] => Some(device),
            _ => None,
        }
    }

    pub fn devices(&self) -> Vec<DeviceId> {
        let all = self.whats.iter().filter_map(|what| match what {
            What::Device { device, .. } => Some(*device),
            What::FailedUpdate { failed_update } => Some(*failed_update),
            What::FailedAgent { failed_on, .. } => Some(*failed_on),
            What::SignIn(SignInTo::Profile { on, .. }) => *on,
            What::SignIn(SignInTo::Connector { .. })
            | What::Extension { .. }
            | What::Skills { .. } => None,
        });
        all.collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    CopiedKey(DeviceId),
    Strange,
    Joined,
    Profile(ProfileId),
    Connector(ToolOwner),
    FailedUpdate,
    FailedAgent(Harness),
    FailedInstall(Harness),
    Outdated,
    Extension,
    Skills(SourceHash),
}

impl Kind {
    fn of(what: What) -> Self {
        match what {
            What::Device { device, about } => match about {
                TrustAlert::CopiedKey => Self::CopiedKey(device),
                TrustAlert::Unknown => Self::Strange,
                TrustAlert::Joined => Self::Joined,
                TrustAlert::Outdated => Self::Outdated,
            },
            What::SignIn(SignInTo::Profile { profile, .. }) => Self::Profile(profile),
            What::SignIn(SignInTo::Connector { connector }) => Self::Connector(connector),
            What::FailedUpdate { .. } => Self::FailedUpdate,
            What::FailedAgent { agent, .. } => Self::FailedAgent(agent),
            What::Extension { .. } => Self::Extension,
            What::Skills { skills_from } => Self::Skills(skills_from),
        }
    }

    fn key(self) -> String {
        match self {
            Self::CopiedKey(device) => format!("copied-key-{device}"),
            Self::Strange => "strange".to_owned(),
            Self::Joined => "joined".to_owned(),
            Self::Profile(profile) => format!("profile-{profile}"),
            Self::Connector(connector) => format!("connector-{connector}"),
            Self::FailedUpdate => "failed-update".to_owned(),
            Self::FailedAgent(agent) => format!("failed-{}", agent.slug()),
            Self::FailedInstall(agent) => format!("not-installed-{}", agent.slug()),
            Self::Outdated => "outdated".to_owned(),
            Self::Extension => "extension".to_owned(),
            Self::Skills(from) => format!("skills-{}", String::from(from)),
        }
    }
}

fn of_devices(about: TrustAlert, devices: &[DeviceId], names: &[String]) -> (Logo, String) {
    let logo = match (about, devices) {
        (TrustAlert::CopiedKey, _) => Logo::Key,
        (TrustAlert::Unknown, _) => Logo::Warning,
        (_, [only]) => Logo::Device(*only),
        _ => Logo::Devices,
    };
    (
        logo,
        device_alerts::line(device_alerts::About::Concern(about), names),
    )
}

fn of_updates(devices: &[DeviceId], names: &[String]) -> (Logo, String) {
    match (devices, names) {
        ([only], [name]) => (Logo::Device(*only), format!("{name} didn't update")),
        _ => {
            let devices = formatting::count(names.len() as u64, "device");
            (Logo::Devices, format!("{devices} didn't update"))
        }
    }
}

pub(crate) fn which(index: &Index, devices: &[DeviceId]) -> String {
    match devices {
        [only] => index.state.device_name(*only),
        several => formatting::count(several.len() as u64, "device"),
    }
}

fn of_agent(index: &Index, agent: Harness, devices: &[DeviceId], didnt: &str) -> (Logo, String) {
    let who = which(index, devices);
    let words = format!("{who} didn't {didnt} {}", agent.name());
    (Logo::Agent(agent), words)
}

pub fn can_install_agent(index: &Index, devices: &[DeviceId]) -> Vec<DeviceId> {
    let is_online = |id: &DeviceId| index.device(*id).is_online();
    devices.iter().copied().filter(is_online).collect()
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
    let lacks_one_for_sandboxes =
        |on| index.missing_sign_in_habitat(on, profile) == HabitatKind::Sandbox;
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
    let has_others = could.any(|id| !on.contains(id) && placement::could_run(index, *id, profile));
    let place = match on {
        [only] if has_others => format!(" on {}", index.state.device_name(*only)),
        [] | [_] => String::new(),
        several => format!(" on {}", formatting::count(several.len() as u64, "device")),
    };
    Some((Logo::Agent(its.harness), format!("{words}{place}")))
}

fn logo_of(index: &Index, connector: ToolOwner) -> Option<(String, Logo)> {
    let its = connectors::row_of(index, connector)?;
    let logo = match connector {
        ToolOwner::Extension(id) => Logo::Extension(extensions::icon_of(&index.state, id.as_str())),
        ToolOwner::Connector(_) => Logo::Site(its.site),
    };
    Some((its.name, logo))
}

fn of_extensions(index: &Index, whats: &[What]) -> (Logo, String) {
    match whats {
        [What::Extension { extension }] => {
            let name = index.state.extension_name(extension.as_str());
            let logo = Logo::Extension(extensions::icon_of(&index.state, extension.as_str()));
            (logo, format!("{name} isn't set up"))
        }
        several => {
            let extensions = formatting::count(several.len() as u64, "extension");
            (Logo::Extensions, format!("{extensions} aren't set up"))
        }
    }
}

fn of_skills(index: &Index, from: SourceHash) -> Option<(Logo, String)> {
    let source = skills::marked(index, from)?;
    let logo = logo_of_skills(index, &source.is.from);
    Some((logo, source.in_the_bell()?))
}

pub(crate) fn logo_of_skills(index: &Index, from: &SkillOrigin) -> Logo {
    match from {
        SkillOrigin::Connector(whose) => {
            logo_of(index, *whose).map_or(Logo::Site(None), |(_, logo)| logo)
        }
        SkillOrigin::Repository(_) => Logo::Extension(REPOSITORY.to_owned()),
    }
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
        isnt_installed: matches!(kind, Kind::FailedInstall(_)),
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
        Kind::CopiedKey(_) => (of(TrustAlert::CopiedKey), "Review"),
        Kind::Strange => (of(TrustAlert::Unknown), "Review"),
        Kind::Joined => (of(TrustAlert::Joined), "Review"),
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
            (Some(of_agent(index, agent, &devices, "update")), button)
        }
        Kind::FailedInstall(agent) => {
            let button = match can_install_agent(index, &devices).is_empty() {
                true => "Review",
                false => "Try again",
            };
            (Some(of_agent(index, agent, &devices, "install")), button)
        }
        Kind::Outdated if !can_update => (of(TrustAlert::Outdated), "Review"),
        Kind::Outdated if is_one => (of(TrustAlert::Outdated), "Update"),
        Kind::Outdated => (of(TrustAlert::Outdated), "Update all"),
        Kind::Extension if is_one => (Some(of_extensions(index, &row.whats)), "Set up"),
        Kind::Extension => (Some(of_extensions(index, &row.whats)), "Review"),
        Kind::Skills(from) => (of_skills(index, from), "Review"),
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
            Kind::FailedAgent(agent) if its.isnt_installed => Kind::FailedInstall(agent),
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
