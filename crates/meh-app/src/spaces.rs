mod form;
#[cfg(all(test, target_os = "linux"))]
mod tests;

pub use form::{SpaceForm, Submitted};

use crate::{
    cards,
    overlays::{DialogOption, Line, then},
    setup::{Setup, Step},
    shell::{At, Shell},
    theme::look,
    ui,
};
use gpui_kit::*;
use meh_client::{
    actions::NotDone,
    drafts::Of,
    now_ms, questions,
    sidebar::Marks,
    spaces::{self, NewSpace, runs_directly_on},
    tabs::{SpacePanel, Tab},
};
use meh_link::{
    api::{
        Index, Threads,
        spaces::{DeleteSpace, SetSpaceIcon, SpaceChange, UpdateSpace, can_link},
        threads::{MOST_LEVELS_BELOW, RestoreThread},
    },
    pairing::Bytes,
    placement, text_sanitize,
};
use meh_proto::{
    id::{DeviceId, SpaceId, ThreadId},
    thread::ThreadTarget,
};
use std::collections::BTreeSet;

const MAX_SPACE_NAME_CHARS: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Promoting {
    pub thread: ThreadId,
    pub title: String,
    pub group: Option<String>,
    pub can_adopt: bool,
}

pub struct Creating {
    pub form: Entity<SpaceForm>,
    pub promoting: Option<Promoting>,
    _watching: [Subscription; 3],
}

pub fn can_promote_to_space(index: &Index, thread: ThreadId) -> bool {
    if !spaces::can_create(index) {
        return false;
    }
    let Some(listed) = index.threads.get(&thread) else {
        return false;
    };
    listed.summary.archived.is_none()
        && !listed.summary.has_expired()
        && listed.summary.parent.is_none()
        && matches!(
            listed.target,
            ThreadTarget::Project(_) | ThreadTarget::Chat(_)
        )
}

