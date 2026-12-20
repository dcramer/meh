use super::{
    Admits, Caller, UntilRemoved,
    extract::{Json, Path, Query},
};
use crate::gateway::{
    Gateway, GatewayError, Keep, Result,
    changes::Signed,
    components::{
        agents,
        connectors::{get_connector_tools, icons},
        devices::get_load,
        extensions, github,
        members::{finish_pairing, make_challenge, make_code, sign_in, start_pairing, type_code},
        notifications::{list_notifications, say_here, see_notifications},
        projects, skills,
        threads::{self, Wake},
        usage::{get_thread_usage, get_usage},
    },
    moving,
    shared::{
        access,
        api::{Goes, Listener, has_a_ticket, kept_forever, listens, tells, where_it_runs},
    },
    together::{
        news::{follow_news, get_index},
        notifications::{clear_notifications, read_notifications},
        threads::{self as threads_together, GIVES_UP_AFTER},
    },
    updates,
};
use crate::{
    moving::moving_out::{self, Incoming},
    now_ms,
};
use axum::{
    Router,
    extract::{FromRequest, Request, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        AddProfiles, AskedUpdate, ConnectorUse, FinishChatGpt, FinishSignIn, ForThread,
        FoundAccount, GitHubRepository, Hidden, Index, Moved, NewestAgent, News, Scope, SetSecret,
        SignInStarted, SignedOut, SkillsThere, StartChatGpt, StartSignIn, StartThread, TakeIn,
        TakeSecrets, TerminalChunk, ThreadCommand, TurnPage, WantSkills, WorkerCommand,
        devices::{FollowNews, GetIndex, GetLoad},
        endpoint::File,
        for_thread,
        github::{
            FinishGitHubSignIn, GetRepositories, GitHubSignInStarted, SignOutOfGitHub,
            SignedOutOfGitHub, StartGitHubSignIn,
        },
        icons::{GetIcon, LookForIcons},
        members::{
            FinishPairing, MakeChallenge, MakeCode, PairingStarted, SignIn, StartPairing, TypeCode,
        },
        moving::{ExpectGateway, Expected, JoinGateway, MoveGateway, MoveOut, SettleMove},
        notifications::{
            ClearNotifications, ListNotifications, Notification, ReadNotifications, SayHere,
            SeeNotifications,
        },
        order,
        profiles::{ChatGptSignInStarted, StartChatGptSignIn},
        projects::{AddProject, AddProjectFrom, StartProject},
        skills::{CheckSkills, UpdateSkills},
        threads::{
            ChooseModel, DeleteThread, EditMessage, FollowThread, GetBlob, ListEvents, ListTurns,
            MarkUnread, ReadThread, ReadTurn, RemoveMessage, RestoreThread, SearchThreads,
            SendMessage, UsePanel,
        },
        tools::{ConnectorTools, GetConnectorTools},
        updates::{
            BuildTaken, CheckAgent, GiveBuildPart, OfferBuilds, Offered, UpdateAgent, UpdateDevices,
        },
        usage::{GetThreadUsage, GetUsage, ThreadUsed, UsageKept},
    },
    load::LoadReport,
    pairing::{Bytes, DeviceKind},
};
use meh_proto::{
    event::Event,
    id::{BlobId, ConnectorId, DeviceId, MessageId, ProfileId, ProjectId, ThreadId},
    known::Known,
    outline::Turn,
    pr::{PrDetail, PrId},
    profile::Harness,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, io, time::Duration};
use tracing::{Instrument, Span};

const STILL_ALLOWED: &str = "you're signed out here, but GitHub couldn't be told. To end meh's access, \
                             revoke it on GitHub, under Settings, Applications";

pub fn for_strangers() -> Router<Gateway> {
    Router::new()
        .route("/v1/pair/start", post(pair_start))
        .route("/v1/pair/finish", post(pair_finish))
        .route("/v1/challenge", post(challenge))
        .route("/v1/token", post(token))
}

