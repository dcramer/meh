use crate::{
    over::{Kind, Line, NOTHING, Over, Tail, then},
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::{
    connectors::ToReview,
    skills::{Choice, Menu, Offers, details::Which},
};
use meh_link::api::{SkillsThere, WantSkills, Whose};
use meh_proto::skills::being_named;
use std::ops::Range;

#[derive(Default)]
pub struct Skills {
    offers: Offers,
    left: Option<Left>,
}

type Left = (Whose, usize);

impl Shell {
    pub fn is_offering_skills(&self) -> bool {
        matches!(&self.over, Some(Over::List(list)) if matches!(list.kind, Kind::Skills))
    }

    fn whose_skills(&self) -> Option<Whose> {
        match self.at {
            At::Thread(thread) => Some(Whose::Thread { thread }),
            At::New(project) => self.composer.start.whose_skills(project?),
            _ => None,
        }
    }

    fn being_typed(&self, cx: &App) -> Option<Left> {
        let field = self.composer.field.read(cx);
        let text = field.value();
        let (place, _) = being_named(&text, field.cursor())?;
        Some((self.whose_skills()?, place.start))
    }

    fn skill_menu(&self, cx: &App) -> Option<Menu> {
        let field = self.composer.field.read(cx);
        let offers = &self.composer.skills.offers;
        offers.menu(&self.whose_skills()?, &field.value(), field.cursor())
    }

    pub fn skill_lines(&self, cx: &App) -> Vec<Line> {
        let Some(menu) = self.skill_menu(cx) else {
            return vec![];
        };
        let place = menu.place;
        let some_are_off = menu.choices.iter().any(|choice| choice.off.is_some());
        let index = &self.hub.read(cx).index;
        let line = |choice: Choice| {
            let (place, written) = (place.clone(), choice.written);
            let off = choice.off.map(|off| ToReview::of(index, &off));
            let tail = off.as_ref().map(|off| match off.has_changed {
                true => Tail::HasChanged,
                false => Tail::TurnsOn,
            });
            let write = then(move |shell: &mut Self, window, cx| {
                shell.write_skill(place.clone(), &written, window, cx);
            });
            Line {
                detail: choice.about.clone(),
                about: choice.about,
                quiet_start: choice.from.len(),
                tail: tail.or(some_are_off.then_some(Tail::Room)),
                ..Line::new(choice.name, move |shell, window, cx| match &off {
                    Some(off) => {
                        let of = Which::Connector(off.clone());
                        shell.show_skill(of, Some(write.clone()), window, cx);
                    }
                    None => write(shell, window, cx),
                })
            }
        };
        menu.choices.into_iter().map(line).collect()
    }

    fn write_skill(
        &mut self,
        place: Range<usize>,
        written: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.skills.left = self.being_typed(cx);
        self.composer.field.update(cx, |field, cx| {
            field.set_selected_range(place, cx);
            field.replace(written.to_owned(), window, cx);
        });
    }

    pub fn is_enter_for_sending(&self, cx: &App) -> bool {
        let Some(Over::List(list)) = self.over.as_ref().filter(|_| self.is_offering_skills())
        else {
            return false;
        };
        self.skill_menu(cx).is_none_or(|menu| {
            let chosen = menu.choices.get(list.chosen);
            chosen.is_none_or(|choice| choice.is_typed)
        })
    }

    pub fn leave_skills(&mut self, cx: &App) {
        if self.is_offering_skills() {
            self.composer.skills.left = self.being_typed(cx);
        }
    }

    pub fn close_skills(&mut self, cx: &mut Context<Self>) {
        if self.is_offering_skills() {
            self.leave_skills(cx);
            self.over = None;
            cx.notify();
        }
    }

    pub fn follow_what_you_type(&mut self, cx: &mut Context<Self>) {
        if self.composer.skills.left.is_some() {
            let typed = self.being_typed(cx);
            let left = &mut self.composer.skills.left;
            left.take_if(|left| Some(&*left) != typed.as_ref());
        }
        if self.is_offering_skills() && self.skill_menu(cx).is_none() {
            self.over = None;
            cx.notify();
        }
    }

    pub fn offer_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let naming = self.being_typed(cx);
        let as_of = self.hub.read(cx).skills_as_of();
        if let Some(want) = self.composer.skills.offers.follow(naming, as_of) {
            self.ask_for_skills(want, window, cx);
        }
        self.show_skills(window, cx);
        self.choose_a_likely_skill(cx);
    }

    pub fn keep_up_with_skills(&mut self, window: &Window, cx: &mut Context<Self>) {
        let as_of = self.hub.read(cx).skills_as_of();
        if let Some(want) = self.composer.skills.offers.keep_up(as_of) {
            self.ask_for_skills(want, window, cx);
        }
    }

    fn likely_skill(&self, cx: &App) -> usize {
        let menu = self.skill_menu(cx);
        menu.and_then(|menu| menu.likely()).unwrap_or(NOTHING)
    }

    fn choose_a_likely_skill(&mut self, cx: &App) {
        if self.is_offering_skills() {
            self.choose(self.likely_skill(cx));
        }
    }

    fn show_skills(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.follow_what_you_type(cx);
        let is_typing = self.composer.field.focus_handle(cx).is_focused(window);
        let may_open = self.over.is_none()
            && self.setup.is_none()
            && self.composer.skills.left.is_none()
            && is_typing;
        if may_open && self.skill_menu(cx).is_some() {
            self.put_over(Kind::Skills, None);
            cx.notify();
        }
    }

    fn ask_for_skills(&mut self, want: WantSkills, window: &Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else {
            return;
        };
        let asked = link.skills_there(want.clone());
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, there, window, cx| match there {
                Ok(there) => shell.know_skills(want, there, window, cx),
            Err(error) => {
                shell.composer.skills.offers.fail(&want);
                tracing::warn!(
                    "exception.message" = %error, "the gateway didn't say which skills there are"
                );
            }
            },
        );
    }

    fn know_skills(
        &mut self,
        asked: WantSkills,
        there: SkillsThere,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let likely = self.likely_skill(cx);
        let picked = match &self.over {
            Some(Over::List(list)) if self.is_offering_skills() && list.chosen != likely => {
                self.lines(cx).into_iter().nth(list.chosen)
            }
            _ => None,
        };
        if let Some(rest) = self.composer.skills.offers.hear(asked, there) {
            self.ask_for_skills(rest, window, cx);
        }
        self.show_skills(window, cx);
        self.choose_a_likely_skill(cx);
        if let Some(picked) = picked.filter(|_| self.is_offering_skills()) {
            let is_it = |line: &Line| line.title == picked.title && line.right == picked.right;
            if let Some(at) = self.lines(cx).iter().position(is_it) {
                self.choose(at);
            }
        }
    }
}
