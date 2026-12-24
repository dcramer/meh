use crate::words;
use meh_link::{
    api::{Index, members, sign_ins::SignInTo, todos::What},
    concern::{Concern, Suspended},
    pairing::DeviceKind,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Account,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum About {
    Concern(Concern),
    SignIn(ProfileId),
}

impl About {
    pub fn name(self) -> &'static str {
        match self {
            Self::Concern(concern) => concern.name(),
            Self::SignIn(_) => "sign_in",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub device: DeviceId,
    pub about: About,
    pub since_ms: Option<u64>,
    pub answers: Vec<Answer>,
}

impl Ask {
    pub fn tag(&self) -> String {
        format!("{}-{}", self.about.name(), self.device)
    }

    fn is_about_joining(&self) -> bool {
        self.about == About::Concern(Concern::Joined)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Update,
    Remove,
    Suspend,
    Settle(Concern),
    RunNoThreads,
    SignIn(ProfileId),
}

const NO_NEW_WORK: &str = "It takes no new work until then.";

struct Words {
    of_one: &'static str,
    of_several: &'static str,
    of_itself: &'static str,
    advice: &'static str,
    settle: Option<&'static str>,
}

const SIGN_IN: Words = Words {
    of_one: " isn't signed in",
    of_several: " aren't signed in",
    of_itself: "Isn't signed in",
    advice: "It can't run threads until then.",
    settle: None,
};

fn words_for(about: About) -> Words {
    match about {
        About::Concern(concern) => words_for_a_concern(concern),
        About::SignIn(_) => SIGN_IN,
    }
}

fn words_for_a_concern(concern: Concern) -> Words {
    match concern {
        Concern::Joined => Words {
            of_one: " joined",
            of_several: " joined",
            of_itself: "Joined",
            advice: "If it isn't yours, remove it in Settings.",
            settle: Some("It's mine"),
        },
        Concern::CopiedKey => Words {
            of_one: "'s key is in two places",
            of_several: "' keys are in two places",
            of_itself: "Its key is in two places",
            advice: "Two devices use it. Suspend it in Settings.",
            settle: Some("Ignore"),
        },
        Concern::Outdated => Words {
            of_one: " needs an update",
            of_several: " need an update",
            of_itself: "Needs an update",
            advice: NO_NEW_WORK,
            settle: None,
        },
        Concern::Unknown => Words {
            of_one: " needs a look",
            of_several: " need a look",
            of_itself: "Needs a look",
            advice: "Update this app to see why.",
            settle: None,
        },
    }
}

fn answers(question: &members::Question) -> Vec<Answer> {
    let its = question.answers.iter().filter_map(|answer| match answer {
        members::Answer::Update => Some(Answer::Update),
        members::Answer::Remove => Some(Answer::Remove),
        members::Answer::Suspend => Some(Answer::Suspend),
        members::Answer::Settle => Some(Answer::Settle(question.about)),
        members::Answer::Unknown => None,
    });
    its.collect()
}

pub fn is_in_doubt(index: &Index, device: DeviceId) -> bool {
    let its = index.state.devices.get(&device);
    its.is_some_and(|its| !its.concerns.is_empty())
}

pub fn all(index: &Index, own: DeviceId) -> Vec<Ask> {
    let questions = index.questions.iter();
    let ask = |question: &members::Question| Ask {
        device: question.device,
        about: About::Concern(question.about),
        since_ms: Some(question.since_ms),
        answers: match question.device == own {
            true => vec![Answer::Remove],
            false => answers(question),
        },
    };
    let mut all: Vec<_> = questions.map(ask).collect();
    if all.iter().any(|it| it.device == own) {
        all.retain(|it| it.device == own && !it.is_about_joining());
        return all;
    }
    all
}

pub fn run_nothing(index: &Index) -> Vec<Ask> {
    let idle = index.todos.iter().filter(|its| its.runs_nothing);
    let asks = idle.filter_map(|its| {
        let What::SignIn(SignInTo::Profile { profile, on }) = its.what else {
            return None;
        };
        Some(Ask {
            device: on?,
            about: About::SignIn(profile),
            since_ms: None,
            answers: vec![Answer::RunNoThreads, Answer::SignIn(profile)],
        })
    });
    asks.collect()
}

pub fn line(about: About, names: &[String]) -> String {
    let words = words_for(about);
    match names {
        [name] => format!("{name}{}", words.of_one),
        _ => {
            let devices = words::count(names.len() as u64, "device");
            format!("{devices}{}", words.of_several)
        }
    }
}

pub fn under_its_name(about: About) -> &'static str {
    words_for(about).of_itself
}

pub fn advice(about: About) -> &'static str {
    words_for(about).advice
}

pub fn detail(index: &Index, ask: &Ask, now: u64) -> String {
    let since = ask.since_ms.map(|since| words::when(since, now));
    let since = since.unwrap_or_default();
    let kind = index.state.devices.get(&ask.device).map(|it| it.kind);
    let what = match kind {
        Some(DeviceKind::Computer) | None => "Runs threads",
        Some(DeviceKind::App) => "App",
        Some(DeviceKind::Phone) => "Phone",
        Some(DeviceKind::Script) => "Script",
        Some(DeviceKind::Unknown) => "Another kind of device",
    };
    match ask.about {
        About::Concern(Concern::Joined) => format!("{what}, {since}"),
        About::Concern(Concern::CopiedKey) => {
            format!("Two devices use its key. Noticed {since}")
        }
        About::Concern(Concern::Outdated | Concern::Unknown) => advice(ask.about).to_owned(),
        About::SignIn(profile) => {
            let Some(its) = index.state.profiles.get(&profile) else {
                return String::new();
            };
            let agent = its.harness.short_name();
            match &its.account {
                Account::Subscription {
                    email: Some(email), ..
                } => match its.account.company() {
                    Some(company) => format!("Sign in to {agent} as {email}, {company}"),
                    None => format!("Sign in to {agent} as {email}"),
                },
                _ => format!("Sign in to {agent}"),
            }
        }
    }
}

pub fn label(answer: Answer, about: About) -> &'static str {
    match answer {
        Answer::Update => "Update",
        Answer::Remove => "Remove…",
        Answer::Suspend => "Suspend",
        Answer::Settle(_) => words_for(about).settle.unwrap_or("Ignore"),
        Answer::RunNoThreads => "Don't run threads",
        Answer::SignIn(_) => "Sign in",
    }
}

