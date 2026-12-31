mod preview;

pub use preview::{has_room_beside, render_said_in_a_row};

use crate::{
    NewThread, ShowKeys, keys, logos,
    middle_click::MiddleClick as _,
    overlays::{Kind, Line, Overlay, Sits, next, then},
    shell::{At, Shell},
    theme::look,
    ui::{self, sentence},
};
use gpui_kit::{
    component::input::{Input, InputState},
    *,
};
use meh_client::{
    activity::Asked,
    link::Link,
    load_trace::{LoadTrace, Screen},
    search::{Found, Is, Looking, Typed},
    sidebar::Place,
    space_icon, spaces,
};
use meh_link::{
    api::threads::{SearchThreads, SearchTitles, ThreadsFound},
    client::ClientError,
    search::Results,
};
use meh_proto::id::DeviceId;
use std::time::Duration;

pub const ALL_BEFORE_YOU_TYPE: Pixels = px(460.);
const TYPING_RESTS: Duration = Duration::from_millis(120);

pub struct Search {
    gateway: DeviceId,
    looking: Looking,
    trouble: Option<String>,
    _asking: Vec<Task<()>>,
}

impl Search {
    pub fn is_done(&self) -> bool {
        self.looking.is_done()
    }

    pub fn says_why_not(&self) -> bool {
        self.trouble.is_some()
    }
}

impl Shell {
    pub fn search_typed(&mut self, cx: &mut Context<Self>) {
        let Some(Overlay::List(list)) = &self.over else {
            return;
        };
        let (Kind::Jump, Some(field)) = (&list.kind, &list.field) else {
            return;
        };
        let typed = field.read(cx).value();
        let known = list.search.as_ref().map(|search| search.looking.words());
        if known == Some(typed.trim()) {
            return;
        }
        self.search(cx);
    }

    pub fn search_again(&mut self, cx: &mut Context<Self>) {
        let gateway = self.link(cx).map(|link| link.paired().gateway);
        let asked = self.looking().map(|search| search.gateway);
        if asked.is_some() && asked == gateway {
            self.search(cx);
        }
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let link = self.link(cx);
        let index = &self.hub.read(cx).index;
        let Some(Overlay::List(list)) = &mut self.over else {
            return;
        };
        let (Kind::Jump, Some(field), Some(link)) = (&list.kind, &list.field, link) else {
            return;
        };
        let gateway = link.paired().gateway;
        let typed = field.read(cx).value();
        let before = list.search.take();
        let read = Typed::read(index, &typed);
        let mut looking = before.map(|search| search.looking).unwrap_or_default();
        looking.start(&typed);
        if read.no_project.is_some() {
            looking.give_up();
            list.search = Some(Search {
                gateway,
                looking,
                trouble: read.no_project,
                _asking: vec![],
            });
            return;
        }
        let (titles, said) = (read.titles(), read.search());
        if titles.is_none() && said.is_none() {
            return;
        }
        if said.is_none() {
            looking.give_up();
        }
        let titles = titles.map(|titles| Self::ask_titles(&link, titles, cx));
        let said = said.map(|said| Self::ask_what_was_said(link, said, cx));
        list.search = Some(Search {
            gateway,
            looking,
            trouble: None,
            _asking: titles.into_iter().chain(said).collect(),
        });
    }

    fn ask_titles(link: &Link, titles: SearchTitles, cx: &mut Context<Self>) -> Task<()> {
        let asked = link.ask(titles);
        cx.spawn(async move |shell, cx| {
            let answer = asked.await;
            let _ = shell.update(cx, |shell, cx| shell.found_titles(answer, cx));
        })
    }

