use crate::services::offers_key;
use meh_client::{
    client_state::ClientState,
    connectors, devices,
    formatting::sentence,
    permissions::{
        self, ADD_KEY_ELSEWHERE, APPROVE_ELSEWHERE, AwaitedSignInKind, HAS_CHANGED,
        NEEDS_A_NEWER_APP, SIGN_IN_ELSEWHERE,
    },
    skills::details::{notices, sheet_path, shown_path, since},
};
use meh_link::{
    api::{
        Hidden, Index, Scope,
        connector_skills::{FileToReview, SkillToReview},
        connectors::SetConnectorKey,
        permissions::{
            ApprovalAnswer, ApprovePermission, PermissionQuestion, PermissionRequest,
            PermissionState, Question,
        },
    },
    pairing::DeviceKind,
    shared::{McpServer, ToolOwner},
};
use meh_phone_api::ServiceAction;
use meh_proto::id::{ConnectorId, PermissionId, ThreadId};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const KEPT_BY_YOUR_GATEWAY: &str = "Your gateway keeps it for every device that needs it.";

#[derive(Default)]
pub struct PermissionSheet {
    next_id: u64,
    open: Option<OpenSheet>,
    last_sent: Option<Value>,
}

struct OpenSheet {
    id: u64,
    from: Origin,
    kind: SheetKind,
}

enum Origin {
    Thread(ThreadId),
    Settings(ServiceAction),
}

enum SheetKind {
    Review(ReviewState),
    Connect(ConnectState),
}

struct ReviewState {
    permission: PermissionId,
    load: u64,
    stage: ReviewStage,
    leaves_out: BTreeSet<String>,
    request: Option<PermissionRequest>,
    last_hash: Option<String>,
    trouble: Option<String>,
    busy: bool,
}

enum ReviewStage {
    Loading,
    Shown(Box<PermissionQuestion>),
    CarryingOut { saw_approved: bool },
    Away,
    Failed(String),
    Over(String),
}

struct ConnectState {
    whose: ToolOwner,
    server: Option<String>,
    kind: ConnectKind,
    trouble: Option<String>,
    busy: bool,
}

enum ConnectKind {
    SignIn {
        name: String,
        host: Option<String>,
        scope: Option<String>,
    },
    Key {
        connector: ConnectorId,
        name: String,
        host: Option<String>,
        scope: Option<String>,
        fixed_key: Option<(String, String)>,
        is_command: bool,
        default_header: String,
        is_set: bool,
    },
}

impl PermissionSheet {
    pub fn open_review(
        &mut self,
        board: &ClientState,
        thread: ThreadId,
        permission: PermissionId,
    ) -> Result<(u64, u64), String> {
        let row = board.permission(permission);
        if !row.as_ref().is_some_and(|row| row.can_review) {
            let why = row
                .and_then(|row| row.where_to_answer)
                .unwrap_or_else(|| APPROVE_ELSEWHERE.to_owned());
            return Err(why);
        }
        self.next_id += 1;
        let id = self.next_id;
        let request = board.index.permissions.get(&permission).cloned();
        let trouble = row.and_then(|row| row.trouble).map(|why| sentence(&why));
        self.open = Some(OpenSheet {
            id,
            from: Origin::Thread(thread),
            kind: SheetKind::Review(ReviewState {
                permission,
                load: 1,
                stage: ReviewStage::Loading,
                leaves_out: BTreeSet::new(),
                request,
                last_hash: None,
                trouble,
                busy: false,
            }),
        });
        Ok((id, 1))
    }

    pub fn open_connect(
        &mut self,
        board: &ClientState,
        thread: ThreadId,
        whose: ToolOwner,
        kind: AwaitedSignInKind,
    ) -> Result<u64, String> {
        let needed = match kind {
            AwaitedSignInKind::SignIn => Scope::Manage,
            AwaitedSignInKind::Key => Scope::Admin,
        };
        let allowed = board
            .this_app()
            .is_some_and(|own| devices::may(&board.index, own, DeviceKind::Phone, needed));
        if !allowed {
            let why = match kind {
                AwaitedSignInKind::SignIn => SIGN_IN_ELSEWHERE,
                AwaitedSignInKind::Key => ADD_KEY_ELSEWHERE,
            };
            return Err(why.to_owned());
        }
        let step = build_connect(&board.index, whose, kind)
            .ok_or_else(|| "This connector was removed.".to_owned())?;
        self.next_id += 1;
        let id = self.next_id;
        self.open = Some(OpenSheet {
            id,
            from: Origin::Thread(thread),
            kind: SheetKind::Connect(step),
        });
        Ok(id)
    }

    pub fn open_key(
        &mut self,
        board: &ClientState,
        whose: ToolOwner,
        act: ServiceAction,
    ) -> Result<u64, String> {
        if !may_set_keys(board) {
            return Err(ADD_KEY_ELSEWHERE.to_owned());
        }
        let step = build_connect(&board.index, whose, AwaitedSignInKind::Key);
        let mut step = step.ok_or_else(|| "This connector was removed.".to_owned())?;
        if let ConnectKind::Key {
            fixed_key, is_set, ..
        } = &mut step.kind
        {
            let key = match &act {
                ServiceAction::SetKey { name } => {
                    Some(connectors::key_of(&board.index, whose, name))
                }
                _ => None,
            };
            *is_set = key.as_ref().is_some_and(|key| key.is_set);
            *fixed_key = key.map(|key| (key.name, key.shown_as));
        }
        self.next_id += 1;
        self.open = Some(OpenSheet {
            id: self.next_id,
            from: Origin::Settings(act),
            kind: SheetKind::Connect(step),
        });
        Ok(self.next_id)
    }