pub fn how_to_resume(gateway: &str) -> String {
    format!("Resume it in another app, or on {gateway} with meh device resume.")
}

pub fn why_suspended(suspended: &Suspended) -> &'static str {
    match suspended.why {
        Some(Concern::CopiedKey) => "Its key was copied. Remove it and add it again for a new one.",
        Some(Concern::Joined | Concern::Outdated | Concern::Unknown) | None => {
            "It's cut off until you resume it."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{WorkerInfo, todos::Todo},
        keys::DeviceKey,
        shared::{Device, Profile},
    };
    use meh_proto::profile::Harness;

    fn question(device: DeviceId, about: Concern, since_ms: u64) -> members::Question {
        members::Question {
            device,
            about,
            since_ms,
            answers: vec![members::Answer::Unknown, members::Answer::Settle],
        }
    }

    #[test]
    fn an_app_in_doubt_only_sees_its_own_and_can_only_go() {
        let mut index = Index::default();
        let [own, script, worker] = [1, 2, 3].map(DeviceId::made_at);
        let mut raised = |id, about, since_ms| {
            index.questions.push(question(id, about, since_ms));
            let all = all(&index, own).into_iter();
            all.map(|it| (it.device, it.answers)).collect::<Vec<_>>()
        };
        let settle = |id, about| (id, vec![Answer::Settle(about)]);
        let copied = settle(worker, Concern::CopiedKey);
        assert_eq!(
            raised(worker, Concern::CopiedKey, 5),
            std::slice::from_ref(&copied),
            "what this app doesn't know it can't offer"
        );
        let joined = settle(script, Concern::Joined);
        assert_eq!(raised(script, Concern::Joined, 9), [copied, joined]);
        assert_eq!(raised(own, Concern::Joined, 7), []);
        let itself = (own, vec![Answer::Remove]);
        assert_eq!(raised(own, Concern::CopiedKey, 8), [itself]);
    }

    #[test]
    fn a_device_that_could_run_nothing_asks_you_to_sign_in_or_to_leave_it() {
        let mut index = Index::default();
        let [own, worker] = [1, 2].map(DeviceId::made_at);
        let device = Device::new(
            "gpu-01".into(),
            DeviceKind::Computer,
            DeviceKey::generate().public(),
        );
        index.state.devices.insert(worker, device);
        let claude = ProfileId::made_at(3);
        let account = Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: Some("max".into()),
            organization: None,
        };
        let profile = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        index.state.profiles.insert(claude, profile);
        index.workers.insert(worker, WorkerInfo::default());
        let wanted = |runs_nothing| Todo {
            what: What::SignIn(SignInTo::Profile {
                profile: claude,
                on: Some(worker),
            }),
            since_ms: 5,
            is_put_off: true,
            runs_nothing,
            isnt_installed: false,
        };
        index.todos = vec![wanted(false)];
        assert_eq!(run_nothing(&index), [], "it still runs others");
        index.todos = vec![wanted(true)];
        assert_eq!(all(&index, own), [], "the sign-in has a line of its own");
        let asks = run_nothing(&index);
        let [ask] = &asks[..] else {
            panic!("{asks:?}");
        };
        assert_eq!((ask.device, ask.about), (worker, About::SignIn(claude)));
        assert_eq!(detail(&index, ask, 1), "Sign in to Claude as dana@acme.dev");
        let both = [Answer::RunNoThreads, Answer::SignIn(claude)];
        assert_eq!(ask.answers, both);
    }

    #[test]
    fn each_question_is_one_line_however_many_devices_it_is_about() {
        let names = |all: &[&str]| all.iter().map(ToString::to_string).collect::<Vec<_>>();
        let (one, two) = (names(&["gpu-01"]), names(&["gpu-01", "gpu-02"]));
        assert_eq!(line(About::Concern(Concern::Joined), &one), "gpu-01 joined");
        assert_eq!(
            line(About::Concern(Concern::Joined), &two),
            "2 devices joined"
        );
        assert_eq!(
            line(About::Concern(Concern::CopiedKey), &one),
            "gpu-01's key is in two places"
        );
        assert_eq!(
            line(About::Concern(Concern::CopiedKey), &two),
            "2 devices' keys are in two places"
        );
        assert_eq!(
            line(About::Concern(Concern::Outdated), &one),
            "gpu-01 needs an update"
        );
        assert_eq!(
            line(About::Concern(Concern::Outdated), &two),
            "2 devices need an update"
        );
        assert_eq!(
            line(About::Concern(Concern::Unknown), &one),
            "gpu-01 needs a look"
        );
        let sign_in = About::SignIn(ProfileId::made_at(1));
        assert_eq!(line(sign_in, &one), "gpu-01 isn't signed in");
        assert_eq!(line(sign_in, &two), "2 devices aren't signed in");
    }
}
