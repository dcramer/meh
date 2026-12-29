mod dictation;
mod keys;
mod meter;

pub use dictation::Talk;
pub use keys::TalkKey;

use crate::{app_state::hub, shell::Shell};
use gpui_kit::*;
use meh_client::{
    drafts::Of,
    speech::{Listener, Models, Vocabulary, used, why_not},
};
use meh_desktop::{
    prefs::Folder,
    speech::{Helper, program},
};
use meh_proto::speech::{Heard, Order, Trouble};
use meter::Meter;
use std::{path::PathBuf, time::Duration};
use tokio::{runtime::Handle, sync::mpsc::unbounded_channel, task::JoinSet};

const RESTS_AFTER: Duration = Duration::from_secs(5 * 60);

pub enum Download {
    Getting {
        percent: u8,
        _gets: JoinSet<()>,
        _shows: Task<()>,
    },
    Failed(String),
}

struct Runs {
    listener: Listener,
    helper: Helper,
    _hears: Task<()>,
}

struct ActiveTalker {
    shell: WeakEntity<Shell>,
    draft: Of,
    generation: u64,
}

pub struct Speech {
    program: Option<PathBuf>,
    models: Models,
    there: Vec<Listener>,
    download: Option<Download>,
    runs: Option<Runs>,
    talker: Option<ActiveTalker>,
    rests: Task<()>,
    meter: Entity<Meter>,
    network: Handle,
}

pub enum SpeechEvent {
    SoFar(String),
    Text(String),
    Failed(Trouble),
}

impl EventEmitter<SpeechEvent> for Speech {}

impl Speech {
    pub fn new(folder: &Folder, network: Handle, cx: &mut Context<Self>) -> Self {
        let models = Models::new(&folder.0);
        Self {
            program: program(),
            there: vec![],
            models,
            download: None,
            runs: None,
            talker: None,
            rests: Task::ready(()),
            meter: cx.new(|_| Meter::default()),
            network,
        }
    }

    pub fn is_here(&self) -> bool {
        self.program.is_some()
    }

    pub fn has(&self, listener: Listener) -> bool {
        self.there.contains(&listener)
    }

    pub fn download(&self) -> Option<&Download> {
        self.download.as_ref()
    }

    pub fn used(&self, cx: &App) -> Option<Listener> {
        self.program.as_ref()?;
        used(hub(cx).read(cx).prefs.speech, &self.there)
    }

    pub fn start(&mut self, wanted: Option<Listener>, cx: &mut Context<Self>) {
        if self.program.is_none() {
            return;
        }
        if let Err(error) = self.models.remove_unused(wanted) {
            meh_telemetry::report!(error, "couldn't remove a speech model");
        }
        self.there = there(&self.models);
        self.get(wanted, cx);
    }

    pub fn choose(&mut self, wanted: Option<Listener>, cx: &mut Context<Self>) {
        hub(cx).update(cx, |hub, cx| {
            hub.remember(cx, |prefs| prefs.speech = wanted);
        });
        if wanted.is_none() {
            self.runs = None;
        }
        self.get(wanted, cx);
        cx.notify();
    }

    fn get(&mut self, wanted: Option<Listener>, cx: &mut Context<Self>) {
        self.download = None;
        let Some(listener) = wanted.filter(|wanted| !self.there.contains(wanted)) else {
            return;
        };
        let (tells, mut told) = unbounded_channel();
        let models = self.models.clone();
        let mut gets = JoinSet::new();
        gets.spawn_on(
            async move {
                let percents = tells.clone();
                let got = models.download(listener, move |percent| {
                    let _ = percents.send(Ok(percent));
                });
                if let Err(error) = got.await {
                    meh_telemetry::report!(error, "couldn't get a speech model");
                    let _ = tells.send(Err(why_not(&error)));
                }
            },
            &self.network,
        );
        let shows = cx.spawn(async move |speech, cx| {
            while let Some(news) = told.recv().await {
                let _ = speech.update(cx, |speech, cx| {
                    match (news, &mut speech.download) {
                        (Ok(now), Some(Download::Getting { percent, .. })) => *percent = now,
                        (Err(why), download) => *download = Some(Download::Failed(why)),
                        _ => {}
                    }
                    cx.notify();
                });
            }
            let _ = speech.update(cx, |speech, cx| {
                speech.there = there(&speech.models);
                if speech.there.contains(&listener) {
                    speech.download = None;
                }
                cx.notify();
            });
        });
        self.download = Some(Download::Getting {
            percent: 0,
            _gets: gets,
            _shows: shows,
        });
    }