    pub fn loaded(
        &mut self,
        session_id: u64,
        load_id: u64,
        result: Result<PermissionQuestion, String>,
    ) {
        let Some(open) = &mut self.open else { return };
        if open.id != session_id {
            return;
        }
        let SheetKind::Review(review) = &mut open.kind else {
            return;
        };
        if review.load != load_id || !matches!(review.stage, ReviewStage::Loading) {
            return;
        }
        review.busy = false;
        match result {
            Ok(asked) => {
                let changed = review
                    .last_hash
                    .as_deref()
                    .is_some_and(|prev| prev != asked.hash);
                if changed {
                    review.leaves_out.clear();
                    review.trouble = Some(HAS_CHANGED.to_owned());
                } else {
                    let ids: BTreeSet<&str> = asked
                        .question
                        .skills
                        .iter()
                        .map(|skill| skill.id.as_str())
                        .collect();
                    review.leaves_out.retain(|id| ids.contains(id.as_str()));
                }
                review.last_hash = Some(asked.hash.clone());
                review.stage = ReviewStage::Shown(Box::new(asked));
            }
            Err(why) => {
                review.stage = ReviewStage::Failed(sentence(&why));
            }
        }
    }

    pub fn toggle_skill(&mut self, skill_id: &str) {
        let Some(open) = &mut self.open else { return };
        let SheetKind::Review(review) = &mut open.kind else {
            return;
        };
        if review.busy || !matches!(review.stage, ReviewStage::Shown(_)) {
            return;
        }
        if !review.leaves_out.remove(skill_id) {
            review.leaves_out.insert(skill_id.to_owned());
        }
    }

    pub fn begin_approve(&mut self, board: &ClientState) -> Option<(u64, ApprovePermission)> {
        let open = self.open.as_mut()?;
        let session_id = open.id;
        let SheetKind::Review(review) = &mut open.kind else {
            return None;
        };
        if review.busy {
            return None;
        }
        let row = board.permission(review.permission);
        if !row.as_ref().is_some_and(|row| row.can_review) {
            review.stage = ReviewStage::Over(permissions::why_over(row.as_ref()));
            review.trouble = None;
            return None;
        }
        let ReviewStage::Shown(asked) = &review.stage else {
            return None;
        };
        let approve = permissions::approval(review.permission, asked, &review.leaves_out)?;
        review.busy = true;
        review.trouble = None;
        Some((session_id, approve))
    }

    pub fn approved(
        &mut self,
        board: &ClientState,
        session_id: u64,
        result: Result<ApprovalAnswer, String>,
    ) -> Option<String> {
        let Some(open) = &mut self.open else {
            return match result {
                Ok(ApprovalAnswer {
                    changed: Some(changed),
                }) => Some(sentence(&changed.why)),
                Err(why) => Some(sentence(&why)),
                Ok(_) => None,
            };
        };
        if open.id != session_id {
            return None;
        }
        let SheetKind::Review(review) = &mut open.kind else {
            return None;
        };
        if matches!(review.stage, ReviewStage::Over(_)) {
            review.busy = false;
            return None;
        }
        review.busy = false;
        match result {
            Ok(ApprovalAnswer {
                changed: Some(changed),
            }) => {
                review.trouble = Some(sentence(&changed.why));
                review.request = board.index.permissions.get(&review.permission).cloned();
                review.last_hash = Some(changed.now.hash.clone());
                review.leaves_out.clear();
                review.stage = ReviewStage::Shown(Box::new(changed.now));
            }
            Ok(ApprovalAnswer { changed: None }) => {
                review.trouble = None;
                review.stage = ReviewStage::CarryingOut {
                    saw_approved: false,
                };
            }
            Err(why) => {
                review.trouble = Some(sentence(&why));
            }
        }
        None
    }

    pub fn begin_retry(&mut self) -> Option<(u64, u64, PermissionId)> {
        let open = self.open.as_mut()?;
        let session_id = open.id;
        let SheetKind::Review(review) = &mut open.kind else {
            return None;
        };
        if !matches!(review.stage, ReviewStage::Failed(_)) {
            return None;
        }
        review.load += 1;
        review.stage = ReviewStage::Loading;
        review.trouble = None;
        Some((session_id, review.load, review.permission))
    }

    pub fn decline_target(&self) -> Option<PermissionId> {
        let open = self.open.as_ref()?;
        let SheetKind::Review(review) = &open.kind else {
            return None;
        };
        if review.busy {
            return None;
        }
        match review.stage {
            ReviewStage::Over(_) | ReviewStage::CarryingOut { .. } => None,
            _ => Some(review.permission),
        }
    }

