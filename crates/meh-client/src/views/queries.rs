use super::{
    is_being_tried, is_in_thread, is_still_there, needs_a_newer_gateway, page_cache::CachedPage,
};
use crate::{
    link::BoxFuture,
    query::{Gets, Query, Reads, Version, Who},
    thread_artifacts::TYPING_RESTS,
};
use meh_link::{
    api::{
        Endpoint, Index,
        views::{
            ArtifactGlances, GetArtifactGlances, GetPanels, Inside, LookAtArtifact, LookAtPage,
            LookAtPanel, LookAtSettings, Looked, OnScreen, PageOf, Panels, WaitForViews, What,
        },
    },
    client::ClientError,
};
use meh_proto::{
    extension::{PageId, SINCE_ARTIFACTS},
    id::ThreadId,
};
use serde_json::Value;

type Result<T> = std::result::Result<T, ClientError>;

impl Reads for WaitForViews {}
impl Reads for GetPanels {}
impl Reads for GetArtifactGlances {}
impl Reads for LookAtPanel {}
impl Reads for LookAtArtifact {}
impl Reads for LookAtPage {}
impl Reads for LookAtSettings {}

fn who(index: &Index, extension: &str, page: Option<PageId>, inside: Inside) -> Who {
    let Some(all) = &index.views else {
        return Who::NotYet;
    };
    let its = all
        .iter()
        .find(|its| its.extension == extension && its.page == page && its.inside == inside);
    its.map_or(Who::Nobody, |its| Who::Is(its.from.clone()))
}

fn is_typed(at: Option<&Value>) -> bool {
    at.is_some_and(|at| at.get("typed").is_some())
}

fn answered_by(looked: &Looked) -> Option<String> {
    Some(looked.from.clone()).filter(|from| !from.is_empty())
}

macro_rules! query_version {
    () => {
        Version::newest()
    };
    ($version:expr) => {
        $version
    };
}

macro_rules! looks {
    ($($request:ident: |$it:ident, $index:ident| $who:expr
        $(, version $version:expr)?
        $(, with $thread:expr)? $(, typed as $typed:expr)? $(, waits as $what:expr)?
        $(, caches $page_hash:ident)? $(, prompt $supports_prompt:ident)?
        $(, destination $supports_destination:ident)?
        $(, copy $supports_copy:ident)?
        $(, one_shot $reload:ident)?;)*) => {
        $(
            impl Query for $request {
                type Answer = Looked;

                const NAME: &'static str = <Self as Endpoint>::NAME;

                fn key(&self) -> String {
                    let key = Self {
                        $($reload: false,)?
                        ..self.clone()
                    };
                    serde_json::to_string(&key).unwrap_or_default()
                }

                fn version(&self, $index: &Index) -> Version {
                    let _ = $index;
                    query_version!($($version)?)
                }

                fn answered_by(&self, answer: &Looked) -> Option<String> {
                    answered_by(answer)
                }

                fn who_answers(&self, $index: &Index) -> Who {
                    let $it = self;
                    $who
                }

                $(fn goes_with(&self) -> Option<ThreadId> {
                    let $it = self;
                    Some($thread)
                })?

                $(fn on_screen(&self, answer: &Looked) -> Option<OnScreen> {
                    let $it = self;
                    $what.map(|what| OnScreen {
                        what,
                        as_of: answer.as_of.clone(),
                    })
                })?

                fn ask(&self, index: &Index, gets: Gets<Looked>) -> BoxFuture<Result<Looked>> {
                    let cached = match self.who_answers(index) {
                        Who::Is(from) => CachedPage::from(&from),
                        _ => CachedPage::default(),
                    };
                    let asked = Self {
                        $($page_hash: cached.hash(),)?
                        $($supports_prompt: true,)?
                        $($supports_destination: true,)?
                        $($supports_copy: true,)?
                        $($reload: gets.is_reload(),)?
                        ..self.clone()
                    };
                    let is_typed = false $(|| {
                        let $it = self;
                        $typed
                    })?;
                    let rests = is_typed && gets.had().is_none();
                    Box::pin(async move {
                        if rests {
                            tokio::time::sleep(TYPING_RESTS).await;
                        }
                        let mut looked = gets.ask(asked).await?;
                        cached.restore_files(&mut looked);
                        Ok(looked)
                    })
                }
            }
        )*
    };
}

