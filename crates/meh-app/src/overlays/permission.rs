use super::{Dialog, Overlay, confirmation::Confirmation};
use crate::{
    automations::form::AutomationForm,
    page_keys::KeySource,
    question::only_skill,
    rows::{self, Row},
    shell::Shell,
    theme::look,
    ui::{self, sentence},
};
use gpui_kit::{component::input::InputState, prelude::FluentBuilder as _, *};
use meh_client::{
    automations, connectors,
    permissions::{
        self, AwaitedSignInKind, NEEDS_A_NEWER_APP, PermissionRow, PermissionStage,
        awaited_auth_kind, awaited_host, awaited_key_header, awaited_required_key, awaited_rows,
    },
    skills::details::Which,
};
use meh_link::{
    api::{
        Hidden,
        automations::AutomationQuestionKind,
        connectors::SetConnectorKey,
        permissions::{
            GetPermission, PermissionQuestion, PermissionRequest, PermissionState, Question,
            RequestedSkill,
        },
    },
    shared::ToolOwner,
};
use meh_proto::id::{ConnectorId, PermissionId, ThreadId};
use std::{collections::BTreeSet, time::Instant};

#[cfg(all(test, target_os = "linux"))]
mod tests;

const IS_ANSWERED: &str = "This doesn't wait for an answer any more.";
const HAS_CHANGED: &str = "This changed while it was open, so look at it again.";
const COULDNT: &str = "Couldn't allow that";

pub struct Review {
    thread: ThreadId,
    permission: Option<PermissionId>,
    load: usize,
    asked: Asked,
    leaves_out: BTreeSet<String>,
    request: Option<PermissionRequest>,
    last_hash: Option<String>,
}

pub enum ConnectStep {
    SignIn {
        whose: ToolOwner,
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
        header: Option<Entity<InputState>>,
        secret: Entity<InputState>,
    },
}

impl ConnectStep {
    pub fn whose(&self) -> ToolOwner {
        match self {
            Self::SignIn { whose, .. } => *whose,
            Self::Key { connector, .. } => (*connector).into(),
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::SignIn { name, .. } => format!("Sign in to {name}"),
            Self::Key { name, .. } => format!("Add a key for {name}"),
        }
    }

    pub fn subtitle(&self) -> String {
        let (host, scope, what) = match self {
            Self::SignIn { host, scope, .. } => (host.as_deref(), scope.as_deref(), "an account"),
            Self::Key { host, scope, .. } => (host.as_deref(), scope.as_deref(), "an API key"),
        };
        match (host, scope) {
            (Some(host), Some(scope)) if scope.to_ascii_lowercase().starts_with("chats") => {
                format!("{host} requires {what} before {scope} can call its tools.")
            }
            (Some(host), Some(scope)) => {
                format!("{host} requires {what} before threads in {scope} can call its tools.")
            }
            (Some(host), None) => {
                format!("{host} requires {what} before agents can call its tools.")
            }
            (None, Some(scope)) if scope.to_ascii_lowercase().starts_with("chats") => {
                format!("Requires {what} before {scope} can call its tools.")
            }
            (None, Some(scope)) => {
                format!("Requires {what} before threads in {scope} can call its tools.")
            }
            (None, None) => format!("Requires {what} before agents can call its tools."),
        }
    }

    pub fn button(&self) -> &'static str {
        match self {
            Self::SignIn { .. } => "Sign in",
            Self::Key { .. } => "Save key",
        }
    }
}

enum Asked {
    Loading,
    Shown(Box<PermissionQuestion>),
    CarryingOut { saw_approved: bool },
    Connect(ConnectStep),
    Failed,
    Away,
    Over { words: String, has_ended: bool },
}

impl Review {
    pub(super) fn can_approve(&self) -> bool {
        match &self.asked {
            Asked::Shown(asked) => permissions::can_show(asked),
            Asked::Connect(_) => true,
            Asked::Loading
            | Asked::CarryingOut { .. }
            | Asked::Failed
            | Asked::Away
            | Asked::Over { .. } => false,
        }
    }

    pub(super) fn has_a_yes(&self) -> bool {
        match &self.asked {
            Asked::Shown(asked) => {
                self.can_approve()
                    && !permissions::leaves_all_out(&asked.question, &self.leaves_out)
            }
            Asked::Connect(_) => true,
            _ => false,
        }
    }

    pub(super) fn is_over(&self) -> bool {
        matches!(self.asked, Asked::Over { .. })
    }

