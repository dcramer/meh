use crate::{
    overlays::{ArtifactDispositionSet, DialogArtifactDisposition, Line, then},
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::tabs::root_of;
use meh_client::{
    artifact_store, formatting, questions, spaces,
    tabs::Key,
    thread_menu::{self, Action, MenuContext, MenuItem},
};
use meh_link::api::{
    Scope,
    threads::{
        ArchiveThread, DeleteThread, DeleteThreadWithArtifacts, DetachThread, PinThread,
        RenameThread, RestoreThread,
    },
};
use meh_proto::id::ThreadId;

fn key_of(action: Action) -> Option<char> {
    match action {
        Action::Stop | Action::CloseTab => None,
        Action::Pin | Action::Unpin => Some('p'),
        Action::MarkRead | Action::MarkUnread => Some('u'),
        Action::ShowSummary | Action::ShowTranscript => Some('v'),
        Action::Rename => Some('r'),
        Action::SetGoal => Some('g'),
        Action::SpaceSettings | Action::PromoteToSpace => Some('s'),
        Action::CopyLink => Some('c'),
        Action::OpenInNewWindow => Some('o'),
        Action::Detach => Some('m'),
        Action::Archive | Action::Restore => Some('a'),
        Action::Delete => Some('d'),
    }
}

impl Shell {
    pub fn pin(&mut self, thread: ThreadId, pinned: bool, cx: &mut Context<Self>) {
        self.tell(PinThread { thread, pinned }, cx);
    }

    pub fn copy_link_to(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        #[expect(
            clippy::disallowed_methods,
            reason = "the menu is gone, so a toast says it"
        )]
        cx.write_to_clipboard(ClipboardItem::new_string(meh_client::link_to(thread)));
        self.done_unseen("Copied the link", cx);
    }

    pub fn archive_or_ask(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let archives = ArchiveThread { thread };
        let Some(asks) = questions::before_archiving(&self.hub.read(cx).index, thread) else {
            return self.put_away(archives, window, cx);
        };
        let archive = then(move |shell, window, cx| shell.put_away(archives, window, cx));
        self.confirm(asks.title, asks.text, asks.button, archive, window, cx);
    }

    pub fn show_thread_menu(
        &mut self,
        thread: ThreadId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_thread_actions(thread, false, at, window, cx);
    }

    pub fn show_open_thread_menu(
        &mut self,
        closes_tab: bool,
        thread: ThreadId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_thread_actions(thread, closes_tab, at, window, cx);
    }

    pub fn show_subthread_tab_menu(
        &mut self,
        thread: ThreadId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_thread_actions(thread, true, at, window, cx);
    }

    fn show_thread_actions(
        &mut self,
        thread: ThreadId,
        is_in_tab: bool,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let context = MenuContext {
            can_operate: hub.may(Scope::Operate),
            can_admin: hub.may(Scope::Admin),
            is_in_tab,
            shows_transcript: hub.prefs.shows_transcript,
            ..MenuContext::of(&hub.index, thread)
        };
        let groups = thread_menu::groups(&hub.index, thread, context);
        if groups.is_empty() {
            return;
        }
        let mut pane_lines = Some(self.pane_lines(thread, cx));
        let groups = groups.into_iter().map(|group| {
            let mut lines = vec![];
            for item in group {
                let is_window = item.action == Action::OpenInNewWindow;
                lines.push(Self::thread_menu_line(thread, item));
                if is_window {
                    lines.extend(pane_lines.take().unwrap_or_default());
                }
            }
            lines
        });
        let pull_requests = self.pull_request_group(thread, cx);
        let mut every: Vec<Line> = vec![];
        for group in [pull_requests].into_iter().chain(groups) {
            if !every.is_empty() && !group.is_empty() {
                every.push(Line::default());
            }
            every.extend(group);
        }
        self.show_menu(at, every, window, cx);
    }

    fn pane_lines(&self, thread: ThreadId, cx: &App) -> Vec<Line> {
        let key = Key::Subthread(thread);
        if self.side.tabs.has_split_key(&key) && self.at != At::Thread(thread) {
            return self.tab_lines(&key);
        }
        let index = &self.hub.read(cx).index;
        let is_subthread = self
            .tab_row_root
            .is_some_and(|root| root != thread && root_of(index, thread) == root);
        if !is_subthread || self.was_narrow_workspace.get() {
            return vec![];
        }
        let beside = Line {
            icon: Some("panel-right"),
            ..Line::new(
                "Move to the right pane",
                move |shell: &mut Self, window, cx| {
                    shell.open_subthread_beside(thread, None, window, cx);
                },
            )
        };
        vec![beside]
    }

    fn pull_request_group(&self, thread: ThreadId, cx: &App) -> Vec<Line> {
        let mut lines = self.pull_request_lines(thread, cx);
        let icon_of = |line: Option<&Line>| {
            let icon = line.and_then(|line| line.pr.map(|(icon, _)| icon));
            Some(icon.unwrap_or("git-pull-request"))
        };
        if lines.len() >= 2 {
            let icon = icon_of(lines.first());
            return vec![Line::submenu("Pull requests", icon, lines)];
        }
        if let Some(only) = lines.first_mut()
            && !only.inside.is_empty()
            && only.icon.is_none()
        {
            only.icon = icon_of(only.inside.first());
        }
        lines
    }

    fn thread_menu_line(thread: ThreadId, item: MenuItem) -> Line {
        let action = item.action;
        Line {
            icon: Some(item.icon),
            danger: action == Action::Delete,
            key: key_of(action),
            ..Line::new(item.name, move |shell: &mut Self, window, cx| {
                shell.run_thread_action(thread, action, window, cx);
            })
        }
    }

    pub(crate) fn run_thread_action(
        &mut self,
        thread: ThreadId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        if !index.threads.contains_key(&thread) {
            return;
        }
        let space = spaces::of_thread(index, thread).map(|(space, _)| space);
        match action {
            Action::Stop => self.stop(thread, cx),
            Action::Pin => self.pin(thread, true, cx),
            Action::Unpin => self.pin(thread, false, cx),
            Action::MarkRead => self.read(thread, cx),
            Action::MarkUnread => self.leave_unread(thread, cx),
            Action::ShowSummary => self.set_shows_transcript(false, cx),
            Action::ShowTranscript => self.set_shows_transcript(true, cx),
            Action::Rename => match space {
                Some(space) => self.rename_space(space, window, cx),
                None => self.rename_thread(thread, window, cx),
            },
            Action::SetGoal => self.set_goal(thread, window, cx),
            Action::SpaceSettings => {
                if let Some(space) = space {
                    self.show_space_settings(space, window, cx);
                }
            }
            Action::CopyLink => self.copy_link_to(thread, cx),
            Action::OpenInNewWindow => Self::open_beside(At::Thread(thread), cx),
            Action::CloseTab => {
                self.close_subthread_tab(thread, window, cx);
            }
            Action::PromoteToSpace => self.promote_to_space(thread, window, cx),
            Action::Detach => self.tell(DetachThread { thread, was: None }, cx),
            Action::Archive => self.archive_or_ask(thread, window, cx),
            Action::Restore => self.tell(RestoreThread { thread }, cx),
            Action::Delete => match space {
                Some(space) => self.delete_space(space, window, cx),
                None => self.ask_to_delete_thread(thread, window, cx),
            },
        }
    }

    fn rename_thread(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(listed) = self.hub.read(cx).index.threads.get(&thread) else {
            return;
        };
        let title = listed.summary.title.clone();
        let rename = move |shell: &mut Self, title, _: &mut Window, cx: &mut Context<Self>| {
            let was = None;
            shell.tell(RenameThread { thread, title, was }, cx);
        };
        self.ask_for("Rename this thread", &title, "Rename", rename, window, cx);
        self.can_suggest_title(thread);
    }

    fn ask_to_delete_thread(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let Some(listed) = index.threads.get(&thread) else {
            return;
        };
        let (deleting, affected) = artifact_store::affected_artifacts_for_threads(index, [thread]);
        let affected: Vec<_> = affected.into_iter().cloned().collect();
        let disposition = (!affected.is_empty()).then(|| {
            DialogArtifactDisposition::single(ArtifactDispositionSet {
                expected: affected.iter().map(|its| its.id).collect(),
                targets: artifact_store::move_targets_for_artifacts(index, &affected, &deleting),
            })
        });
        let what = match meh_link::api::family(&index.threads, thread).len() as u64 {
            0 => "Its conversation".to_owned(),
            1 => "This thread, its subthread".to_owned(),
            below => format!("This thread, its {}", formatting::count(below, "subthread")),
        };
        let when = match index.device(listed.worker).is_online() {
            true => String::new(),
            false => format!(", once {} is back online", hub.device_name(listed.worker)),
        };
        let body = if listed.target.is_chat() {
            format!("{what} and its files will be permanently deleted{when}.")
        } else {
            let commits = questions::commits_after_deleting(index, thread);
            format!(
                "{what} and any uncommitted changes will be permanently deleted{when}. {commits}"
            )
        };
        let title = format!("Delete “{}”?", listed.summary.title);
        let chosen = disposition.clone();
        let delete = then(move |shell, window, cx| {
            let chosen = chosen.as_ref().and_then(|its| its.chosen(false));
            if let Some((disposition, expected_artifacts)) = chosen {
                let deletes = DeleteThreadWithArtifacts {
                    thread,
                    disposition,
                    expected_artifacts,
                };
                shell.put_away(deletes, window, cx);
            } else {
                shell.put_away(DeleteThread { thread }, window, cx);
            }
        });
        self.confirm_removal(title, body, vec![], "Delete thread", delete, window, cx);
        if let Some(disposition) = disposition {
            self.offer_artifact_disposition(disposition);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui;
    use std::{collections::BTreeSet, prelude::v1::test};

    #[test]
    fn each_line_has_an_icon_we_can_draw() {
        for action in Action::ALL {
            let icon = action.item(MenuContext::default()).icon;
            assert!(ui::has_icon(icon), "{icon}");
        }
    }

    #[test]
    fn no_two_lines_of_a_menu_share_a_key() {
        let apart = [
            [Action::Pin, Action::Unpin],
            [Action::MarkRead, Action::MarkUnread],
            [Action::ShowSummary, Action::ShowTranscript],
            [Action::SpaceSettings, Action::PromoteToSpace],
            [Action::Archive, Action::Restore],
        ];
        let second = apart.map(|[_, second]| second);
        let shown = Action::ALL.into_iter().filter(|its| !second.contains(its));
        let keys: Vec<_> = shown.filter_map(key_of).collect();
        let each: BTreeSet<_> = keys.iter().collect();
        assert_eq!(each.len(), keys.len(), "{keys:?}");
    }
}