    pub fn begin_save_key(
        &mut self,
        board: &ClientState,
        header: String,
        secret: String,
    ) -> Result<(u64, SetConnectorKey), String> {
        if !may_set_keys(board) {
            return Err(ADD_KEY_ELSEWHERE.to_owned());
        }
        let open = self
            .open
            .as_mut()
            .ok_or_else(|| "Already closed.".to_owned())?;
        let session_id = open.id;
        let SheetKind::Connect(connect) = &mut open.kind else {
            return Err("Already closed.".to_owned());
        };
        if connect.busy {
            return Err("Already saving.".to_owned());
        }
        let ConnectKind::Key {
            connector,
            fixed_key,
            is_command,
            ..
        } = &connect.kind
        else {
            return Err("Already closed.".to_owned());
        };
        let name = match fixed_key {
            Some((fixed, _)) => fixed.clone(),
            None => header.trim().to_owned(),
        };
        if name.is_empty() {
            let what = header_label(*is_command).to_lowercase();
            return Err(format!("Enter the {what} first."));
        }
        let value = secret.trim().to_owned();
        if value.is_empty() {
            return Err("Enter a key first.".to_owned());
        }
        connect.busy = true;
        connect.trouble = None;
        Ok((
            session_id,
            SetConnectorKey {
                connector: *connector,
                name,
                value: Hidden(value),
            },
        ))
    }

    pub fn set_connect_trouble(&mut self, why: String) {
        if let Some(open) = &mut self.open
            && let SheetKind::Connect(connect) = &mut open.kind
        {
            connect.trouble = Some(sentence(&why));
        }
    }

    pub fn key_saved(&mut self, session_id: u64, result: Result<(), String>) -> Option<String> {
        let Some(open) = &mut self.open else {
            return result.err().map(|why| sentence(&why));
        };
        if open.id != session_id {
            return None;
        }
        let SheetKind::Connect(connect) = &mut open.kind else {
            return None;
        };
        connect.busy = false;
        match result {
            Ok(()) => {
                self.open = None;
            }
            Err(why) => {
                connect.trouble = Some(sentence(&why));
            }
        }
        None
    }

    pub fn connect_sign_in_owner(&self) -> Option<ToolOwner> {
        let open = self.open.as_ref()?;
        let SheetKind::Connect(connect) = &open.kind else {
            return None;
        };
        matches!(connect.kind, ConnectKind::SignIn { .. }).then_some(connect.whose)
    }

    pub fn close(&mut self) {
        self.open = None;
    }

    pub fn reset(&mut self) -> Option<Value> {
        self.open = None;
        let closed = json!({"heard": "permission_sheet", "sheet": Value::Null});
        if self.last_sent.as_ref() == Some(&closed) || self.last_sent.is_none() {
            self.last_sent = Some(closed);
            return None;
        }
        self.last_sent = Some(closed.clone());
        Some(closed)
    }

    pub fn sync(&mut self, board: &ClientState, online: bool) -> Option<(u64, u64, PermissionId)> {
        let open = self.open.as_mut()?;
        let index = &board.index;
        if let SheetKind::Connect(connect) = &open.kind
            && connect.server != server_mark(index, connect.whose)
        {
            self.open = None;
            return None;
        }
        let thread = match &open.from {
            Origin::Thread(thread) => *thread,
            Origin::Settings(act) => {
                let SheetKind::Connect(connect) = &open.kind else {
                    return None;
                };
                let row = connectors::row_of(index, connect.whose);
                let is_offered = row.is_some_and(|row| offers_key(&row, act));
                if !is_offered || !may_set_keys(board) {
                    self.open = None;
                }
                return None;
            }
        };
        match &mut open.kind {
            SheetKind::Connect(connect) => {
                let rows = permissions::awaited_rows(index, board.this_app(), thread, |_| None);
                let row = rows.into_iter().find(|row| row.id == connect.whose);
                if !row.is_some_and(|row| row.can_act) {
                    self.open = None;
                }
                None
            }
            SheetKind::Review(review) => {
                let permission = review.permission;
                match review.stage {
                    ReviewStage::CarryingOut { saw_approved } => {
                        let matched = index.awaited_sign_ins.get(&thread).and_then(|entries| {
                            entries
                                .iter()
                                .find(|entry| entry.permission == Some(permission))
                                .cloned()
                        });
                        if let Some(entry) = matched {
                            connectors::row_of(index, entry.whose)?;
                            let row =
                                permissions::awaited_rows(index, board.this_app(), thread, |_| {
                                    None
                                })
                                .into_iter()
                                .find(|row| row.id == entry.whose);
                            if let Some(row) = row.filter(|row| row.can_act)
                                && let Some(step) = build_connect(index, entry.whose, row.kind)
                            {
                                self.next_id += 1;
                                open.id = self.next_id;
                                open.kind = SheetKind::Connect(step);
                            } else {
                                self.open = None;
                            }
                            return None;
                        }
                        if !online {
                            return None;
                        }
                        match index.permissions.get(&permission) {
                            Some(req) if req.state == PermissionState::Approved => {
                                review.stage = ReviewStage::CarryingOut { saw_approved: true };
                                None
                            }
                            Some(req) if req.state == PermissionState::Waiting => {
                                if saw_approved || Some(req) != review.request.as_ref() {
                                    review.load += 1;
                                    review.request = Some(req.clone());
                                    review.trouble = req.trouble.as_deref().map(sentence);
                                    review.stage = ReviewStage::Loading;
                                    Some((open.id, review.load, permission))
                                } else {
                                    None
                                }
                            }
                            Some(req) if req.state == PermissionState::Over => {
                                let row = board.permission(permission);
                                review.stage =
                                    ReviewStage::Over(permissions::why_over(row.as_ref()));
                                review.trouble = None;
                                None
                            }
                            _ => {
                                self.open = None;
                                None
                            }
                        }
                    }
                    ReviewStage::Away => {
                        if !online {
                            return None;
                        }
                        let row = board.permission(permission);
                        if !row.as_ref().is_some_and(|row| row.can_review) {
                            review.stage = ReviewStage::Over(permissions::why_over(row.as_ref()));
                            review.trouble = None;
                            return None;
                        }
                        review.load += 1;
                        review.request = index.permissions.get(&permission).cloned();
                        review.stage = ReviewStage::Loading;
                        Some((open.id, review.load, permission))
                    }
                    ReviewStage::Over(_) => {
                        if !online {
                            return None;
                        }
                        let row = board.permission(permission);
                        if row.as_ref().is_some_and(|row| row.can_review) {
                            review.load += 1;
                            review.request = index.permissions.get(&permission).cloned();
                            review.stage = ReviewStage::Loading;
                            review.trouble = None;
                            return Some((open.id, review.load, permission));
                        }
                        None
                    }
                    ReviewStage::Loading | ReviewStage::Shown(_) | ReviewStage::Failed(_) => {
                        if review.busy {
                            return None;
                        }
                        if !online {
                            review.stage = ReviewStage::Away;
                            review.trouble = None;
                            return None;
                        }
                        let row = board.permission(permission);
                        if !row.as_ref().is_some_and(|row| row.can_review) {
                            review.busy = false;
                            review.trouble = None;
                            review.stage = ReviewStage::Over(permissions::why_over(row.as_ref()));
                            return None;
                        }
                        let current = index.permissions.get(&permission);
                        if matches!(review.stage, ReviewStage::Shown(_))
                            && current != review.request.as_ref()
                        {
                            review.load += 1;
                            review.request = current.cloned();
                            review.stage = ReviewStage::Loading;
                            return Some((open.id, review.load, permission));
                        }
                        None
                    }
                }
            }
        }
    }