pub fn for_members() -> Router<Gateway> {
    Router::new()
        .route("/v1/gateway", post(move_gateway))
        .route("/v1/gateway/out", post(move_out))
        .route("/v1/gateway/expect", post(expect))
        .route("/v1/gateway/worker", post(become_worker))
        .route("/v1/gateway/settle", post(settle))
        .route("/v1/codes", post(new_code))
        .route("/v1/index", get(index))
        .route("/v1/news", get(news))
        .route("/v1/audit", get(audit))
        .route(
            "/v1/notifications",
            get(notifications).post(change_notifications),
        )
        .route("/v1/here", post(here))
        .route("/v1/usage", get(usage))
        .route("/v1/threads/{thread}/usage", get(thread_used))
        .route("/v1/workers/{worker}", post(tell_worker))
        .route("/v1/workers/{worker}/load", get(load))
        .route("/v1/builds", post(offer_builds))
        .route("/v1/builds/{sum}", post(take_build_part))
        .route("/v1/updates", post(update_devices))
        .route("/v1/agents/check", post(check_agent))
        .route("/v1/agents/update", post(update_agent))
        .route("/v1/skills", post(skills_there))
        .route("/v1/skills/check", post(check_skills))
        .route("/v1/skills/update", post(update_skills))
        .route("/v1/icons", post(look_for_icons))
        .route("/v1/icons/{sum}", get(icon))
        .route("/v1/github", post(begin_github))
        .route("/v1/github/finish", post(finish_github))
        .route("/v1/github/leave", post(leave_github))
        .route("/v1/repositories", get(repositories))
        .route("/v1/profiles", post(add_profiles))
        .route("/v1/chatgpt", post(begin_chatgpt))
        .route("/v1/chatgpt/finish", post(finish_chatgpt))
        .route("/v1/pulls/{owner}/{repository}/{number}", get(pull_request))
        .route("/v1/projects", post(add_project))
        .route("/v1/changes", post(change))
        .route(
            "/v1/connectors/{connector}/secrets",
            post(set_connector_secret),
        )
        .route("/v1/connectors/{connector}/import", post(take_secrets))
        .route("/v1/connectors/{connector}/sign-in", post(begin_sign_in))
        .route(
            "/v1/connectors/{connector}/sign-in/finish",
            post(finish_sign_in),
        )
        .route(
            "/v1/connectors/{connector}/sign-out",
            post(sign_out_of_connector),
        )
        .route("/v1/connectors/{connector}/look", post(look_at_connector))
        .route("/v1/connectors/{connector}/tools", get(connector_tools))
        .route("/v1/threads", post(start_thread))
        .route("/v1/threads/{thread}", post(tell_thread))
        .route("/v1/threads/{thread}/log", get(list_events))
        .route("/v1/threads/{thread}/events", get(follow_thread))
        .route("/v1/threads/{thread}/turns", get(list_turns))
        .route("/v1/threads/{thread}/turns/{at}", get(read_turn))
        .route("/v1/threads/{thread}/blobs/{blob}", get(get_blob))
        .route("/v1/search", get(search_threads))
        .route("/v1/terminals/{terminal}", get(follow_terminal))
}

pub fn for_tickets() -> Router<Gateway> {
    Router::new().route("/v1/gateway/take", post(take_in))
}

async fn move_gateway(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(asked): Json<MoveGateway>,
) -> Result<Json<Moved>> {
    goes_on(moving::move_gateway(gateway, caller, asked)).await
}

async fn move_out(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(expected): Json<Expected>,
) -> Result<Json<Moved>> {
    goes_on(moving::move_out(gateway, caller, MoveOut { expected })).await
}

async fn expect(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(asked): Json<ExpectGateway>,
) -> Result<Json<Expected>> {
    goes_on(moving::expect_gateway(gateway, caller, asked)).await
}

#[derive(Deserialize)]
struct BecomeWorker {
    of: DeviceId,
    addresses: Vec<String>,
    code: Hidden,
}

async fn become_worker(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(BecomeWorker {
        of: gateway_of,
        addresses,
        code,
    }): Json<BecomeWorker>,
) -> Result<Json<DeviceId>> {
    let asked = JoinGateway {
        gateway: gateway_of,
        addresses,
        code,
    };
    goes_on(moving::join_gateway(gateway, caller, asked)).await
}

async fn settle(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(asked): Json<SettleMove>,
) -> Result<Json<()>> {
    moving::settle_move(gateway, caller, asked).await.map(Json)
}

