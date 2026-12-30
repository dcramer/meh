use super::{Dialog, Overlay, confirmation::Confirmation};
use crate::{
    automations::form::AutomationForm,
    page_keys::KeySource,
    question::only_skill,
    rows::{self, Row},
    shell::Shell,
    ui::{self, sentence},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    automations,
    permissions::{self, NEEDS_A_NEWER_APP, PermissionRow, PermissionStage},
    skills::details::Which,
};
use meh_link::api::{
    automations::AutomationQuestionKind,
    permissions::{
        GetPermission, PermissionQuestion, PermissionRequest, PermissionState, Question,
        RequestedSkill,
    },
};
use meh_proto::id::{PermissionId, ThreadId};
use std::{collections::BTreeSet, time::Instant};

#[cfg(all(test, target_os = "linux"))]
mod tests;

const IS_ANSWERED: &str = "This doesn't wait for an answer any more.";
const HAS_CHANGED: &str = "This changed while it was open, so look at it again.";
const COULDNT: &str = "Couldn't allow that";

pub struct Review {
    permission: PermissionId,
    load: usize,
    asked: Asked,
    leaves_out: BTreeSet<String>,
    request: Option<PermissionRequest>,
    last_hash: Option<String>,
}

enum Asked {
    Loading,
    Shown(Box<PermissionQuestion>),
    Failed,
    Away,
    Over { words: String, has_ended: bool },
}

impl Review {
    pub(super) fn can_approve(&self) -> bool {
        match &self.asked {
            Asked::Shown(asked) => permissions::can_show(asked),
            Asked::Loading | Asked::Failed | Asked::Away | Asked::Over { .. } => false,
        }
    }

    pub(super) fn has_a_yes(&self) -> bool {
        match &self.asked {
            Asked::Shown(asked) => {
                self.can_approve()
                    && !permissions::leaves_all_out(&asked.question, &self.leaves_out)
            }
            _ => false,
        }
    }

    pub(super) fn is_over(&self) -> bool {
        matches!(self.asked, Asked::Over { .. })
    }

    pub(super) fn has_failed(&self) -> bool {
        matches!(self.asked, Asked::Failed)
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
            Asked::Shown(_) | Asked::Failed | Asked::Away => return None,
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
            permission,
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

    fn load_permission(&mut self, opened: usize, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link(cx);
        let its = self.confirmation_of_review(opened);
        let Some(permission) = its.and_then(|its| Some(its.review.as_ref()?.permission)) else {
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
        let permission = review.permission;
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
        let Asked::Shown(asked) = &review.asked else {
            return;
        };
        let skill = asked.question.skills.iter().find(|skill| skill.id == id);
        let of = skill.map(|skill| requested(review.permission, skill));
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

    pub fn decline_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let permission = self
            .over
            .as_ref()
            .and_then(Overlay::confirmation)
            .and_then(|c| c.review.as_ref())
            .filter(|r| !r.is_over())
            .map(|r| r.permission);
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
        let link = self.link(cx);
        let (opened, has_failed) = match &self.over {
            Some(over) => match over.confirmation() {
                Some(its) => match &its.review {
                    Some(review) => (its.opened, review.has_failed()),
                    None => return,
                },
                None => return,
            },
            None => return,
        };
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
        let Asked::Shown(asked) = &review.asked else {
            return;
        };
        let approval = permissions::approval_with_automation(
            review.permission,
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
            its.waits = false;
            match answer.map(|its| its.changed) {
                Ok(None) => return shell.dismiss(window, cx),
                Ok(Some(changed)) => {
                    its.trouble = Some(sentence(&changed.why));
                    shell.shows_question(changed.now, window, cx);
                }
                Err(why) => its.trouble = Some(sentence(&why)),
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
        let hub = self.hub.read(cx);
        let row = hub.board.permission(review.permission);
        let request = hub.board.index.permissions.get(&review.permission);
        hub.why_not_online().is_none()
            && row.is_some_and(|row| row.can_review)
            && request == review.request.as_ref()
    }

    pub fn follow_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_still_review_list(cx) {
            self.returns_to_request(window, cx);
        }
        let Some(over) = &mut self.over else { return };
        let Some(its) = over.confirmation_mut() else {
            return;
        };
        let (opened, waits) = (its.opened, its.waits);
        let Some(review) = its.review.as_mut().filter(|_| !waits) else {
            return;
        };
        let hub = self.hub.read(cx);
        let row = hub.board.permission(review.permission);
        if let Some(away) = hub.why_not_online() {
            if !review.is_over() {
                review.asked = Asked::Away;
                its.trouble = Some(sentence(&away));
                cx.notify();
            }
        } else if row.as_ref().is_some_and(|row| row.can_review) {
            let request = hub.board.index.permissions.get(&review.permission);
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
            let request = hub.board.index.permissions.get(&review.permission);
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
