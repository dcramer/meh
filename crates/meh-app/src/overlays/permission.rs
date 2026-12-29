use super::{Dialog, Overlay, ReadingTime, then};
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

impl Dialog {
    fn reviews(&mut self, opened: usize) -> Option<&mut Review> {
        self.review.as_mut().filter(|_| self.opened == opened)
    }

    fn needs_a_new_look(&mut self) {
        self.read_first = Some(ReadingTime::default());
        self.scroll.set_offset(Point::default());
    }

    fn shows_question(&mut self, asked: PermissionQuestion) {
        self.title.clone_from(&asked.question.title);
        let can_show = permissions::can_show(&asked);
        self.question = can_show.then(|| Box::new(asked.question.clone()));
        self.waits = false;
        if let Some(review) = &mut self.review {
            review.asked = Asked::Shown(Box::new(asked));
        }
        self.needs_a_new_look();
    }
}

impl Shell {
    fn dialog_of_review(&mut self, opened: usize) -> Option<&mut Dialog> {
        match &mut self.over {
            Some(Overlay::Dialog(dialog)) => dialog.reviews(opened).is_some().then_some(dialog),
            _ => None,
        }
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
        let Some(Overlay::Dialog(dialog)) = &mut self.over else {
            return;
        };
        dialog.review = Some(Review {
            permission,
            load: 0,
            asked: Asked::Loading,
        });
        dialog.trouble = row.trouble;
        dialog.needs_a_new_look();
        let opened = dialog.opened;
        self.load_permission(opened, window, cx);
        self.follow_review(window, cx);
    }

    fn load_permission(&mut self, opened: usize, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link(cx);
        let Some(dialog) = self.dialog_of_review(opened) else {
            return;
        };
        let Some(review) = dialog.review.as_mut() else {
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
            let Some(dialog) = shell.dialog_of_review(opened) else {
                return;
            };
            let Some(review) = dialog.review.as_mut() else {
                return;
            };
            if review.load != load || !matches!(review.asked, Asked::Loading) {
                return;
            }
            match answer {
                Ok(asked) => dialog.shows_question(asked),
                Err(why) => {
                    review.asked = Asked::Failed;
                    dialog.trouble = Some(sentence(&why));
                    shell.follow_review(window, cx);
                }
            }
        });
    }

    pub(super) fn answer_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link(cx);
        let Some(Overlay::Dialog(dialog)) = &mut self.over else {
            return;
        };
        let opened = dialog.opened;
        let Some(review) = &dialog.review else {
            return;
        };
        if review.has_failed() {
            dialog.trouble = None;
            dialog.needs_a_new_look();
            return self.load_permission(opened, window, cx);
        }
        let Asked::Shown(asked) = &review.asked else {
            return;
        };
        let approval = permissions::approval(review.permission, asked);
        let Some((link, approval)) = link.zip(approval) else {
            return;
        };
        dialog.waits = true;
        dialog.trouble = None;
        cx.notify();
        let asked = link.tell(approval);
        self.ask_either(asked, window, cx, move |shell, answer, window, cx| {
            let Some(dialog) = shell.dialog_of_review(opened) else {
                let why = match answer {
                    Ok(answer) => answer.changed.map(|its| its.why),
                    Err(why) => Some(why),
                };
                let Some(why) = why else {
                    return;
                };
                return shell.failed(COULDNT, &why, cx);
            };
            dialog.waits = false;
            match answer.map(|its| its.changed) {
                Ok(None) => return shell.dismiss(window, cx),
                Ok(Some(changed)) => {
                    dialog.shows_question(changed.now);
                    dialog.trouble = Some(sentence(&changed.why));
                }
                Err(why) => dialog.trouble = Some(sentence(&why)),
            }
            shell.list_focus.focus(window, cx);
            shell.follow_review(window, cx);
        });
    }

    pub fn has_to_be_read_again(&mut self) {
        if let Some(Overlay::Dialog(dialog)) = &mut self.over
            && dialog.read_first.is_some()
        {
            dialog.read_first = Some(ReadingTime::default());
        }
    }

    pub fn follow_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Dialog(dialog)) = &mut self.over else {
            return;
        };
        let (opened, waits) = (dialog.opened, dialog.waits);
        let Some(review) = dialog.review.as_mut().filter(|_| !waits) else {
            return;
        };
        let hub = self.hub.read(cx);
        let row = hub.board.permission(review.permission);
        if let Some(away) = hub.why_not_online() {
            if !review.is_over() {
                review.asked = Asked::Away;
                dialog.trouble = Some(sentence(&away));
                cx.notify();
            }
        } else if row.as_ref().is_some_and(|row| row.can_review) {
            if matches!(review.asked, Asked::Over { .. } | Asked::Away) {
                dialog.trouble = row.and_then(|row| row.trouble);
                dialog.needs_a_new_look();
                self.load_permission(opened, window, cx);
            }
        } else if row.is_some() || !review.has_ended() {
            let its = hub.board.index.permissions.get(&review.permission);
            let is_on_its_way = its
                .is_some_and(|its| its.state == PermissionState::Declined && its.says.is_empty());
            let row = row.filter(|_| !is_on_its_way);
            review.asked = Asked::Over {
                words: why_over(row.as_ref()),
                has_ended: row.is_some_and(|row| row.stage.has_ended()),
            };
            dialog.trouble = None;
            cx.notify();
        }
    }
}
