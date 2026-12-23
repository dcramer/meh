use super::{Act, Didnt, FOR_A_DROP, Goes, Repeats, Result, sum_of};
use crate::{
    board::Problem,
    connectors::{self, OffersFor},
    door::Door,
    drafts::Posted,
    link::BoxFuture,
    query::Queries,
    words,
};
use meh_link::{
    api::{
        Endpoint, Hidden, Index,
        agents::InstallAgent,
        connector_skills::TurnConnectorSkill,
        connectors::{
            AddConnector, FinishSignIn, SetConnectorKey, SignOut, StartSignIn, TryConnector,
        },
        devices::{GetDebugReport, UseCloneFolder},
        exports::{SetExport, TryExport},
        extensions::{AddExtension, CheckExtension, GetOfferedExtensions, SetUpExtension},
        members::{MakeCode, TurnAway, TypeCode},
        profiles::{
            AddProfile, EndAgentSignIn, FinishChatGptSignIn, SendAgentSignInCode, SignInToAgent,
            StartChatGptSignIn,
        },
        projects::{AddProject, StartProject, UseProjectFolder},
        skills::{CheckSkills, UpdateSkills},
        threads::UsePanel,
        updates::{
            AgentNotAsked, AskedUpdate, CheckAgent, CheckForUpdates, FoundUpdates, LookForRelease,
            UpdateAgent, UpdateAgents, UpdateDevices,
        },
    },
    client::ClientError,
    shared::Whose,
    words::sentence,
};
use meh_proto::{
    id::{DeviceId, ThreadId},
    ui::Shown,
};
use std::{any::Any, collections::BTreeMap, time::Duration};

macro_rules! acts {
    ($($request:ident: |$it:ident, $index:ident| $to:expr
        $(, same by $same:expr)?
        $(, replaces $replaced:expr)?
        $(, makes old $old:ty)?
        $(, again within $within:expr)?
        $(, while away: $away:expr)?;)*) => {
        $(
            impl Act for $request {
                type Answer = <Self as Endpoint>::Answer;

                const NAME: &'static str = <Self as Endpoint>::NAME;

                $(fn same_as(&self) -> Option<String> {
                    let $it = self;
                    let _ = $it;
                    Some(sum_of(&$same))
                })?

                $(fn replaces(&self) -> Option<String> {
                    let $it = self;
                    let _ = $it;
                    Some(sum_of(&$replaced))
                })?

                $(fn makes_old(&self, queries: &Queries) {
                    queries.are_old::<$old>();
                })?

                $(fn begins_while_away(&self) -> bool {
                    $away
                })?

                fn to(&self, $index: &Index) -> String {
                    let $it = self;
                    let _ = ($it, $index);
                    $to.into()
                }

                fn go(&self, goes: Goes) -> BoxFuture<Result<Self::Answer>> {
                    let asked = self.clone();
                    Box::pin(async move { tells!(goes, asked $(, $within)?) })
                }
            }
        )*
    };
}

macro_rules! tells {
    ($goes:ident, $asked:ident) => {
        $goes.tell($asked).await
    };
    ($goes:ident, $asked:ident, $within:expr) => {
        $goes.tell_again($asked, $within).await
    };
}

const WAITS_FOR_THE_BROWSER: Duration = Duration::from_secs(10 * 60);

impl Repeats for AddConnector {}
impl Repeats for EndAgentSignIn {}
impl Repeats for FinishChatGptSignIn {}
impl Repeats for FinishSignIn {}
impl Repeats for StartProject {}

fn change_it_on(index: &Index, device: DeviceId) -> String {
    format!("change it on {}", index.state.device_name(device))
}

fn named(index: &Index, whose: Whose) -> String {
    let its = connectors::row_of(index, whose);
    its.map_or_else(|| "that connector".to_owned(), |its| its.name)
}

