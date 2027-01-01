use crate::{
    overlays::{Kind, Line, NOTHING, Overlay, Tail, then},
    shell::{At, Shell},
    ui,
};
use gpui_kit::*;
use meh_client::tabs::Pane;
use meh_client::{
    artifact_mentions::{self, MentionContext, MentionMenu},
    skills::{Choice, Menu, Offers, Usage, details::Which},
};
use meh_link::api::{SkillsThere, Whose};
use meh_proto::skills::{being_named, short};
use std::{ops::Range, sync::Arc};

#[derive(Default)]
pub struct Skills {
    offers: Offers,
    left: Option<Left>,
    left_mention: Option<usize>,
}

type Left = (Whose, usize);

impl Skills {
    pub fn forget(&mut self) {
        (self.left, self.left_mention) = (None, None);
    }
}

impl Shell {
    pub fn is_offering_skills(&self) -> bool {
        matches!(
            &self.over,
            Some(Overlay::List(list)) if matches!(list.kind, Kind::Skills | Kind::Mentions)
        )
    }

    pub fn is_offering_skills_in(&self, pane: Pane) -> bool {
        self.composing() == pane && self.is_offering_skills()
    }

    fn is_offering_only_skills(&self, pane: Pane) -> bool {
        self.composing() == pane
            && matches!(&self.over, Some(Overlay::List(list)) if matches!(list.kind, Kind::Skills))
    }

    fn is_offering_mentions(&self, pane: Pane) -> bool {
        self.composing() == pane
            && matches!(&self.over, Some(Overlay::List(list)) if matches!(list.kind, Kind::Mentions))
    }

    fn mention_context(&self, pane: Pane) -> Option<MentionContext> {
        match self.at_in(pane) {
            At::Thread(thread) => Some(MentionContext::Thread(thread)),
            At::New(Some(target)) => Some(MentionContext::Target(target)),
            _ => None,
        }
    }

    fn mention_menu(&self, pane: Pane, cx: &App) -> Option<MentionMenu> {
        let context = self.mention_context(pane)?;
        let field = self.composer_in(pane).field().read(cx);
        let index = &self.hub.read(cx).index;
        artifact_mentions::menu(index, context, &field.value(), field.cursor())
    }

    pub fn mention_lines(&self, pane: Pane, cx: &App) -> Vec<Line> {
        let Some(menu) = self.mention_menu(pane, cx) else {
            return vec![];
        };
        let place = menu.place;
        menu.choices
            .into_iter()
            .map(|choice| {
                let place = place.clone();
                let written = choice.written;
                Line {
                    icon: Some(ui::known_icon(&choice.icon)),
                    right: choice.scope_label,
                    ..Line::new(choice.name, move |shell, window, cx| {
                        shell.write_mention(pane, place.clone(), &written, window, cx);
                    })
                }
            })
            .collect()
    }

    fn write_mention(
        &mut self,
        pane: Pane,
        place: Range<usize>,
        written: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer_in_mut(pane).skills.left_mention = None;
        self.composer_in(pane).field().update(cx, |field, cx| {
            field.set_selected_range(place, cx);
            field.replace(written.to_owned(), window, cx);
        });
        self.over = None;
        cx.notify();
    }

    fn whose_skills(&self, pane: Pane) -> Option<Whose> {
        match self.at_in(pane) {
            At::Thread(thread) => Some(Whose::Thread { thread }),
            At::New(project) => self.composer_in(pane).start.whose_skills(project?),
            _ => None,
        }
    }

    fn being_typed(&self, pane: Pane, cx: &App) -> Option<Left> {
        let field = self.composer_in(pane).field().read(cx);
        let text = field.value();
        let of = self.whose_skills(pane)?;
        let offers = &self.composer_in(pane).skills.offers;
        let place = offers.place(&of, &text, field.cursor())?;
        Some((of, place.start))
    }

    fn skill_menu(&self, pane: Pane, cx: &App) -> Option<Menu> {
        let field = self.composer_in(pane).field().read(cx);
        let offers = &self.composer_in(pane).skills.offers;
        offers.menu(&self.whose_skills(pane)?, &field.value(), field.cursor())
    }