    fn ask_what_was_said(link: Link, said: SearchThreads, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(TYPING_RESTS).await;
            let opening = LoadTrace::of(Screen::Search);
            let mut answers = opening.within(|| link.search(said));
            let mut failed = false;
            while let Some(results) = answers.news.recv().await {
                failed |= results.is_err();
                let told = shell.update(cx, |shell, cx| shell.found(results, cx));
                if told.is_err() {
                    return;
                }
            }
            let fails_as = shell.read_with(cx, |shell, cx| shell.hub.read(cx).fails_as());
            match (failed, fails_as) {
                (true, Ok(why)) => opening.failed(why),
                (true, Err(_)) => drop(opening),
                (false, _) => opening.shown(),
            }
        })
    }

    fn found_titles(&mut self, answer: Result<ThreadsFound, ClientError>, cx: &mut Context<Self>) {
        let trouble = answer.as_ref().err();
        let trouble = trouble.map(|error| sentence(&self.hub.read(cx).why(error)));
        self.finds(cx, |search| match answer {
            Ok(found) => search.looking.found_titles(found),
            Err(_) => search.trouble = trouble,
        });
    }

    fn found(&mut self, results: Result<Results, ClientError>, cx: &mut Context<Self>) {
        let trouble = results.as_ref().err();
        let trouble = trouble.map(|error| sentence(&self.hub.read(cx).why(error)));
        self.finds(cx, |search| {
            search.trouble = trouble;
            match results {
                Ok(results) => search.looking.take(results),
                Err(_) => search.looking.give_up(),
            }
        });
    }

    fn finds(&mut self, cx: &mut Context<Self>, more: impl FnOnce(&mut Search)) {
        let mut before = self.lines(cx);
        let Some(Overlay::List(list)) = &mut self.over else {
            return;
        };
        let Some(search) = &mut list.search else {
            return;
        };
        more(search);
        let chosen = list.chosen;
        let is_first = next(&before, None, 1) == Some(chosen);
        let chosen = (!is_first && chosen < before.len()).then(|| before.swap_remove(chosen));
        let lines = self.lines(cx);
        let same = |line: &Line| chosen.as_ref().is_some_and(|chosen| chosen.is_same(line));
        let chosen = lines.iter().position(same);
        if let Some(Overlay::List(list)) = &mut self.over {
            list.chosen = chosen.or_else(|| next(&lines, None, 1)).unwrap_or(0);
        }
        cx.notify();
    }

    pub fn go_to_found(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        match place {
            Place::Thread(thread) => self.go(At::Thread(thread), window, cx),
            Place::Project(project) => self.go(At::New(Some(project.into())), window, cx),
            Place::NewThread => self.new_thread(window, cx),
            Place::NewSpace => self.new_space(window, cx),
            Place::NewChat => self.new_chat(window, cx),
            Place::Notifications => self.go(At::Notifications, window, cx),
            Place::Automations => self.go(At::Automations, window, cx),
            Place::Activity => self.show_activity(Asked::default(), window, cx),
            Place::AddProject => self.add_project(window, cx),
            Place::NewProject => self.new_project(window, cx),
            Place::AddComputer => self.add_computer(window, cx),
            Place::Keys => self.show_keys(window, cx),
            Place::Profile(id) => self.go(At::Profile(id), window, cx),
            Place::Connector(id) => self.go(At::Connector(id), window, cx),
            Place::Skills(mark) => self.go(At::Skills(mark), window, cx),
            Place::Device(id) => self.go(At::Device(id), window, cx),
            Place::Settings(page) => self.go(At::Settings(page), window, cx),
            Place::ProjectSettings(project) => self.go(At::Project(project), window, cx),
            Place::Extension(project, id, page) => {
                self.go(At::Extension(project, id, page), window, cx)
            }
            Place::PageOfAccount(id, page) => self.go(At::PageOfAccount(id, page), window, cx),
            Place::Artifact(id) => self.open_artifact_from_place(id, window, cx),
        }
    }

    fn looking(&self) -> Option<&Search> {
        match &self.over {
            Some(Overlay::List(list)) => list.search.as_ref(),
            _ => None,
        }
    }

    pub fn jump_lines(&self, typed: &str, cx: &App) -> Vec<Line> {
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let can_operate = hub.may(meh_link::api::Scope::Operate);
        let can_admin = hub.may(meh_link::api::Scope::Admin);
        let search = self.looking();
        let nothing = Looking::default();
        let looking = search.map_or(&nothing, |search| &search.looking);
        let groups = meh_client::search::groups_of(
            index,
            typed,
            looking,
            &self.pages(cx),
            meh_client::now_ms(),
            |place| match place {
                Place::NewThread | Place::NewChat | Place::NewSpace | Place::NewProject => {
                    can_operate
                }
                Place::AddProject | Place::AddComputer => can_admin,
                _ => true,
            },
        );
        let space_icons = space_icon::all(&index.spaces);
        let project_icons = meh_client::project_icon::all(&index.state.projects);
        let lines = groups.into_iter().flat_map(|group| {
            let found = group.found.into_iter();
            let found = found.map(|found| self.found_line(found, &project_icons, &space_icons, cx));
            [Line::heading(group.name)].into_iter().chain(found)
        });
        let mut lines: Vec<_> = lines.collect();
        let trouble = search.and_then(|search| search.trouble.clone());
        let note = trouble.or_else(|| looking.not_searched(index));
        lines.extend(note.map(|note| Line::note(note).sits(Sits::Below)));
        lines
    }

    fn found_line(
        &self,
        found: Found,
        project_icons: &std::collections::BTreeMap<
            meh_proto::id::ProjectId,
            meh_client::project_icon::ProjectIcon,
        >,
        space_icons: &std::collections::BTreeMap<
            meh_proto::id::SpaceId,
            meh_client::space_icon::SpaceIcon,
        >,
        cx: &App,
    ) -> Line {
        let place = found.place;
        let project_icon = match place {
            Place::Project(id) | Place::ProjectSettings(id) => project_icons.get(&id).cloned(),
            _ => None,
        };
        let space_icon = match place {
            Place::Thread(thread) => {
                let index = &self.hub.read(cx).index;
                let its = spaces::of_thread(index, thread);
                its.and_then(|(id, _)| space_icons.get(&id).cloned())
            }
            _ => None,
        };
        let icon = match place {
            Place::Device(id) => Some(logos::device(self.hub.read(cx), id)),
            _ if project_icon.is_some() || space_icon.is_some() => None,
            _ => found.icon.as_deref().map(ui::known_icon),
        };
        let line = Line {
            icon,
            project_icon,
            space_icon,
            place: Some(place),
            ..Line::new(found.title, move |shell, window, cx| {
                shell.go_to_found(place, window, cx);
            })
        };
        let its = match found.is {
            Is::Elsewhere { kind } => {
                let right = shortcut(place).unwrap_or(kind);
                return Line { right, ..line };
            }
            Is::Thread(its) => its,
        };
        let line = Line {
            mark: Some(its.mark),
            right: its.within,
            age: its.age,
            is_over: its.is_archived,
            said: its.said.clone(),
            ..line
        };
        match (place, its.said) {
            (Place::Thread(thread), Some(said)) => Line {
                then: Some(then(move |shell, window, cx| {
                    shell.go_and_find(thread, said.seq, said.words(), window, cx);
                })),
                ..line
            },
            _ => line,
        }
    }
}

pub fn render_field(field: &Entity<InputState>, cx: &App) -> AnyElement {
    let icon = ui::icon("search").size(px(15.));
    let icon = icon.text_color(look(cx).quiet);
    div()
        .flex()
        .items_center()
        .pl(px(5.))
        .child(icon)
        .child(Input::new(field).appearance(false))
        .pastes_into(field)
        .into_any_element()
}

fn shortcut(place: Place) -> Option<String> {
    match place {
        Place::NewThread => Some(keys::that(&NewThread)),
        Place::Keys => Some(keys::that(&ShowKeys)),
        _ => None,
    }
}
