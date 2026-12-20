mod preview;

pub use preview::{has_room_beside, render_said_in_a_row};

use crate::{
    NewThread, ShowKeys, keys, logos,
    look::look,
    over::{Kind, Line, Over, Sits, next, then},
    shell::{At, Shell},
    ui::{self, sentence},
};
use gpui_kit::{
    component::input::{Input, InputState},
    *,
};
use meh_client::{
    opening::{Opening, Screen},
    search::{Found, Is, Looking, Quoted, Typed, groups},
    sidebar::Place,
};
use meh_link::{client::ClientError, search::Results};
use meh_proto::id::ThreadId;
use std::time::Duration;

pub const ALL_BEFORE_YOU_TYPE: Pixels = px(460.);
const TYPING_RESTS: Duration = Duration::from_millis(120);

pub struct Search {
    looking: Looking,
    trouble: Option<String>,
    _asking: Task<()>,
}

impl Search {
    pub fn is_done(&self) -> bool {
        self.looking.is_done()
    }
}

impl Shell {
    pub fn search_typed(&mut self, cx: &mut Context<Self>) {
        let link = self.link(cx);
        let index = &self.hub.read(cx).index;
        let Some(Over::List(list)) = &mut self.over else {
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
        let before = list.search.take();
        let read = Typed::read(index, &typed);
        let mut looking = before.map(|search| search.looking).unwrap_or_default();
        looking.start(&typed);
        if read.no_project.is_some() {
            looking.give_up();
            list.search = Some(Search {
                looking,
                trouble: read.no_project,
                _asking: Task::ready(()),
            });
            return;
        }
        let (Some(link), Some(search)) = (link, read.search()) else {
            return;
        };
        let asking = cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(TYPING_RESTS).await;
            let opening = Opening::of(Screen::Search);
            let mut answers = opening.within(|| link.search(search));
            let mut failed = false;
            while let Some(results) = answers.news.recv().await {
                failed |= results.is_err();
                let told = shell.update(cx, |shell, cx| shell.found(results, cx));
                if told.is_err() {
                    return;
                }
            }
            match failed {
                true => opening.failed("refused"),
                false => opening.shown(),
            }
        });
        list.search = Some(Search {
            looking,
            trouble: None,
            _asking: asking,
        });
    }

    fn found(&mut self, results: Result<Results, ClientError>, cx: &mut Context<Self>) {
        let trouble = results.as_ref().err();
        let trouble = trouble.map(|error| sentence(&self.hub.read(cx).why(error)));
        let mut before = self.lines(cx);
        let Some(Over::List(list)) = &mut self.over else {
            return;
        };
        let Some(search) = &mut list.search else {
            return;
        };
        search.trouble = trouble;
        match results {
            Ok(results) => search.looking.take(results),
            Err(_) => search.looking.give_up(),
        }
        let chosen = list.chosen;
        let chosen = (chosen < before.len()).then(|| before.swap_remove(chosen));
        let lines = self.lines(cx);
        let same = |line: &Line| chosen.as_ref().is_some_and(|chosen| chosen.is_same(line));
        let chosen = lines.iter().position(same);
        if let Some(Over::List(list)) = &mut self.over {
            list.chosen = chosen.or_else(|| next(&lines, None, 1)).unwrap_or(0);
        }
        cx.notify();
    }

    fn go_to_said(
        &mut self,
        thread: ThreadId,
        said: &Quoted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go(At::Thread(thread), window, cx);
        self.page.update(cx, |page, _| {
            page.find(thread, said.seq, said.words());
        });
    }

    fn go_to_found(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        match place {
            Place::Thread(thread) => self.go(At::Thread(thread), window, cx),
            Place::Project(project) => self.go(At::New(Some(project)), window, cx),
            Place::NewThread => self.new_thread(window, cx),
            Place::NewChat => self.new_chat(window, cx),
            Place::Notifications => self.go(At::Notifications, window, cx),
            Place::AddProject => self.add_project(window, cx),
            Place::NewProject => self.new_project(window, cx),
            Place::AddComputer => self.add_computer(window, cx),
            Place::Keys => self.show_keys(window, cx),
            Place::Profile(id) => self.go(At::Profile(id), window, cx),
            Place::Connector(id) => self.go(At::Connector(id), window, cx),
            Place::Skills(id) => self.go(At::Skills(id), window, cx),
            Place::Device(id) => self.go(At::Device(id), window, cx),
            Place::Settings(page) => self.go(At::Settings(page), window, cx),
            Place::ProjectSettings(project) => self.go(At::Project(project), window, cx),
            Place::Extension(project, id) => self.go(At::Extension(project, id), window, cx),
        }
    }

    fn looking(&self) -> Option<&Search> {
        match &self.over {
            Some(Over::List(list)) => list.search.as_ref(),
            _ => None,
        }
    }

    pub fn jump_lines(&self, typed: &str, cx: &App) -> Vec<Line> {
        let index = &self.hub.read(cx).index;
        let search = self.looking();
        let nothing = Looking::default();
        let looking = search.map_or(&nothing, |search| &search.looking);
        let groups = groups(index, typed, looking, &self.pages(cx), meh_client::now_ms());
        let lines = groups.into_iter().flat_map(|group| {
            let found = group.found.into_iter();
            let found = found.map(|found| self.found_line(found, cx));
            [Line::heading(group.name)].into_iter().chain(found)
        });
        let mut lines: Vec<_> = lines.collect();
        let trouble = search.and_then(|search| search.trouble.clone());
        let note = trouble.or_else(|| looking.not_searched(index));
        lines.extend(note.map(|note| Line::note(note).sits(Sits::Below)));
        lines
    }

    fn found_line(&self, found: Found, cx: &App) -> Line {
        let place = found.place;
        let icon = match place {
            Place::Device(id) => Some(logos::device(self.hub.read(cx), id)),
            _ => found.icon,
        };
        let line = Line {
            icon,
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
                    shell.go_to_said(thread, &said, window, cx);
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
        .into_any_element()
}

fn shortcut(place: Place) -> Option<String> {
    match place {
        Place::NewThread => Some(keys::that(&NewThread)),
        Place::Keys => Some(keys::that(&ShowKeys)),
        _ => None,
    }
}
