use super::{
    Admits, Limit, UntilRemoved,
    extract::{Json, Path, Query},
};
use crate::gateway::{
    Gateway, GatewayError, Keep, Result,
    components::{
        agents,
        connectors::icons,
        devices::get_load,
        extensions, github,
        members::{finish_pairing, make_challenge, make_code, sign_in, start_pairing, type_code},
        notifications::{list_notifications, say_here, see_notifications},
        projects, skills,
        usage::{get_thread_usage, get_usage},
    },
    shared::api::{Listener, kept_forever, listens},
    together::{
        news::{follow_news, get_index},
        notifications::{clear_notifications, read_notifications},
    },
};
use axum::{
    Router,
    extract::State,
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use meh_link::{
    answer::Failure,
    api::{
        AddProfiles, FinishChatGpt, FoundAccount, GitHubRepository, Hidden, Index, News, Scope,
        SetSecret, SkillsThere, StartChatGpt, WantSkills,
        devices::{FollowNews, GetIndex, GetLoad},
        endpoint::File,
        github::{
            FinishGitHubSignIn, GetRepositories, GitHubSignInStarted, SignOutOfGitHub,
            SignedOutOfGitHub, StartGitHubSignIn,
        },
        icons::{GetIcon, LookForIcons},
        members::{
            FinishPairing, MakeChallenge, MakeCode, PairingStarted, SignIn, StartPairing, TypeCode,
        },
        notifications::{
            ClearNotifications, ListNotifications, Notification, ReadNotifications, SayHere,
            SeeNotifications,
        },
        profiles::{ChatGptSignInStarted, StartChatGptSignIn},
        projects::{AddProject, AddProjectFrom, AddedProject, StartProject},
        skills::{CheckSkills, UpdateSkills},
        usage::{GetThreadUsage, GetUsage, ThreadUsed, UsageKept},
    },
    load::LoadReport,
    pairing::DeviceKind,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    known::Known,
    pr::{PrDetail, PrId},
};
use serde::Deserialize;
use serde_json::json;
use std::{io, time::Duration};
use tracing::Instrument;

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
        .route("/v1/workers/{worker}/load", get(load))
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
        .route("/v1/projects/{project}/secrets", post(set_secret))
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
    type_code(gateway, caller, TypeCode { code }).await?;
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
            return goes_on(projects::start_project(gateway, caller, asked)).await;
        }
        ProjectSource::Remote { remote } => AddProjectFrom::Remote { remote },
        ProjectSource::Folder {
            worker: device,
            path,
        } => AddProjectFrom::Folder { device, path },
    };
    let caller = gateway.lets_in(caller.device(), &[Scope::Admin])?;
    let asked = AddProject { project, from };
    goes_on(projects::add_project(gateway, caller, asked)).await
}

async fn goes_on(
    adding: impl Future<Output = Result<AddedProject>> + Send + 'static,
) -> Result<Json<ProjectId>> {
    let added = tokio::spawn(adding.in_current_span()).await;
    let AddedProject { project, .. } = added.map_err(io::Error::other)??;
    Ok(Json(project))
}

async fn set_secret(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(project): Path<ProjectId>,
    Json(SetSecret { name, value }): Json<SetSecret>,
) -> Result<Json<()>> {
    projects::set_by_name(&gateway, &caller, project, name, value).map(Json)
}
