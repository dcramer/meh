mod form;
#[cfg(all(test, target_os = "linux"))]
mod tests;

pub use form::{SpaceForm, Submitted};
pub use meh_client::spaces::Promoting;

use crate::{
    cards,
    overlays::{ArtifactDispositionSet, DialogArtifactDisposition, DialogOption, then},
    setup::{Setup, Step},
    shell::{At, Shell},
    theme::look,
    ui,
};
use gpui_kit::*;
use meh_client::{
    actions::NotDone,
    drafts::Of,
    now_ms,
    spaces::{
        self, NewSpace, can_adopt, promote_draft, promote_note, promoted_new_space,
        runs_directly_on,
    },
    tabs::{SpacePanel, Tab},
};
use meh_link::api::{
    spaces::{DeleteSpace, DeleteSpaceWithArtifacts, SpaceChange, UpdateSpace},
    threads::AdoptThread,
};
use meh_proto::id::{SpaceId, ThreadId};

pub struct Creating {
    pub form: Entity<SpaceForm>,
    pub promoting: Option<Promoting>,
    _watching: [Subscription; 3],
}

impl Shell {
    pub fn new_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !spaces::can_create(&self.hub.read(cx).index) {
            return;
        }
        let new = NewSpace::on(&self.hub.read(cx).index, now_ms());
        self.open_new_space(new, None, window, cx);
    }

    pub fn promote_to_space(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((new, promoting)) = promoted_new_space(&self.hub.read(cx).index, thread, now_ms())
        else {
            return;
        };
        self.open_new_space(new, Some(promoting), window, cx);
    }

    fn open_new_space(
        &mut self,
        new: NewSpace,
        promoting: Option<Promoting>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.clone();
        let spots = self.spots.clone();
        let form = cx.new(|cx| SpaceForm::to_create(new, (hub, spots), window, cx));
        let [events, changed] = cards::watch(&form, window, cx);
        let submitted = cx.subscribe_in(&form, window, |shell, _, _: &Submitted, window, cx| {
            shell.prompt_enter_guard.arm(std::time::Instant::now());
            shell.setup_next(window, cx)
        });
        let creating = Creating {
            form: form.clone(),
            promoting,
            _watching: [events, changed, submitted],
        };
        self.setup = Some(Setup::new(Step::Space(creating), "", window, cx));
        self.setup_shown(window, cx);
        form.update(cx, |form, cx| form.focus_name(window, cx));
    }

    pub fn create_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut().filter(|setup| !setup.waiting) else {
            return;
        };
        let Step::Space(creating) = &setup.step else {
            return;
        };
        let form = creating.form.clone();
        let promoting = creating.promoting.clone();
        let asks = form.read(cx).asks(cx);
        let creates = match asks {
            Ok(creates) => creates,
            Err(why) => return self.setup_failed(why, cx),
        };
        (setup.waiting, setup.trouble) = (true, None);
        let id = setup.id;
        self.does_then(creates, window, cx, move |shell, made, window, cx| {
            if let (Some(Ok(its)), Some(promoting)) = (&made, &promoting)
                && its.group == promoting.group
            {
                let of = Of::Thread(its.thread_id);
                shell.hub.update(cx, |hub, cx| {
                    if hub.drafts().text(&of).is_empty() {
                        let title = hub
                            .index
                            .threads
                            .get(&promoting.thread)
                            .map_or(promoting.title.as_str(), |listed| {
                                listed.summary.title.as_str()
                            });
                        let can_adopt = can_adopt(&hub.index.threads, promoting.thread);
                        let draft = promote_draft(promoting.thread, title, can_adopt);
                        hub.types(&of, &draft, cx);
                    }
                });
            }
            if shell.setup.as_ref().map(|setup| setup.id) != Some(id) {
                return made.map_or(Ok(()), |made| made.map(drop));
            }
            match made {
                None => shell.setup_waits_no_more(),
                Some(Ok(its)) => {
                    shell.setup = None;
                    shell.go(At::Thread(its.thread_id), window, cx);
                }
                Some(Err(why)) => {
                    if !why.may_have_arrived {
                        form.update(cx, |form, _| form.takes_a_new_id());
                    }
                    shell.setup_failed(why.words(), cx);
                }
            }
            Ok(())
        });
    }

    pub fn render_new_space(
        &self,
        creating: &Creating,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let form = creating.form.read(cx);
        let index = &self.hub.read(cx).index;
        let ready = form.is_named(cx) && form.device().is_some();
        let says = match form.device() {
            Some(device) => runs_directly_on(index, device),
            None => spaces::NO_DEVICE.to_owned(),
        };
        let note = creating.promoting.as_ref().map(|promoting| {
            let same_group = form.group() == promoting.group.as_deref();
            promote_note(&promoting.title, same_group, promoting.can_adopt)
        });
        let says = ui::text(says, cx)
            .text_size(ui::text::NOTE)
            .text_color(look(cx).quiet);
        let create = self.next_button("Create space", ready, cx);
        let title = match creating.promoting {
            Some(_) => "Promote to Space",
            None => "New space",
        };
        let mut content = Vec::with_capacity(4);
        if let Some(note) = note {
            let note = ui::text(note, cx)
                .text_size(ui::text::NOTE)
                .text_color(look(cx).quiet);
            content.push(note.into_any_element());
        }
        content.push(creating.form.clone().into_any_element());
        content.push(says.into_any_element());
        content.push(self.foot(None, vec![create], cx));
        (title.to_owned(), content)
    }

    pub(crate) fn move_thread_to_space(
        &mut self,
        thread: ThreadId,
        space: ThreadId,
        cx: &mut Context<Self>,
    ) {
        let threads = &self.hub.read(cx).index.threads;
        let Some(name) = threads.get(&space).map(|its| its.summary.title.clone()) else {
            return;
        };
        let asked = AdoptThread {
            thread,
            parent: space,
            was: None,
        };
        self.tell_unless_undone(format!("Moved to {name}"), asked, cx);
    }

    pub fn show_space_settings(
        &mut self,
        space: SpaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let Some(thread) = index.spaces.get(&space).map(|its| its.thread_id) else {
            return;
        };
        self.go_with_tab(thread, Tab::space(SpacePanel::Settings), false, window, cx);
    }

    pub(crate) fn rename_space(
        &mut self,
        space: SpaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(its) = self.hub.read(cx).index.spaces.get(&space) else {
            return;
        };
        let name = its.name.clone();
        self.ask_for(
            "Rename this space",
            &name,
            "Rename",
            move |shell, name, _, cx| {
                let name = SpaceChange::Name { name };
                let changes = vec![name];
                shell.does(UpdateSpace { space, changes }, cx);
            },
            window,
            cx,
        );
    }

    pub fn delete_space(&mut self, space: SpaceId, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let Some(its) = index.spaces.get(&space) else {
            return;
        };
        let (thread, asks) = (its.thread_id, spaces::deleting(index, its));
        let (keep_deleting, keep_affected) =
            meh_client::artifact_store::affected_artifacts_for_space(index, space, false);
        let keep_owned: Vec<_> = keep_affected.into_iter().cloned().collect();
        let keep_set = ArtifactDispositionSet {
            expected: keep_owned.iter().map(|a| a.id).collect(),
            targets: meh_client::artifact_store::move_targets_for_artifacts(
                index,
                &keep_owned,
                &keep_deleting,
            ),
        };
        let (del_deleting, del_affected) =
            meh_client::artifact_store::affected_artifacts_for_space(index, space, true);
        let del_owned: Vec<_> = del_affected.into_iter().cloned().collect();
        let del_set = ArtifactDispositionSet {
            expected: del_owned.iter().map(|a| a.id).collect(),
            targets: meh_client::artifact_store::move_targets_for_artifacts(
                index,
                &del_owned,
                &del_deleting,
            ),
        };
        let has_any_artifacts = !keep_set.expected.is_empty() || !del_set.expected.is_empty();
        let disposition =
            has_any_artifacts.then(|| DialogArtifactDisposition::for_space(keep_set, del_set));
        let option = asks.children.map(DialogOption::off);
        let children = option.clone();
        let chosen_disp = disposition.clone();
        let expected_children = asks.expected_children;
        let delete = then(move |shell, window, cx| {
            let delete_children = children.as_ref().is_some_and(DialogOption::is_on);
            if let Some((disposition, expected_artifacts)) =
                chosen_disp.as_ref().and_then(|d| d.chosen(delete_children))
            {
                let deletes = DeleteSpaceWithArtifacts {
                    space,
                    delete_children,
                    expected_children: Some(expected_children.clone()),
                    disposition,
                    expected_artifacts,
                };
                shell.does_then(deletes, window, cx, move |shell, ended, window, cx| {
                    ended.map_or(Ok(()), |ended| ended.map(drop))?;
                    if shell.at == At::Thread(thread) {
                        shell.new_thread(window, cx);
                    }
                    Ok::<_, NotDone>(())
                });
            } else {
                let deletes = DeleteSpace {
                    space,
                    delete_children,
                    expected_children: Some(expected_children.clone()),
                };
                shell.does_then(deletes, window, cx, move |shell, ended, window, cx| {
                    ended.map_or(Ok(()), |ended| ended.map(drop))?;
                    if shell.at == At::Thread(thread) {
                        shell.new_thread(window, cx);
                    }
                    Ok::<_, NotDone>(())
                });
            }
        });
        let button = "Delete space";
        self.confirm_removal(asks.title, asks.text, vec![], button, delete, window, cx);
        if let Some(option) = option {
            self.offer_option(option);
        }
        if let Some(disposition) = disposition {
            self.offer_artifact_disposition(disposition);
        }
    }
}