async fn take_in(State(gateway): State<Gateway>, request: Request) -> Result<Json<()>> {
    let ticket = has_a_ticket(&gateway, &request)?;
    let Json(TakeIn {
        from,
        name,
        database,
        secrets,
    }) = Json::from_request(request, &gateway).await?;
    let incoming = Incoming {
        from,
        name,
        database,
        secrets,
    };
    let taken = moving_out::take_in(gateway, ticket, incoming).await;
    taken.map(Json)
}

async fn pair_start(
    State(gateway): State<Gateway>,
    Json(start): Json<StartPairing>,
) -> Result<Response> {
    let PairingStarted { pairing, message } = start_pairing(gateway, start).await?;
    let started = json!({"attempt": pairing, "message": message});
    Ok(Json(started).into_response())
}

async fn pair_finish(
    State(gateway): State<Gateway>,
    Json(finish): Json<FinishPairing>,
) -> Result<Response> {
    Ok(Json(finish_pairing(gateway, finish).await?).into_response())
}

async fn challenge(State(gateway): State<Gateway>) -> Result<Response> {
    let made = make_challenge(gateway, MakeChallenge {}).await?;
    Ok(Json(made).into_response())
}

async fn token(State(gateway): State<Gateway>, Json(says): Json<SignIn>) -> Result<Response> {
    Ok(Json(sign_in(gateway, says).await?).into_response())
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WantCode {
    code: Option<Hidden>,
    kind: Option<DeviceKind>,
}

async fn new_code(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(WantCode { code, kind }): Json<WantCode>,
) -> Result<Response> {
    let Some(code) = code else {
        let made = make_code(gateway, caller, MakeCode { kind }).await?;
        return Ok(Json(made).into_response());
    };
    type_code(gateway, caller, TypeCode { code, device: None }).await?;
    Ok(Json(()).into_response())
}

impl Gateway {
    fn index_with_files(&self, index: Index) -> Index {
        let state = self.with(|core| extensions::with_files(&core.view(), index.state));
        Index { state, ..index }
    }

    fn news_with_files(&self, news: News) -> News {
        match news {
            News::All { index } => News::All {
                index: Box::new(self.index_with_files(*index)),
            },
            News::State {
                state,
                newest,
                questions,
                may_answer,
            } => News::State {
                state: Box::new(self.with(|core| extensions::with_files(&core.view(), *state))),
                newest,
                questions,
                may_answer,
            },
            news => news,
        }
    }
}

async fn index(State(gateway): State<Gateway>, Admits(caller): Admits) -> Result<Json<Index>> {
    let index = get_index(gateway.clone(), caller, GetIndex {}).await?;
    Ok(Json(gateway.index_with_files(index)))
}

async fn news(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    UntilRemoved(session): UntilRemoved,
    headers: HeaderMap,
) -> Result<Response> {
    let asked = (gateway, caller, FollowNews::default());
    let follows = |gateway: Gateway, caller, asked, listener: Listener<News>| {
        let its = gateway.clone();
        let listener = listener.after(move |news| its.news_with_files(news.clone()));
        follow_news(gateway, caller, asked, listener)
    };
    listens(asked, session, &headers, follows).await
}

async fn audit(
    State(gateway): State<Gateway>,
    _: Admits,
    Query(Limit { limit }): Query<Limit>,
) -> Result<Response> {
    Ok(Json(gateway.audited(limit)?).into_response())
}

#[derive(Deserialize)]
struct Older {
    before: Option<String>,
    limit: Option<usize>,
}

async fn notifications(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Query(Older { before, limit }): Query<Older>,
) -> Result<Json<Vec<Notification>>> {
    let asked = ListNotifications {
        after: before,
        limit,
    };
    let page = list_notifications(gateway, caller, asked).await?;
    Ok(Json(page.items))
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum ForNotifications {
    Read {
        ids: Vec<String>,
    },
    Clear {
        #[serde(default)]
        ids: Vec<String>,
    },
    Seen,
}

async fn change_notifications(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(change): Json<ForNotifications>,
) -> Result<Json<()>> {
    let changed = match change {
        ForNotifications::Read { ids } => {
            read_notifications(gateway, caller, ReadNotifications { ids }).await
        }
        ForNotifications::Clear { ids } => {
            clear_notifications(gateway, caller, ClearNotifications { ids }).await
        }
        ForNotifications::Seen => see_notifications(gateway, caller, SeeNotifications {}).await,
    };
    changed.map(Json)
}

async fn here(State(gateway): State<Gateway>, Admits(caller): Admits) -> Result<Json<()>> {
    say_here(gateway, caller, SayHere {}).await.map(Json)
}

async fn usage(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Query(asked): Query<GetUsage>,
) -> Result<Json<UsageKept>> {
    get_usage(gateway, caller, asked).await.map(Json)
}

async fn thread_used(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(thread): Path<ThreadId>,
) -> Result<Json<ThreadUsed>> {
    let asked = GetThreadUsage { thread };
    get_thread_usage(gateway, caller, asked).await.map(Json)
}

async fn load(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(device): Path<DeviceId>,
) -> Result<Json<LoadReport>> {
    get_load(gateway, caller, GetLoad { device })
        .await
        .map(Json)
}

async fn skills_there(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(WantSkills { of, wait }): Json<WantSkills>,
) -> Result<Json<SkillsThere>> {
    skills::there(gateway, caller, of, wait).await.map(Json)
}

async fn check_skills(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(asked): Json<CheckSkills>,
) -> Result<Json<()>> {
    for look in skills::check_now(&gateway, &caller, asked)? {
        let _ = look.ends().await;
    }
    Ok(Json(()))
}

async fn update_skills(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(update): Json<UpdateSkills>,
) -> Result<Json<()>> {
    skills::update(gateway, caller, update).await.map(Json)
}

async fn look_for_icons(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
) -> Result<Json<()>> {
    icons::look_for_icons(gateway, caller, LookForIcons {})
        .await
        .map(Json)
}

async fn icon(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(sum): Path<String>,
) -> Result<Response> {
    let File { mime, bytes } = icons::get_icon(gateway, caller, GetIcon { sum }).await?;
    Ok(kept_forever(&mime, bytes.0))
}

async fn begin_github(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(asked): Json<StartGitHubSignIn>,
) -> Result<Json<GitHubSignInStarted>> {
    github::start(gateway, caller, asked).await.map(Json)
}

async fn finish_github(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(asked): Json<FinishGitHubSignIn>,
) -> Result<Json<()>> {
    github::finish(gateway, caller, asked).await.map(Json)
}

async fn leave_github(State(gateway): State<Gateway>, Admits(caller): Admits) -> Result<Json<()>> {
    let SignedOutOfGitHub { may_still_be_live } =
        github::sign_out(gateway, caller, SignOutOfGitHub {}).await?;
    match may_still_be_live {
        true => Err(GatewayError::Worker(STILL_ALLOWED.into())),
        false => Ok(Json(())),
    }
}

async fn repositories(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Query(asked): Query<GetRepositories>,
) -> Result<Json<Known<Vec<GitHubRepository>>>> {
    let listed = github::get_repositories(gateway, caller, asked).await;
    listed.map(Json)
}

async fn add_profiles(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(add): Json<AddProfiles>,
) -> Result<Json<Vec<ProfileId>>> {
    let added = gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            agents::add_profiles(step, caller.device(), add)
        })
    });
    added.map(Json)
}