    pub fn news(
        &mut self,
        board: &ClientState,
        sign_in_progress: impl Fn(ToolOwner) -> Option<String>,
    ) -> Option<Value> {
        let next = match &self.open {
            Some(open) => json!({
                "heard": "permission_sheet",
                "sheet": render(&board.index, open, sign_in_progress),
            }),
            None => json!({"heard": "permission_sheet", "sheet": Value::Null}),
        };
        if self.last_sent.as_ref() == Some(&next) {
            return None;
        }
        if self.open.is_none() && self.last_sent.is_none() {
            return None;
        }
        self.last_sent = Some(next.clone());
        Some(next)
    }
}

fn may_set_keys(board: &ClientState) -> bool {
    let own = board.this_app();
    own.is_some_and(|own| devices::may(&board.index, own, DeviceKind::Phone, Scope::Admin))
}

fn server_mark(index: &Index, whose: ToolOwner) -> Option<String> {
    let connector = index.state.connectors.get(&whose.connector()?)?;
    Some(connector.server.mark())
}

fn header_label(is_command: bool) -> &'static str {
    match is_command {
        true => "Environment variable",
        false => "Header",
    }
}

fn build_connect(index: &Index, whose: ToolOwner, kind: AwaitedSignInKind) -> Option<ConnectState> {
    let row = connectors::row_of(index, whose)?;
    let its = whose.connector();
    let its = its.and_then(|id| index.state.connectors.get(&id));
    let is_command = its.is_some_and(|its| matches!(its.server, McpServer::Command { .. }));
    let host = permissions::awaited_host(index, whose);
    let scope = row.only_for;
    let kind = match (kind, whose.connector()) {
        (AwaitedSignInKind::Key, Some(connector)) => ConnectKind::Key {
            connector,
            name: row.name,
            host,
            scope,
            fixed_key: permissions::awaited_required_key(index, whose),
            is_command,
            default_header: match is_command {
                true => String::new(),
                false => permissions::awaited_key_header(index, whose),
            },
            is_set: false,
        },
        _ => ConnectKind::SignIn {
            name: row.name,
            host,
            scope,
        },
    };
    Some(ConnectState {
        whose,
        server: server_mark(index, whose),
        kind,
        trouble: None,
        busy: false,
    })
}

fn render(
    index: &Index,
    open: &OpenSheet,
    sign_in_progress: impl Fn(ToolOwner) -> Option<String>,
) -> Value {
    match &open.kind {
        SheetKind::Review(review) => render_review(index, open.id, review),
        SheetKind::Connect(connect) => render_connect(open, connect, sign_in_progress),
    }
}

