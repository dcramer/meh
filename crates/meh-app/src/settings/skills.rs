use super::search::Search;
use crate::{
    emblem,
    groups::Grouped,
    look::{button_ground, look},
    names,
    over::{Line, then},
    rows::{Head, Row, failed, group, needs_you},
    setup::Setup,
    shell::{At, Shell},
    switch_list::SwitchList,
    ui::{self, Weight, field, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    now_ms,
    picker::Choice,
    sidebar::Page,
    skills::{self, Chosen, Source, details::Which, says},
    words::count,
};
use meh_link::{
    api::{
        settings::Change,
        skill_sources::{SetSource, SkillIsNow, SourceSkill},
        skills::CheckSkills,
    },
    shared::{SkillsFrom, SourceMark, Whose},
};
use meh_proto::skills::repository_of;
use std::{cmp::Reverse, iter};

pub const SEARCH: &str = "skills";
const MOST_FOUND: usize = 100;
const NARROW: f32 = 420.;
const COUNT: f32 = 64.;

impl Shell {
    pub fn render_skills(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let all = skills::sources(&self.hub.read(cx).index);
        let is_empty = all.is_empty();
        let add = ui::button("add-skills", "Add repository", Weight::Main, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_skills(window, cx)));
        let mut head = Head::new("Skills");
        if !is_empty {
            head = head.action(self.check_all_button(&all, cx));
        }
        let count = all.iter().map(|it| it.is.skills.len().max(1)).sum();
        let search = self.search_page(Page::Skills, count, window, cx);
        let rows = match search.is_on() {
            true => self.skills_found(&all, &search, window, cx),
            false => {
                let all = all.iter();
                all.map(|it| self.source_line(it, window, cx)).collect()
            }
        };
        let mut content = vec![head.action(add).render()];
        content.extend(search.field);
        content.push(match rows.is_empty() {
            false => group(rows),
            true if is_empty => {
                let words = "Give every agent the same skills, on all your devices. Add a \
                             repository, then pick the ones you want.";
                ui::quiet(words, cx)
                    .text_size(ui::CONTROL)
                    .into_any_element()
            }
            true => ui::nothing_found(cx),
        });
        content
    }

    fn check_all_button(&self, all: &[Source], cx: &mut Context<Self>) -> Stateful<Div> {
        let checked = skills::last_checked(all, now_ms());
        let words = iter::once("Check for updates".to_owned()).chain(checked);
        let words = words.collect::<Vec<_>>().join(". ");
        let is_checking = all.iter().any(|it| it.is_checking) || self.is_checking_skills(&None, cx);
        let icon = match ui::working(is_checking, Weight::Plain, cx) {
            Some(turning) => turning,
            None => ui::icon("refresh-cw")
                .text_color(look(cx).quiet)
                .into_any_element(),
        };
        ui::icon_button_with(icon, "check-all-skills", words, &self.holes, cx)
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.does(CheckSkills { repository: None }, cx);
            }))
    }

    fn skills_found(
        &self,
        all: &[Source],
        search: &Search,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let mut found = vec![];
        for source in all {
            let group = source.only_for.as_deref();
            let its = source.is.skills.iter().filter_map(|skill| {
                let also = [Some(&*source.is.name), group, Some(&*skill.about)];
                let score = search.score(&skill.name, &also)?;
                Some((score, source, Some(skill)))
            });
            found.extend(its);
            if source.is.skills.is_empty()
                && let Some(score) = search.score(&source.is.name, &[group])
            {
                found.push((score, source, None));
            }
        }
        found.sort_by_key(|(score, ..)| Reverse(*score));
        let rows = found.into_iter().take(MOST_FOUND);
        rows.map(|(_, source, skill)| match skill {
            Some(skill) => self.skill_line(source, skill, true, cx),
            None => self.source_line(source, window, cx),
        })
        .collect()
    }

    fn source_line(&self, it: &Source, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = look(cx);
        let trouble = it.trouble.as_deref().map(sentence);
        let why = it.why();
        let is_loud = trouble.is_some() || why.is_some();
        let about = why.or_else(|| trouble.clone());
        let about = SharedString::from(about.unwrap_or_else(|| it.names()));
        let mark = trouble.filter(|its| **its == *about).map(|_| {
            let mark = ui::icon("x").size(px(13.));
            mark.text_color(look.failed)
        });
        let line = || div().min_w_0().line_height(px(18.)).truncate();
        let name = line()
            .text_size(ui::CONTROL)
            .font_weight(FontWeight::SEMIBOLD)
            .child(it.is.name.clone());
        let tag = it.only_for.clone().map(|name| ui::tag(name, true, cx));
        let named = div().flex().items_center().gap(px(6.)).child(name);
        let detail = line()
            .text_size(px(12.))
            .text_color(if is_loud { look.text } else { look.quiet })
            .child(about.clone());
        let detail = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .children(mark)
            .child(detail);
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(named.children(tag))
            .when(!about.is_empty(), |words| words.child(detail));
        let who = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(self.emblem_of(&it.icon, emblem::IN_A_ROW, cx))
            .child(words);
        let is_narrow = self.room_on_a_page(window) < NARROW;
        let mut ends = vec![];
        if it.is_reading {
            ends.push(ui::busy("Reading", cx));
        }
        if let Some(first) = it.first() {
            let button = self.review_button(&it.is.name, first, is_narrow, cx);
            ends.push(button.into_any_element());
        }
        if !it.is_reading {
            let count = ui::quiet(it.how_many(), cx).flex_none().text_right();
            let count = count.min_w(px(COUNT));
            let count = count.when(it.is.how_many_on() > 0, |count| count.text_color(look.text));
            ends.push(count.into_any_element());
        }
        let mark = it.source_mark();
        let id = SharedString::from(format!("source-{}", it.is.from));
        let row = Row::new(it.is.name.clone()).two_lines(who, ends, true);
        let row = row.opens(
            id,
            cx.listener(move |shell, _, window, cx| shell.go(At::Skills(mark), window, cx)),
        );
        let described = [it.how_many(), about.to_string()].join(". ");
        let row = row.render(cx).aria_description(described);
        match about.is_empty() {
            true => row,
            false => row.tooltip(ui::tip(about, &self.holes)),
        }
    }

    fn review_button(
        &self,
        name: &str,
        first: Which,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = SharedString::from(format!("review-{}", first.key()));
        let named = format!("Review {name}");
        let button = match is_narrow {
            true => ui::icon_button_with(needs_you(cx), key, named, &self.holes, cx)
                .bg(button_ground(&look(cx))),
            false => ui::button_named(key, named, "Review", Weight::Plain, cx)
                .flex_row_reverse()
                .gap(px(7.))
                .child(needs_you(cx)),
        };
        button.on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.show_skill(first.clone(), None, window, cx);
        }))
    }

    fn skill_line(
        &self,
        source: &Source,
        it: &SourceSkill,
        says_from: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = Row::new(it.name.clone()).in_brief();
        let row = match says_from {
            true => {
                let tag = source.only_for.clone().map(|name| ui::tag(name, true, cx));
                let its = ui::quiet(source.is.name.clone(), cx)
                    .text_size(px(12.))
                    .font_weight(FontWeight::NORMAL);
                let its = its.min_w_0().truncate();
                let beside = div().min_w_0().flex().items_center().gap(px(6.));
                row.lead(self.emblem_of(&source.icon, emblem::IN_A_ROW, cx))
                    .beside(Some(beside.child(its).children(tag)))
            }
            false => row,
        };
        let row = row.detail(says(it).unwrap_or_else(|| it.about.clone()));
        if it.is == SkillIsNow::CantBeUsed && it.review.is_none() {
            return row.render(cx);
        }
        let of = source.which(&it.id);
        let key = of.key();
        let row = match it.review.is_some() {
            true => {
                let review = self.review_button(&it.name, of.clone(), false, cx);
                row.loud(true).control(review)
            }
            false => row.control(self.switch_of_skill(source, it, cx)),
        };
        row.opens(
            SharedString::from(format!("open-{key}")),
            cx.listener(move |shell, _, window, cx| {
                shell.show_skill(of.clone(), None, window, cx);
            }),
        )
        .render(cx)
    }

    fn switch_of_skill(
        &self,
        source: &Source,
        it: &SourceSkill,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_on = matches!(it.is, SkillIsNow::On | SkillIsNow::Coming);
        let id = SharedString::from(format!("skill-{}:{}", source.is.from, it.id));
        let (name, turn) = (it.name.clone(), source.turns(&it.id, !is_on));
        ui::switch(id, it.name.clone(), is_on, cx).on_click(cx.listener(move |shell, _, _, cx| {
            cx.stop_propagation();
            if let Some(turn) = turn.clone() {
                shell.turn_skill(&name, turn, cx);
            }
        }))
    }

    pub(super) fn row_to_skills(
        &self,
        whose: Whose,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let from = SkillsFrom::Connector(whose);
        let its = skills::source(&self.hub.read(cx).index, &from)?;
        let mark = its.source_mark();
        let row = Row::new("Skills")
            .icon("book-open", cx)
            .show_some(its.is.review.is_some().then(|| needs_you(cx)))
            .state(its.how_many(), cx)
            .opens(
                "its-skills",
                cx.listener(move |shell, _, window, cx| shell.go(At::Skills(mark), window, cx)),
            );
        Some(row.render(cx))
    }

    pub fn render_skills_of(
        &mut self,
        mark: SourceMark,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(it) = skills::marked(&self.hub.read(cx).index, mark) else {
            return vec![];
        };
        let tag = it.only_for.clone().map(|name| ui::tag(name, true, cx));
        let head = Head::new(it.is.name.clone())
            .lead(self.emblem_of(&it.icon, emblem::ON_ITS_OWN, cx))
            .beside(tag)
            .below(self.at, &cx.weak_entity(), cx)
            .action(self.action_of_source(&it, cx));
        let checked = it.checked(now_ms()).filter(|_| it.trouble.is_none());
        let head = match checked {
            Some(checked) => head.about(ui::quiet(checked, cx)),
            None => head,
        };
        let mut rows: Vec<_> = self.trouble_of_source(&it, cx).into_iter().collect();
        rows.extend(self.row_to_approve_all(&it, cx));
        if it.is_reading {
            let row = Row::new("Skills").show(ui::busy("Reading", cx));
            rows.push(row.render(cx));
        }
        if it.repository().is_some() {
            rows.push(self.group_row(Grouped::Skills(mark), cx));
        }
        rows.push(self.trust_row(&it, cx));
        let mut content = vec![head.render(), group(rows)];
        if !it.is.skills.is_empty() || it.is.has_more {
            content.push(self.render_switches(&it, window, cx));
        }
        content
    }

    fn action_of_source(&self, it: &Source, cx: &mut Context<Self>) -> Stateful<Div> {
        match it.is.from {
            SkillsFrom::Repository(_) => {
                let mark = it.source_mark();
                ui::more("skills", &self.spots, &self.holes, cx)
                    .bg(button_ground(&look(cx)))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        let at = shell.spots.menu("skills");
                        shell.show_skills_menu(mark, at, window, cx)
                    }))
            }
            SkillsFrom::Connector(whose) => {
                let words = match whose {
                    Whose::Connector(_) => "Open connector",
                    Whose::Extension(_) => "Open extension",
                };
                ui::button("open-its-page", words, Weight::Plain, cx).on_click(cx.listener(
                    move |shell, _, window, cx| {
                        shell.go(At::of(whose), window, cx);
                    },
                ))
            }
        }
    }

    fn trouble_of_source(&self, it: &Source, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let trouble = it.trouble.as_deref().map(sentence)?;
        let repository = it.repository().map(str::to_owned);
        let row = failed(trouble, cx).detail(it.checked(now_ms()).unwrap_or_default());
        let check = self.check_skills_button(repository, it.is_checking, cx);
        Some(row.control(check).render(cx))
    }

    fn row_to_approve_all(&self, it: &Source, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let waits = it.waits();
        if waits.len() < 2 {
            return None;
        }
        let names: Vec<_> = waits.iter().map(|skill| &*skill.name).collect();
        let approves = it.approves_all();
        let approve = ui::button("approve-all-skills", "Approve all", Weight::Main, cx);
        let approve = approve.on_click(cx.listener(move |shell, _, _, cx| {
            shell.does(approves.clone(), cx);
        }));
        let row = Row::new(format!("{} to review", count(waits.len() as u64, "skill")));
        let row = row.lead(needs_you(cx)).detail(names.join(", "));
        Some(row.control(approve).render(cx))
    }

    fn trust_row(&self, it: &Source, cx: &mut Context<Self>) -> Stateful<Div> {
        const NAME: &str = "Approve new versions automatically";
        let turn = SetSource {
            from: it.is.from.clone(),
            is_trusted: Some(!it.is.is_trusted),
            takes_all: None,
            yes: [].into(),
            off: [].into(),
        };
        let switch = ui::switch("trust-skills", NAME, it.is.is_trusted, cx)
            .on_click(cx.listener(move |shell, _, _, cx| shell.does(turn.clone(), cx)));
        Row::new(NAME)
            .beside(Some(ui::tag("Unsafe", false, cx)))
            .control(switch)
            .render(cx)
    }

    fn check_skills_button(
        &self,
        repository: Option<String>,
        is_checking: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_checking = is_checking || self.is_checking_skills(&repository, cx);
        ui::button("check-skills", "Check now", Weight::Plain, cx)
            .when(is_checking, |button| button.opacity(0.5))
            .children(names::off(is_checking))
            .children(ui::working(is_checking, Weight::Plain, cx))
            .on_click(cx.listener(move |shell, _, _, cx| {
                let repository = repository.clone();
                shell.does(CheckSkills { repository }, cx);
            }))
    }

    fn is_checking_skills(&self, repository: &Option<String>, cx: &App) -> bool {
        self.is_doing(|its: &CheckSkills| its.repository == *repository, cx)
    }

    fn render_switches(
        &mut self,
        it: &Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let total = it.is.skills.len();
        let search = self.search_for(SEARCH, "Search skills", total, window, cx);
        let found = it.is.skills.iter();
        let found = found.filter(|skill| search.finds(&skill.name, &[Some(&skill.about)]));
        let rows = found.map(|skill| self.skill_line(it, skill, false, cx));
        let rows = rows.collect();
        let empty = match it.is.skills.is_empty() {
            true => "None that agents could use",
            false => "No skill is called that",
        };
        let more = it.is.has_more.then(|| {
            let more = ui::quiet("And more, which meh left out", cx);
            more.px(px(16.)).pt(px(10.)).into_any_element()
        });
        SwitchList::new("Skills", it.is.how_many_on(), total)
            .picker(self.pick_skills(it, cx))
            .search(search.field)
            .rows(rows)
            .empty(empty)
            .footer(more)
            .render(cx)
    }

    fn pick_skills(&self, it: &Source, cx: &mut Context<Self>) -> Stateful<Div> {
        let now = Choice::Skills(Chosen::of(&it.is));
        let words = now.words(&self.hub.read(cx).index);
        let then = |shell: &mut Self, from, to, _: &mut Window, cx: &mut Context<Self>| {
            let (Choice::Skills(was), Choice::Skills(now)) = (from, to) else {
                return;
            };
            if let Some(sets) = now.sets(&was) {
                shell.does(sets, cx);
            }
        };
        self.select_from("which-skills", "Turned on", words, now, then, cx)
    }

    fn show_skills_menu(
        &mut self,
        mark: SourceMark,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(it) = skills::marked(&self.hub.read(cx).index, mark) else {
            return;
        };
        let (Some(page), Some(repository)) = (it.page(), it.repository().map(str::to_owned)) else {
            return;
        };
        let name = it.is.name;
        let open = Line::new("Open on GitHub", move |_, _, cx| cx.open_url(&page));
        let remove = Line {
            danger: true,
            ..Line::new("Remove…", move |shell, window, cx| {
                let repository = repository.clone();
                shell.confirm_removal(
                    format!("Remove {name}?"),
                    "New threads won't have its skills, on any of your devices.",
                    vec![],
                    "Remove repository",
                    then(move |shell, window, cx| {
                        let repository = repository.clone();
                        shell.change(Change::RemoveSkills { repository }, cx);
                        shell.leave_removed(Page::Skills, window, cx);
                    }),
                    window,
                    cx,
                );
            })
        };
        self.show_menu(at, vec![open, remove], window, cx);
    }

    fn add_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let setup = Setup::skills(window, cx);
        setup.field.update(cx, |field, cx| field.focus(window, cx));
        (self.setup, self.over) = (Some(setup), None);
        cx.notify();
    }

    pub fn render_add_skills(
        &self,
        setup: &Setup,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let is_ready = !setup.field.read(cx).value().trim().is_empty();
        let mut content = vec![field("Repository on GitHub", &setup.field, cx)];
        content.extend(self.group_of_new(cx));
        let add = self.next_button("Add", is_ready, cx);
        content.push(self.foot(None, vec![add], cx));
        ("Add skills".into(), content)
    }

    pub fn skills_next(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        if typed.is_empty() {
            return;
        }
        let Some(repository) = repository_of(typed) else {
            setup.trouble = Some("That isn't a repository on GitHub.".into());
            return cx.notify();
        };
        let group = setup.group.take();
        self.close_setup(window, cx);
        let mark = SkillsFrom::Repository(repository.clone()).as_mark();
        if !self
            .hub
            .read(cx)
            .index
            .state
            .skills
            .contains_key(&repository)
        {
            self.change(vec![Change::AddSkills { repository, group }], cx);
        }
        self.go(At::Skills(mark), window, cx);
    }
}