async fn begin_chatgpt(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(StartChatGpt { redirect, again }): Json<StartChatGpt>,
) -> Result<Json<ChatGptSignInStarted>> {
    let asked = StartChatGptSignIn {
        redirect,
        profile: again,
    };
    agents::start_chatgpt(gateway, caller, asked)
        .await
        .map(Json)
}

async fn finish_chatgpt(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(asked): Json<FinishChatGpt>,
) -> Result<Json<FoundAccount>> {
    agents::finish_before_v2(gateway, caller, asked)
        .await
        .map(Json)
}

#[derive(Deserialize)]
struct AtMost {
    #[serde(default = "a_minute")]
    at_most: u64,
}

fn a_minute() -> u64 {
    60
}

async fn pull_request(
    State(gateway): State<Gateway>,
    _: Admits,
    Path((owner, repository, number)): Path<(String, String, u64)>,
    Query(AtMost { at_most }): Query<AtMost>,
) -> Result<Json<Known<PrDetail>>> {
    let id = PrId::new(&format!("{owner}/{repository}"), number);
    let id = id.map_err(|error| Failure::from(error.to_string()))?;
    gateway
        .pr(&id, Duration::from_secs(at_most))
        .await
        .map(Json)
}

#[derive(Deserialize)]
struct AddedByV1 {
    id: ProjectId,
    from: ProjectSource,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ProjectSource {
    Remote {
        remote: String,
    },
    New {
        worker: DeviceId,
        name: String,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        commit: Option<String>,
    },
    Folder {
        worker: DeviceId,
        path: String,
    },
}

async fn add_project(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(AddedByV1 { id: project, from }): Json<AddedByV1>,
) -> Result<Json<ProjectId>> {
    let from = match from {
        ProjectSource::New {
            worker: device,
            name,
            path,
            commit,
        } => {
            let asked = StartProject {
                project,
                device,
                name,
                path,
                commit,
            };
            let started = goes_on(projects::start_project(gateway, caller, asked)).await?;
            return Ok(Json(started.0.project));
        }
        ProjectSource::Remote { remote } => AddProjectFrom::Remote { remote },
        ProjectSource::Folder {
            worker: device,
            path,
        } => AddProjectFrom::Folder { device, path },
    };
    let caller = gateway.lets_in(caller.device(), &[Scope::Admin])?;
    let asked = AddProject { project, from };
    let added = goes_on(projects::add_project(gateway, caller, asked)).await?;
    Ok(Json(added.0.project))
}

async fn goes_on<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<Json<T>> {
    to_the_end(work).await.map(Json)
}

async fn tell_worker(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(worker): Path<DeviceId>,
    Json(command): Json<WorkerCommand>,
) -> Result<Json<Value>> {
    Span::current().record("rpc.method", command.method());
    let device = caller.device();
    gateway.may_tell_worker(device, &command)?;
    let told = gateway.command_worker(device, worker, command).await;
    told.map(Json)
}

async fn offer_builds(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(offer): Json<OfferBuilds>,
) -> Result<Json<Offered>> {
    let offered = updates::offer_builds(gateway, caller, offer).await?;
    Ok(Json(Offered {
        takes_v2: false,
        ..offered
    }))
}

#[derive(Deserialize)]
struct BuildPart {
    at: u64,
    bytes: Bytes,
    #[serde(default)]
    packed: bool,
}

async fn take_build_part(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(sum): Path<String>,
    Json(BuildPart { at, bytes, packed }): Json<BuildPart>,
) -> Result<Json<BuildTaken>> {
    let part = GiveBuildPart {
        sum,
        at,
        bytes,
        packed,
        skips_v2: false,
    };
    goes_on(updates::give_build_part(gateway, caller, part)).await
}

async fn update_devices(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(asked): Json<UpdateDevices>,
) -> Result<Json<BTreeMap<DeviceId, AskedUpdate>>> {
    gateway.may_update(caller.device(), &asked.devices)?;
    goes_on(updates::update_devices(gateway, caller, asked)).await
}

#[derive(Deserialize)]
struct WhichAgent {
    harness: Harness,
}

async fn check_agent(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(WhichAgent { harness: agent }): Json<WhichAgent>,
) -> Result<Json<NewestAgent>> {
    goes_on(updates::check_agent(gateway, caller, CheckAgent { agent })).await
}

async fn update_agent(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(WhichAgent { harness: agent }): Json<WhichAgent>,
) -> Result<Json<BTreeMap<DeviceId, String>>> {
    goes_on(updates::update_agent(
        gateway,
        caller,
        UpdateAgent { agent },
    ))
    .await
}

async fn set_connector_secret(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
    Json(secret): Json<SetSecret>,
) -> Result<Json<()>> {
    gateway
        .set_connector_secret(device, connector, &secret.name, &secret.value)
        .map(Json)
}

async fn take_secrets(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
    Json(take): Json<TakeSecrets>,
) -> Result<Json<()>> {
    let taken = gateway.take_secrets(device, connector, take).await;
    taken.map(Json)
}

async fn begin_sign_in(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
    Json(start): Json<StartSignIn>,
) -> Result<Json<SignInStarted>> {
    let begun = gateway.begin_sign_in(device, connector, start).await;
    begun.map(Json)
}

async fn finish_sign_in(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
    Json(finish): Json<FinishSignIn>,
) -> Result<Json<()>> {
    let finished = gateway.finish_sign_in(device, connector, finish).await;
    finished.map(Json)
}

async fn sign_out_of_connector(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
) -> Result<Json<SignedOut>> {
    let ended = gateway.sign_out_of_connector(device, connector).await;
    ended.map(Json)
}

async fn look_at_connector(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
) -> Result<Json<ConnectorUse>> {
    let looked = gateway.look_at_connector(device, connector).await;
    looked.map(Json)
}

async fn connector_tools(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(connector): Path<ConnectorId>,
) -> Result<Json<ConnectorTools>> {
    let asked = GetConnectorTools { connector };
    get_connector_tools(gateway, caller, asked).await.map(Json)
}

async fn change(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(changes): Json<Vec<Signed>>,
) -> Result<Json<()>> {
    gateway.change(device, &changes).map(Json)
}

async fn to_the_end<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    let done = tokio::spawn(work.in_current_span()).await;
    done.map_err(io::Error::other)?
}

