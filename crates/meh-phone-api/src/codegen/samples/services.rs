use super::{profile, text};
use crate::*;
use meh_proto::thread::State;

fn accounts() -> [ServiceAccount; 2] {
    let actions = [
        ServiceAction::SignIn,
        ServiceAction::SwitchAccount,
        ServiceAction::SignOut,
        ServiceAction::Check,
        ServiceAction::AddKey,
        ServiceAction::SetKey {
            name: text("X-API-Key"),
        },
    ];
    let offers = actions.map(|action| ServiceOffer {
        label: text("Do it"),
        action,
    });
    let least = ServiceAccount {
        owner: text("linear"),
        words: text("Signed in as ada@acme.dev"),
        about: String::new(),
        needs_you: false,
        main: None,
        more: vec![],
        doing: None,
        is_checking: false,
        desktop_note: None,
        in_browser: false,
    };
    let most = ServiceAccount {
        about: text("Finish in your browser"),
        needs_you: true,
        main: Some(offers[0].clone()),
        more: offers.into(),
        doing: Some(text("Signing out")),
        is_checking: true,
        desktop_note: Some(text("Sign in from the desktop app.")),
        in_browser: true,
        ..least.clone()
    };
    [least, most]
}

fn linked_skills() -> LinkedSkills {
    LinkedSkills {
        id: text("linear"),
        how_many: text("2 of 3"),
        needs_you: true,
    }
}

pub fn connectors() -> Vec<ConnectorInfo> {
    let [least, most] = accounts();
    let least = ConnectorInfo {
        id: text("linear"),
        name: text("Linear"),
        icon: text("plug"),
        host: None,
        address: text("npx linear"),
        is_on_the_device: false,
        subtitle: text("On your computers"),
        only_for: None,
        used_in: None,
        mark: None,
        needs_you: false,
        account: least,
        problems: vec![],
        skills: None,
        aloud: text("Linear"),
    };
    let most = ConnectorInfo {
        host: Some(text("linear.app")),
        is_on_the_device: true,
        only_for: Some(text("Work")),
        used_in: Some(text("calc")),
        mark: Some(State::NeedsYou),
        needs_you: true,
        account: most,
        problems: vec![text("It timed out")],
        skills: Some(linked_skills()),
        ..least.clone()
    };
    vec![least, most]
}

pub fn extensions() -> Vec<ExtensionInfo> {
    let [_, account] = accounts();
    let least = ExtensionInfo {
        id: text("sentry"),
        name: text("Sentry"),
        icon: text("puzzle"),
        kind: text("Service"),
        is_experimental: false,
        host: None,
        subtitle: text("Service"),
        used_in: None,
        mark: None,
        needs_you: false,
        account: None,
        setup_note: None,
        problems: vec![],
        profiles: vec![],
        pages: vec![],
        skills: None,
        aloud: text("Sentry, Service"),
    };
    let pages = [None, Some("issues".parse().unwrap())].map(|page| ExtensionPageRef {
        extension_id: "sentry".parse().unwrap(),
        page,
        name: text("Issues"),
        icon: text("bug"),
    });
    let most = ExtensionInfo {
        is_experimental: true,
        host: Some(text("sentry.io")),
        used_in: Some(text("calc")),
        mark: Some(State::Failed),
        needs_you: true,
        account: Some(account),
        setup_note: Some(text("Set up this extension in the desktop app.")),
        problems: vec![text("It timed out")],
        profiles: vec![ExtensionProfileRef {
            id: profile(),
            name: text("Work"),
        }],
        pages: pages.into(),
        skills: Some(linked_skills()),
        ..least.clone()
    };
    vec![least, most]
}

pub fn skill_sources() -> Vec<SkillSourceInfo> {
    let plain = SkillSourceSkill {
        id: text("deploy"),
        name: text("deploy"),
        about: text("Ship it"),
        says: None,
        sum: None,
        is_on: false,
        is_downloading: false,
        needs_review: false,
        can_toggle: false,
        cant_use: false,
        review: None,
    };
    let changed = SkillSourceSkill {
        says: Some(text("Changed")),
        sum: Some(text("sum")),
        is_on: true,
        is_downloading: true,
        needs_review: true,
        can_toggle: true,
        cant_use: true,
        review: Some(ReviewableSkill {
            from: text("acme/tools"),
            id: text("deploy"),
            name: text("deploy"),
            source: text("acme/tools"),
            has_changed: true,
            is_on: true,
            takes_all: true,
        }),
        ..plain.clone()
    };
    let least = SkillSourceInfo {
        id: text("acme/tools"),
        name: text("acme/tools"),
        icon: text("github"),
        only_for: None,
        detail: text("deploy"),
        is_loud: false,
        how_many: text("None"),
        on_count: 0,
        needs_you: false,
        is_reading: false,
        trouble: None,
        checked: None,
        has_more: false,
        takes_all: false,
        search: false,
        owner: None,
        skills: vec![],
        aloud: text("acme/tools"),
    };
    let most =
        [SkillSourceKind::Connector, SkillSourceKind::Extension].map(|kind| SkillSourceInfo {
            only_for: Some(text("Work")),
            is_loud: true,
            on_count: 1,
            needs_you: true,
            is_reading: true,
            trouble: Some(text("It timed out.")),
            checked: Some(text("Checked 3m ago")),
            has_more: true,
            takes_all: true,
            search: true,
            owner: Some(SkillSourceOwner {
                kind,
                id: text("linear"),
                label: text("Open it"),
            }),
            skills: vec![plain.clone(), changed.clone()],
            ..least.clone()
        });
    [least].into_iter().chain(most).collect()
}

pub fn settings(is_on: bool) -> SettingsSummary {
    SettingsSummary {
        notify_finished: is_on,
        devices_needs_you: is_on,
        profiles_needs_you: is_on,
        connectors_needs_you: is_on,
        skills_needs_you: is_on,
        skills_say: text("2 of 3"),
        extensions_needs_you: is_on,
        search_devices: is_on,
        search_profiles: is_on,
        search_connectors: is_on,
        search_skills: is_on,
        search_extensions: is_on,
    }
}