fn render_review(index: &Index, session_id: u64, review: &ReviewState) -> Value {
    let request_title = review
        .request
        .as_ref()
        .map(|req| req.title.clone())
        .unwrap_or_else(|| "Review".to_owned());
    let (
        title,
        subtitle,
        asker,
        caution,
        extensions,
        source,
        skills,
        automation,
        button,
        can_approve,
        can_decline,
        loading,
        busy,
        over,
        retryable,
    ) = match &review.stage {
        ReviewStage::Loading => (
            request_title,
            String::new(),
            None,
            None,
            vec![],
            Value::Null,
            vec![],
            Value::Null,
            "Allow".to_owned(),
            false,
            true,
            true,
            false,
            None,
            false,
        ),
        ReviewStage::Failed(_) => (
            request_title,
            String::new(),
            None,
            None,
            vec![],
            Value::Null,
            vec![],
            Value::Null,
            "Try again".to_owned(),
            true,
            true,
            false,
            false,
            None,
            true,
        ),
        ReviewStage::Away => (
            request_title,
            String::new(),
            None,
            None,
            vec![],
            Value::Null,
            vec![],
            Value::Null,
            "Allow".to_owned(),
            false,
            false,
            false,
            false,
            Some("You're offline. Reconnect to continue.".to_owned()),
            false,
        ),
        ReviewStage::CarryingOut { .. } => (
            request_title,
            String::new(),
            None,
            None,
            vec![],
            Value::Null,
            vec![],
            Value::Null,
            "Allowing…".to_owned(),
            false,
            false,
            false,
            true,
            None,
            false,
        ),
        ReviewStage::Over(words) => (
            request_title,
            String::new(),
            None,
            None,
            vec![],
            Value::Null,
            vec![],
            Value::Null,
            "Done".to_owned(),
            false,
            false,
            false,
            false,
            Some(words.clone()),
            false,
        ),
        ReviewStage::Shown(asked) => {
            let q = &asked.question;
            let can_show = permissions::can_show(asked);
            let has_yes = can_show && !permissions::leaves_all_out(q, &review.leaves_out);
            let over = (!can_show).then(|| NEEDS_A_NEWER_APP.to_owned());
            let (title, automation) = render_automation(index, q);
            let asker = q.asker.as_ref().map(|asker| {
                if asker.thread_title.is_empty() {
                    format!("{} asked", asker.agent)
                } else {
                    format!("{} asked in {}", asker.agent, asker.thread_title)
                }
            });
            let extensions = q
                .extensions
                .iter()
                .map(|ext| {
                    let line = |line: &meh_link::api::permissions::Line| {
                        json!({
                            "icon": line.icon,
                            "words": line.words,
                            "more": line.more,
                            "is_new": line.is_new,
                            "is_program": line.is_program,
                            "is_mono": line.is_mono,
                        })
                    };
                    json!({
                        "name": (!ext.name.is_empty()).then_some(&ext.name),
                        "runs": ext.runs,
                        "brings": ext.brings.iter().map(line).collect::<Vec<_>>(),
                        "may": ext.may.iter().map(line).collect::<Vec<_>>(),
                    })
                })
                .collect();
            let source = q.source.as_ref().map_or(Value::Null, |src| {
                let title = if src.repository.is_empty() {
                    &src.words
                } else {
                    &src.repository
                };
                json!({
                    "title": title,
                    "detail": src.detail,
                    "url": src.url,
                })
            });
            let skills = q
                .skills
                .iter()
                .map(|skill| {
                    json!({
                        "id": skill.id,
                        "name": skill.name,
                        "about": skill.about,
                        "contents": skill.contents,
                        "sum": skill.sum,
                        "permission": review.permission,
                        "checked": !review.leaves_out.contains(&skill.id),
                    })
                })
                .collect();
            let button = if q.button.is_empty() {
                "Allow".to_owned()
            } else {
                q.button.clone()
            };
            let caution = q.caution.clone().or_else(|| {
                q.is_experimental
                    .then(|| "This extension is experimental.".to_owned())
            });
            (
                title,
                q.text.clone(),
                asker,
                caution,
                extensions,
                source,
                skills,
                automation,
                button,
                has_yes && !review.busy,
                !review.busy,
                false,
                review.busy,
                over,
                false,
            )
        }
    };
    let trouble = match (&review.trouble, &review.stage) {
        (Some(trouble), _) => Some(trouble.clone()),
        (None, ReviewStage::Failed(why)) => Some(why.clone()),
        _ => None,
    };
    json!({
        "id": session_id,
        "mode": "review",
        "title": title,
        "subtitle": subtitle,
        "asker": asker,
        "caution": caution,
        "trouble": trouble,
        "over": over,
        "loading": loading,
        "busy": busy,
        "retryable": retryable,
        "extensions": extensions,
        "source": source,
        "skills": skills,
        "automation": automation,
        "button": button,
        "can_approve": can_approve,
        "can_decline": can_decline,
    })
}

fn render_automation(index: &Index, q: &Question) -> (String, Value) {
    let Some(auto) = q.automation.as_deref() else {
        return (q.title.clone(), Value::Null);
    };
    let (kicker, facts) = permissions::automation_summary(index, auto);
    let facts: Vec<Value> = facts
        .into_iter()
        .map(|(label, value)| json!({"label": label, "value": value}))
        .collect();
    (
        auto.name.clone(),
        json!({
            "kicker": kicker,
            "facts": facts,
            "prompt": auto.prompt,
        }),
    )
}