async fn start_thread(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(start): Json<StartThread>,
) -> Result<Json<ThreadId>> {
    let started = to_the_end(threads_together::start_thread(gateway, caller, start)).await?;
    Ok(Json(started.thread))
}

fn scope_of_command(command: &ForThread) -> Scope {
    let command = match command {
        ForThread::ThreadCommand(command) => command,
        ForThread::App(_) => return Scope::Operate,
        ForThread::LookInFolder(_) => return Scope::Read,
        ForThread::Panels(_)
        | ForThread::Panel(_)
        | ForThread::Fetch(_)
        | ForThread::WatchFolder(_)
        | ForThread::SeeScreens(_)
        | ForThread::UseScreen(_)
        | ForThread::UnsavedFolders(_)
        | ForThread::SayTried(_) => return Scope::Admin,
    };
    match command {
        ThreadCommand::Archive { drop_folders } if !drop_folders.is_empty() => Scope::Admin,
        ThreadCommand::Send { .. }
        | ThreadCommand::Edit { .. }
        | ThreadCommand::Remove { .. }
        | ThreadCommand::Move { .. }
        | ThreadCommand::CancelWait { .. }
        | ThreadCommand::StopTask { .. }
        | ThreadCommand::Interrupt
        | ThreadCommand::Answer { .. }
        | ThreadCommand::Suggestion { .. }
        | ThreadCommand::Choose { .. }
        | ThreadCommand::Rename { .. }
        | ThreadCommand::DontResume
        | ThreadCommand::Pin { .. }
        | ThreadCommand::Read { .. }
        | ThreadCommand::Unread
        | ThreadCommand::Archive { .. }
        | ThreadCommand::Restore
        | ThreadCommand::Keep => Scope::Operate,
        ThreadCommand::DropFolder
        | ThreadCommand::StopTrying
        | ThreadCommand::Note { .. }
        | ThreadCommand::Delete => Scope::Admin,
        ThreadCommand::LetRun { .. } => Scope::App,
    }
}