    pub(super) fn has_failed(&self) -> bool {
        matches!(self.asked, Asked::Failed)
    }

    pub(super) fn is_connect(&self) -> bool {
        matches!(self.asked, Asked::Connect(_))
    }

    pub(super) fn is_carrying_out(&self) -> bool {
        matches!(self.asked, Asked::CarryingOut { .. })
    }

    pub(super) fn connect_step(&self) -> Option<&ConnectStep> {
        match &self.asked {
            Asked::Connect(step) => Some(step),
            _ => None,
        }
    }

    pub(super) fn connect_button(&self) -> Option<String> {
        self.connect_step().map(|step| step.button().to_owned())
    }

    pub(super) fn connect_is_ready(&self, shell: &Shell, cx: &App) -> bool {
        match &self.asked {
            Asked::Connect(ConnectStep::SignIn { whose, .. }) => {
                shell.how_far_it_is(*whose, cx).is_none()
            }
            Asked::Connect(ConnectStep::Key {
                fixed_key,
                header,
                secret,
                ..
            }) => {
                let has_header = fixed_key.is_some()
                    || header
                        .as_ref()
                        .is_some_and(|field| !field.read(cx).value().trim().is_empty());
                has_header && !secret.read(cx).value().trim().is_empty()
            }
            _ => true,
        }
    }

    pub(super) fn has_focused_field(&self, window: &Window, cx: &App) -> bool {
        match &self.asked {
            Asked::Connect(ConnectStep::Key { header, secret, .. }) => {
                header
                    .as_ref()
                    .is_some_and(|field| field.focus_handle(cx).is_focused(window))
                    || secret.focus_handle(cx).is_focused(window)
            }
            _ => false,
        }
    }

    fn has_ended(&self) -> bool {
        matches!(
            self.asked,
            Asked::Over {
                has_ended: true,
                ..
            }
        )
    }

    pub(super) fn says(&self, cx: &App) -> Option<Div> {
        let words = match &self.asked {
            Asked::Loading => "Loading.".to_owned(),
            Asked::Shown(asked) if !permissions::can_show(asked) => NEEDS_A_NEWER_APP.to_owned(),
            Asked::Shown(_)
            | Asked::CarryingOut { .. }
            | Asked::Connect(_)
            | Asked::Failed
            | Asked::Away => return None,
            Asked::Over { words, .. } => words.clone(),
        };
        Some(ui::quiet(words, cx).flex_none().line_height(px(20.)))
    }
}