    pub fn why_no_skills(&self, pane: Pane, cx: &App) -> Option<String> {
        let of = self.whose_skills(pane)?;
        let field = self.composer_in(pane).field().read(cx);
        being_named(&field.value(), field.cursor())?;
        self.composer_in(pane).skills.offers.why_none(&of)
    }

    pub fn names_a_command(&self, pane: Pane, text: &str) -> bool {
        let of = self.whose_skills(pane);
        of.is_some_and(|of| {
            self.composer_in(pane)
                .skills
                .offers
                .names_a_command(&of, text)
        })
    }

    pub fn command_usage(&self, pane: Pane, cx: &App) -> Option<(Usage, Vec<String>)> {
        let menu = self.skill_menu(pane, cx)?;
        let column = menu.column();
        Some((menu.usage?, column))
    }

    fn has_a_skill_menu(&self, pane: Pane, cx: &App) -> bool {
        self.skill_menu(pane, cx).is_some() || self.why_no_skills(pane, cx).is_some()
    }

    pub fn skill_lines(&self, pane: Pane, cx: &App) -> Vec<Line> {
        let Some(menu) = self.skill_menu(pane, cx) else {
            return vec![];
        };
        let column = menu.column();
        let place = menu.place;
        let some_are_off = menu.choices.iter().any(|choice| choice.off.is_some());
        let line = |choice: Choice| {
            let (place, written) = (place.clone(), choice.written);
            let tail = choice.off.as_ref().map(|off| match off.was_on {
                true => Tail::WasOn,
                false => Tail::TurnsOn,
            });
            let off = choice.off.map(|off| Which::Shared {
                name: short(&off.name).to_owned(),
                from: off.from,
                id: off.id,
            });
            let write = then(move |shell: &mut Self, window, cx| {
                shell.write_skill(pane, place.clone(), &written, window, cx);
            });
            Line {
                detail: choice.about.clone(),
                about: choice.about,
                quiet_start: choice.from.len(),
                column: column.clone(),
                tail: tail.or(some_are_off.then_some(Tail::Room)),
                ..Line::new(choice.name, move |shell, window, cx| match &off {
                    Some(off) => {
                        shell.show_skill(off.clone(), Some(write.clone()), window, cx);
                    }
                    None => write(shell, window, cx),
                })
            }
        };
        menu.choices.into_iter().map(line).collect()
    }

    fn write_skill(
        &mut self,
        pane: Pane,
        place: Range<usize>,
        written: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = self.being_typed(pane, cx);
        self.composer_in_mut(pane).skills.left = typed;
        self.composer_in(pane).field().update(cx, |field, cx| {
            field.set_selected_range(place, cx);
            field.replace(written.to_owned(), window, cx);
        });
    }

    pub fn is_enter_for_sending(&self, pane: Pane, cx: &App) -> bool {
        if self.is_offering_mentions(pane) {
            return false;
        }
        let Some(Overlay::List(list)) = self
            .over
            .as_ref()
            .filter(|_| self.is_offering_only_skills(pane))
        else {
            return false;
        };
        self.skill_menu(pane, cx).is_none_or(|menu| {
            let chosen = menu.choices.get(list.chosen);
            chosen.is_none_or(|choice| choice.is_typed)
        })
    }

    pub fn leave_skills(&mut self, pane: Pane, cx: &App) {
        if self.is_offering_only_skills(pane) {
            let typed = self.being_typed(pane, cx);
            self.composer_in_mut(pane).skills.left = typed;
        } else if self.is_offering_mentions(pane) {
            let field = self.composer_in(pane).field().read(cx);
            let active = artifact_mentions::active_range(&field.value(), field.cursor())
                .map(|(range, _)| range.start);
            self.composer_in_mut(pane).skills.left_mention = active;
        }
    }

    pub fn close_skills(&mut self, cx: &mut Context<Self>) {
        if self.is_offering_skills() {
            self.leave_skills(self.composing(), cx);
            self.over = None;
            cx.notify();
        }
    }