async fn tell_thread(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(thread): Path<ThreadId>,
    Json(command): Json<ForThread>,
) -> Result<Json<Value>> {
    Span::current().record("rpc.method", command.method());
    let caller = gateway.lets_in(caller.device(), &[scope_of_command(&command)])?;
    to_the_end(told(gateway, caller, thread, command))
        .await
        .map(Json)
}

async fn told(
    gateway: Gateway,
    caller: access::Caller,
    thread: ThreadId,
    command: ForThread,
) -> Result<Value> {
    let done = match command {
        ForThread::Panel(for_thread::Panel { panel, action }) => {
            let asked = UsePanel {
                thread,
                panel,
                action,
            };
            let shown = threads_together::use_panel(gateway, caller, asked).await?;
            return Ok(json!(shown));
        }
        ForThread::ThreadCommand(ThreadCommand::Send {
            id, content, seen, ..
        }) => {
            let id = id.unwrap_or_else(|| MessageId::made_at(now_ms()));
            let asked = SendMessage {
                thread,
                id,
                content,
                seen,
            };
            threads_together::send_message(gateway, caller, asked).await
        }
        ForThread::ThreadCommand(ThreadCommand::Edit { message, content }) => {
            let asked = EditMessage {
                thread,
                message,
                content,
            };
            threads_together::edit_message(gateway, caller, asked).await
        }
        ForThread::ThreadCommand(ThreadCommand::Remove { message }) => {
            let asked = RemoveMessage { thread, message };
            threads_together::remove_message(gateway, caller, asked).await
        }
        ForThread::ThreadCommand(ThreadCommand::Choose { choice }) => {
            threads::choose_model(gateway, caller, ChooseModel { thread, choice }).await
        }
        ForThread::ThreadCommand(ThreadCommand::Read { upto }) => {
            let asked = ReadThread { thread, upto };
            threads_together::read_thread(gateway, caller, asked).await
        }
        ForThread::ThreadCommand(ThreadCommand::Unread) => {
            threads_together::mark_unread(gateway, caller, MarkUnread { thread }).await
        }
        ForThread::ThreadCommand(ThreadCommand::Restore) => {
            threads_together::restore_thread(gateway, caller, RestoreThread { thread }).await
        }
        ForThread::ThreadCommand(ThreadCommand::Delete) => {
            threads_together::delete_thread(gateway, caller, DeleteThread { thread }).await
        }
        command => {
            let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
            let what = order::Thread::new(thread, command).into();
            return tells(&gateway, &caller, device, what, GIVES_UP_AFTER).await;
        }
    };
    done.map(|()| Value::Null)
}

