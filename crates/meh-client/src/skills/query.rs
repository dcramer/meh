use super::{Menu, menu::place_being_typed};
use crate::{
    client_state::ClientState,
    link::BoxFuture,
    query::{Fresh, Gets, LiveQuery, Query, Shows, Version},
};
use meh_link::{
    api::{
        Index, SkillsThere, WantSkills, Whose,
        skills::{GetChatSkills, GetProjectSkills, GetThreadSkills, On},
    },
    client::ClientError,
};
use meh_proto::{command, id::ThreadId, thread::ThreadTarget};
use std::{ops::Range, sync::Arc};

impl Query for WantSkills {
    type Answer = SkillsThere;

    const NAME: &'static str = "WantSkills";

    fn key(&self) -> String {
        serde_json::to_string(&(&self.of, self.wait)).unwrap_or_default()
    }

    fn version(&self, index: &Index) -> Version {
        let thread = self.goes_with().and_then(|id| index.threads.get(&id));
        let goal = thread.and_then(|listed| listed.summary.goal.as_ref());
        let is_held = thread.is_some_and(|listed| listed.summary.waits_for_you.is_some());
        Version::newest_of((
            goal.map(|goal| (goal.id, goal.stuck.is_some(), goal.is_paused(), is_held)),
            &index.state,
            &index.skill_sources,
            &index.connectors,
            &index.services,
            &index.sign_ins,
        ))
    }

    fn goes_with(&self) -> Option<ThreadId> {
        match self.of {
            Whose::Thread { thread } => Some(thread),
            Whose::New { .. } => None,
        }
    }

    fn ask(
        &self,
        _: &Index,
        gets: Gets<SkillsThere>,
    ) -> BoxFuture<Result<SkillsThere, ClientError>> {
        let Self { of, wait } = self.clone();
        Box::pin(async move {
            let there = match of {
                Whose::Thread { thread } => gets.ask(GetThreadSkills { thread, wait }).await,
                Whose::New {
                    target,
                    profile,
                    on,
                } => {
                    let on = On(on);
                    match target {
                        ThreadTarget::Project(project) => {
                            let asked = GetProjectSkills {
                                project,
                                profile,
                                on,
                                wait,
                            };
                            gets.ask(asked).await
                        }
                        ThreadTarget::Chat(chat) => {
                            let asked = GetChatSkills {
                                chat,
                                profile,
                                on,
                                wait,
                            };
                            gets.ask(asked).await
                        }
                        ThreadTarget::Space(_) => Ok(SkillsThere::default()),
                    }
                }
            }?;
            if wait && there.is_looking {
                gets.lacks_something();
            }
            Ok(there)
        })
    }
}

type Naming = (Whose, usize);

#[derive(Default)]
pub struct Offers {
    naming: Option<Naming>,
    of: Option<Whose>,
    there: Arc<SkillsThere>,
    at_once: Option<LiveQuery<WantSkills>>,
    in_the_end: Option<LiveQuery<WantSkills>>,
}

impl Offers {
    pub fn follow(&mut self, board: &ClientState, naming: Option<Naming>) {
        if self.naming == naming {
            return;
        }
        self.naming = naming;
        (self.at_once, self.in_the_end) = (None, None);
        let Some((of, _)) = self.naming.clone() else {
            return;
        };
        if self.of.as_ref() != Some(&of) {
            (self.of, self.there) = (Some(of.clone()), Arc::default());
        }
        self.at_once = Some(board.shows(WantSkills { of, wait: false }));
        if let Some(there) = self.keeps_up(board) {
            self.knows(there);
        }
    }

    pub fn keeps_up(&mut self, board: &ClientState) -> Option<Arc<SkillsThere>> {
        let at_once = self.at_once.as_ref()?.now();
        let is_sure = !matches!(at_once.is(), Fresh::Coming | Fresh::Failed(_));
        if is_sure && let Some(answer) = at_once.here() {
            match answer.is_looking {
                false => self.in_the_end = None,
                true if self.in_the_end.is_none() => {
                    let (of, wait) = (self.of.clone()?, true);
                    self.in_the_end = Some(board.shows(WantSkills { of, wait }));
                }
                true => {}
            }
        }
        let is_empty = *self.there == SkillsThere::default();
        let in_the_end = self.in_the_end.as_ref().map(LiveQuery::now);
        let mut both = in_the_end.iter().chain([&at_once]);
        let sure = |shows: &&Shows<SkillsThere>| {
            shows.is() == Fresh::Now || (shows.as_of().is_some() && shows.here().is_some())
        };
        let newest = both.find(sure);
        let there = newest.or(is_empty.then_some(&at_once))?.here()?;
        (**there != *self.there).then(|| there.clone())
    }

    pub fn why_none(&self, of: &Whose) -> Option<String> {
        let is_its = self.of.as_ref() == Some(of) && *self.there == SkillsThere::default();
        let at_once = self.at_once.as_ref().filter(|_| is_its)?.now();
        match at_once {
            Shows::Not { why } => Some(why),
            _ => None,
        }
    }

    pub fn knows(&mut self, there: Arc<SkillsThere>) {
        self.there = there;
    }

    fn known(&self, of: &Whose) -> Option<&SkillsThere> {
        let is_its = self.of.as_ref() == Some(of) && *self.there != SkillsThere::default();
        is_its.then_some(&*self.there)
    }

    pub fn place(&self, of: &Whose, text: &str, cursor: usize) -> Option<Range<usize>> {
        let commands = self.known(of).map(|there| &*there.commands);
        place_being_typed(text, cursor, commands)
    }

    pub fn names_a_command(&self, of: &Whose, text: &str) -> bool {
        let named = command::split(text).map(|(name, _)| name);
        let commands = self.known(of).map_or(&[][..], |there| &there.commands);
        named.is_some_and(|name| commands.iter().any(|its| its.name == name))
    }

    pub fn menu(&self, of: &Whose, text: &str, cursor: usize) -> Option<Menu> {
        Menu::read(text, cursor, self.known(of)?)
    }
}

#[cfg(test)]
mod tests;