fn why_over(row: Option<&PermissionRow>) -> String {
    let Some(row) = row else {
        return IS_ANSWERED.to_owned();
    };
    let elsewhere = row.where_to_answer.as_deref();
    match (row.stage, elsewhere) {
        (PermissionStage::Waiting, Some(words)) => sentence(words),
        (PermissionStage::Waiting, None) => IS_ANSWERED.to_owned(),
        _ => {
            let words = [&row.says, &row.title];
            let words = words.into_iter().filter(|words| !words.is_empty());
            words
                .map(|words| sentence(words))
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}

impl Overlay {
    fn into_confirmation(self) -> Option<Confirmation> {
        match self {
            Self::Dialog(dialog) => Some(dialog.confirmation),
            Self::Skill(dialog) => Some(dialog.confirmation),
            Self::List(_) | Self::Notifications(_) => None,
        }
    }
}

fn requested(permission: PermissionId, skill: &RequestedSkill) -> Which {
    Which::Requested {
        permission,
        id: skill.id.clone(),
        sum: skill.sum.clone(),
        name: skill.name.clone(),
    }
}

impl Shell {
    fn over_of_review(&mut self, opened: usize) -> Option<&mut Overlay> {
        let is_its = |its: &Confirmation| its.opened == opened && its.is_review();
        let over = self.over.as_mut();
        over.filter(|over| over.confirmation().is_some_and(is_its))
    }

    fn confirmation_of_review(&mut self, opened: usize) -> Option<&mut Confirmation> {
        self.over_of_review(opened)?.confirmation_mut()
    }

    pub fn review_permission(
        &mut self,
        thread: ThreadId,
        permission: PermissionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.covers_pages(KeySource::Conversation(thread), cx) {
            return;
        }
        let row = self.hub.read(cx).board.permission(permission);
        let Some(row) = row.filter(|row| row.can_review) else {
            return;
        };
        self.prompt_enter_guard.arm(Instant::now());
        self.make_way(window, cx);
        self.list_focus.focus(window, cx);
        let opened = self.next_opened();
        let mut its = Confirmation::new(opened);
        its.review = Some(Review {
            thread,
            permission: Some(permission),
            load: 0,
            asked: Asked::Loading,
            leaves_out: BTreeSet::new(),
            request: None,
            last_hash: None,
        });
        its.trouble = row.trouble;
        its.starts_reading();
        self.over = Some(Overlay::Dialog(Dialog::new(its, row.title)));
        self.load_permission(opened, window, cx);
        self.follow_review(window, cx);
    }

    pub fn open_connector_key_dialog(
        &mut self,
        thread: ThreadId,
        connector: ConnectorId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, host, scope, fixed_key, default_header) = {
            let index = &self.hub.read(cx).index;
            let Some(row) = connectors::row_of(index, connector.into()) else {
                return;
            };
            let host = awaited_host(index, connector.into());
            let fixed_key = awaited_required_key(index, connector.into());
            let default_header = awaited_key_header(index, connector.into());
            (row.name, host, row.only_for, fixed_key, default_header)
        };
        self.make_way(window, cx);
        let opened = self.next_opened();
        let header = fixed_key
            .is_none()
            .then(|| self.new_field("Header name", &default_header, window, cx));
        let secret = self.new_field("Paste API key", "", window, cx);
        secret.update(cx, |field, cx| {
            field.set_masked(true, window, cx);
            field.focus(window, cx);
        });
        let step = ConnectStep::Key {
            connector,
            name,
            host,
            scope,
            fixed_key,
            header,
            secret,
        };
        let title = step.title();
        let mut its = Confirmation::new(opened);
        its.review = Some(Review {
            thread,
            permission: None,
            load: 0,
            asked: Asked::Connect(step),
            leaves_out: BTreeSet::new(),
            request: None,
            last_hash: None,
        });
        self.over = Some(Overlay::Dialog(Dialog::new(its, title)));
        cx.notify();
    }

    fn load_permission(&mut self, opened: usize, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link(cx);
        let its = self.confirmation_of_review(opened);
        let Some(permission) = its.and_then(|its| its.review.as_ref()?.permission) else {
            return;
        };
        let index = &self.hub.read(cx).index;
        let request = index.permissions.get(&permission).cloned();
        let its = self.confirmation_of_review(opened);
        let Some(review) = its.and_then(|its| its.review.as_mut()) else {
            return;
        };
        let Some(link) = link else {
            return self.review_failed(opened, None, window, cx);
        };
        review.asked = Asked::Loading;
        review.request = request;
        review.load += 1;
        let load = review.load;
        cx.notify();
        let asked = link.ask(GetPermission { permission });
        self.ask_either(asked, window, cx, move |shell, answer, window, cx| {
            let Some(over) = shell.over_of_review(opened) else {
                return;
            };
            let Some(its) = over.confirmation_mut() else {
                return;
            };
            let Some(review) = its.review.as_mut() else {
                return;
            };
            if review.load != load || !matches!(review.asked, Asked::Loading) {
                return;
            }
            match answer {
                Ok(asked) => shell.shows_question(asked, window, cx),
                Err(why) => shell.review_failed(opened, Some(why), window, cx),
            }
        });
    }

    pub fn review_failed(
        &mut self,
        opened: usize,
        why: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(its) = self.confirmation_of_review(opened) else {
            return;
        };
        let review = its.review.as_mut();
        let is_open =
            |review: &&mut Review| matches!(review.asked, Asked::Loading | Asked::Shown(_));
        let Some(review) = review.filter(is_open) else {
            return;
        };
        review.asked = Asked::Failed;
        its.trouble = why.as_deref().map(sentence);
        cx.notify();
        self.follow_review(window, cx);
    }

    fn shows_question(
        &mut self,
        asked: PermissionQuestion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = self.link(cx);
        let Some(over) = &mut self.over else { return };
        let is_all_there = match over {
            Overlay::Dialog(dialog) => dialog.question.is_some(),
            Overlay::Skill(dialog) => dialog.has_been_read(),
            Overlay::List(_) | Overlay::Notifications(_) => false,
        };
        let Some(its) = over.confirmation_mut() else {
            return;
        };
        let Some(review) = &mut its.review else {
            return;
        };
        cx.notify();
        its.waits = false;
        let last_hash = review.last_hash.replace(asked.hash.clone());
        let is_the_same = last_hash.as_ref() == Some(&asked.hash);
        let question = permissions::can_show(&asked).then(|| asked.question.clone());
        let title = asked.question.title.clone();
        review.asked = Asked::Shown(Box::new(asked));
        if is_the_same && is_all_there && question.is_some() {
            its.starts_reading();
            return;
        }
        review.leaves_out.clear();
        if last_hash.is_some() && !is_the_same && its.trouble.is_none() {
            its.trouble = Some(HAS_CHANGED.to_owned());
        }
        let Some(permission) = review.permission else {
            return;
        };
        its.starts_reading();
        let Some(its) = self.over.take().and_then(Overlay::into_confirmation) else {
            return;
        };
        let opened = its.opened;
        let skill = question.as_ref().and_then(only_skill);
        let of = skill.map(|skill| requested(permission, skill));
        let is_unread = of.is_some();
        if let (Some(question), Some(link), Some(of)) = (&question, &link, of) {
            return self.show_requested_skill(link, its, of, question.clone(), window, cx);
        }
        let (automation_form, automation_kicker, dialog_title) =
            if let Some(auto_q) = question.as_ref().and_then(|q| q.automation.as_ref()) {
                let owner_name = automations::owner_name(&self.hub.read(cx).index, auto_q.owner);
                let kicker = match &auto_q.kind {
                    AutomationQuestionKind::Update { .. } => {
                        format!("{owner_name} wants to update an automation")
                    }
                    _ => format!("{owner_name} wants to schedule an automation"),
                };
                let hub = self.hub.clone();
                let auto_box = auto_q.clone();
                let form = cx.new(|cx| AutomationForm::for_approval(auto_box, hub, window, cx));
                let title = auto_q.name.clone();
                (Some(form), Some(kicker), title)
            } else {
                (None, None, title)
            };
        self.over = Some(Overlay::Dialog(Dialog {
            question: question.map(Box::new),
            automation_form,
            automation_kicker,
            ..Dialog::new(its, dialog_title)
        }));
        self.list_focus.focus(window, cx);
        if is_unread {
            self.review_failed(opened, None, window, cx);
        }
    }

    fn shows_connect_step(
        &mut self,
        opened: usize,
        whose: ToolOwner,
        kind: AwaitedSignInKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, host, scope, fixed_key, default_header) = {
            let index = &self.hub.read(cx).index;
            let Some(row) = connectors::row_of(index, whose) else {
                return;
            };
            let host = awaited_host(index, whose);
            let fixed_key = awaited_required_key(index, whose);
            let default_header = awaited_key_header(index, whose);
            (row.name, host, row.only_for, fixed_key, default_header)
        };
        let step = match (kind, whose.connector()) {
            (AwaitedSignInKind::Key, Some(connector)) => {
                let header = fixed_key
                    .is_none()
                    .then(|| self.new_field("Header name", &default_header, window, cx));
                let secret = self.new_field("Paste API key", "", window, cx);
                secret.update(cx, |field, cx| {
                    field.set_masked(true, window, cx);
                    field.focus(window, cx);
                });
                ConnectStep::Key {
                    connector,
                    name,
                    host,
                    scope,
                    fixed_key,
                    header,
                    secret,
                }
            }
            _ => ConnectStep::SignIn {
                whose,
                name,
                host,
                scope,
            },
        };
        let title = step.title();
        let is_sign_in = matches!(step, ConnectStep::SignIn { .. });
        let Some(over) = self.over.take() else {
            return;
        };
        let Some(mut its) = over.into_confirmation() else {
            return;
        };
        if its.opened != opened {
            return;
        }
        its.waits = false;
        its.trouble = None;
        its.read_first = None;
        if let Some(review) = &mut its.review {
            review.asked = Asked::Connect(step);
        }
        self.over = Some(Overlay::Dialog(Dialog::new(its, title)));
        if is_sign_in {
            self.list_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub fn returns_to_request(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(Overlay::Skill(skill)) = &mut self.over else {
            return false;
        };
        let Some(mut list) = skill.list.take() else {
            return false;
        };
        self.prompt_enter_guard.arm(Instant::now());
        list.confirmation.starts_reading();
        self.over = Some(Overlay::Dialog(*list));
        self.let_go_of_page(cx);
        self.list_focus.focus(window, cx);
        cx.notify();
        true
    }

    fn reads_one_requested(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link(cx);
        let Some(Overlay::Dialog(dialog)) = &self.over else {
            return;
        };
        let review = dialog.confirmation.review.as_ref();
        let Some(review) = review.filter(|_| !dialog.confirmation.waits) else {
            return;
        };
        let Some(permission) = review.permission else {
            return;
        };
        let Asked::Shown(asked) = &review.asked else {
            return;
        };
        let skill = asked.question.skills.iter().find(|skill| skill.id == id);
        let of = skill.map(|skill| requested(permission, skill));
        let Some((link, of)) = link.zip(of) else {
            return;
        };
        if let Some(Overlay::Dialog(dialog)) = self.over.take() {
            self.show_skill_of_list(&link, dialog, of, window, cx);
        }
    }

    fn ticks_requested(&mut self, id: &str, cx: &mut Context<Self>) {
        let its = self.over.as_mut().and_then(Overlay::confirmation_mut);
        let Some(its) = its.filter(|its| !its.waits && its.is_shown()) else {
            return;
        };
        if let Some(review) = &mut its.review {
            if !review.leaves_out.remove(id) {
                review.leaves_out.insert(id.to_owned());
            }
            cx.notify();
        }
    }

    pub(super) fn requested_skills(
        &self,
        its: &Confirmation,
        question: &Question,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let review = its.review.as_ref()?;
        if question.skills.is_empty() {
            return None;
        }
        let is_loading = matches!(review.asked, Asked::Loading);
        let is_dim = its.waits || !(its.is_shown() || is_loading);
        let skills = question.skills.iter();
        let rows: Vec<_> = skills
            .map(|skill| {
                let is_on = !review.leaves_out.contains(&skill.id);
                let row = self.requested_skill(skill, is_on, its.is_over(), cx);
                row.when(is_dim, |row| row.opacity(0.5))
            })
            .collect();
        let rows = div()
            .flex_none()
            .pt(px(4.))
            .pb(px(6.))
            .child(rows::group(rows));
        Some(rows.into_any_element())
    }

    fn requested_skill(
        &self,
        skill: &RequestedSkill,
        is_on: bool,
        is_over: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let RequestedSkill {
            id,
            name,
            about,
            sum: _,
            contents,
        } = skill;
        let contents = (!contents.is_empty()).then(|| {
            ui::quiet(contents.clone(), cx)
                .flex_none()
                .text_size(px(12.))
                .font_weight(FontWeight::NORMAL)
        });
        let row = Row::new(name.clone())
            .beside(contents)
            .detail(about.clone())
            .in_brief()
            .a_thing();
        let tick_id = SharedString::from(format!("tick-{id}"));
        if is_over {
            let tick = ui::tick_box(tick_id, is_on, cx);
            return row.lead(tick).render(cx);
        }
        let (ticked, opened) = (id.clone(), id.clone());
        let tick = ui::checkbox(tick_id, name.clone(), is_on, cx)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.ticks_requested(&ticked, cx);
            }));
        row.lead(tick)
            .opens(
                SharedString::from(format!("read-{id}")),
                cx.listener(move |shell, _, window, cx| {
                    shell.reads_one_requested(&opened, window, cx)
                }),
            )
            .render(cx)
    }

    pub(super) fn render_connect_step(
        &self,
        its: &Confirmation,
        step: &ConnectStep,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = look(cx);
        match step {
            ConnectStep::SignIn { whose, host, .. } => {
                if let Some(words) = self.how_far_it_is(*whose, cx) {
                    let row =
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(10.))
                            .px(px(12.))
                            .py(px(10.))
                            .rounded(px(9.))
                            .bg(look.ink)
                            .child(ui::spinner(&look))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(look.text)
                                            .child(words),
                                    )
                                    .children(host.clone().map(|host| {
                                        ui::quiet(host, cx).text_size(px(12.)).mt(px(1.))
                                    })),
                            );
                    return vec![row.into_any_element()];
                }
                vec![]
            }
            ConnectStep::Key {
                fixed_key,
                header,
                secret,
                ..
            } => {
                let labeled = |label: String, field: &Entity<InputState>| {
                    let input = ui::input(field).disabled(its.waits);
                    let wrapped = crate::ui_inspector::field(label.clone(), input);
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(4.))
                        .child(ui::quiet(label, cx).text_size(px(12.)))
                        .child(wrapped)
                        .into_any_element()
                };
                let key_label = match fixed_key {
                    Some((_, shown_as)) => shown_as.clone(),
                    None => "Key".to_owned(),
                };
                header
                    .as_ref()
                    .map(|header| labeled("Header".to_owned(), header))
                    .into_iter()
                    .chain([labeled(key_label, secret)])
                    .collect()
            }
        }
    }

    pub fn decline_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let permission = self
            .over
            .as_ref()
            .and_then(Overlay::confirmation)
            .and_then(|c| c.review.as_ref())
            .filter(|r| !r.is_over() && !r.is_connect() && !r.is_carrying_out())
            .and_then(|r| r.permission);
        if let Some(permission) = permission {
            self.hub.update(cx, |hub, cx| {
                if hub.board.decline_permission(permission) {
                    cx.notify();
                }
            });
        }
        self.dismiss(window, cx);
    }

    pub fn answer_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (opened, has_failed, connect_action) = match &self.over {
            Some(over) => match over.confirmation() {
                Some(its) => match &its.review {
                    Some(review) => {
                        let connect = match &review.asked {
                            Asked::Connect(ConnectStep::SignIn { whose, .. }) => {
                                Some(ConnectAction::SignIn(*whose))
                            }
                            Asked::Connect(ConnectStep::Key {
                                connector,
                                fixed_key,
                                header,
                                secret,
                                ..
                            }) => Some(ConnectAction::Key {
                                connector: *connector,
                                header: match fixed_key {
                                    Some((name, _)) => name.clone(),
                                    None => header
                                        .as_ref()
                                        .map(|field| field.read(cx).value().trim().to_owned())
                                        .unwrap_or_default(),
                                },
                                secret: secret.read(cx).value().trim().to_owned(),
                            }),
                            _ => None,
                        };
                        (its.opened, review.has_failed(), connect)
                    }
                    None => return,
                },
                None => return,
            },
            None => return,
        };
        if let Some(action) = connect_action {
            match action {
                ConnectAction::SignIn(whose) => {
                    if self.how_far_it_is(whose, cx).is_none() {
                        self.sign_in_to_connector(whose, window, cx);
                        cx.notify();
                    }
                }
                ConnectAction::Key {
                    connector,
                    header,
                    secret,
                } => {
                    if header.is_empty() || secret.is_empty() {
                        return;
                    }
                    if let Some(its) = self.confirmation_of_review(opened) {
                        its.waits = true;
                        its.trouble = None;
                    }
                    cx.notify();
                    let asked = SetConnectorKey {
                        connector,
                        name: header,
                        value: Hidden(secret),
                    };
                    self.does_then(asked, window, cx, move |shell, ended, window, cx| {
                        let not_done = ended.and_then(Result::err);
                        let why = not_done.as_ref().map(|its| its.words());
                        let is_open = shell.closes(opened, why.as_deref(), window, cx);
                        not_done.filter(|_| !is_open).map_or(Ok(()), Err)
                    });
                }
            }
            return;
        }
        let link = self.link(cx);
        if has_failed {
            if let Some(over) = &mut self.over {
                if let Some(its) = over.confirmation_mut() {
                    its.trouble = None;
                }
                over.needs_a_new_look();
            }
            return self.load_permission(opened, window, cx);
        }
        let automation_form = match &self.over {
            Some(Overlay::Dialog(dialog)) => dialog.automation_form.clone(),
            _ => None,
        };
        let automation_edit = if let Some(form) = automation_form {
            match form.read(cx).to_approval_edit() {
                Ok(edit) => edit,
                Err(why) => {
                    if let Some(its) = self.over.as_mut().and_then(Overlay::confirmation_mut) {
                        its.trouble = Some(sentence(&why));
                    }
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let Some(over) = &mut self.over else { return };
        let Some(its) = over.confirmation_mut() else {
            return;
        };
        let Some(review) = &its.review else {
            return;
        };
        let Some(permission) = review.permission else {
            return;
        };
        let Asked::Shown(asked) = &review.asked else {
            return;
        };
        let approval = permissions::approval_with_automation(
            permission,
            asked,
            &review.leaves_out,
            automation_edit,
        );
        let Some((link, approval)) = link.zip(approval) else {
            return;
        };
        its.waits = true;
        its.trouble = None;
        cx.notify();
        let asked = link.tell(approval);
        self.ask_either(asked, window, cx, move |shell, answer, window, cx| {
            let Some(over) = shell.over_of_review(opened) else {
                let why = match answer {
                    Ok(answer) => answer.changed.map(|its| its.why),
                    Err(why) => Some(why),
                };
                let Some(why) = why else {
                    return;
                };
                return shell.failed(COULDNT, &why, cx);
            };
            let Some(its) = over.confirmation_mut() else {
                return;
            };
            match answer.map(|its| its.changed) {
                Ok(None) => {
                    if let Some(review) = &mut its.review {
                        review.asked = Asked::CarryingOut {
                            saw_approved: false,
                        };
                    }
                    its.waits = true;
                    its.trouble = None;
                    cx.notify();
                    shell.follow_review(window, cx);
                    return;
                }
                Ok(Some(changed)) => {
                    its.waits = false;
                    its.trouble = Some(sentence(&changed.why));
                    shell.shows_question(changed.now, window, cx);
                }
                Err(why) => {
                    its.waits = false;
                    its.trouble = Some(sentence(&why));
                }
            }
            shell.list_focus.focus(window, cx);
            shell.follow_review(window, cx);
        });
    }

    fn can_still_review_list(&self, cx: &App) -> bool {
        let Some(Overlay::Skill(skill)) = &self.over else {
            return true;
        };
        let list = skill.list.as_ref();
        let Some(review) = list.and_then(|list| list.confirmation.review.as_ref()) else {
            return true;
        };
        let Some(permission) = review.permission else {
            return true;
        };
        let hub = self.hub.read(cx);
        let row = hub.board.permission(permission);
        let request = hub.board.index.permissions.get(&permission);
        hub.why_not_online().is_none()
            && row.is_some_and(|row| row.can_review)
            && request == review.request.as_ref()
    }

    pub fn follow_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_still_review_list(cx) {
            self.returns_to_request(window, cx);
        }
        let step_check = match self.over.as_ref().and_then(Overlay::confirmation) {
            Some(its) => match its.review.as_ref() {
                Some(review) => match &review.asked {
                    Asked::Connect(step) => Some(FollowMode::Connect {
                        thread: review.thread,
                        whose: step.whose(),
                    }),
                    Asked::CarryingOut { saw_approved } => {
                        review.permission.map(|permission| FollowMode::CarryingOut {
                            opened: its.opened,
                            thread: review.thread,
                            permission,
                            saw_approved: *saw_approved,
                            request: review.request.clone(),
                        })
                    }
                    _ => None,
                },
                None => None,
            },
            None => None,
        };
        if let Some(mode) = step_check {
            match mode {
                FollowMode::Connect { thread, whose } => {
                    let still_awaited = {
                        let index = &self.hub.read(cx).index;
                        let listed = index.threads.get(&thread);
                        let entries = index.awaited_sign_ins.get(&thread);
                        listed.zip(entries).is_some_and(|(listed, entries)| {
                            entries.iter().any(|entry| {
                                entry.whose == whose
                                    && awaited_auth_kind(index, listed.target, entry).is_some()
                            })
                        })
                    };
                    if !still_awaited {
                        self.dismiss(window, cx);
                    }
                    return;
                }
                FollowMode::CarryingOut {
                    opened,
                    thread,
                    permission,
                    saw_approved,
                    request: before_request,
                } => {
                    enum Next {
                        Wait {
                            mark_approved: bool,
                            away: Option<String>,
                        },
                        Connect(ToolOwner, AwaitedSignInKind),
                        Reload(Option<String>),
                        ShowOver(String),
                        Dismiss,
                    }
                    let next = {
                        let hub = self.hub.read(cx);
                        let index = &hub.board.index;
                        let matched = index.awaited_sign_ins.get(&thread).and_then(|entries| {
                            entries
                                .iter()
                                .find(|entry| entry.permission == Some(permission))
                                .cloned()
                        });
                        if let Some(entry) = matched {
                            if connectors::row_of(index, entry.whose).is_none() {
                                Next::Wait {
                                    mark_approved: saw_approved,
                                    away: hub.why_not_online(),
                                }
                            } else {
                                let row =
                                    awaited_rows(index, hub.board.this_app(), thread, |_| None)
                                        .into_iter()
                                        .find(|row| row.id == entry.whose);
                                match row.filter(|row| row.can_act) {
                                    Some(row) => Next::Connect(entry.whose, row.kind),
                                    None => Next::Dismiss,
                                }
                            }
                        } else if let Some(away) = hub.why_not_online() {
                            Next::Wait {
                                mark_approved: saw_approved,
                                away: Some(away),
                            }
                        } else if let Some(req) = index.permissions.get(&permission) {
                            match req.state {
                                PermissionState::Approved => Next::Wait {
                                    mark_approved: true,
                                    away: None,
                                },
                                PermissionState::Waiting => {
                                    if saw_approved
                                        || req.trouble.is_some()
                                        || Some(req) != before_request.as_ref()
                                    {
                                        Next::Reload(req.trouble.clone())
                                    } else {
                                        Next::Wait {
                                            mark_approved: false,
                                            away: None,
                                        }
                                    }
                                }
                                PermissionState::Over if self.at.thread() != Some(thread) => {
                                    let row = hub.board.permission(permission);
                                    Next::ShowOver(why_over(row.as_ref()))
                                }
                                PermissionState::Done
                                | PermissionState::Declined
                                | PermissionState::Over
                                | PermissionState::Unknown => Next::Dismiss,
                            }
                        } else {
                            Next::Dismiss
                        }
                    };
                    match next {
                        Next::Wait {
                            mark_approved,
                            away,
                        } => {
                            if let Some(its) = self.confirmation_of_review(opened) {
                                let trouble = away.as_deref().map(sentence);
                                let changed =
                                    its.trouble != trouble || (mark_approved && !saw_approved);
                                its.trouble = trouble;
                                if mark_approved
                                    && !saw_approved
                                    && let Some(review) = &mut its.review
                                {
                                    review.asked = Asked::CarryingOut { saw_approved: true };
                                }
                                if changed {
                                    cx.notify();
                                }
                            }
                        }
                        Next::Connect(whose, kind) => {
                            self.shows_connect_step(opened, whose, kind, window, cx);
                        }
                        Next::Reload(trouble) => {
                            if let Some(over) = self.over_of_review(opened) {
                                if let Some(its) = over.confirmation_mut() {
                                    its.waits = false;
                                    its.trouble = trouble.as_deref().map(sentence);
                                }
                                over.needs_a_new_look();
                            }
                            self.load_permission(opened, window, cx);
                        }
                        Next::ShowOver(words) => {
                            if let Some(its) = self.confirmation_of_review(opened) {
                                its.waits = false;
                                its.trouble = None;
                                if let Some(review) = &mut its.review {
                                    review.asked = Asked::Over {
                                        words,
                                        has_ended: true,
                                    };
                                }
                                cx.notify();
                            }
                        }
                        Next::Dismiss => self.dismiss(window, cx),
                    }
                    return;
                }
            }
        }
        let Some(over) = &mut self.over else { return };
        let Some(its) = over.confirmation_mut() else {
            return;
        };
        let (opened, waits) = (its.opened, its.waits);
        let Some(review) = its.review.as_mut().filter(|_| !waits) else {
            return;
        };
        let Some(permission) = review.permission else {
            return;
        };
        let hub = self.hub.read(cx);
        let row = hub.board.permission(permission);
        if let Some(away) = hub.why_not_online() {
            if !review.is_over() {
                review.asked = Asked::Away;
                its.trouble = Some(sentence(&away));
                cx.notify();
            }
        } else if row.as_ref().is_some_and(|row| row.can_review) {
            let request = hub.board.index.permissions.get(&permission);
            let has_changed = request != review.request.as_ref();
            if matches!(review.asked, Asked::Over { .. } | Asked::Away) {
                its.trouble = row.and_then(|row| row.trouble);
                over.needs_a_new_look();
                self.load_permission(opened, window, cx);
            } else if has_changed {
                let trouble = row.and_then(|row| row.trouble);
                its.trouble = trouble.or(its.trouble.take());
                self.load_permission(opened, window, cx);
            }
        } else if row.is_some() || !review.has_ended() {
            let request = hub.board.index.permissions.get(&permission);
            let is_on_its_way = request
                .is_some_and(|it| it.state == PermissionState::Declined && it.says.is_empty());
            let row = row.filter(|_| !is_on_its_way);
            review.asked = Asked::Over {
                words: why_over(row.as_ref()),
                has_ended: row.is_some_and(|row| row.stage.has_ended()),
            };
            its.trouble = None;
            cx.notify();
        }
    }
}

enum ConnectAction {
    SignIn(ToolOwner),
    Key {
        connector: ConnectorId,
        header: String,
        secret: String,
    },
}

enum FollowMode {
    Connect {
        thread: ThreadId,
        whose: ToolOwner,
    },
    CarryingOut {
        opened: usize,
        thread: ThreadId,
        permission: PermissionId,
        saw_approved: bool,
        request: Option<PermissionRequest>,
    },
}
