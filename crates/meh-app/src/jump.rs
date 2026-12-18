use crate::{
    logos,
    opening::{Opening, Screen},
    over::{Kind, Line, Over, Quote, Sits, next},
    shell::{At, Shell},
    ui::sentence,
};
use gpui_kit::{App, Context, Task, Window};
use meh_client::{
    search::{Looking, Said, Typed},
    sidebar::{self, Place, State},
};
use meh_link::{client::ClientError, search::Results};
use meh_proto::id::ThreadId;
use std::time::Duration;

const TYPING_RESTS: Duration = Duration::from_millis(120);
const MOST_TITLES: usize = 8;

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
            let mut answers = opening.within(|| link.search(&search));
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

    fn go_to_said(&mut self, said: &Said, window: &mut Window, cx: &mut Context<Self>) {
        self.go(At::Thread(said.thread), window, cx);
        if let Some(page) = &self.page {
            page.update(cx, |page, _| page.find(said.thread, said.seq, said.words()));
        }
    }

    fn said_lines(&self, titles: &[ThreadId], cx: &App) -> Vec<Line> {
        let Some(Over::List(list)) = &self.over else {
            return vec![];
        };
        let Some(search) = &list.search else {
            return vec![];
        };
        let index = &self.hub.read(cx).index;
        let mut lines: Vec<_> = search
            .looking
            .said(index, titles, meh_client::now_ms())
            .into_iter()
            .map(|said| Line {
                mark: Some(said.mark),
                right: said.about.clone(),
                quote: Some(Quote {
                    line: said.line.clone(),
                    found: said.found.clone(),
                }),
                ..Line::new(said.title.clone(), move |shell, window, cx| {
                    shell.go_to_said(&said, window, cx);
                })
            })
            .collect();
        if !lines.is_empty() {
            lines.insert(0, Line::heading("In your threads"));
        }
        let note = search.trouble.clone();
        let note = note.or_else(|| search.looking.not_searched(index));
        lines.extend(note.map(|note| Line::note(note).sits(Sits::Below)));
        lines
    }

    pub fn jump_lines(&self, typed: &str, cx: &App) -> Vec<Line> {
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let mut found = sidebar::jump(index, typed, meh_client::now_ms());
        if Typed::read(index, typed).search().is_some() {
            found.truncate(MOST_TITLES);
        }
        let threads = found.iter().filter_map(|found| match found.place {
            Place::Thread(thread) => Some(thread),
            _ => None,
        });
        let threads: Vec<_> = threads.collect();
        let titles = found.into_iter().map(|found| {
            let place = found.place;
            let mark = match place {
                Place::Thread(thread) => index.threads.get(&thread).map(|listed| {
                    let summary = &listed.summary;
                    (State::of(summary), State::is_working(summary))
                }),
                _ => None,
            };
            let icon = match place {
                Place::Thread(_) => None,
                Place::Project(_) => Some("folder"),
                Place::NewThread => Some("square-pen"),
                Place::Archived => Some("archive"),
                Place::AddProject => Some("folder-plus"),
                Place::AddComputer => Some("server"),
                Place::Keys => Some("keyboard"),
                Place::Connector(_) => Some("plug"),
                Place::Device(id) => Some(logos::device(hub, id)),
                Place::Settings(_) | Place::Profile(_) | Place::ProjectSettings(_) => {
                    Some("settings")
                }
            };
            Line {
                icon,
                mark,
                detail: found.detail,
                ..Line::new(found.title, move |shell, window, cx| match place {
                    Place::Thread(thread) => shell.go(At::Thread(thread), window, cx),
                    Place::Project(project) => shell.go(At::New(Some(project)), window, cx),
                    Place::NewThread => shell.new_thread(window, cx),
                    Place::Archived => shell.go(At::Archived, window, cx),
                    Place::AddProject => shell.add_project(window, cx),
                    Place::AddComputer => shell.add_computer(window, cx),
                    Place::Keys => shell.show_keys(window, cx),
                    Place::Profile(id) => shell.go(At::Profile(id), window, cx),
                    Place::Connector(id) => shell.go(At::Connector(id), window, cx),
                    Place::Device(id) => shell.go(At::Device(id), window, cx),
                    Place::Settings(page) => shell.go(At::Settings(page), window, cx),
                    Place::ProjectSettings(project) => shell.go(At::Project(project), window, cx),
                })
            }
        });
        titles.chain(self.said_lines(&threads, cx)).collect()
    }
}
