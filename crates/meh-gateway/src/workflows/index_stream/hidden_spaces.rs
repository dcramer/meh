use meh_link::api::{Index, Listed, News};
use meh_proto::{id::ThreadId, living_artifact::LivingArtifactScope};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct HiddenSpaces(BTreeSet<ThreadId>);

impl HiddenSpaces {
    pub fn remove_from(&mut self, index: &mut Index) {
        let spaces = std::mem::take(&mut index.spaces);
        self.0.extend(spaces.values().map(|its| its.thread_id));
        let threads = index.threads.iter();
        let theirs = threads.filter(|(_, its)| its.target.space().is_some());
        self.0.extend(theirs.map(|(thread, _)| *thread));
        index.state.spaces.clear();
        let is_shown = |thread: &ThreadId| !self.0.contains(thread);
        index.threads.retain(|thread, _| is_shown(thread));
        index.held_messages.retain(|thread, _| is_shown(thread));
        index.held_answers.retain(|thread, _| is_shown(thread));
        index.starting.retain(|thread, _| is_shown(thread));
        index.permissions.retain(|_, its| is_shown(&its.thread));
        let unread = &mut index.notifications.unread;
        unread.retain(|thread, _| is_shown(thread));
        index.last_here = index.last_here.take().filter(|its| is_shown(&its.thread));
        index.living_artifacts.retain(|_, its| match its.scope {
            LivingArtifactScope::Space(_) => false,
            LivingArtifactScope::Thread(thread) => is_shown(&thread),
            LivingArtifactScope::Project(_) => true,
        });
    }

    fn hides_listed(&mut self, thread: ThreadId, listed: Option<&Listed>) -> bool {
        if listed.is_some_and(|listed| listed.target.space().is_some()) {
            self.0.insert(thread);
        }
        self.0.contains(&thread)
    }

    pub fn shown(&mut self, mut news: News) -> Option<News> {
        let is_hidden = match &mut news {
            News::All { index } => {
                self.remove_from(index);
                false
            }
            News::State { state, .. } => {
                state.spaces.clear();
                false
            }
            News::Space { summary, .. } => {
                self.0.extend(summary.as_ref().map(|its| its.thread_id));
                true
            }
            News::Thread { thread, listed } => self.hides_listed(*thread, Some(listed)),
            News::NotOnTheList { thread, listed } => self.hides_listed(*thread, listed.as_deref()),
            News::LeftTheList { threads } => {
                threads.retain(|thread| !self.0.contains(thread));
                threads.is_empty()
            }
            News::Alert {
                thread, threads, ..
            } => {
                threads.retain(|thread| !self.0.contains(thread));
                self.0.contains(thread)
            }
            News::LastHere { last_here } => {
                *last_here = last_here.take().filter(|its| !self.0.contains(&its.thread));
                false
            }
            News::ThreadGone { thread }
            | News::HeldMessages { thread, .. }
            | News::HeldAnswers { thread, .. }
            | News::Starting { thread, .. }
            | News::Notified { thread, .. } => self.0.contains(thread),
            News::Permission {
                request: Some(request),
                ..
            } => self.0.contains(&request.thread),
            News::LivingArtifact {
                summary: Some(summary),
                ..
            } => match summary.scope {
                LivingArtifactScope::Space(_) => true,
                LivingArtifactScope::Thread(thread) => self.0.contains(&thread),
                LivingArtifactScope::Project(_) => false,
            },
            News::LivingArtifact { summary: None, .. }
            | News::Permission { request: None, .. }
            | News::Worker { .. }
            | News::App { .. }
            | News::Load { .. }
            | News::Quota { .. }
            | News::Models { .. }
            | News::AgentSignIn { .. }
            | News::SignIns { .. }
            | News::DeviceIs { .. }
            | News::ProfileIs { .. }
            | News::ExtensionIs { .. }
            | News::TagIs { .. }
            | News::Icons { .. }
            | News::ConnectorTools { .. }
            | News::Connector { .. }
            | News::Service { .. }
            | News::Todos { .. }
            | News::Pr { .. }
            | News::GitHub { .. }
            | News::SkillSources { .. }
            | News::ExtensionCatalogs { .. }
            | News::Work { .. }
            | News::Waiting { .. }
            | News::Updates { .. }
            | News::NewestAgents { .. }
            | News::NewestCommands { .. }
            | News::SignInAlert { .. }
            | News::DeviceAlert { .. }
            | News::DoorAlert { .. }
            | News::NotificationsSeen { .. }
            | News::NotificationsCleared { .. }
            | News::UpdatesFinished { .. }
            | News::Flags { .. }
            | News::SlowMove { .. }
            | News::PanelsOpened { .. }
            | News::PagesUnread { .. }
            | News::Moved { .. } => false,
        };
        (!is_hidden).then_some(news)
    }
}