pub(crate) fn promoted_space_name(title: &str) -> String {
    let clean = text_sanitize::on_one_line(title);
    if clean.chars().count() <= MAX_SPACE_NAME_CHARS {
        return clean;
    }
    clean
        .chars()
        .take(MAX_SPACE_NAME_CHARS)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn pick_promoted_device(
    index: &Index,
    worker: DeviceId,
    group: &Option<String>,
) -> Option<DeviceId> {
    let compatible: Vec<DeviceId> = spaces::owners(index)
        .into_iter()
        .map(|owner| owner.device)
        .filter(|device| {
            index
                .state
                .devices
                .get(device)
                .is_some_and(|its| placement::may_run_in(its, group).is_ok())
        })
        .collect();
    let in_same_group = |device: &DeviceId| spaces::group_of_device(index, *device) == *group;
    compatible
        .iter()
        .copied()
        .find(|device| *device == worker && in_same_group(device))
        .or_else(|| compatible.iter().copied().find(in_same_group))
        .or_else(|| compatible.iter().copied().find(|device| *device == worker))
        .or_else(|| compatible.first().copied())
}

fn levels_below(threads: &Threads, root: ThreadId) -> usize {
    let mut seen = BTreeSet::from([root]);
    let mut depth = 0;
    let mut frontier = vec![root];
    while !frontier.is_empty() {
        let mut next = vec![];
        for (&id, listed) in threads {
            if listed
                .summary
                .parent
                .is_some_and(|parent| frontier.contains(&parent))
                && seen.insert(id)
            {
                next.push(id);
            }
        }
        if next.is_empty() {
            break;
        }
        depth += 1;
        frontier = next;
    }
    depth
}

pub(crate) fn promoted_new_space(
    index: &Index,
    thread: ThreadId,
    now_ms: u64,
) -> Option<(NewSpace, Promoting)> {
    if !can_promote_to_space(index, thread) {
        return None;
    }
    let listed = index.threads.get(&thread)?;
    let mut new = NewSpace::on(index, now_ms);
    new.name = promoted_space_name(&listed.summary.title);
    let source_group = index.state.group_of(listed.target).cloned().flatten();
    if let Some(device) = pick_promoted_device(index, listed.worker, &source_group) {
        new.pick_device(index, device);
        new.pick_group(index, source_group.clone());
    } else if new.device.is_none() {
        new.pick_group(index, source_group.clone());
    }
    if let Some(project) = listed.target.project()
        && can_link(&index.state, new.group.as_ref(), project)
    {
        new.linked_projects.insert(project);
    }
    let promoting = Promoting {
        thread,
        title: listed.summary.title.clone(),
        group: source_group,
        can_adopt: levels_below(&index.threads, thread) < MOST_LEVELS_BELOW,
    };
    Some((new, promoting))
}

pub(crate) fn promote_draft(thread: ThreadId, title: &str, can_adopt: bool) -> String {
    let link = meh_client::link_to(thread);
    let title = text_sanitize::on_one_line(title);
    match (can_adopt, title.is_empty()) {
        (true, true) => format!(
            "Adopt {link} into this Space with thread_adopt, read it with thread_read, set a concise Space brief with space_update, and capture the key context, decisions, and open work in MEMORY.md."
        ),
        (true, false) => format!(
            "Adopt {link} (\"{title}\") into this Space with thread_adopt, read it with thread_read, set a concise Space brief with space_update, and capture the key context, decisions, and open work in MEMORY.md."
        ),
        (false, true) => format!(
            "Read {link} with thread_read (its subthreads are too deep to adopt directly), set a concise Space brief with space_update, capture the key context, decisions, and open work in MEMORY.md, and confirm once everything is captured so I can archive the old thread."
        ),
        (false, false) => format!(
            "Read {link} (\"{title}\") with thread_read (its subthreads are too deep to adopt directly), set a concise Space brief with space_update, capture the key context, decisions, and open work in MEMORY.md, and confirm once everything is captured so I can archive the old thread."
        ),
    }
}

pub(crate) fn promote_note(title: &str, same_group: bool, can_adopt: bool) -> String {
    let title = text_sanitize::on_one_line(title);
    let subject = if title.is_empty() {
        "this thread".to_owned()
    } else {
        format!("“{title}”")
    };
    if !same_group {
        return format!(
            "This Space is in a different group from {subject}, so it won't be able to adopt it."
        );
    }
    if can_adopt {
        format!(
            "Creating this Space prefills a prompt to adopt {subject} and set up the brief and memory. You can edit it before sending."
        )
    } else {
        format!(
            "Creating this Space prefills a prompt to read {subject} and set up the brief and memory. Its subthreads are too deep to adopt directly."
        )
    }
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
        let (spots, holes) = (self.spots.clone(), self.holes.clone());
        let is_promoting = promoting.is_some();
        let form = cx.new(|cx| match is_promoting {
            true => SpaceForm::to_promote(new, (hub, spots, holes), window, cx),
            false => SpaceForm::to_create(new, (hub, spots, holes), window, cx),
        });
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
        let (space, picture) = (creates.id, form.read(cx).picture());
        (setup.waiting, setup.trouble) = (true, None);
        let id = setup.id;
        self.does_then(creates, window, cx, move |shell, made, window, cx| {
            if let (Some(Ok(_)), Some(picture)) = (&made, picture) {
                let bytes = Bytes(picture.to_vec());
                shell.does(SetSpaceIcon { space, bytes }, cx);
            }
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
                        let can_adopt =
                            levels_below(&hub.index.threads, promoting.thread) < MOST_LEVELS_BELOW;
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
            .text_size(px(12.))
            .text_color(look(cx).quiet);
        let create = self.next_button("Create space", ready, cx);
        let title = match creating.promoting {
            Some(_) => "Promote to Space",
            None => "New space",
        };
        let mut content = Vec::with_capacity(4);
        if let Some(note) = note {
            let note = ui::text(note, cx)
                .mt(px(-10.))
                .text_size(px(12.))
                .text_color(look(cx).quiet);
            content.push(note.into_any_element());
        }
        content.push(creating.form.clone().into_any_element());
        content.push(says.into_any_element());
        content.push(self.foot(None, vec![create], cx));
        (title.to_owned(), content)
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

    pub(crate) fn show_space_menu(
        &mut self,
        space: SpaceId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let Some(its) = index.spaces.get(&space) else {
            return;
        };
        let thread = its.thread_id;
        let name = its.name.clone();
        let listed = index.threads.get(&thread);
        let marks = listed.and_then(Marks::of).map(|marks| {
            Line::new(marks.words(), move |shell: &mut Self, _, cx| match marks {
                Marks::Read => shell.read(thread, cx),
                Marks::Unread => shell.leave_unread(thread, cx),
            })
            .by_key('u')
        });
        let is_archived = listed.is_some_and(|listed| listed.summary.archived.is_some());
        let can_archive = spaces::can_archive(index, its);
        let asks = questions::before_archiving(index, thread).is_some();
        let opens = (self.at != At::Thread(thread)).then(|| {
            Line::new("Open", move |shell: &mut Self, window, cx| {
                shell.go(At::Thread(thread), window, cx)
            })
        });
        let rename = Line::new("Rename", move |shell: &mut Self, window, cx| {
            shell.rename_space(space, &name, window, cx)
        });
        let settings = Line::new("Space settings", move |shell: &mut Self, window, cx| {
            shell.show_space_settings(space, window, cx)
        });
        let copy = Line::new("Copy link", move |shell: &mut Self, _, cx| {
            shell.copy_link_to(thread, cx)
        });
        let beside = Line::new("Open in new window", move |_: &mut Self, _, cx| {
            Self::open_beside(At::Thread(thread), cx)
        });
        let away = can_archive.then(|| match is_archived {
            true => Line::new("Restore", move |shell: &mut Self, _, cx| {
                shell.tell(RestoreThread { thread }, cx)
            }),
            false => {
                let name = if asks { "Archive…" } else { "Archive" };
                Line::new(name, move |shell: &mut Self, window, cx| {
                    shell.archive_or_ask(thread, window, cx)
                })
            }
        });
        let delete = Line {
            danger: true,
            key: Some('d'),
            ..Line::new("Delete…", move |shell: &mut Self, window, cx| {
                shell.delete_space(space, window, cx)
            })
        };
        let mut lines: Vec<_> = opens.into_iter().chain(marks).collect();
        lines.extend([rename.by_key('r'), settings.by_key('s')]);
        lines.extend([copy.by_key('c'), beside.by_key('o'), Line::default()]);
        lines.extend(away.map(|away| away.by_key('a')));
        lines.push(delete);
        self.show_menu(at, lines, window, cx);
    }

    fn rename_space(
        &mut self,
        space: SpaceId,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_for(
            "Rename this space",
            name,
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
        let option = asks.children.map(DialogOption::off);
        let children = option.clone();
        let expected_children = asks.expected_children;
        let delete = then(move |shell, window, cx| {
            let delete_children = children.as_ref().is_some_and(DialogOption::is_on);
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
        });
        let button = "Delete space";
        self.confirm_removal(asks.title, asks.text, vec![], button, delete, window, cx);
        if let Some(option) = option {
            self.offer_option(option);
        }
    }
}
