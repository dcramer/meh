use crate::{
    emblem::{self, emblem},
    groups::Grouped,
    look::{button_ground, look},
    rows::{Head, Row, failed, group, needs_you, section, section_of},
    settings::{
        connectors::{ADD_CONNECTOR, fit::name_and_host},
        habitat::HabitatOf,
    },
    shell::{At, Shell},
    ui::{self, Weight, mono},
};
use gpui_kit::*;
use meh_client::{
    known::Is,
    project_page::{
        From, Icon, LeadsTo, NO_INSTRUCTIONS, SetupFailed, Shared, WITHOUT_INSTRUCTIONS, not_added,
        own_connectors, setup_failed, shared_connectors, shared_skills, sign_in_problems,
    },
    prompts::{NEW_SKILL, WRITE_INSTRUCTIONS, fix_setup},
    skills::details::Which,
};
use meh_link::{
    api::{
        guide::ProjectGuide,
        settings::{Change, SetupPart},
    },
    shared::{Setup, Whose, Within},
};
use meh_proto::id::ProjectId;
use std::sync::Arc;

pub const ITS_SKILLS: &str = "a project's skills";
pub const ITS_CONNECTORS: &str = "a project's connectors";
const IN_A_THREAD: &str = "in-a-thread";
const LEAST_NAME: f32 = 118.;
const MOST_NAME: f32 = 220.;
const UNDER: Pixels = px(32.);

struct Read {
    guide: Option<Arc<ProjectGuide>>,
    is: Is,
    as_of: Option<String>,
}

