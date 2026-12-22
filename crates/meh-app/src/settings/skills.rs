use super::search::Search;
use crate::{
    emblem,
    groups::Grouped,
    look::{button_ground, look},
    names,
    over::{Line, then},
    rows::{Head, Row, failed, group, needs_you, section_of},
    setup::Setup,
    shell::{At, Shell},
    ui::{self, Weight, field, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    now_ms,
    sidebar::Page,
    skills::{self, Id, Listed as Skill, Newer, Origin, Repository, Source, Waits, details::Which},
};
use meh_link::{api::settings::Change, shared::Whose};
use meh_proto::skills::repository_of;
use std::{cmp::Reverse, iter};

pub const SEARCH: &str = "skills";
const CANT_BE_USED: &str = "Can't be used, since its connector doesn't say what's in it";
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
        let count = all.iter().map(|it| it.skills.len().max(1)).sum();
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
        let repositories = skills::repositories(&self.hub.read(cx).index);
        let checked = skills::last_checked(&repositories, now_ms());
        let words = iter::once("Check for updates".to_owned()).chain(checked);
        let words = words.collect::<Vec<_>>().join(". ");
        let is_checking =
            all.iter().any(|it| it.is_checking) || self.fields.checking_skills.contains(&None);
        let icon = match ui::working(is_checking, Weight::Plain, cx) {
            Some(turning) => turning,
            None => ui::icon("refresh-cw")
                .text_color(look(cx).quiet)
                .into_any_element(),
        };
        ui::icon_button_with(icon, "check-all-skills", words, &self.holes, cx)
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.check_skills(None, window, cx);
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
            let its = source.skills.iter().filter_map(|skill| {
                let also = [Some(&*source.name), group, Some(&*skill.about)];
                let score = search.score(skill.which.name(), &also)?;
                Some((score, source, Some(skill)))
            });
            found.extend(its);
            if source.skills.is_empty()
                && let Some(score) = search.score(&source.name, &[group])
            {
                found.push((score, source, None));
            }
        }
        found.sort_by_key(|(score, ..)| Reverse(*score));
        let rows = found.into_iter().take(MOST_FOUND);
        rows.map(|(_, source, skill)| match skill {
            Some(skill) => self.skill_line(skill, Some(source), cx),
            None => self.source_line(source, window, cx),
        })
        .collect()
    }

    fn source_line(&self, it: &Source, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = look(cx);
        let trouble = it.trouble.as_deref().map(sentence);
        let why = it.review.as_ref().map(|review| review.why.clone());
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
            .child(it.name.clone());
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
        if let Some(review) = &it.review {
            let button =
                self.review_button(&it.name, it.origin, review.first.clone(), is_narrow, cx);
            ends.push(button.into_any_element());
        }
        if !it.is_reading {
            let count = ui::quiet(it.how_many(), cx).flex_none().text_right();
            let count = count.min_w(px(COUNT));
            let count = count.when(it.is_any_on(), |count| count.text_color(look.text));
            ends.push(count.into_any_element());
        }
        let origin = it.origin;
        let id = SharedString::from(format!("source-{origin:?}"));
        let row = Row::new(it.name.clone()).two_lines(who, ends, true);
        let row = row.opens(
            id,
            cx.listener(move |shell, _, window, cx| shell.go(At::Skills(origin), window, cx)),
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
        origin: Origin,
        first: Option<Which>,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = first.as_ref().map(Which::key);
        let key = key.unwrap_or_else(|| format!("{origin:?}"));
        let key = SharedString::from(format!("review-{key}"));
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
            match first.clone() {
                Some(first) => shell.show_skill(first, None, window, cx),
                None => shell.go(At::Skills(origin), window, cx),
            }
        }))
    }

    fn skill_line(
        &self,
        it: &Skill,
        from: Option<&Source>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = it.which.name().to_owned();
        let row = Row::new(name.clone()).in_brief();
        let row = match from {
            Some(from) => {
                let tag = from.only_for.clone().map(|name| ui::tag(name, true, cx));
                let its = ui::quiet(from.name.clone(), cx)
                    .text_size(px(12.))
                    .font_weight(FontWeight::NORMAL);
                let its = its.min_w_0().truncate();
                let beside = div().min_w_0().flex().items_center().gap(px(6.));
                row.lead(self.emblem_of(&from.icon, emblem::IN_A_ROW, cx))
                    .beside(Some(beside.child(its).children(tag)))
            }
            None => row,
        };
        if !it.can_be_used {
            return row.detail(CANT_BE_USED).render(cx);
        }
        let key = it.which.key();
        let row = match (it.why, it.which.origin()) {
            (Some(why), Some(origin)) => {
                let first = Some(it.which.clone());
                let review = self.review_button(&name, origin, first, false, cx);
                row.detail(why.words()).loud(true).control(review)
            }
            (None, Some(origin)) if from.is_some() && it.newer.is_some() => {
                let words = it.newer.map(Newer::words).unwrap_or_default();
                let review = self.review_button(&name, origin, None, false, cx);
                row.detail(words).loud(true).control(review)
            }
            _ => {
                let id = SharedString::from(format!("skill-{key}"));
                let (named, of) = (name.clone(), it.which.clone());
                let switch = ui::switch(id, name, it.is_on, cx).on_click(cx.listener(
                    move |shell, _, _, cx| {
                        let index = &shell.hub.read(cx).index;
                        let turn = of.listed(index).and_then(|it| it.switched(index));
                        if let Some(turn) = turn {
                            shell.turn_skill(&named, turn, cx);
                        }
                    },
                ));
                row.detail(it.about.clone()).control(switch)
            }
        };
        let of = it.which.clone();
        row.opens(
            SharedString::from(format!("open-{key}")),
            cx.listener(move |shell, _, window, cx| {
                shell.show_skill(of.clone(), None, window, cx);
            }),
        )
        .render(cx)
    }

    pub(super) fn row_to_skills(&self, whose: Whose, cx: &mut Context<Self>) -> Option<AnyElement> {
        let origin = Origin::Connector(whose);
        let its = skills::source(&self.hub.read(cx).index, origin)?;
        let row = Row::new("Skills")
            .icon("book-open", cx)
            .show_some(its.review.is_some().then(|| needs_you(cx)))
            .state(its.how_many(), cx)
            .opens(
                "its-skills",
                cx.listener(move |shell, _, window, cx| shell.go(At::Skills(origin), window, cx)),
            );
        Some(group([row.render(cx)]))
    }

    pub fn render_skills_of(
        &mut self,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let index = &self.hub.read(cx).index;
        let Some(source) = skills::source(index, origin) else {
            return vec![];
        };
        let repository = match origin {
            Origin::Repository(id) => skills::repository(index, id),
            Origin::Connector(_) => None,
        };
        let tag = source.only_for.clone().map(|name| ui::tag(name, true, cx));
        let head = Head::new(source.name.clone())
            .lead(self.emblem_of(&source.icon, emblem::ON_ITS_OWN, cx))
            .beside(tag)
            .below(self.at, &cx.weak_entity(), cx);
        let mut content = match (origin, &repository) {
            (Origin::Repository(id), Some(it)) => self.above_repository(id, it, head, cx),
            (Origin::Connector(whose), _) => {
                let words = match whose {
                    Whose::Connector(_) => "Open connector",
                    Whose::Extension(_) => "Open extension",
                };
                let open = ui::button("open-its-page", words, Weight::Plain, cx).on_click(
                    cx.listener(move |shell, _, window, cx| {
                        shell.go(At::of(whose), window, cx);
                    }),
                );
                vec![head.action(open).render()]
            }
            _ => vec![head.render()],
        };
        if !source.skills.is_empty() || source.has_more {
            content.push(self.render_switches(&source, repository.as_ref(), window, cx));
        }
        content
    }

    fn above_repository(
        &self,
        id: Id,
        it: &Repository,
        head: Head,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let more = ui::more("skills", &self.spots, &self.holes, cx)
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("skills");
                shell.show_skills_menu(id, at, window, cx)
            }));
        let standing = self.render_standing(it, cx);
        let updated = it.updated(now_ms()).filter(|_| standing.is_none());
        let head = head.action(more);
        let head = match updated {
            Some(updated) => head.about(ui::quiet(updated, cx)),
            None => head,
        };
        let mut rows: Vec<_> = standing.into_iter().collect();
        if it.is_reading() {
            let row = Row::new("Skills").show(ui::busy("Reading", cx));
            rows.push(row.render(cx));
        }
        rows.push(self.group_row(Grouped::Skills(id), cx));
        vec![head.render(), group(rows)]
    }

    fn render_standing(&self, it: &Repository, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let standing = it.standing(now_ms())?;
        let row = match (&it.trouble, &it.waits) {
            (Some(_), _) => failed(standing.title, cx),
            (None, Some(_)) => Row::new(standing.title).lead(needs_you(cx)),
            (None, None) => return None,
        };
        let row = row.detail(standing.about);
        let row = match &it.waits {
            Some(waits) => Self::update_buttons(row, it, waits, cx),
            None => {
                let repository = Some(it.repository.clone());
                row.control(self.check_skills_button(repository, it.is_checking, cx))
            }
        };
        Some(row.render(cx))
    }

    fn update_buttons(row: Row, it: &Repository, waits: &Waits, cx: &mut Context<Self>) -> Row {
        let page = waits.compared.clone();
        let see = ui::button("see-changes", "See changes", Weight::Plain, cx)
            .on_click(move |_, _, cx| cx.open_url(&page));
        let (repository, to) = (it.repository.clone(), waits.newest.clone());
        let update = ui::button("update-skills", "Update", Weight::Main, cx).on_click(cx.listener(
            move |shell, _, _, cx| {
                let Some(link) = shell.link(cx) else { return };
                let asked = link.update_skills(repository.clone(), to.clone());
                shell.hub.update(cx, |hub, cx| {
                    hub.report(asked, "Couldn't update those skills", cx)
                });
            },
        ));
        row.control(see).control(update)
    }

    fn check_skills_button(
        &self,
        repository: Option<String>,
        is_checking: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_checking = is_checking || self.fields.checking_skills.contains(&repository);
        ui::button("check-skills", "Check now", Weight::Plain, cx)
            .when(is_checking, |button| button.opacity(0.5))
            .children(names::off(is_checking))
            .children(ui::working(is_checking, Weight::Plain, cx))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.check_skills(repository.clone(), window, cx)
            }))
    }

    fn check_skills(
        &mut self,
        repository: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        if !self.fields.checking_skills.insert(repository.clone()) {
            return;
        }
        cx.notify();
        let asked = link.check_skills(repository.clone());
        self.ask_either(asked, window, cx, move |shell, checked, _, cx| {
            shell.fields.checking_skills.remove(&repository);
            if let Err(why) = checked {
                shell.failed("Couldn't check for updates", &why, cx);
            }
        });
    }

    fn render_switches(
        &mut self,
        it: &Source,
        repository: Option<&Repository>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let search = self.search_for(SEARCH, "Search skills", it.skills.len(), window, cx);
        let mut rows = vec![];
        if let Some(repository) = repository.filter(|_| !search.is_on()) {
            let is_all = repository.is_all();
            let op = repository.turn_all(!is_all);
            let switch = ui::switch("all-skills", "All", is_all, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.change(op.clone(), cx)));
            let row = Row::new("All").detail("Also the ones added later");
            rows.push(row.control(switch).render(cx));
        }
        let found = it.urgent_first().into_iter();
        let found = found.filter(|skill| search.finds(skill.which.name(), &[Some(&skill.about)]));
        rows.extend(found.map(|skill| self.skill_line(skill, None, cx)));
        if rows.is_empty() {
            let words = match it.skills.is_empty() {
                true => "None that agents could use",
                false => "No skill is called that",
            };
            rows.push(Row::new(words).render(cx));
        }
        let count = ui::quiet(it.how_many(), cx).text_size(ui::CONTROL);
        let field = search.field.map(|field| div().w(px(220.)).child(field));
        let beside = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(count)
            .children(field);
        let more = it.has_more.then(|| {
            let more = ui::quiet("And more, which meh left out", cx);
            more.px(px(16.)).pt(px(10.))
        });
        section_of("Skills", beside, div().child(group(rows)).children(more))
    }

    fn show_skills_menu(
        &mut self,
        id: Id,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(it) = skills::repository(&self.hub.read(cx).index, id) else {
            return;
        };
        let (page, name, repository) = (it.page(), it.name, it.repository);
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
        let id = Id::of(&repository);
        if id.find(&self.hub.read(cx).index.state).is_none() {
            self.change(vec![Change::AddSkills { repository, group }], cx);
        }
        self.go(At::Skills(Origin::Repository(id)), window, cx);
    }
}
