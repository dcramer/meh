use super::{Act, Didnt, FOR_A_DROP, Goes, Repeats, Result, sum_of};
use crate::{
    client_state::Problem,
    connectors::{self, OffersFor},
    drafts::Posted,
    formatting,
    link::BoxFuture,
    oauth_callback::OAuthCallbackServer,
    query::{Queries, Who},
};
use meh_link::{
    api::{
        Endpoint, Hidden, Index, SpaceSummary,
        agents::InstallAgent,
        automations::{
            CreateAutomation, DeleteAutomation, DismissAutomationFindings, GetAutomation,
            ListAutomationRuns, RunAutomation, UpdateAutomation,
        },
        connectors::{
            AddConnector, FinishSignIn, SetConnectorKey, SignOut, StartSignIn, TryConnector,
        },
        devices::{GetDebugReport, UseCloneFolder},
        exports::{SetExport, TryExport},
        extensions::{
            AddExtension, AddFromRepository, AddRepository, CheckExtension, ChooseServer,
            GetExtension, GetExtensions, RemoveRepository, SetUpExtension,
        },
        members::{MakeCode, TurnAway, TypeCode},
        profiles::{
            AddProfile, EndAgentSignIn, FinishChatGptSignIn, SendAgentSignInCode, SignInToAgent,
            StartChatGptSignIn,
        },
        projects::{AddProject, StartProject, UseProjectFolder},
        provider_keys::{EndProviderSignIn, FinishProviderSignIn, StartProviderSignIn},
        settings::ChangeSettings,
        skill_sources::{SetSkills, SetSource},
        skills::CheckSkills,
        spaces::{
            CreateSpace, DeleteSpace, DeleteSpaceWithArtifacts, GetSpaceBrief, GetSpaceMemory,
            PutSpaceBrief, PutSpaceMemory, SetSpaceIcon, UpdateSpace,
        },
        threads::{
            DeleteThreads, DeleteThreadsWithArtifacts, ExpireThreads, LeftAlone, ListArchived,
        },
        updates::{
            AgentNotAsked, AskedUpdate, CheckAgent, CheckForUpdates, FoundUpdates, LookForRelease,
            UpdateAgent, UpdateAgents, UpdateCommand, UpdateDevices,
        },
        views::KeepTried,
    },
    client::ClientError,
    copy::sentence,
    icons::IconOverride,
    shared::ToolOwner,
};
use meh_proto::id::{DeviceId, SpaceId, ThreadId};
use std::{any::Any, collections::BTreeMap, time::Duration};