    fn listen(
        &mut self,
        talker: WeakEntity<Shell>,
        draft: Of,
        generation: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(listener), Some(program)) = (self.used(cx), self.program.clone()) else {
            return false;
        };
        self.runs.take_if(|runs| runs.listener != listener);
        self.rests = Task::ready(());
        self.talker = Some(ActiveTalker {
            shell: talker,
            draft,
            generation,
        });
        self.meter.update(cx, |meter, _| meter.clear());
        let runs = self.runs.get_or_insert_with(|| {
            let model = self.models.path(listener);
            let (helper, mut heard) = Helper::start(&self.network, program, model);
            let hears = cx.spawn(async move |speech, cx| {
                while let Some(heard) = heard.recv().await {
                    if speech
                        .update(cx, |speech, cx| speech.hear(heard, cx))
                        .is_err()
                    {
                        return;
                    }
                }
            });
            Runs {
                listener,
                helper,
                _hears: hears,
            }
        });
        let words = your_words(cx).hints();
        if !words.is_empty() {
            runs.helper.tell(Order::Hints(words));
        }
        runs.helper.tell(Order::Start);
        true
    }

    fn is_taken(&self) -> bool {
        self.talker
            .as_ref()
            .is_some_and(|it| it.shell.is_upgradable())
    }

    pub fn is_talking_in(&self, of: &Of, generation: u64) -> bool {
        self.talker.as_ref().is_some_and(|it| {
            it.shell.is_upgradable() && &it.draft == of && it.generation == generation
        })
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn set_talker_for_test(
        &mut self,
        shell: WeakEntity<Shell>,
        draft: Of,
        generation: u64,
    ) {
        self.talker = Some(ActiveTalker {
            shell,
            draft,
            generation,
        });
    }

    fn stop(&self) {
        if let Some(runs) = &self.runs {
            runs.helper.tell(Order::Stop);
        }
    }

    fn give_up(&mut self) {
        (self.runs, self.talker) = (None, None);
    }

    fn hear(&mut self, heard: Heard, cx: &mut Context<Self>) {
        if self.talker.is_some() && !self.is_taken() {
            return self.give_up();
        }
        match heard {
            Heard::Ready { .. } => {}
            Heard::Level(level) => self.meter.update(cx, |meter, cx| meter.show(level, cx)),
            Heard::SoFar(said) => cx.emit(SpeechEvent::SoFar(said)),
            Heard::Text(said) => {
                self.talker = None;
                self.rest_later(cx);
                cx.emit(SpeechEvent::Text(said));
            }
            Heard::Failed(trouble) => {
                self.give_up();
                cx.emit(SpeechEvent::Failed(trouble));
            }
        }
    }

    fn rest_later(&mut self, cx: &mut Context<Self>) {
        self.rests = cx.spawn(async move |speech, cx| {
            cx.background_executor().timer(RESTS_AFTER).await;
            let _ = speech.update(cx, |speech, _| speech.runs = None);
        });
    }
}

fn your_words(cx: &App) -> Vocabulary {
    Vocabulary::of(&hub(cx).read(cx).index.state)
}

fn there(models: &Models) -> Vec<Listener> {
    let all = Listener::ON_A_COMPUTER.into_iter();
    all.filter(|listener| models.has(*listener)).collect()
}