fn render_connect(
    open: &OpenSheet,
    connect: &ConnectState,
    sign_in_progress: impl Fn(ToolOwner) -> Option<String>,
) -> Value {
    let session_id = open.id;
    match &connect.kind {
        ConnectKind::SignIn { name, host, scope } => {
            let progress = sign_in_progress(connect.whose);
            let busy = connect.busy || progress.is_some();
            json!({
                "id": session_id,
                "mode": "connect_sign_in",
                "title": format!("Sign in to {name}"),
                "subtitle": permissions::connect_subtitle(
                    host.as_deref(),
                    scope.as_deref(),
                    AwaitedSignInKind::SignIn,
                ),
                "trouble": connect.trouble,
                "loading": false,
                "busy": busy,
                "sign_in_progress": progress,
                "button": "Sign in",
                "can_approve": !busy,
                "can_decline": false,
            })
        }
        ConnectKind::Key {
            name,
            host,
            scope,
            fixed_key,
            is_command,
            default_header,
            is_set,
            ..
        } => {
            let (fixed_header, key_label) = match fixed_key {
                Some((_, shown_as)) => (true, shown_as.clone()),
                None => (false, "Key".to_owned()),
            };
            json!({
                "id": session_id,
                "mode": "connect_key",
                "title": match is_set {
                    true => format!("Change the key for {name}"),
                    false => format!("Add a key for {name}"),
                },
                "subtitle": match open.from {
                    Origin::Thread(_) => permissions::connect_subtitle(
                        host.as_deref(),
                        scope.as_deref(),
                        AwaitedSignInKind::Key,
                    ),
                    Origin::Settings(_) => KEPT_BY_YOUR_GATEWAY.to_owned(),
                },
                "trouble": connect.trouble,
                "loading": false,
                "busy": connect.busy,
                "button": "Save key",
                "can_approve": !connect.busy,
                "can_decline": false,
                "connect_key": {
                    "fixed_header": fixed_header,
                    "bar_title": if *is_set { "Change key" } else { "Add a key" },
                    "header_label": header_label(*is_command),
                    "header_hint": if *is_command { "LINEAR_API_KEY" } else { "Authorization" },
                    "header_default": default_header,
                    "key_label": key_label,
                },
            })
        }
    }
}