looks! {
    LookAtPanel: |it, index| match is_being_tried(index, it.thread, &it.panel) {
        true => Who::CantSay,
        false if index.views.is_some() && !is_in_thread(index, it.thread, &it.panel) => Who::Nobody,
        false => who(index, &it.panel, None, Inside::Thread),
    },
        with it.thread, typed as is_typed(it.at.as_ref()), waits as Some(What::Panel(it.clone())),
        caches page_hash, prompt supports_prompt, copy supports_copy;
    LookAtArtifact: |it, index| who(index, &it.extension, None, Inside::Artifact),
        version Version::newest_of(needs_a_newer_gateway(index) || index.knows_extensions < SINCE_ARTIFACTS),
        waits as Some(What::Artifact(it.clone()));
    LookAtPage: |it, index| who(index, &it.extension, it.page, match it.of {
        PageOf::Project { .. } => Inside::Project,
        PageOf::Account => Inside::Account,
    }), waits as match it.of {
        PageOf::Project { .. } => Some(What::Page(LookAtPage {
            reload: false,
            ..it.clone()
        })),
        PageOf::Account => None,
    }, caches page_hash, prompt supports_prompt, destination supports_destination, copy supports_copy, one_shot reload;
    LookAtSettings: |it, index| who(index, it.extension.as_str(), None, Inside::Settings),
        copy supports_copy;
}

impl Query for GetArtifactGlances {
    type Answer = ArtifactGlances;

    const NAME: &'static str = <Self as Endpoint>::NAME;

    fn key(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    fn version(&self, index: &Index) -> Version {
        Version::newest_of(needs_a_newer_gateway(index) || index.knows_extensions < SINCE_ARTIFACTS)
    }

    fn on_screen(&self, answer: &ArtifactGlances) -> Option<OnScreen> {
        Some(OnScreen {
            what: What::ArtifactGlances(self.clone()),
            as_of: answer.as_of.clone(),
        })
    }

    fn ask(&self, _: &Index, gets: Gets<ArtifactGlances>) -> BoxFuture<Result<ArtifactGlances>> {
        let asked = self.clone();
        Box::pin(async move { gets.ask(asked).await })
    }
}

impl Query for GetPanels {
    type Answer = Panels;

    const NAME: &'static str = <Self as Endpoint>::NAME;

    fn key(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    fn version(&self, index: &Index) -> Version {
        Version::newest_of(needs_a_newer_gateway(index))
    }

    fn goes_with(&self) -> Option<ThreadId> {
        Some(self.thread)
    }

    fn on_screen(&self, answer: &Panels) -> Option<OnScreen> {
        Some(OnScreen {
            what: What::Panels(self.clone()),
            as_of: answer.as_of.clone(),
        })
    }

    fn ask(&self, index: &Index, gets: Gets<Panels>) -> BoxFuture<Result<Panels>> {
        let asked = self.clone();
        let had = gets.had().map(|had| Panels::clone(&had.answer));
        let Panels {
            mut tabs, tried, ..
        } = had.unwrap_or_default();
        let its = index.threads.get(&self.thread);
        let is_trying = its.is_some_and(|its| its.summary.trying.is_some());
        let tried = tried.filter(|_| is_trying);
        let its = tried.as_ref().map(|its| its.extension.as_str());
        tabs.retain(|tab| is_still_there(index, its, &tab.id));
        Box::pin(async move {
            let now = gets.ask(asked).await?;
            Ok(match now.is_away {
                true => Panels { tabs, tried, ..now },
                false => now,
            })
        })
    }
}
