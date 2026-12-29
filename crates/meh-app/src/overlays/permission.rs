use super::{Overlay, confirmation::Confirmation, then};
use crate::{
    page_keys::KeySource,
    shell::Shell,
    ui::{self, sentence},
};
use gpui_kit::*;
use meh_client::permissions::{self, NEEDS_A_NEWER_APP, PermissionRow, PermissionStage};
use meh_link::api::permissions::{GetPermission, PermissionQuestion, PermissionState};
use meh_proto::id::{PermissionId, ThreadId};
use std::time::Instant;

#[cfg(all(test, target_os = "linux"))]
mod tests;

const IS_ANSWERED: &str = "This doesn't wait for an answer any more.";
const COULDNT: &str = "Couldn't allow that";

pub struct Review {
    permission: PermissionId,
    load: usize,
    asked: Asked,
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
    fn shows_question(&mut self, asked: PermissionQuestion) {
        if let Self::Dialog(dialog) = self {
            dialog.title.clone_from(&asked.question.title);
            let can_show = permissions::can_show(&asked);
            dialog.question = can_show.then(|| Box::new(asked.question.clone()));
        }
        if let Some(its) = self.confirmation_mut() {
            its.waits = false;
            if let Some(review) = &mut its.review {
                review.asked = Asked::Shown(Box::new(asked));
            }
        }
        self.needs_a_new_look();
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
        let nothing = then(|_, _, _| {});
        self.confirm_with(row.title, "", vec![], "", nothing, window, cx);
        self.starts_review(permission, row.trouble, window, cx);
    }

    fn starts_review(
        &mut self,
        permission: PermissionId,
        trouble: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(over) = &mut self.over else { return };
        let Some(its) = over.confirmation_mut() else {
            return;
        };
        its.review = Some(Review {
            permission,
            load: 0,
            asked: Asked::Loading,
        });
        its.trouble = trouble;
        let opened = its.opened;
        over.needs_a_new_look();
        self.load_permission(opened, window, cx);
        self.follow_review(window, cx);
    }

    fn load_permission(&mut self, opened: usize, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link(cx);
        let its = self.confirmation_of_review(opened);
        let Some(review) = its.and_then(|its| its.review.as_mut()) else {
            return;
        };
        let Some(link) = link else {
            review.asked = Asked::Failed;
            return self.follow_review(window, cx);
        };
        review.asked = Asked::Loading;
        review.load += 1;
        let load = review.load;
        let permission = review.permission;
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
                Ok(asked) => over.shows_question(asked),
                Err(why) => {
                    review.asked = Asked::Failed;
                    its.trouble = Some(sentence(&why));
                    shell.follow_review(window, cx);
                }
            }
        });
    }

    pub fn answer_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link(cx);
        let Some(over) = &mut self.over else { return };
        let Some(its) = over.confirmation_mut() else {
            return;
        };
        let opened = its.opened;
        let Some(review) = &its.review else {
            return;
        };
        if review.has_failed() {
            its.trouble = None;
            over.needs_a_new_look();
            return self.load_permission(opened, window, cx);
        }
        let Asked::Shown(asked) = &review.asked else {
            return;
        };
        let approval = permissions::approval(review.permission, asked);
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
                    over.shows_question(changed.now);
                }
                Err(why) => its.trouble = Some(sentence(&why)),
            }
            shell.list_focus.focus(window, cx);
            shell.follow_review(window, cx);
        });
    }

    pub fn follow_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            if matches!(review.asked, Asked::Over { .. } | Asked::Away) {
                its.trouble = row.and_then(|row| row.trouble);
                over.needs_a_new_look();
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