acts! {
    AddConnector: |it, index| "set up that connector",
        same by it.connector,
        makes old OffersFor,
        again within FOR_A_DROP;
    AddExtension: |it, index| "add that extension",
        makes old GetOfferedExtensions;
    AddProfile: |it, index| "add that profile";
    AddProject: |it, index| "add that project";
    CheckAgent: |it, index| "check for updates",
        same by it.agent;
    CheckExtension: |it, index| format!("check {}", index.state.device_name(it.device)),
        same by it;
    CheckSkills: |it, index| "check for updates",
        same by it.repository;
    FinishChatGptSignIn: |it, index| "sign in to ChatGPT",
        again within FOR_A_DROP,
        while away: true;
    GetDebugReport: |it, index| "get a debug report",
        same by ();
    InstallAgent: |it, index| format!("install {}", it.harness.name()),
        same by it;
    MakeCode: |it, index| "make a code";
    SendAgentSignInCode: |it, index| "send that code";
    SetConnectorKey: |it, index| format!("save {}", it.name),
        replaces (it.connector, &it.name);
    SetExport: |it, index| "send your threads there",
        replaces ();
    SetUpExtension: |it, index| "set up that extension";
    SignInToAgent: |it, index| format!("sign in to {}", it.harness.name());
    SignOut: |it, index| format!("sign out of {}", named(index, it.connector)),
        same by it.connector;
    StartChatGptSignIn: |it, index| "sign in to ChatGPT",
        replaces ();
    StartProject: |it, index| "start that project",
        again within FOR_A_DROP;
    TryConnector: |it, index| format!("check {}", named(index, it.connector)),
        same by it.connector;
    TryExport: |it, index| "send a test";
    TurnAway: |it, index| "turn that device away",
        same by it.device;
    TurnConnectorSkill: |it, index| match it.agreed_to {
        Some(_) => "turn that skill on",
        None => "turn that skill off",
    },
        replaces (it.connector, &it.uri);
    TypeCode: |it, index| "let that device in";
    UpdateSkills: |it, index| "update those skills",
        same by it.repository;
    UseCloneFolder: |it, index| change_it_on(index, it.device),
        replaces it.device;
    UseProjectFolder: |it, index| change_it_on(index, it.device),
        replaces (it.device, it.project);
}

#[derive(Clone)]
pub struct Said<A> {
    pub act: A,
    to: String,
}

pub trait InWords: Act + Sized {
    fn said_as(self, to: impl Into<String>) -> Said<Self> {
        let to = to.into();
        Said { act: self, to }
    }
}

impl<A: Act> InWords for A {}

impl<A: Act> Act for Said<A> {
    type Answer = A::Answer;

    const NAME: &'static str = A::NAME;

    fn same_as(&self) -> Option<String> {
        self.act.same_as()
    }

    fn replaces(&self) -> Option<String> {
        self.act.replaces()
    }

    fn to(&self, _: &Index) -> String {
        self.to.clone()
    }

    fn goes_with(&self) -> Option<ThreadId> {
        self.act.goes_with()
    }

    fn said(&self) -> Option<&Posted> {
        self.act.said()
    }

    fn begins_while_away(&self) -> bool {
        self.act.begins_while_away()
    }

    fn makes_old(&self, queries: &Queries) {
        self.act.makes_old(queries);
    }

    fn shows(&self, answer: &A::Answer, queries: &Queries) {
        self.act.shows(answer, queries);
    }

    fn didnt(&self, answer: &A::Answer) -> Option<Didnt> {
        self.act.didnt(answer)
    }

    fn itself(&self) -> &dyn Any {
        self.act.itself()
    }

    fn but(&self, answer: &A::Answer, index: &Index) -> Vec<Problem> {
        self.act.but(answer, index)
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<A::Answer>> {
        self.act.go(goes)
    }
}

impl Act for UpdateDevices {
    type Answer = BTreeMap<DeviceId, AskedUpdate>;

    const NAME: &'static str = <Self as Endpoint>::NAME;

    fn to(&self, index: &Index) -> String {
        let names = self.devices.iter().map(|id| index.state.device_name(*id));
        format!("update {}", words::all(&names.collect::<Vec<_>>()))
    }

    fn but(&self, answer: &Self::Answer, index: &Index) -> Vec<Problem> {
        let problems = answer
            .iter()
            .filter_map(|(id, its)| Some((*id, its.problem.as_ref()?)));
        let problems = problems.map(|(id, why)| {
            let what = format!("Couldn't update {}", index.state.device_name(id));
            Problem::once(what, sentence(why))
        });
        problems.collect()
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<Self::Answer>> {
        let asked = self.clone();
        Box::pin(async move { goes.tell(asked).await })
    }
}

fn werent_asked(all: &[AgentNotAsked], index: &Index) -> Vec<Problem> {
    let Some(first) = all.first() else {
        return vec![];
    };
    let its = all.iter().filter(|its| its.agent == first.agent);
    let names: Vec<_> = its.map(|its| index.state.device_name(its.device)).collect();
    let what = format!(
        "Couldn't update {} on {}",
        first.agent.name(),
        words::all(&names)
    );
    vec![Problem::once(what, first.why.clone())]
}

impl Act for UpdateAgent {
    type Answer = BTreeMap<DeviceId, String>;

