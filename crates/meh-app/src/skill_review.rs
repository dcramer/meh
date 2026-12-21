use crate::{
    look::look,
    over::{Answer, Over, Then, Wait, then},
    shell::Shell,
    ui::{self, mono},
};
use gpui_kit::*;
use meh_client::connectors::{Skill, ToReview};
use meh_link::api::connector_skills::{SkillToReview, TurnConnectorSkill};
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
pub struct Reading(Option<SkillToReview>);

impl Reading {
    pub fn is_done(&self) -> bool {
        self.0.is_some()
    }

    pub fn render(&self, cx: &App) -> Vec<AnyElement> {
        let Some(skill) = &self.0 else {
            let busy = div().py(px(6.)).child(ui::busy("Reading", cx));
            return vec![busy.into_any_element()];
        };
        let sheet = mono(skill.sheet.trim_end().to_owned())
            .flex_none()
            .w_full()
            .mt(px(6.))
            .p(px(12.))
            .rounded(px(8.))
            .bg(look(cx).deep)
            .line_height(relative(1.5));
        let files = ToReview::files(&skill.files).into_iter();
        let files = files.map(|(path, since)| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(12.))
                .min_h(px(26.))
                .child(mono(path).flex_1().min_w_0())
                .children(since.map(|words| ui::quiet(words, cx).text_size(px(12.))))
                .into_any_element()
        });
        let first = div().flex_none().h(px(8.)).into_any_element();
        let all = [sheet.into_any_element(), first].into_iter();
        all.chain(files).collect()
    }
}

impl Shell {
    pub fn review_skill(
        &mut self,
        of: ToReview,
        once_its_on: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let (title, about) = (of.title(), of.about());
        self.confirm(title, about, "Turn on", then(|_, _, _| {}), window, cx);
        let Some(Over::Dialog(dialog)) = &mut self.over else {
            return;
        };
        let opened = dialog.opened();
        let seen: Rc<RefCell<Option<String>>> = Rc::default();
        let asked = link.ask(of.reads());
        dialog.skill = Some(Reading::default());
        if of.has_changed {
            let of = of.clone();
            let leave = then(move |shell: &mut Self, _, cx| shell.turn_skill_off(&of, cx));
            dialog.also_does("Leave it off", leave);
        }
        dialog.then = Rc::new({
            let (seen, of) = (seen.clone(), of.clone());
            move |shell, _, _, cx| {
                let sum = seen.borrow().clone();
                let (Some(sum), Some(link)) = (sum, shell.link(cx)) else {
                    return Answer::Done;
                };
                Answer::Waits(Wait {
                    on: link.ask(of.turns_on(sum)),
                    to: format!("turn on {}", of.name),
                    then: once_its_on.clone(),
                })
            }
        });
        self.ask_either(asked, window, cx, move |shell, read, window, cx| {
            let dialog = match &mut shell.over {
                Some(Over::Dialog(dialog)) if dialog.opened() == opened => dialog,
                _ => return,
            };
            match read {
                Ok(skill) => {
                    *seen.borrow_mut() = Some(skill.sum.clone());
                    dialog.skill = Some(Reading(Some(skill)));
                }
                Err(why) => {
                    shell.dismiss(window, cx);
                    shell.failed(format!("Couldn't read {}", of.name), &why, cx);
                }
            }
        });
    }

    pub fn switch_skill(&mut self, it: &Skill, cx: &mut Context<Self>) {
        if let Some(turn) = it.switched() {
            self.turn_skill(&it.is.name, turn, cx);
        }
    }

    pub fn turn_skill_off(&mut self, it: &ToReview, cx: &mut Context<Self>) {
        self.turn_skill(&it.name, it.turns_off(), cx);
    }

    fn turn_skill(&mut self, name: &str, turn: TurnConnectorSkill, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let way = if turn.agreed_to.is_some() {
            "on"
        } else {
            "off"
        };
        let failed = format!("Couldn't turn {name} {way}");
        let asked = link.ask(turn);
        self.hub
            .update(cx, |hub, cx| hub.report(asked, &failed, cx));
    }
}