macro_rules! acts {
    ($($request:ident: |$it:ident, $index:ident| $to:expr
        $(, same by $same:expr)?
        $(, replaces $replaced:expr)?
        $(, makes old $($old:ident)and+)?
        $(, answers $answered:expr)?
        $(, updates space $space_id:expr => |$answer:ident| $space_summary:expr)?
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
                    $(queries.are_old::<$old>();)+
                })?

                $(fn shows(&self, answer: &Self::Answer, index: &Index, queries: &Queries) {
                    let $it = self;
                    queries.shows_now(&$answered, answer.clone(), Who::CantSay, index);
                })?

                $(fn space_id(&self) -> Option<SpaceId> {
                    let $it = self;
                    Some($space_id)
                }

                fn space_update(&self, $answer: &Self::Answer, $index: &Index) -> Option<SpaceSummary> {
                    let $it = self;
                    let _ = ($it, $index);
                    $space_summary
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
impl Repeats for EndProviderSignIn {}
impl Repeats for FinishChatGptSignIn {}
impl Repeats for FinishProviderSignIn {}
impl Repeats for FinishSignIn {}
impl Repeats for StartProject {}
impl Repeats for CreateSpace {}
impl Repeats for DeleteSpace {}
impl Repeats for DeleteSpaceWithArtifacts {}
impl Repeats for PutSpaceBrief {}
impl Repeats for UpdateSpace {}
impl Repeats for UpdateAutomation {}
impl Repeats for DeleteAutomation {}
impl Repeats for DismissAutomationFindings {}

fn change_it_on(index: &Index, device: DeviceId) -> String {
    format!("change it on {}", index.state.device_name(device))
}

fn space_named(index: &Index, space: SpaceId) -> String {
    let its = index.spaces.get(&space);
    its.map_or_else(|| "that space".to_owned(), |its| its.name.clone())
}

fn named(index: &Index, whose: ToolOwner) -> String {
    let its = connectors::row_of(index, whose);
    its.map_or_else(|| "that connector".to_owned(), |its| its.name)
}

acts! {
    AddConnector: |it, index| "set up that connector",
        same by it.connector,
        makes old OffersFor,
        again within FOR_A_DROP;
    AddExtension: |it, index| "add that extension",
        makes old GetExtensions and GetExtension;
    AddFromRepository: |it, index| "add that extension",
        same by &it.extension,
        makes old GetExtensions and GetExtension;
    AddProfile: |it, index| "add that profile";
    AddProject: |it, index| "add that project";
    AddRepository: |it, index| format!("add {}", it.repository),
        same by it.repository,
        makes old GetExtensions;
    ChangeSettings: |it, index| "save those settings";
    CheckAgent: |it, index| "check for updates",
        same by it.agent;
    CheckExtension: |it, index| format!("check {}", index.state.device_name(it.device)),
        same by it;
    ChooseServer: |it, index| "use that server",
        replaces it.extension,
        makes old GetExtensions and GetExtension;
    CreateAutomation: |it, index| format!("create automation {}", it.input.name.trim()),
        makes old ListAutomationRuns;
    CreateSpace: |it, index| "create that space",
        same by it.id,
        updates space it.id => |summary| Some(summary.clone()),
        again within FOR_A_DROP;
    CheckSkills: |it, index| "check for updates",
        same by it.repository;
    DeleteAutomation: |it, index| "delete that automation",
        same by it.automation,
        makes old GetAutomation and ListAutomationRuns,
        again within FOR_A_DROP;
    DeleteSpace: |it, index| format!("delete {}", space_named(index, it.space)),
        same by it.space,
        again within FOR_A_DROP;
    DeleteSpaceWithArtifacts: |it, index| format!("delete {}", space_named(index, it.space)),
        same by it.space,
        again within FOR_A_DROP;
    DismissAutomationFindings: |it, index| "dismiss automation findings",
        makes old ListAutomationRuns,
        again within FOR_A_DROP;
    EndProviderSignIn: |it, index| format!("cancel sign-in to {}", index.state.provider_name(&it.provider)),
        same by (&it.provider, it.run);
    FinishChatGptSignIn: |it, index| "sign in to ChatGPT",
        again within FOR_A_DROP,
        while away: true;
    FinishProviderSignIn: |it, index| format!("sign in to {}", index.state.provider_name(&it.provider)),
        again within FOR_A_DROP,
        while away: true;
    GetDebugReport: |it, index| "get a debug report",
        same by ();
    InstallAgent: |it, index| format!("install {}", it.harness.name()),
        same by it;
    KeepTried: |it, index| "keep that extension",
        same by it;
    MakeCode: |it, index| "make a code";
    PutSpaceBrief: |it, index| "save that brief",
        replaces it.space,
        makes old GetSpaceBrief,
        answers GetSpaceBrief { space: it.space },
        again within FOR_A_DROP;
    PutSpaceMemory: |it, index| "save that memory",
        replaces it.space,
        makes old GetSpaceMemory,
        answers GetSpaceMemory { space: it.space };
    RemoveRepository: |it, index| format!("remove {}", it.repository),
        same by it.repository,
        makes old GetExtensions and GetExtension;
    RunAutomation: |it, index| "run that automation",
        same by it.automation,
        makes old GetAutomation and ListAutomationRuns;
    SendAgentSignInCode: |it, index| "send that code";
    SetConnectorKey: |it, index| format!("save {}", it.name),
        replaces (it.connector, &it.name);
    SetExport: |it, index| "send your threads there",
        replaces ();
    SetSkills: |it, index| match it.yes.is_empty() {
        true => "turn that skill off",
        false => "turn that skill on",
    };
    SetSource: |it, index| "change that";
    SetSpaceIcon: |it, index| "change that icon",
        replaces it.space,
        updates space it.space => |icon| {
            let mut summary = index.spaces.get(&it.space)?.clone();
            summary.icon = Some(IconOverride::from_image(icon.clone()));
            Some(summary)
        };
    SetUpExtension: |it, index| "set up that extension";
    SignInToAgent: |it, index| format!("sign in to {}", it.harness.name());
    SignOut: |it, index| format!("sign out of {}", named(index, it.connector)),
        same by it.connector;
    StartChatGptSignIn: |it, index| "sign in to ChatGPT",
        replaces ();
    StartProviderSignIn: |it, index| format!("sign in to {}", index.state.provider_name(&it.provider)),
        replaces &it.provider;
    StartProject: |it, index| "start that project",
        again within FOR_A_DROP;
    TryConnector: |it, index| format!("check {}", named(index, it.connector)),
        same by it.connector;
    TryExport: |it, index| "send a test";
    TurnAway: |it, index| "turn that device away",
        same by it.device;
    TypeCode: |it, index| "let that device in";
    UpdateAutomation: |it, index| "update that automation",
        makes old GetAutomation and ListAutomationRuns,
        answers GetAutomation { automation: it.automation },
        again within FOR_A_DROP;
    UpdateCommand: |it, index| format!("update {}", it.command),
        same by it;
    UpdateSpace: |it, index| format!("change {}", space_named(index, it.space)),
        updates space it.space => |summary| Some(summary.clone()),
        again within FOR_A_DROP;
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

    fn shows(&self, answer: &A::Answer, index: &Index, queries: &Queries) {
        self.act.shows(answer, index, queries);
    }

    fn space_id(&self) -> Option<SpaceId> {
        self.act.space_id()
    }

    fn space_update(&self, answer: &A::Answer, index: &Index) -> Option<SpaceSummary> {
        self.act.space_update(answer, index)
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
        format!("update {}", formatting::all(&names.collect::<Vec<_>>()))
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
        formatting::all(&names)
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

fn were_left_alone(to: &str, answer: &LeftAlone) -> Vec<Problem> {
    let Some(why) = answer.why.values().next() else {
        return vec![];
    };
    let threads = formatting::count(answer.why.len() as u64, "thread");
    vec![Problem::once(
        format!("Couldn't {to} {threads}"),
        sentence(why),
    )]
}

impl Act for ExpireThreads {
    type Answer = LeftAlone;

    const NAME: &'static str = <Self as Endpoint>::NAME;

    fn to(&self, _: &Index) -> String {
        let threads = formatting::count(self.archived_at_ms.len() as u64, "thread");
        format!("expire {threads}")
    }

    fn makes_old(&self, queries: &Queries) {
        queries.are_old::<ListArchived>();
    }

    fn but(&self, answer: &Self::Answer, _: &Index) -> Vec<Problem> {
        were_left_alone("expire", answer)
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<Self::Answer>> {
        let asked = self.clone();
        Box::pin(async move { goes.tell(asked).await })
    }
}

impl Act for DeleteThreads {
    type Answer = LeftAlone;

    const NAME: &'static str = <Self as Endpoint>::NAME;

    fn to(&self, _: &Index) -> String {
        let threads = formatting::count(self.archived_at_ms.len() as u64, "thread");
        format!("delete {threads}")
    }

    fn makes_old(&self, queries: &Queries) {
        queries.are_old::<ListArchived>();
    }

    fn but(&self, answer: &Self::Answer, _: &Index) -> Vec<Problem> {
        were_left_alone("delete", answer)
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<Self::Answer>> {
        let asked = self.clone();
        Box::pin(async move { goes.tell(asked).await })
    }
}

impl Act for DeleteThreadsWithArtifacts {
    type Answer = LeftAlone;

    const NAME: &'static str = <Self as Endpoint>::NAME;

    fn to(&self, _: &Index) -> String {
        let threads = formatting::count(self.archived_at_ms.len() as u64, "thread");
        format!("delete {threads}")
    }

    fn makes_old(&self, queries: &Queries) {
        queries.are_old::<ListArchived>();
    }

    fn but(&self, answer: &Self::Answer, _: &Index) -> Vec<Problem> {
        were_left_alone("delete", answer)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignedIn {
    Yes,
    NobodyCameBack,
}

#[derive(Clone)]
pub struct SignsIn {
    pub connector: ToolOwner,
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
            let door = OAuthCallbackServer::open().await.map_err(lost)?;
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