    const NAME: &'static str = <Self as Endpoint>::NAME;

    fn same_as(&self) -> Option<String> {
        Some(sum_of(self))
    }

    fn to(&self, _: &Index) -> String {
        "update your agents".to_owned()
    }

    fn but(&self, answer: &Self::Answer, index: &Index) -> Vec<Problem> {
        let all = answer.iter().map(|(device, why)| AgentNotAsked {
            agent: self.agent,
            device: *device,
            why: why.clone(),
        });
        werent_asked(&all.collect::<Vec<_>>(), index)
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<Self::Answer>> {
        let asked = *self;
        Box::pin(async move { goes.tell(asked).await })
    }
}

impl Act for UpdateAgents {
    type Answer = Vec<AgentNotAsked>;

    const NAME: &'static str = <Self as Endpoint>::NAME;

    fn to(&self, _: &Index) -> String {
        "update your agents".to_owned()
    }

    fn but(&self, answer: &Self::Answer, index: &Index) -> Vec<Problem> {
        werent_asked(answer, index)
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<Self::Answer>> {
        let asked = self.clone();
        Box::pin(async move { goes.tell(asked).await })
    }
}

#[derive(Clone)]
pub struct AddsProfiles(pub Vec<AddProfile>);

impl Act for AddsProfiles {
    type Answer = ();

    const NAME: &'static str = "AddsProfiles";

    fn to(&self, _: &Index) -> String {
        "add your accounts".to_owned()
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<()>> {
        let all = self.0.clone();
        Box::pin(async move {
            for asked in all {
                goes.tell(asked).await?;
            }
            Ok(())
        })
    }
}

#[derive(Clone, Copy)]
pub struct LooksForUpdates;

impl Act for LooksForUpdates {
    type Answer = FoundUpdates;

    const NAME: &'static str = <CheckForUpdates as Endpoint>::NAME;

    fn same_as(&self) -> Option<String> {
        Some(String::new())
    }

    fn to(&self, _: &Index) -> String {
        "check for updates".to_owned()
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<FoundUpdates>> {
        Box::pin(async move {
            match goes.tell(CheckForUpdates {}).await {
                Err(ClientError::OlderGateway { .. }) => Ok(FoundUpdates {
                    release: goes.tell(LookForRelease {}).await?,
                    ..FoundUpdates::default()
                }),
                found => found,
            }
        })
    }
}

#[derive(Clone)]
pub struct PressesInPanel {
    pub asked: UsePanel,
    pub said: Option<Posted>,
}

impl Act for PressesInPanel {
    type Answer = Shown;

    const NAME: &'static str = <UsePanel as Endpoint>::NAME;

    fn to(&self, _: &Index) -> String {
        "do that".to_owned()
    }

    fn goes_with(&self) -> Option<ThreadId> {
        Some(self.asked.thread)
    }

    fn said(&self) -> Option<&Posted> {
        self.said.as_ref()
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<Shown>> {
        let asked = self.asked.clone();
        Box::pin(async move { goes.tell(asked).await })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignedIn {
    Yes,
    NobodyCameBack,
}

#[derive(Clone)]
pub struct SignsIn {
    pub connector: Whose,
    pub name: Option<String>,
}

impl Act for SignsIn {
    type Answer = SignedIn;

    const NAME: &'static str = "SignsIn";

    fn same_as(&self) -> Option<String> {
        Some(sum_of(&self.connector))
    }

    fn to(&self, index: &Index) -> String {
        let its = connectors::row_of(index, self.connector).map(|its| its.name);
        let name = its.or_else(|| self.name.clone());
        let name = name.unwrap_or_else(|| "that connector".to_owned());
        format!("sign in to {name}")
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<SignedIn>> {
        let connector = self.connector;
        let lost = |error: std::io::Error| {
            ClientError::GaveUp(format!("couldn't wait for your browser: {error}"))
        };
        Box::pin(async move {
            let door = Door::open().await.map_err(lost)?;
            let redirect = door.redirect();
            let started = StartSignIn {
                connector,
                redirect,
            };
            let page = goes.tell(started).await?.url;
            goes.opens_page(page.clone());
            let back = tokio::time::timeout(WAITS_FOR_THE_BROWSER, door.answer_to(&page));
            let Ok(back) = back.await else {
                return Ok(SignedIn::NobodyCameBack);
            };
            let back = Hidden(back.map_err(lost)?);
            let finish = FinishSignIn { connector, back };
            goes.tell_again(finish, FOR_A_DROP).await?;
            Ok(SignedIn::Yes)
        })
    }
}