    pub fn follow_what_you_type(&mut self, pane: Pane, cx: &mut Context<Self>) {
        if self.composer_in(pane).skills.left.is_some() {
            let typed = self.being_typed(pane, cx);
            let left = &mut self.composer_in_mut(pane).skills.left;
            left.take_if(|left| Some(&*left) != typed.as_ref());
        }
        if self.composer_in(pane).skills.left_mention.is_some() {
            let field = self.composer_in(pane).field().read(cx);
            let active = artifact_mentions::active_range(&field.value(), field.cursor())
                .map(|(range, _)| range.start);
            let left = &mut self.composer_in_mut(pane).skills.left_mention;
            left.take_if(|left| Some(*left) != active);
        }
        if (self.is_offering_only_skills(pane) && !self.has_a_skill_menu(pane, cx))
            || (self.is_offering_mentions(pane) && self.mention_menu(pane, cx).is_none())
        {
            self.over = None;
            cx.notify();
        }
    }

    pub fn offer_skills(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let naming = self.being_typed(pane, cx);
        let hub = self.hub.clone();
        let composer = self.composer_in_mut(pane);
        composer.skills.offers.follow(&hub.read(cx).board, naming);
        self.show_skills(pane, window, cx);
        self.choose_a_likely_skill(pane, cx);
    }

    pub fn keep_up_with_skills(&mut self, pane: Pane, window: &Window, cx: &mut Context<Self>) {
        let hub = self.hub.clone();
        let offers = &mut self.composer_in_mut(pane).skills.offers;
        if let Some(there) = offers.keeps_up(&hub.read(cx).board) {
            self.know_skills(pane, there, window, cx);
        } else if self.why_no_skills(pane, cx).is_some() != self.says_why_no_skills(pane, cx) {
            self.show_skills(pane, window, cx);
        }
    }

    fn says_why_no_skills(&self, pane: Pane, cx: &App) -> bool {
        self.is_offering_only_skills(pane) && self.skill_menu(pane, cx).is_none()
    }

    fn likely_skill(&self, pane: Pane, cx: &App) -> usize {
        let menu = self.skill_menu(pane, cx);
        menu.and_then(|menu| menu.likely()).unwrap_or(NOTHING)
    }

    fn choose_a_likely_skill(&mut self, pane: Pane, cx: &mut Context<Self>) {
        if self.is_offering_only_skills(pane) {
            self.choose(self.likely_skill(pane, cx));
        } else if self.is_offering_mentions(pane) {
            self.choose(0);
        }
    }

    fn show_skills(&mut self, pane: Pane, window: &Window, cx: &mut Context<Self>) {
        self.follow_what_you_type(pane, cx);
        let is_typing = self.composer_in(pane).is_focused(window, cx);
        let may_open = self.over.is_none() && self.setup.is_none() && is_typing;
        if may_open
            && self.composer_in(pane).skills.left.is_none()
            && self.has_a_skill_menu(pane, cx)
        {
            self.opener = None;
            self.put_over(Kind::Skills, None);
            cx.notify();
        } else if may_open
            && self.composer_in(pane).skills.left_mention.is_none()
            && self.mention_menu(pane, cx).is_some()
        {
            self.opener = None;
            self.put_over(Kind::Mentions, None);
            cx.notify();
        }
    }

    fn know_skills(
        &mut self,
        pane: Pane,
        there: Arc<SkillsThere>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let likely = self.likely_skill(pane, cx);
        let picked = match &self.over {
            Some(Overlay::List(list))
                if self.is_offering_only_skills(pane) && list.chosen != likely =>
            {
                self.lines(cx).into_iter().nth(list.chosen)
            }
            _ => None,
        };
        self.composer_in_mut(pane).skills.offers.knows(there);
        self.show_skills(pane, window, cx);
        self.choose_a_likely_skill(pane, cx);
        if let Some(picked) = picked.filter(|_| self.is_offering_only_skills(pane)) {
            let is_it = |line: &Line| line.title == picked.title && line.right == picked.right;
            if let Some(at) = self.lines(cx).iter().position(is_it) {
                self.choose(at);
            }
        }
    }
}