#[derive(Deserialize)]
struct Limit {
    #[serde(default = "Limit::usual")]
    limit: u32,
}

impl Limit {
    fn usual() -> u32 {
        200
    }
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: u64,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    turns: Option<usize>,
}

async fn list_events(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(thread): Path<ThreadId>,
    Query(After { after, limit, .. }): Query<After>,
) -> Result<Json<Vec<Event>>> {
    let asked = ListEvents {
        thread,
        after,
        limit,
        whole: limit == Some(1),
    };
    let listed = threads::list_events(gateway, caller, asked).await?;
    Ok(Json(listed.items))
}

async fn follow_thread(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    UntilRemoved(session): UntilRemoved,
    headers: HeaderMap,
    Path(thread): Path<ThreadId>,
    Query(After { after, turns, .. }): Query<After>,
) -> Result<Response> {
    let asked = FollowThread {
        thread,
        after,
        turns,
    };
    let asked = (gateway, caller, asked);
    listens(asked, session, &headers, threads::follow_thread).await
}

#[derive(Deserialize)]
struct Before {
    #[serde(default)]
    before: Option<u64>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn list_turns(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(thread): Path<ThreadId>,
    Query(Before { before, limit }): Query<Before>,
) -> Result<Json<TurnPage>> {
    let asked = ListTurns {
        thread,
        before,
        limit,
    };
    threads::list_turns(gateway, caller, asked).await.map(Json)
}

async fn read_turn(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path((thread, seq)): Path<(ThreadId, u64)>,
) -> Result<Json<Option<Turn>>> {
    let turn = threads::read_turn(gateway, caller, ReadTurn { thread, seq }).await;
    match turn {
        Err(GatewayError::Worker(why)) if why.kind == FailureKind::Gone => Ok(Json(None)),
        turn => turn.map(|turn| Json(Some(turn))),
    }
}

async fn get_blob(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path((thread, blob)): Path<(ThreadId, BlobId)>,
) -> Result<Response> {
    let File { mime, bytes } = threads::get_blob(gateway, caller, GetBlob { thread, blob }).await?;
    Ok(kept_forever(&mime, bytes.0))
}

async fn search_threads(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    UntilRemoved(session): UntilRemoved,
    headers: HeaderMap,
    Query(asked): Query<SearchThreads>,
) -> Result<Response> {
    let asked = (gateway, caller, asked);
    listens(asked, session, &headers, threads_together::search_threads).await
}

async fn follow_terminal(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    UntilRemoved(session): UntilRemoved,
    headers: HeaderMap,
    Path(terminal): Path<String>,
) -> Result<Response> {
    let follows = |gateway: Gateway, _, terminal: String, listener: Listener<TerminalChunk>| async move {
        let mut output = gateway.with(|core| threads::listens_to(&mut core.view(), &terminal));
        let goes: Goes = Box::pin(async move {
            loop {
                let heard = output.recv().await;
                match heard {
                    Ok((_, Wake::News(chunk))) if listener.hears(&chunk).await => {}
                    Ok((_, Wake::Away | Wake::Back)) => {}
                    Ok(_) | Err(_) => return,
                }
            }
        });
        Ok(goes)
    };
    listens((gateway, caller, terminal), session, &headers, follows).await
}