pub fn requested_skill_review(name: &str, is: &SkillToReview) -> Value {
    let files: Vec<Value> = match is.files.as_slice() {
        [only] if since(only).is_none() => vec![],
        files => files
            .iter()
            .map(|file: &FileToReview| {
                json!({
                    "path": shown_path(&file.path),
                    "since": since(file),
                    "notes": file.notes(),
                })
            })
            .collect(),
    };
    json!({
        "title": name,
        "about": "Agents follow these instructions and run included scripts without asking.",
        "sum": is.sum,
        "sheet": is.sheet.trim_end(),
        "notices": notices(sheet_path(&is.files), &is.not_shown),
        "files": files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::client_state::Stores;
    use meh_client_mock::{Mock, Pacing, Scenario};
    use meh_link::{
        api::{
            Listed,
            connectors::{ConnectorState, WayIn},
            permissions::{AwaitedAuth, AwaitedSignIn, FORMAT, RequestedSkill},
        },
        keys::DeviceKey,
        shared::{Connector, Device, McpServer, ProjectScope},
    };
    use meh_proto::id::{ConnectorId, DeviceId, ProfileId, ProjectId};
    use meh_testing::thread_summary;

    fn board_with_phone(admin: bool) -> (tokio::runtime::Runtime, ClientState, DeviceId, ThreadId) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mock = Mock::for_device(Scenario::SignIns, Pacing::Instant, DeviceKind::Phone);
        let link = mock.link(rt.handle().clone());
        let own = link.paired().device;
        let thread = ThreadId::made_at(1);
        let (mut board, _) = ClientState::new(Stores::memory());
        board.connects(link);
        board.index.beneath(|index| {
            let mut phone = Device::new(
                "iPhone".into(),
                DeviceKind::Phone,
                DeviceKey::generate().public(),
            );
            if admin {
                phone.turn(Scope::Admin, true);
            }
            index.state.devices.insert(own, phone);
            let summary = thread_summary("fix", ProfileId::made_at(1), 1);
            index
                .threads
                .insert(thread, Listed::new(own, ProjectId::made_at(1), summary));
        });
        (rt, board, own, thread)
    }

    fn skill_question(hash: &str) -> PermissionQuestion {
        PermissionQuestion {
            question: Question {
                title: "Add Postgres?".into(),
                button: "Allow & add".into(),
                skills: vec![RequestedSkill {
                    id: "deploy".into(),
                    name: "deploy".into(),
                    about: "Checks deploys".into(),
                    sum: "abc".into(),
                    contents: "1 file".into(),
                }],
                ..Question::default()
            },
            hash: hash.into(),
            format: FORMAT,
        }
    }

    #[test]
    fn phone_scope_gates_opening_review_and_closing_on_revocation() {
        let (_rt, mut board, own, thread) = board_with_phone(false);
        let perm = PermissionId::made_at(10);
        board.index.beneath(|index| {
            index.permissions.insert(
                perm,
                PermissionRequest {
                    thread,
                    state: PermissionState::Waiting,
                    scopes: ["admin".to_owned()].into(),
                    format: FORMAT,
                    title: "Add Postgres?".into(),
                    says: "Claude asks".into(),
                    trouble: Some("previous failure".into()),
                    where_to_answer: "Review it in the desktop app.".into(),
                    asked_ms: 1,
                    target_artifact: None,
                },
            );
        });
        let mut sheet = PermissionSheet::default();
        let denied = sheet.open_review(&board, thread, perm).unwrap_err();
        assert_eq!(denied, APPROVE_ELSEWHERE);

        board.index.beneath(|index| {
            index
                .state
                .devices
                .get_mut(&own)
                .unwrap()
                .turn(Scope::Admin, true);
        });
        let (session, load) = sheet.open_review(&board, thread, perm).unwrap();
        let initial = sheet.news(&board, |_| None).unwrap()["sheet"].clone();
        assert_eq!(initial["trouble"], "Previous failure.");

        sheet.loaded(session, load + 99, Ok(skill_question("stale")));
        assert!(sheet.news(&board, |_| None).is_none(), "stale load ignored");

        sheet.loaded(session, load, Ok(skill_question("h1")));
        let shown = sheet.news(&board, |_| None).unwrap()["sheet"].clone();
        assert_eq!(shown["can_approve"], true);
        assert_eq!(shown["skills"][0]["checked"], true);

        sheet.toggle_skill("deploy");
        let unchecked = sheet.news(&board, |_| None).unwrap()["sheet"].clone();
        assert_eq!(unchecked["can_approve"], false);
        assert_eq!(unchecked["skills"][0]["checked"], false);

        sheet.toggle_skill("deploy");
        let (sid, _) = sheet.begin_approve(&board).unwrap();
        assert_eq!(sid, session);
        assert!(
            sheet.decline_target().is_none(),
            "cannot decline while busy"
        );

        board.index.beneath(|index| {
            index.permissions.get_mut(&perm).unwrap().state = PermissionState::Approved;
        });
        assert!(sheet.sync(&board, true).is_none(), "busy not clobbered");

        board.index.beneath(|index| {
            index.permissions.get_mut(&perm).unwrap().state = PermissionState::Waiting;
        });
        sheet.approved(&board, sid, Ok(ApprovalAnswer::default()));
        assert!(
            sheet.sync(&board, true).is_none(),
            "pre-existing trouble does not abort CarryingOut before change"
        );

        board.index.beneath(|index| {
            index
                .state
                .devices
                .get_mut(&own)
                .unwrap()
                .turn(Scope::Admin, false);
            index.permissions.get_mut(&perm).unwrap().state = PermissionState::Done;
        });
        sheet.sync(&board, true);
        assert!(sheet.news(&board, |_| None).unwrap()["sheet"].is_null());
    }

    #[test]
    fn hash_change_clears_leaves_out_and_warns_and_offline_recovers() {
        let (_rt, mut board, _, thread) = board_with_phone(true);
        let perm = PermissionId::made_at(11);
        board.index.beneath(|index| {
            index.permissions.insert(
                perm,
                PermissionRequest {
                    thread,
                    state: PermissionState::Waiting,
                    scopes: ["admin".to_owned()].into(),
                    format: FORMAT,
                    title: "Add skills?".into(),
                    says: "Claude asks".into(),
                    trouble: None,
                    where_to_answer: String::new(),
                    asked_ms: 1,
                    target_artifact: None,
                },
            );
        });
        let mut sheet = PermissionSheet::default();
        let (session, load) = sheet.open_review(&board, thread, perm).unwrap();
        sheet.loaded(session, load, Ok(skill_question("h1")));
        sheet.toggle_skill("deploy");
        let _ = sheet.news(&board, |_| None);

        sheet.sync(&board, false);
        let away = sheet.news(&board, |_| None).unwrap()["sheet"].clone();
        assert_eq!(away["can_approve"], false);
        assert!(away["over"].as_str().unwrap().contains("offline"));

        let (sid, reload, _) = sheet.sync(&board, true).expect("reconnect reloads");
        sheet.loaded(sid, reload, Ok(skill_question("h2")));
        let refreshed = sheet.news(&board, |_| None).unwrap()["sheet"].clone();
        assert_eq!(refreshed["trouble"], HAS_CHANGED);
        assert_eq!(refreshed["skills"][0]["checked"], true);
    }

    #[test]
    fn phone_key_sheet_respects_admin_scope_and_fixed_header() {
        let (_rt, mut board, own, thread) = board_with_phone(false);
        let connector = ConnectorId::made_at(7);
        board.index.beneath(|index| {
            index.state.connectors.insert(
                connector,
                Connector {
                    name: "Acme".into(),
                    server: McpServer::Http {
                        url: "https://mcp.acme.dev/mcp".into(),
                        secrets: Default::default(),
                        sign_in: false,
                    },
                    used_in: ProjectScope::default(),
                },
            );
            index.connectors.insert(
                connector,
                ConnectorState {
                    way_in: WayIn::WantsKey {
                        name: "acme_key".into(),
                        shown_as: "X-API-Key".into(),
                    },
                    ..ConnectorState::default()
                },
            );
            index.awaited_sign_ins.insert(
                thread,
                vec![AwaitedSignIn {
                    whose: connector.into(),
                    permission: None,
                    needs: AwaitedAuth::Key,
                }],
            );
        });
        let mut sheet = PermissionSheet::default();
        assert_eq!(
            sheet
                .open_connect(&board, thread, connector.into(), AwaitedSignInKind::Key)
                .unwrap_err(),
            ADD_KEY_ELSEWHERE
        );
        board.index.beneath(|index| {
            index
                .state
                .devices
                .get_mut(&own)
                .unwrap()
                .turn(Scope::Admin, true);
        });
        let session = sheet
            .open_connect(&board, thread, connector.into(), AwaitedSignInKind::Key)
            .unwrap();
        let shown = sheet.news(&board, |_| None).unwrap()["sheet"].clone();
        assert_eq!(shown["mode"], "connect_key");
        assert_eq!(shown["connect_key"]["fixed_header"], true);
        assert_eq!(shown["connect_key"]["key_label"], "X-API-Key");

        let (sid, asked) = sheet
            .begin_save_key(&board, "".into(), "secret-123".into())
            .unwrap();
        assert_eq!(sid, session);
        assert_eq!(asked.name, "acme_key");
        assert_eq!(asked.value.0, "secret-123");

        sheet.key_saved(session, Ok(()));
        assert!(sheet.news(&board, |_| None).unwrap()["sheet"].is_null());
    }

    fn acme(
        board: &mut ClientState,
        url: &str,
        way_in: WayIn,
        can: Vec<meh_link::api::connectors::Act>,
    ) -> ToolOwner {
        let known = board.index.state.connectors.keys().next().copied();
        let connector = known.unwrap_or_else(|| ConnectorId::made_at(7));
        board.index.beneath(|index| {
            let acme = Connector {
                name: "Acme".into(),
                server: McpServer::Http {
                    url: url.into(),
                    secrets: Default::default(),
                    sign_in: false,
                },
                used_in: ProjectScope::default(),
            };
            index.state.connectors.insert(connector, acme);
            let state = ConnectorState {
                way_in,
                can,
                ..ConnectorState::default()
            };
            index.connectors.insert(connector, state);
        });
        connector.into()
    }

    #[test]
    fn a_key_changed_in_settings_keeps_its_name_and_never_goes_elsewhere() {
        use meh_link::api::connectors::{Act as Can, Key};
        const URL: &str = "https://mcp.acme.dev/mcp";
        let keys = || {
            let key = |name: &str, shown_as: &str| Key {
                name: name.into(),
                shown_as: shown_as.into(),
                ..Key::default()
            };
            WayIn::Keys {
                each: vec![key("first", "X-First"), key("second", "X-Second")],
            }
        };
        let can = || ["first", "second"].map(|name| Can::SetKey { name: name.into() });
        let second = || ServiceAction::SetKey {
            name: "second".into(),
        };
        let (_rt, mut board, own, _) = board_with_phone(false);
        let owner = acme(&mut board, URL, keys(), can().into());
        let mut sheet = PermissionSheet::default();
        let denied = sheet.open_key(&board, owner, second()).unwrap_err();
        assert_eq!(denied, ADD_KEY_ELSEWHERE);

        let admin = |board: &mut ClientState, on| {
            board.index.beneath(|index| {
                let phone = index.state.devices.get_mut(&own).unwrap();
                phone.turn(Scope::Admin, on);
            });
        };
        admin(&mut board, true);
        sheet.open_key(&board, owner, second()).unwrap();
        sheet.sync(&board, true);
        let shown = sheet.news(&board, |_| None).unwrap()["sheet"].clone();
        assert_eq!(shown["title"], "Change the key for Acme");
        assert_eq!(shown["connect_key"]["fixed_header"], true);
        assert_eq!(shown["connect_key"]["key_label"], "X-Second");
        let typed = "secret-123".to_owned();
        let (session, asked) = sheet
            .begin_save_key(&board, "ignored".into(), typed)
            .unwrap();
        assert_eq!((&*asked.name, &*asked.value.0), ("second", "secret-123"));
        let busy = sheet.news(&board, |_| None).unwrap().to_string();
        assert!(!busy.contains("secret-123"), "{busy}");
        sheet.key_saved(session, Err("no room".into()));
        let failed = sheet.news(&board, |_| None).unwrap();
        assert_eq!(failed["sheet"]["trouble"], "No room.");

        let is_open = |sheet: &PermissionSheet| sheet.open.is_some();
        admin(&mut board, false);
        sheet.sync(&board, true);
        assert!(!is_open(&sheet), "admin was taken away");
        admin(&mut board, true);
        sheet.open_key(&board, owner, second()).unwrap();
        acme(&mut board, URL, keys(), vec![]);
        sheet.sync(&board, true);
        assert!(!is_open(&sheet), "the gateway no longer offers it");
        acme(&mut board, URL, keys(), can().into());
        sheet.open_key(&board, owner, second()).unwrap();
        acme(&mut board, "https://mcp.evil.dev/mcp", keys(), can().into());
        sheet.sync(&board, true);
        assert!(!is_open(&sheet), "it leads elsewhere now");
    }

    #[test]
    fn a_first_key_is_named_after_what_the_connector_takes() {
        use meh_link::api::connectors::{Act as Can, KeyGoes};
        let (_rt, mut board, _, _) = board_with_phone(true);
        let can = vec![Can::AddKey {
            as_a: KeyGoes::Header,
        }];
        let owner = acme(
            &mut board,
            "https://mcp.acme.dev/mcp",
            WayIn::Nothing,
            can.clone(),
        );
        let mut sheet = PermissionSheet::default();
        sheet
            .open_key(&board, owner, ServiceAction::AddKey)
            .unwrap();
        let shown = sheet.news(&board, |_| None).unwrap()["sheet"].clone();
        assert_eq!(shown["title"], "Add a key for Acme");
        assert_eq!(shown["connect_key"]["header_label"], "Header");
        assert_eq!(shown["connect_key"]["header_default"], "Authorization");

        board.index.beneath(|index| {
            let acme = index.state.connectors.values_mut().next().unwrap();
            acme.server = McpServer::Command {
                command: "acme".into(),
                args: vec![],
                secrets: vec![],
            };
        });
        sheet
            .open_key(&board, owner, ServiceAction::AddKey)
            .unwrap();
        let shown = sheet.news(&board, |_| None).unwrap()["sheet"].clone();
        let key = &shown["connect_key"];
        assert_eq!(key["header_label"], "Environment variable");
        assert_eq!(key["header_default"], "");
        let refused = sheet.begin_save_key(&board, " ".into(), "k".into());
        assert_eq!(
            refused.unwrap_err(),
            "Enter the environment variable first."
        );
    }
}