impl Shell {
    pub fn render_project(
        &mut self,
        id: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(project) = self.hub.read(cx).index.state.projects.get(&id).cloned() else {
            return vec![];
        };
        let from = self.where_from(id, &project, cx);
        let from = if project.remote.is_some() {
            mono(from).text_color(look(cx).quiet).into_any_element()
        } else {
            ui::quiet(from, cx)
                .text_size(ui::CONTROL)
                .into_any_element()
        };
        let more = ui::more("project", &self.spots, &self.holes, cx)
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("project");
                shell.show_project_menu(id, at, window, cx)
            }));
        let group = self.group_select(Grouped::Project(id), "No group", cx);
        let head = Head::new(project.name)
            .below(self.at, &cx.weak_entity(), cx)
            .about(from)
            .action(group)
            .action(more);
        let seen = self.hub.read(cx).board.project_guide(id);
        let read = Read {
            as_of: seen.as_of(),
            guide: seen.answer,
            is: seen.is,
        };
        let mut page = vec![head.render()];
        page.extend(self.problems_of_project(id, cx));
        page.push(self.instructions_of(id, &read, window, cx));
        page.push(self.skills_of(id, &read, window, cx));
        page.push(self.connectors_of(id, window, cx));
        if !project.is_folder {
            page.push(self.environment_of(id, &project.setup, window, cx));
        }
        page.extend(self.render_folders_of(id, cx));
        page
    }

    fn problems_of_project(&self, id: ProjectId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let setup = setup_failed(index, id);
        let signs_in = sign_in_problems(index, id);
        let setup = setup.map(|its| self.setup_problem(id, its, cx));
        let signs_in = signs_in.into_iter().map(|(it, words)| {
            let button = self.sign_in_button(it, "Sign in", false, cx);
            Row::new(words)
                .lead(needs_you(cx))
                .control(button)
                .render(cx)
        });
        let rows: Vec<_> = setup.into_iter().chain(signs_in).collect();
        (!rows.is_empty()).then(|| group(rows))
    }

    fn setup_problem(
        &self,
        id: ProjectId,
        its: SetupFailed,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let threads = &self.hub.read(cx).index.threads;
        let title = its.said_in.and_then(|(thread, _)| threads.get(&thread));
        let title = title.map(|listed| listed.summary.title.clone());
        let words = fix_setup(&its.script, title.as_deref());
        let see = its.said_in.map(|(thread, seq)| {
            ui::button("see-output", "See output", Weight::Plain, cx).on_click(cx.listener(
                move |shell, _, window, cx| shell.go_and_find(thread, seq, vec![], window, cx),
            ))
        });
        let fix = self.in_a_thread(id, "Fix in a thread", words, cx);
        let buttons = div().flex().gap(px(8.)).children(see).child(fix);
        failed("The setup script failed", cx)
            .detail(its.on)
            .control(buttons)
            .render(cx)
    }

    fn in_a_thread(
        &self,
        project: ProjectId,
        label: &'static str,
        words: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, words) = (format!("{IN_A_THREAD}-{label}"), words.into());
        ui::button(SharedString::from(id), label, Weight::Plain, cx).on_click(
            cx.listener(move |shell, _, window, cx| {
                shell.begin_thread(project, &words, window, cx)
            }),
        )
    }

    fn instructions_of(
        &self,
        id: ProjectId,
        read: &Read,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = "Instructions";
        let Some(guide) = &read.guide else {
            return section_of(title, div(), self.not_read(&read.is, cx));
        };
        if guide.instructions.is_empty() {
            let write = self.in_a_thread(id, "Write in a thread", WRITE_INSTRUCTIONS, cx);
            let row = Row::new(NO_INSTRUCTIONS).detail(WITHOUT_INSTRUCTIONS);
            return section(title, [row.control(write).render(cx)]);
        }
        let its = guide.instructions.iter();
        let width = width_of_names(its.clone().map(|it| &*it.path), window);
        let rows = its.map(|it| {
            let of = Which::Project {
                project: id,
                sum: guide.sum.clone(),
                path: it.path.clone(),
                name: it.path.clone(),
            };
            self.line_of_guide(of, it.headings.join(", "), width, cx)
        });
        let rows = group(rows.collect::<Vec<_>>());
        let as_of = read.as_of.clone().map(|as_of| ui::quiet(as_of, cx));
        section_of(title, div().children(as_of), rows)
    }

    fn not_read(&self, is: &Is, cx: &App) -> AnyElement {
        match self.hub.read(cx).why_not(is) {
            None => ui::busy("Reading", cx),
            Some(why) => ui::quiet(why, cx).text_size(ui::CONTROL).into_any_element(),
        }
    }

    fn line_of_guide(
        &self,
        of: Which,
        about: String,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = SharedString::from(of.name().to_owned());
        let id = SharedString::from(format!("read-{name}"));
        let parts = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .text_size(ui::CONTROL)
            .child(
                div()
                    .flex_none()
                    .w(width)
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.clone()),
            )
            .child(ui::quiet(about.clone(), cx).flex_1().min_w_0().truncate());
        let row = Row::new(name).in_a_line(parts);
        let row = row.opens(
            id,
            cx.listener(move |shell, _, window, cx| {
                shell.show_skill(of.clone(), None, window, cx);
            }),
        );
        row.render(cx).aria_description(about)
    }

    fn skills_of(
        &mut self,
        id: ProjectId,
        read: &Read,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let own = read.guide.as_ref().map_or(&[][..], |guide| &guide.skills);
        let words = "Search its skills";
        let search = self.search_for(ITS_SKILLS, words, own.len(), window, cx);
        let found = own.iter();
        let found = found.filter(|it| search.finds(&it.name, &[Some(&*it.about)]));
        let found: Vec<_> = found.collect();
        let width = width_of_names(found.iter().map(|it| &*it.name), window);
        let sum = read.guide.as_ref().map_or("", |guide| &guide.sum);
        let rows = found.into_iter().map(|it| {
            let of = Which::Project {
                project: id,
                sum: sum.to_owned(),
                path: it.path.clone(),
                name: it.name.clone(),
            };
            self.line_of_guide(of, it.about.clone(), width, cx)
        });
        let mut rows: Vec<_> = rows.collect();
        let shared = shared_skills(&self.hub.read(cx).index, id);
        if !search.is_on() {
            rows.extend(self.shared_rows("shared-skills", shared, None, cx));
        }
        let add = self.in_a_thread(id, "New skill", NEW_SKILL, cx);
        if read.guide.is_none() {
            let content = div().flex().flex_col().gap(px(12.));
            let content = content.child(self.not_read(&read.is, cx));
            let shared = (!rows.is_empty()).then(|| group(rows));
            return section_of("Skills", add, content.children(shared));
        }
        let none = "This project has no skills.";
        section_of(
            "Skills",
            add,
            with_search(search.field, rows, search.typed.is_empty(), none, cx),
        )
    }

    fn connectors_of(
        &mut self,
        id: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let index = &self.hub.read(cx).index;
        let (mut own, shared) = (own_connectors(index, id), shared_connectors(index, id));
        let offers = self.shown_connectors(cx).found;
        let mut offers = not_added(offers, id);
        let (count, words) = (own.len() + offers.len(), "Search its connectors");
        let search = self.search_for(ITS_CONNECTORS, words, count, window, cx);
        own.retain(|it| search.finds(&it.name, &[Some(it.leads_to.as_str())]));
        offers.retain(|(it, _)| search.finds(&it.is.name, &[]));
        let own = own.into_iter();
        let own = own.map(|it| self.connector_line_of_a_project(it, id, window, cx));
        let mut rows: Vec<_> = own.collect();
        for (offer, file) in offers {
            rows.push(self.offer_line_of_a_project(offer, file, window, cx));
        }
        if !search.is_on() {
            rows.extend(self.shared_rows("shared-connectors", shared, Some(id), cx));
        }
        let add = ui::button("add-connector", ADD_CONNECTOR, Weight::Plain, cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.go(At::AddConnector(id), window, cx)),
        );
        let none = "Its agents have no connectors.";
        section_of(
            "Connectors",
            add,
            with_search(search.field, rows, search.typed.is_empty(), none, cx),
        )
    }

    fn shared_rows(
        &self,
        key: &'static str,
        shared: Shared,
        turns_off_in: Option<ProjectId>,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        if shared.all.is_empty() {
            return vec![];
        }
        let is_open = self.fields.unfolded.contains(key);
        let turn = cx.listener(move |shell, _, _, cx| {
            let unfolded = &mut shell.fields.unfolded;
            if !unfolded.remove(key) {
                unfolded.insert(key);
            }
            cx.notify();
        });
        let row = Row::new(shared.title).icon("layers", cx).in_brief();
        let row = row.detail(shared.about).unfolds(key, is_open, turn);
        let all = shared.all.into_iter().filter(|_| is_open).enumerate();
        let all = all.map(|(at, from)| self.shared_row((key, at), from, turns_off_in, cx));
        let all: Vec<_> = all.collect();
        [row.render(cx)].into_iter().chain(all).collect()
    }

    fn shared_row(
        &self,
        key: (&'static str, usize),
        from: From,
        turns_off_in: Option<ProjectId>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let icon = match &from.icon {
            Icon::Of(name) => emblem::tile(name, emblem::IN_A_ROW, cx),
            Icon::Extension(name) => emblem::tile(name, emblem::IN_A_ROW, cx),
            Icon::Site(site) => {
                let icon = self.hub.read(cx).icon(site.as_ref());
                emblem(icon, emblem::IN_A_ROW, cx)
            }
        };
        let words = name_and_host(from.name.clone().into(), None, from.about, cx);
        let who = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(UNDER)
            .child(icon)
            .child(words);
        let kept_in = ui::quiet(from.kept_in, cx).flex_none().into_any_element();
        let switch = match from.leads_to {
            LeadsTo::Whose(whose) => turns_off_in.map(|project| {
                let within = Within::Project(project);
                self.switch_within(whose, within, from.name.clone(), true, cx)
            }),
            LeadsTo::Skills(_) => None,
        };
        let ends = [kept_in].into_iter();
        let ends = ends.chain(switch.map(IntoElement::into_any_element));
        let to = match from.leads_to {
            LeadsTo::Skills(id) => At::Skills(id),
            LeadsTo::Whose(Whose::Connector(id)) => At::Connector(id),
            LeadsTo::Whose(Whose::Extension(id)) => At::ExtensionSettings(id),
        };
        let go = cx.listener(move |shell, _, window, cx| shell.go(to, window, cx));
        let row = Row::new(from.name).two_lines(who, ends.collect(), true);
        row.opens(key, go).render(cx)
    }

    fn environment_of(
        &mut self,
        id: ProjectId,
        setup: &Setup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let set = move |part: fn(Option<String>) -> SetupPart| {
            move |shell: &mut Self, value: String, cx: &mut Context<Self>| {
                let part = part((!value.is_empty()).then_some(value));
                shell.change(Change::SetUpWorktrees { project: id, part }, cx);
            }
        };
        let script = self.saved_field(
            "script",
            setup.script.as_deref().unwrap_or(""),
            "scripts/setup.sh",
            set(SetupPart::Script),
            window,
            cx,
        );
        let cleanup = self.saved_field(
            "cleanup",
            setup.cleanup.as_deref().unwrap_or(""),
            "docker compose down",
            set(SetupPart::Cleanup),
            window,
            cx,
        );
        let scripts = [
            ("Setup script", "When a thread starts", "script", script),
            (
                "Cleanup script",
                "Before a thread's files are deleted",
                "cleanup",
                cleanup,
            ),
        ];
        let mut rows = vec![self.habitat_row(HabitatOf::Project(id), cx)];
        rows.extend(scripts.map(|(name, detail, key, input)| {
            let row = Row::new(name).detail(detail);
            self.field_row(row, Some(key), input, true, window, cx)
                .render(cx)
        }));
        section("Environment", rows)
    }
}

fn width_of_names<'a>(names: impl Iterator<Item = &'a str>, window: &Window) -> Pixels {
    let widths = names.map(|name| ui::width_of(name, ui::CONTROL, FontWeight::SEMIBOLD, window));
    px(widths.fold(LEAST_NAME, f32::max).min(MOST_NAME).ceil())
}

fn with_search(
    field: Option<AnyElement>,
    rows: Vec<Stateful<Div>>,
    shows_all: bool,
    none: &'static str,
    cx: &App,
) -> Div {
    let list = match rows.is_empty() {
        true if shows_all => ui::quiet(none, cx)
            .text_size(ui::CONTROL)
            .into_any_element(),
        true => ui::nothing_found(cx),
        false => group(rows),
    };
    let content = div().flex().flex_col().gap(px(12.));
    content.children(field).child(list)
}
