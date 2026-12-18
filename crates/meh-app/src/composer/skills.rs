use crate::{
    over::{Kind, Line, NOTHING, Over},
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::{
    compose,
    skills::{Choice, Menu, given},
};
use meh_link::api::for_worker;
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    skills::{Skill, being_named},
};
use std::{
    collections::BTreeMap,
    ops::Range,
    time::{Duration, Instant},
};

const AGAIN_AFTER: Duration = Duration::from_secs(60);
const FORGOTTEN_AFTER: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub struct Skills {
    known: BTreeMap<Of, Known>,
    left: Option<Left>,
}

type Of = (DeviceId, ProfileId, ProjectId, Option<ThreadId>);
type Left = (Of, usize);

struct Known {
    asked: Instant,
    given: Vec<Skill>,
    skills: Option<Vec<Skill>>,
}

impl Shell {
    pub fn is_offering_skills(&self) -> bool {
        matches!(&self.over, Some(Over::List(list)) if matches!(list.kind, Kind::Skills))
    }

    fn whose_skills(&self, cx: &App) -> Option<Of> {
        let project = match self.at {
            At::Thread(thread) => self.hub.read(cx).index.threads.get(&thread)?.project,
            At::New(project) => project?,
            _ => return None,
        };
        Some((
            self.worker(cx)?,
            self.profile(cx)?,
            project,
            self.at.thread(),
        ))
    }

    fn being_typed(&self, cx: &App) -> Option<Left> {
        let field = self.composer.field.read(cx);
        let text = field.value();
        let (place, _) = being_named(&text, field.cursor())?;
        Some((self.whose_skills(cx)?, place.start))
    }

    fn skill_menu(&self, cx: &App) -> Option<Menu> {
        let of = self.whose_skills(cx)?;
        let field = self.composer.field.read(cx);
        let (text, cursor) = (field.value(), field.cursor());
        let known = self.composer.skills.known.get(&of);
        match known.and_then(|known| known.skills.as_ref()) {
            Some(skills) => Menu::read(&text, cursor, skills),
            None => Menu::of_given(&text, cursor, &given(&self.hub.read(cx).index, of.2)),
        }
    }

    pub fn skill_lines(&self, cx: &App) -> Vec<Line> {
        let Some(menu) = self.skill_menu(cx) else {
            return vec![];
        };
        let place = menu.place;
        let line = |choice: Choice| {
            let (place, written) = (place.clone(), choice.written);
            Line {
                detail: choice.about.clone(),
                about: choice.about,
                right: choice.from,
                ..Line::new(choice.name, move |shell, window, cx| {
                    shell.write_skill(place.clone(), &written, window, cx);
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
            chosen.is_none_or(|choice| menu.is_typed(choice))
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
            left.take_if(|left| Some(*left) != typed);
        }
        if self.is_offering_skills() && self.skill_menu(cx).is_none() {
            self.over = None;
            cx.notify();
        }
    }

    pub fn offer_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.being_typed(cx).is_some() {
            self.ask_for_skills(window, cx);
        }
        self.show_skills(window, cx);
        self.choose_a_likely_skill(cx);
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

    fn ask_for_skills(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (Some(link), Some(of)) = (self.link(cx), self.whose_skills(cx)) else {
            return;
        };
        let (worker, profile, project, thread) = of;
        let hub = self.hub.read(cx);
        let info = hub.index.workers.get(&worker);
        let is_ready = hub.cut_off().is_none()
            && info.is_some_and(|info| info.online)
            && compose::is_signed_in(&hub.index, worker, profile);
        let given = given(&hub.index, project);
        let is_fresh = |known: &Known| known.asked.elapsed() < AGAIN_AFTER && known.given == given;
        if !is_ready || self.composer.skills.known.get(&of).is_some_and(is_fresh) {
            return;
        }
        let all = &mut self.composer.skills.known;
        all.retain(|_, known| known.asked.elapsed() < FORGOTTEN_AFTER);
        let skills = all.remove(&of);
        let known = Known {
            asked: Instant::now(),
            given,
            skills: skills.and_then(|known| known.skills),
        };
        self.composer.skills.known.insert(of, known);
        let asks = for_worker::Skills {
            profile,
            project,
            thread,
        };
        let asked = link.ask_worker(worker, asks);
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, skills, window, cx| match skills {
                Ok(skills) => shell.know_skills(of, skills, window, cx),
                Err(error) => tracing::warn!(
                    "exception.message" = %error, "an agent didn't say which skills it has"
                ),
            },
        );
    }

    fn know_skills(&mut self, of: Of, skills: Vec<Skill>, window: &Window, cx: &mut Context<Self>) {
        let likely = self.likely_skill(cx);
        let picked = match &self.over {
            Some(Over::List(list)) if self.is_offering_skills() && list.chosen != likely => {
                self.lines(cx).into_iter().nth(list.chosen)
            }
            _ => None,
        };
        if let Some(known) = self.composer.skills.known.get_mut(&of) {
            known.skills = Some(skills);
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
