use super::threads::starts;
use crate::{Gateway, Result, shared::access::Caller};
use meh_link::{
    api::{Index, StartThread, agents},
    placement, recent_defaults,
    rpc::RpcError,
    shared::Where,
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    extension::ExtensionMetadata,
    formatting,
    id::{ChatId, DeviceId, ProfileId, ThreadId},
};

const ONE_FOR_EACH: &str = "Start a subthread on each of these devices with thread_start, all at \
                            once, and tell it all that's here about its device. Then wait for \
                            them, and tell me in one answer how it went.";
const AGREED: &str = "I've agreed to what's listed here, from where it says. Look at what's there \
                      first, and change nothing else. Ask me before you accept a licence, or do \
                      anything that isn't listed. If something needs a password, give me the \
                      command to run.";

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub device: DeviceId,
    pub why: String,
    pub how: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Errand {
    pub does: String,
    pub jobs: Vec<Job>,
    pub is_done: String,
    pub notes: ExtensionMetadata,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Handed {
    Over,
    SignsIn {
        device: DeviceId,
        profile: ProfileId,
    },
    NoProfile {
        device: DeviceId,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum Goes {
    To {
        device: DeviceId,
        chat: ChatId,
        profile: ProfileId,
        choice: ModelChoice,
    },
    Not(Handed),
    Cant(String),
}

impl Errand {
    fn asks(&self, index: &Index) -> String {
        let named = |jobs: &mut dyn Iterator<Item = &Job>| {
            let names = jobs.map(|job| index.state.device_name(job.device));
            formatting::all(&names.collect::<Vec<_>>())
        };
        let mut all = vec![format!(
            "{} on {}.",
            self.does,
            named(&mut self.jobs.iter())
        )];
        let is_alike = |one: &Job, other: &Job| (&one.why, &one.how) == (&other.why, &other.how);
        for (at, job) in self.jobs.iter().enumerate() {
            if self.jobs[..at].iter().any(|before| is_alike(before, job)) {
                continue;
            }
            let on = named(&mut self.jobs.iter().filter(|its| is_alike(its, job)));
            all.push(format!("On {on}: {}\n{}", job.why, job.how));
        }
        if self.jobs.len() > 1 {
            all.push(ONE_FOR_EACH.to_owned());
        }
        all.push(AGREED.to_owned());
        all.push(self.is_done.clone());
        all.join("\n\n")
    }

    fn goes(&self, index: &Index) -> Goes {
        let state = &index.state;
        let usual = recent_defaults::chats(index, None);
        let others = state.chats.keys().copied().filter(|id| Some(*id) != usual);
        let chats: Vec<_> = usual.into_iter().chain(others).collect();
        let could = || {
            self.jobs.iter().flat_map(|job| {
                let chats = chats.iter().copied();
                chats.flat_map(move |chat| {
                    let last = recent_defaults::profile(index, chat);
                    let all = placement::allowed(state, chat).into_iter();
                    let all = all.filter(move |id| placement::suits(state, chat, *id));
                    let others = all.filter(move |id| Some(*id) != last);
                    let all = last.into_iter().chain(others);
                    all.map(move |profile| (job.device, chat, profile))
                })
            })
        };
        let mut why = None;
        for (device, chat, profile) in could() {
            let on = Where::Computer { id: device };
            let choice = agents::usual(index, chat, profile, &on);
            match placement::pick(index, chat, profile, Some(&choice.model), &on) {
                Ok(device) => {
                    return Goes::To {
                        device,
                        chat,
                        profile,
                        choice,
                    };
                }
                Err(not) => why = why.or(Some(not.words)),
            }
        }
        let mut could = could();
        let signs_in =
            could.find(|(device, _, its)| placement::could_sign_in(index, *device, *its));
        let first = self.jobs.first().map(|job| job.device);
        match (signs_in, why, first) {
            (Some((device, _, profile)), _, _) => Goes::Not(Handed::SignsIn { device, profile }),
            (None, None, Some(device)) => Goes::Not(Handed::NoProfile { device }),
            (None, why, _) => Goes::Cant(why.unwrap_or_else(|| "There's nothing to do".to_owned())),
        }
    }
}

pub async fn hands_over(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    errand: Errand,
) -> Result<Handed> {
    let (goes, asks) = gateway.with(|core| {
        let view = core.view();
        (errand.goes(view.index()), errand.asks(view.index()))
    });
    let (device, chat, profile, choice) = match goes {
        Goes::To {
            device,
            chat,
            profile,
            choice,
        } => (device, chat, profile, choice),
        Goes::Not(why) => return Ok(why),
        Goes::Cant(why) => return Err(RpcError::from(why).into()),
    };
    let start = StartThread {
        id: thread,
        on: Where::Computer { id: device },
        target: chat.into(),
        profile,
        choice,
        content: vec![Block::text(asks)],
        parent: None,
        sender: None,
        artifact: None,
        title: Some(errand.does),
        notes: errand.notes,
        message: None,
        may_wait: false,
        habitat: None,
        prompt_source: None,
    };
    starts(gateway, Some(caller.device()), start, None, None).await?;
    Ok(Handed::Over)
}
