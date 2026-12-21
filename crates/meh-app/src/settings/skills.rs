use crate::{
    groups::Grouped,
    look::{button_ground, look},
    names,
    over::{Line, then},
    rows::{Head, Row, failed, group, needs_you, section, section_with},
    settings::search::Search,
    setup::Setup,
    shell::{At, Shell},
    ui::{self, Weight, field, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    now_ms,
    sidebar::Page,
    skills::{self, Id, Repository, Skill, Waits, details::Which},
};
use meh_link::api::settings::{self, Change};
use meh_proto::skills::{Picked, repository_of};

pub const SEARCH: &str = "skills";

impl Shell {
    pub fn render_skills(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let add = ui::button("add-skills", "Add repository", Weight::Main, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_skills(window, cx)));
        let mut all = skills::repositories(&self.hub.read(cx).index);
        let checked = skills::last_checked(&all, now_ms());
        let is_checking = all.iter().any(|it| it.is_checking);
        let is_empty = all.is_empty();
        let search = self.search_page(Page::Skills, all.len(), window, cx);
        all.retain(|it| search.finds(&it.name, &[it.group.as_deref()]));
        let rows = all.into_iter().enumerate();
        let rows: Vec<_> = rows
            .map(|(at, it)| Self::render_skills_line(at, it, cx))
            .collect();
        let mut content = vec![Head::new("Skills").action(add).render()];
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
            true => Search::nothing(cx),
        });
        if !is_empty {
            let row = Row::new("Check for updates")
                .detail(checked.unwrap_or_default())
                .control(self.check_skills_button(None, is_checking, cx));
            content.push(section("Updates", [row.render(cx)]));
        }
        content
    }

    fn render_skills_line(at: usize, it: Repository, cx: &mut Context<Self>) -> Stateful<Div> {
        let (id, is_reading) = (it.id, it.is_reading());
        let row = Row::new(it.name.clone());
        let row = match &it.trouble {
            Some(trouble) => {
                let mark = ui::icon("x").text_color(look(cx).failed);
                row.lead(mark).detail(sentence(trouble))
            }
            None => {
                let updated = it.updated(now_ms()).filter(|_| it.waits.is_none());
                let all = [it.how_many()].into_iter().chain(updated);
                let about = all.filter(|said| !said.is_empty()).collect::<Vec<_>>();
                row.icon("book-open", cx).detail(about.join(". "))
            }
        };
        row.show_some(is_reading.then(|| ui::busy("Reading", cx)))
            .show_some(it.waits.map(|waits| ui::tag(waits.words(), true, cx)))
            .show_some(it.group.map(|group| ui::tag(group, true, cx)))
            .opens(
                ("skills", at),
                cx.listener(move |shell, _, window, cx| shell.go(At::Skills(id), window, cx)),
            )
            .render(cx)
    }

    pub fn render_skills_of(
        &mut self,
        id: Id,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(it) = skills::repository(&self.hub.read(cx).index, id) else {
            return vec![];
        };
        let more = ui::more("skills", &self.spots, &self.holes, cx)
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("skills");
                shell.show_skills_menu(id, at, window, cx)
            }));
        let mut rows = vec![];
        rows.extend(self.render_standing(&it, cx));
        if it.is_reading() {
            let row = Row::new("Skills").show(ui::busy("Reading", cx));
            rows.push(row.render(cx));
        }
        rows.push(self.group_row(Grouped::Skills(id), cx));
        let head = Head::new(it.name.clone())
            .below(self.at, &cx.weak_entity(), cx)
            .action(more)
            .render();
        let mut content = vec![head, group(rows)];
        if !it.skills.is_empty() {
            content.push(self.render_switches(&it, window, cx));
        }
        content
    }

    fn render_standing(&self, it: &Repository, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let standing = it.standing(now_ms())?;
        let row = match (&it.trouble, &it.waits) {
            (Some(_), _) => failed(standing.title, cx),
            (None, Some(_)) => Row::new(standing.title).lead(needs_you(cx)),
            (None, None) => Row::new(standing.title),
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
        it: &Repository,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let search = self.search_for(SEARCH, "Search skills", it.skills.len(), window, cx);
        let mut rows = vec![];
        if !search.is_on() {
            let op = it.turn_all(!it.is_all());
            let switch = ui::switch("all-skills", "All", it.is_all(), cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.change(op.clone(), cx)));
            let row = Row::new("All").detail("Also the ones added later");
            rows.push(row.control(switch).render(cx));
        }
        let found = it.skills.iter();
        let found = found.filter(|skill| search.finds(&skill.name, &[Some(&skill.about)]));
        rows.extend(found.map(|skill| Self::render_skill(it, skill, cx)));
        let rows = match rows.is_empty() {
            true => vec![Row::new("No skill is called that").render(cx)],
            false => rows,
        };
        let count = ui::quiet(it.how_many(), cx).text_size(ui::CONTROL);
        let field = search.field.map(|field| div().w(px(220.)).child(field));
        let beside = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(count)
            .children(field);
        section_with("Skills", beside, rows)
    }

    fn render_skill(it: &Repository, skill: &Skill, cx: &mut Context<Self>) -> Stateful<Div> {
        let op = it.turn(&skill.name, !skill.is_on);
        let id = SharedString::from(format!("skill-{}", skill.name));
        let switch = ui::switch(id, skill.name.clone(), skill.is_on, cx)
            .on_click(cx.listener(move |shell, _, _, cx| shell.change(op.clone(), cx)));
        let of = Which::Repository {
            id: it.id,
            repository: it.repository.clone(),
            skill: skill.name.clone(),
        };
        let open = SharedString::from(format!("open-{}", skill.name));
        Row::new(skill.name.clone())
            .detail(skill.about.clone())
            .in_brief()
            .control(switch)
            .opens(
                open,
                cx.listener(move |shell, _, window, cx| {
                    shell.show_skill(of.clone(), None, window, cx);
                }),
            )
            .render(cx)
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
            let added = Change::PickSkills {
                repository: repository.clone(),
                picked: Picked::default(),
            };
            let of = settings::Grouped::Skills(repository);
            self.change(vec![added, Change::Group { of, group }], cx);
        }
        self.go(At::Skills(id), window, cx);
    }
}
