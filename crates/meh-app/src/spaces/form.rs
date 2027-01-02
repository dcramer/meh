use crate::{
    app_state::AppState,
    cards::{CardEvent, CardMenuLine, MenuRun},
    groups::line_of_new,
    icon_picker, icon_tiles,
    shell::Shell,
    theme::look,
    ui::{self, Spots, Unavailable as _, Weight},
    ui_inspector,
};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use meh_client::{
    picker::Choice,
    project_icon::{self, PROJECT_TINT_COUNT},
    space_commands::SpaceCommand,
    space_icon::{Mark, SpaceIcon},
    spaces::{
        NewSpace, Owner, changes, group_of_device, groups, linkable, linked_projects_label, owners,
        runs_directly_on,
    },
};
use meh_link::{
    api::{
        SpaceSummary,
        spaces::{CreateSpace, SetSpaceIcon, valid_name},
    },
    copy::sentence,
    icons::IconOverride,
    pairing::Bytes,
};
use meh_proto::id::{DeviceId, ProjectId, SpaceId};
use std::rc::Rc;

const EXAMPLE_NAME: &str = "Home";
const PREVIEW: Pixels = px(40.);
const ICON: &str = "space-icon";
const MOST_LETTERS: usize = 2;

pub struct Submitted;

struct Existing {
    saved: SpaceSummary,
    icons_rev: u64,
    next_image: Option<Vec<u8>>,
}

pub struct SpaceForm {
    hub: Entity<AppState>,
    spots: Spots,
    its: NewSpace,
    existing: Option<Existing>,
    name: Entity<InputState>,
    letters: Entity<InputState>,
    linked_scroll: ScrollHandle,
    icon_rev: u64,
    is_uploading: bool,
    is_renaming: bool,
    trouble: Option<String>,
    _watching: Vec<Subscription>,
}

impl EventEmitter<CardEvent> for SpaceForm {}
impl EventEmitter<Submitted> for SpaceForm {}

fn as_letters(typed: &str) -> Option<String> {
    let letters = typed.chars().filter(|it| it.is_alphabetic());
    let letters = letters.flat_map(char::to_uppercase).take(MOST_LETTERS);
    let letters: String = letters.collect();
    (!letters.is_empty()).then_some(letters)
}

impl SpaceForm {
    pub fn to_create(
        its: NewSpace,
        around: (Entity<AppState>, Spots),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(its, None, around, window, cx)
    }

    pub fn to_change(
        space: SpaceId,
        its: &SpaceSummary,
        around: (Entity<AppState>, Spots),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let existing = Existing {
            saved: its.clone(),
            icons_rev: around.0.read(cx).icons_rev(),
            next_image: None,
        };
        let its = NewSpace::of(space, its);
        Self::new(its, Some(existing), around, window, cx)
    }

    fn new(
        its: NewSpace,
        existing: Option<Existing>,
        (hub, spots): (Entity<AppState>, Spots),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (name, label) = (its.name.clone(), its.icon.label.clone());
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(EXAMPLE_NAME)
                .default_value(name)
        });
        let letters = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Aa")
                .default_value(label.unwrap_or_default())
        });
        let watching = vec![
            cx.observe_in(&hub, window, |form, _, window, cx| {
                form.follows(window, cx);
            }),
            cx.subscribe_in(&name, window, |form, _, event, window, cx| match event {
                InputEvent::Change => form.typed_name(cx),
                InputEvent::PressEnter { .. } if form.existing.is_none() => cx.emit(Submitted),
                InputEvent::PressEnter { .. } | InputEvent::Blur => form.names_it(window, cx),
                InputEvent::Focus => {}
            }),
            cx.subscribe_in(&letters, window, |form, _, event, window, cx| match event {
                InputEvent::Change => form.typed_letters(cx),
                InputEvent::PressEnter { .. } | InputEvent::Blur => form.letters_done(window, cx),
                InputEvent::Focus => {}
            }),
        ];
        Self {
            hub,
            spots,
            its,
            existing,
            name,
            letters,
            linked_scroll: ScrollHandle::new(),
            icon_rev: 0,
            is_uploading: false,
            is_renaming: false,
            trouble: None,
            _watching: watching,
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn types(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name
            .update(cx, |field, cx| field.set_value(name.to_owned(), window, cx));
        self.typed_name(cx);
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn name_value(&self, cx: &App) -> String {
        self.name.read(cx).value().to_string()
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn linked_projects(&self) -> &std::collections::BTreeSet<ProjectId> {
        &self.its.linked_projects
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn shows_icon(&self) -> bool {
        self.existing.is_some()
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn open_projects_picker(&mut self, cx: &mut Context<Self>) {
        self.offers_projects(cx);
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn unlink_project(
        &mut self,
        project: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.unlink(project, window, cx);
    }

    pub fn focus_name(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |field, cx| field.focus(window, cx));
    }

    pub fn is_named(&self, cx: &App) -> bool {
        !self.name.read(cx).value().trim().is_empty()
    }

    pub fn device(&self) -> Option<DeviceId> {
        self.its.device
    }

    pub fn group(&self) -> Option<&str> {
        self.its.group.as_deref()
    }

    pub fn asks(&self, cx: &App) -> Result<CreateSpace, String> {
        self.its.asks(&self.hub.read(cx).index)
    }

    pub fn takes_a_new_id(&mut self) {
        self.its.id = SpaceId::made_at(meh_client::now_ms());
    }

    fn follows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.clone();
        let hub_read = hub.read(cx);
        let icons_rev = hub_read.icons_rev();
        let index = &hub_read.index;
        let Some(existing) = &mut self.existing else {
            self.its.follows(index);
            return cx.notify();
        };
        let Some(now) = index.spaces.get(&self.its.id).cloned() else {
            return;
        };
        let icons_changed = existing.icons_rev != icons_rev;
        existing.icons_rev = icons_rev;
        if existing.saved != now {
            let before = NewSpace::of(self.its.id, &existing.saved);
            self.merges(&before, now, window, cx);
        } else if icons_changed {
            cx.notify();
        }
        self.uploads_next(window, cx);
    }

    fn merges(
        &mut self,
        before: &NewSpace,
        now: SpaceSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut its = self.its.clone();
        its.merge(before, NewSpace::of(self.its.id, &now));
        self.shows(its, now, window, cx);
    }

    fn shows(
        &mut self,
        its: NewSpace,
        now: SpaceSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_typing = |field: &Entity<InputState>, window: &Window, cx: &App| {
            field.focus_handle(cx).is_focused(window)
        };
        if its.name != self.its.name && !is_typing(&self.name, window, cx) {
            let name = its.name.clone();
            self.name
                .update(cx, |field, cx| field.set_value(name, window, cx));
        }
        let clears_letters = its.icon.label.is_none()
            && its.icon.image.is_some()
            && !self.letters.read(cx).value().is_empty();
        if clears_letters
            || (its.icon.label != self.its.icon.label && !is_typing(&self.letters, window, cx))
        {
            let label = its.icon.label.clone().unwrap_or_default();
            self.letters
                .update(cx, |field, cx| field.set_value(label, window, cx));
        }
        self.its = its;
        if let Some(existing) = &mut self.existing {
            existing.saved = now;
        }
        cx.notify();
    }

    fn typed_name(&mut self, cx: &mut Context<Self>) {
        match self.existing {
            Some(_) => self.is_renaming = true,
            None => self.its.name = self.name.read(cx).value().to_string(),
        }
        self.trouble = None;
        cx.notify();
    }

    fn names_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(existing) = &self.existing else {
            return;
        };
        let typed = self.name.read(cx).value().to_string();
        let name = match (self.is_renaming, typed.trim().is_empty()) {
            (false, _) => Ok(self.its.name.clone()),
            (true, true) => Ok(existing.saved.name.clone()),
            (true, false) => valid_name(&typed),
        };
        self.is_renaming = false;
        match name {
            Ok(name) => {
                if name != typed {
                    let name = name.clone();
                    self.name
                        .update(cx, |field, cx| field.set_value(name, window, cx));
                }
                self.its.name = name;
                self.saves(window, cx);
            }
            Err(why) => {
                self.trouble = Some(sentence(&why.to_string()));
                cx.notify();
            }
        }
    }

    fn typed_letters(&mut self, cx: &mut Context<Self>) {
        let letters = as_letters(&self.letters.read(cx).value());
        if letters.is_some() {
            self.its.icon.glyph = None;
            self.drops_image();
        }
        self.its.icon.label = letters;
        self.trouble = None;
        cx.notify();
    }

    fn letters_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.its.icon.label.clone().unwrap_or_default();
        self.letters.update(cx, |field, cx| {
            if field.value() != label.as_str() {
                field.set_value(label, window, cx);
            }
        });
        self.saves(window, cx);
    }

    fn next_icon_rev(&mut self) -> u64 {
        self.icon_rev = self.icon_rev.wrapping_add(1);
        self.icon_rev
    }

    fn drops_image(&mut self) {
        self.next_icon_rev();
        self.its.icon.image = None;
        if let Some(existing) = &mut self.existing {
            existing.next_image = None;
        }
    }

    fn picks(
        &mut self,
        change: impl FnOnce(&mut IconOverride),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drops_image();
        change(&mut self.its.icon);
        self.trouble = None;
        self.saves(window, cx);
        cx.notify();
    }

    fn saves(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(existing) = &self.existing else {
            return;
        };
        let mut sent = self.its.clone();
        if self.is_uploading {
            sent.icon = existing.saved.icon.clone().unwrap_or_default();
        }
        let changes = changes(&existing.saved, &sent);
        if changes.is_empty() {
            return;
        }
        self.trouble = None;
        let space = self.its.id;
        self.hub.update(cx, |hub, cx| {
            for does in changes {
                hub.change_space(SpaceCommand::new(space, does), cx);
            }
        });
        self.shows_what_became_of(&sent, window, cx);
        cx.notify();
    }

    fn shows_what_became_of(
        &mut self,
        sent: &NewSpace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.hub.read(cx).index.spaces.get(&self.its.id).cloned();
        if let Some(now) = now {
            self.merges(sent, now, window, cx);
        }
    }

    fn chooses_an_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rev = self.next_icon_rev();
        let asked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose icon".into()),
        });
        cx.spawn_in(window, async move |form, cx| {
            let Ok(Ok(Some(mut paths))) = asked.await else {
                return;
            };
            let Some(path) = paths.pop() else {
                return;
            };
            let read = cx
                .background_spawn(async move { crate::icons::read_icon_upload(&path) })
                .await;
            let _ = form.update_in(cx, |form, window, cx| {
                form.apply_picked_image(rev, read, window, cx);
            });
        })
        .detach();
    }

    fn apply_picked_image(
        &mut self,
        rev: u64,
        read: Result<Vec<u8>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.icon_rev != rev {
            return;
        }
        match read {
            Ok(bytes) => self.takes_an_image(bytes, window, cx),
            Err(why) => {
                self.trouble = Some(why);
                cx.notify();
            }
        }
    }

    fn takes_an_image(&mut self, bytes: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        self.next_icon_rev();
        self.trouble = None;
        cx.notify();
        if self.existing.is_some() {
            self.uploads(bytes, window, cx);
        }
    }

    fn uploads(&mut self, bytes: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(existing) = &mut self.existing {
            existing.next_image = Some(bytes);
            self.uploads_next(window, cx);
        }
    }

    fn uploads_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let space = self.its.id;
        let board = &self.hub.read(cx).board;
        let is_changing = board.is_changing_icon(space) && !board.has_lost_its_gateway();
        if self.is_uploading || is_changing {
            return;
        }
        let next = self.existing.as_mut().and_then(|its| its.next_image.take());
        let Some(bytes) = next else {
            return;
        };
        let sent = self.its.clone();
        let bytes = Bytes(bytes);
        (self.is_uploading, self.trouble) = (true, None);
        let sets = SetSpaceIcon { space, bytes };
        let doing = self.hub.update(cx, |hub, cx| hub.does(sets, cx));
        cx.spawn_in(window, async move |form, cx| {
            let ended = doing.ended().await;
            let heard = form.update_in(cx, |form, window, cx| {
                form.is_uploading = false;
                if let Some(Ok(_)) = &ended {
                    form.shows_what_became_of(&sent, window, cx);
                }
                form.saves(window, cx);
                form.uploads_next(window, cx);
                if let Some(Err(why)) = ended {
                    form.trouble = Some(why.words());
                }
                cx.notify();
            });
            if heard.is_ok() {
                doing.is_heard();
            }
        })
        .detach();
        cx.notify();
    }

    fn line(
        label: impl Into<String>,
        on: bool,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> CardMenuLine {
        let form = cx.weak_entity();
        let run: MenuRun = Rc::new(move |window, cx| {
            let _ = form.update(cx, |form, cx| {
                run(form, window, cx);
                cx.notify();
            });
        });
        CardMenuLine {
            label: label.into(),
            icon: None,
            project_icon: None,
            on,
            danger: false,
            run,
        }
    }

    fn offers_devices(&mut self, cx: &mut Context<Self>) {
        let hub = self.hub.clone();
        let owners = owners(&hub.read(cx).index);
        let lines = owners.into_iter().map(|its| {
            let (device, on) = (its.device, self.its.device == Some(its.device));
            Self::line(its.name, on, cx, move |form, _, cx| {
                let hub = form.hub.clone();
                form.its.pick_device(&hub.read(cx).index, device);
            })
        });
        let lines = lines.collect();
        self.offers("devices", "space-device", lines, cx);
    }

    fn offers_groups(&mut self, groups: Vec<String>, cx: &mut Context<Self>) {
        let none = Self::line(
            "No group",
            self.its.group.is_none(),
            cx,
            |form, window, cx| form.picks_group(None, window, cx),
        );
        let named = groups.into_iter().map(|group| {
            let on = self.its.group.as_ref() == Some(&group);
            Self::line(group.clone(), on, cx, move |form, window, cx| {
                form.picks_group(Some(group.clone()), window, cx)
            })
        });
        let lines = [none].into_iter().chain(named).collect();
        self.offers("groups", "space-group", lines, cx);
    }

    fn picks_group(&mut self, group: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.clone();
        self.its.pick_group(&hub.read(cx).index, group);
        self.saves(window, cx);
    }

    fn offers_projects(&mut self, cx: &mut Context<Self>) {
        let choice = Choice::SpaceProjects {
            group: self.its.group.clone(),
            linked: self.its.linked_projects.clone(),
        };
        let form = cx.weak_entity();
        let on_change = Rc::new(move |from, to, window: &mut Window, cx: &mut App| {
            if let (
                Choice::SpaceProjects { linked: from, .. },
                Choice::SpaceProjects { linked: to, .. },
            ) = (from, to)
            {
                let _ = form.update(cx, |form, cx| {
                    form.apply_linked_projects(from, to, window, cx);
                });
            }
        });
        let at = self.spots.menu("space-projects");
        cx.emit(CardEvent::ShowPicker {
            at,
            choice,
            on_change,
        });
    }

    fn apply_linked_projects(
        &mut self,
        from: std::collections::BTreeSet<ProjectId>,
        to: std::collections::BTreeSet<ProjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.clone();
        self.its
            .apply_linked_projects_diff(&hub.read(cx).index, &from, &to);
        self.saves(window, cx);
        cx.notify();
    }

    fn unlink(&mut self, project: ProjectId, window: &mut Window, cx: &mut Context<Self>) {
        if self.its.unlink_project(project) {
            self.saves(window, cx);
            cx.notify();
        }
    }

    fn offers_icons(&self, current: Option<&'static str>, cx: &mut Context<Self>) {
        let form = cx.weak_entity();
        let pick = Rc::new(
            move |_: &mut Shell,
                  glyph: Option<&'static str>,
                  window: &mut Window,
                  cx: &mut Context<Shell>| {
                let glyph = glyph.map(str::to_owned);
                let _ = form.update(cx, |form, cx| {
                    form.picks(|icon| icon.glyph = glyph, window, cx)
                });
            },
        );
        cx.emit(CardEvent::PickIcon {
            opener: ICON,
            current,
            pick,
        });
    }

    fn offers(
        &self,
        title: &'static str,
        id: &'static str,
        lines: Vec<CardMenuLine>,
        cx: &mut Context<Self>,
    ) {
        let at = self.spots.menu(id);
        cx.emit(CardEvent::ShowMenu { title, at, lines });
    }

    fn render_icon(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.existing.as_ref()?;
        let look = look(cx);
        let name = self.name.read(cx).value();
        let name = Some(name.trim()).filter(|name| !name.is_empty());
        let shown = SpaceIcon::preview(name.unwrap_or(EXAMPLE_NAME), Some(&self.its.icon));
        let has_image = matches!(shown.mark(), Mark::Image(_));
        let preview = icon_tiles::space_tile(&shown, PREVIEW, self.hub.read(cx), cx);
        let swatches = (0..PROJECT_TINT_COUNT).map(|tint| {
            let on = !has_image && shown.tint == tint;
            ui::icon_colour_dot(("space-tint", usize::from(tint)), tint, on, false, cx).on_click(
                cx.listener(move |form, _, window, cx| {
                    form.picks(|icon| icon.tint = Some(tint), window, cx)
                }),
            )
        });
        let swatches: Vec<_> = swatches.collect();
        let current = shown.glyph.filter(|_| !has_image);
        let icon = icon_picker::opener(ICON, &self.spots, cx)
            .on_click(cx.listener(move |form, _, _, cx| form.offers_icons(current, cx)));
        let letters = ui::input(&self.letters).aria_label("Icon letters");
        let letters = div()
            .w(px(52.))
            .child(ui_inspector::field("Icon letters", letters));
        let words = if has_image { "Replace…" } else { "Image…" };
        let image = ui::button("space-image", words, Weight::Plain, cx)
            .unavailable(self.is_uploading, Weight::Plain, cx)
            .children(ui::working(self.is_uploading, cx))
            .on_click(cx.listener(|form, _, window, cx| form.chooses_an_image(window, cx)));
        let is_own = !self.its.icon.is_empty();
        let reset = is_own.then(|| {
            ui::button("space-icon-reset", "Reset", Weight::Quiet, cx)
                .text_color(look.quiet)
                .on_click(cx.listener(|form, _, window, cx| {
                    form.letters
                        .update(cx, |field, cx| field.set_value("", window, cx));
                    form.picks(|icon| *icon = IconOverride::default(), window, cx)
                }))
        });
        Some(
            div()
                .flex()
                .items_start()
                .gap(px(14.))
                .child(preview)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .child(div().flex().gap(px(5.)).children(swatches))
                                .child(letters),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(4.))
                                .child(icon)
                                .child(image)
                                .children(reset),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_device(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let device = self.its.device?;
        let index = &self.hub.read(cx).index;
        let name = index.state.device_name(device);
        let is_another = |its: &Owner| its.device != device;
        let can_choose = self.existing.is_none() && owners(index).iter().any(is_another);
        if !can_choose {
            return Some(line_of_new(
                "Device",
                ui::quiet(name, cx).id("space-device"),
            ));
        }
        let select = ui::select("space-device", None, name.clone(), &self.spots, cx)
            .aria_label(format!("Device: {name}"))
            .on_click(cx.listener(|form, _, _, cx| form.offers_devices(cx)));
        Some(line_of_new("Device", select))
    }

    fn render_group(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let device = self.its.device?;
        let groups = groups(index, device);
        if groups.is_empty() {
            let group = self.its.group.clone().or(group_of_device(index, device))?;
            return Some(line_of_new("Group", ui::quiet(group, cx).id("space-group")));
        }
        let words = self.its.group.clone().unwrap_or_else(|| "No group".into());
        let select = ui::select("space-group", None, words.clone(), &self.spots, cx)
            .aria_label(format!("Group: {words}"))
            .on_click(cx.listener(move |form, _, _, cx| form.offers_groups(groups.clone(), cx)));
        Some(line_of_new("Group", select))
    }

    fn render_projects(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let projects = linkable(index, self.its.group.as_ref());
        let mut linked: Vec<(ProjectId, String)> = self
            .its
            .linked_projects
            .iter()
            .map(|id| {
                let name = index
                    .state
                    .projects
                    .get(id)
                    .map(|project| project.name.clone())
                    .unwrap_or_else(|| id.to_string());
                (*id, name)
            })
            .collect();
        linked.sort_by_key(|(_, name)| name.to_lowercase());
        if projects.is_empty() && linked.is_empty() {
            return None;
        }
        let icons = project_icon::all(&index.state.projects);
        let trigger = (!projects.is_empty()).then(|| {
            let words = linked_projects_label(linked.len());
            ui::select("space-projects", None, words.clone(), &self.spots, cx)
                .aria_label(format!("Linked projects: {words}"))
                .on_click(cx.listener(|form, _, _, cx| form.offers_projects(cx)))
        });
        let tags: Vec<_> = linked
            .into_iter()
            .map(|(id, name)| {
                let off = SharedString::from(format!("unlink-{id}"));
                let off = ui::tag_off(off, format!("Unlink {name}"), cx)
                    .on_click(cx.listener(move |form, _, window, cx| form.unlink(id, window, cx)));
                let tile = icons.get(&id).map(|icon| {
                    icon_tiles::project_tile_sized(icon, px(14.), hub, cx).into_any_element()
                });
                ui::removable_tag(tile, name, off, cx)
            })
            .collect();
        let chips = (!tags.is_empty())
            .then(|| ui::chip_list("space-linked-projects", &self.linked_scroll, tags));
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child("Linked projects"),
                        )
                        .children(trigger),
                )
                .children(chips)
                .into_any_element(),
        )
    }
}

impl SpaceForm {
    fn render_end(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let device = self.existing.as_ref()?.saved.owner_device_id;
        let runs = runs_directly_on(&self.hub.read(cx).index, device);
        let runs = ui::quiet(runs, cx).text_size(ui::text::NOTE);
        let space = self.its.id;
        let delete = ui::button("delete-space", "Delete space…", Weight::Plain, cx)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(CardEvent::DeleteSpace(space))));
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(runs)
                .child(div().flex().child(delete))
                .into_any_element(),
        )
    }
}

impl Render for SpaceForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(crate::panel::layout::SECTION_GAP))
            .text_size(ui::text::CONTROL)
            .child(ui::field("Name", &self.name, cx))
            .children(self.render_icon(cx))
            .children(self.render_device(cx))
            .children(self.render_group(cx))
            .children(self.render_projects(cx))
            .children(self.trouble.as_deref().map(|why| ui::trouble_line(why, cx)))
            .children(self.render_end(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn letters_are_the_first_two_and_nothing_else() {
        assert_eq!(as_letters("home").as_deref(), Some("HO"));
        assert_eq!(as_letters(" h 1").as_deref(), Some("H"));
        assert_eq!(as_letters("42"), None);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod window_tests {
    use super::*;
    use crate::linux::mock_shell::{draws, runs_in_a_window, until};
    use meh_client_mock::Scenario;
    use std::prelude::v1::test;

    const ITS_NAME: &str =
        "spaces::form::window_tests::a_name_is_only_saved_if_you_typed_it_and_only_once";

    #[test]
    fn a_name_is_only_saved_if_you_typed_it_and_only_once() {
        runs_in_a_window(ITS_NAME, Scenario::Spaces, async |shell, window, cx| {
            let hub = cx.update(|cx| shell.read(cx).hub.clone());
            let named = |cx: &App| {
                let spaces = &hub.read(cx).index.spaces;
                let home = spaces.iter().find(|(_, its)| its.name == "Home").unwrap();
                (*home.0, home.1.clone())
            };
            let (space, its) = cx.update(|cx| named(cx));
            let form = window.update(cx, |_, window, cx| {
                cx.new(|cx| {
                    let around = (hub.clone(), Spots::default());
                    let form = SpaceForm::to_change(space, &its, around, window, cx);
                    form.focus_name(window, cx);
                    form
                })
            });
            let form = form.unwrap();
            let is_named = |name: &'static str, cx: &App| {
                let form = form.read(cx);
                let there = &hub.read(cx).index.spaces[&space].name;
                (form.its.name == name && there == name).then_some(())
            };
            let leaves = |cx: &mut AsyncApp| {
                let left = window.update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        let before = hub.read(cx).index.generation();
                        form.names_it(window, cx);
                        let saves = hub.read(cx).index.generation() != before;
                        (form.name.read(cx).value().to_string(), saves)
                    })
                });
                left.unwrap()
            };

            let theirs = SpaceCommand::renames(space, "House".into());
            cx.update(|cx| hub.update(cx, |hub, cx| hub.change_space(theirs, cx)));
            until(cx, "their name", |cx| is_named("House", cx)).await;
            assert_eq!(leaves(cx), ("House".to_owned(), false), "you typed nothing");

            let typed = window.update(cx, |_, window, cx| {
                let name = form.read(cx).name.clone();
                name.update(cx, |field, cx| {
                    field.replace_all("Home  lab".to_owned(), window, cx)
                });
            });
            typed.unwrap();
            draws(1, window, cx).await;
            assert_eq!(leaves(cx), ("Home lab".to_owned(), true));
            assert_eq!(
                cx.update(|cx| is_named("Home lab", cx)),
                Some(()),
                "at once"
            );
            assert_eq!(leaves(cx), ("Home lab".to_owned(), false));

            let mock = cx.update(|cx| hub.read(cx).mock().unwrap());
            until(cx, "the gateway's new name", |_| {
                (mock.space_name(space).as_deref() == Some("Home lab")).then_some(())
            })
            .await;
            mock.refuse_space_updates(Some("no"));
            let edited = window.update(cx, |_, window, cx| {
                form.update(cx, |form, cx| {
                    form.types("Attic", window, cx);
                    form.names_it(window, cx);
                    form.its.icon.tint = Some(2);
                    form.its.name.clone()
                })
            });
            assert_eq!(edited.unwrap(), "Attic");
            until(cx, "the name from before", |cx| is_named("Home lab", cx)).await;
            cx.update(|cx| {
                let form = form.read(cx);
                assert_eq!(form.name_value(cx), "Home lab");
                assert_eq!(form.its.icon.tint, Some(2), "what wasn't sent yet stays");
            });
        });
    }

    fn png_bytes(rgba: [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(16, 16, |x, y| {
            let color = if (4..12).contains(&x) && (4..12).contains(&y) {
                rgba
            } else {
                [0, 0, 0, 0]
            };
            image::Rgba(color)
        });
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::from(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn icon_edits_and_image_uploads_update_sidebar_and_form_immediately() {
        let name = "spaces::form::window_tests::icon_edits_and_image_uploads_update_sidebar_and_form_immediately";
        runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
            let hub = cx.update(|cx| shell.read(cx).hub.clone());
            let (space, its) = cx.update(|cx| {
                let spaces = &hub.read(cx).index.spaces;
                let home = spaces.iter().find(|(_, its)| its.name == "Home").unwrap();
                (*home.0, home.1.clone())
            });
            let form = window
                .update(cx, |_, window, cx| {
                    cx.new(|cx| {
                        let around = (hub.clone(), Spots::default());
                        SpaceForm::to_change(space, &its, around, window, cx)
                    })
                })
                .unwrap();
            assert!(
                cx.update(|cx| form.read(cx).shows_icon()),
                "Space settings keeps the icon picker"
            );

            let notifications = std::rc::Rc::new(std::cell::Cell::new(0usize));
            let count = notifications.clone();
            let _watch = cx.update(|cx| cx.observe(&form, move |_, _| count.set(count.get() + 1)));

            let sidebar_icon = |cx: &mut App| {
                shell.update(cx, |shell, cx| {
                    shell
                        .sidebar
                        .read(cx)
                        .sections(cx)
                        .into_iter()
                        .flat_map(|section| section.rows)
                        .find_map(|row| row.space.filter(|s| s.id == space).map(|s| s.icon))
                        .expect("Home space is in the sidebar")
                })
            };

            window
                .update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        form.picks(
                            |icon| {
                                icon.tint = Some(4);
                                icon.glyph = Some("rocket".into());
                            },
                            window,
                            cx,
                        );
                    });
                })
                .unwrap();
            until(cx, "sidebar tint and glyph", |cx| {
                let icon = sidebar_icon(cx);
                (icon.tint == 4 && icon.glyph == Some("rocket")).then_some(())
            })
            .await;

            window
                .update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        form.letters.update(cx, |field, cx| {
                            field.set_value("hl".to_owned(), window, cx);
                        });
                        form.typed_letters(cx);
                        form.letters_done(window, cx);
                    });
                })
                .unwrap();
            until(cx, "sidebar monogram", |cx| {
                let icon = sidebar_icon(cx);
                (icon.glyph.is_none() && icon.label == "HL").then_some(())
            })
            .await;

            let red = png_bytes([220, 40, 30, 255]);
            let red_sum = meh_link::icons::sum_of(&red);
            window
                .update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        form.letters.update(cx, |field, cx| {
                            field.focus(window, cx);
                            field.set_value("XY".to_owned(), window, cx);
                        });
                        form.typed_letters(cx);
                        form.takes_an_image(red.clone(), window, cx);
                    });
                })
                .unwrap();
            until(cx, "first uploaded image in sidebar and icon cache", |cx| {
                let icon = sidebar_icon(cx);
                let has_sum = icon.image.as_ref().is_some_and(|img| img.sum == red_sum);
                let loaded = hub.read(cx).icon_by_sum(&red_sum).is_some();
                let form_settled = form
                    .read(cx)
                    .its
                    .icon
                    .image
                    .as_ref()
                    .is_some_and(|img| img.sum == red_sum)
                    && form.read(cx).letters.read(cx).value().is_empty();
                (has_sum && loaded && form_settled).then_some(())
            })
            .await;
            draws(2, window, cx).await;

            let blue = png_bytes([30, 100, 220, 255]);
            let blue_sum = meh_link::icons::sum_of(&blue);
            assert_ne!(red_sum, blue_sum);
            let before_notify = notifications.get();
            window
                .update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        form.letters.update(cx, |field, cx| {
                            field.focus(window, cx);
                            field.set_value("42".to_owned(), window, cx);
                        });
                        form.typed_letters(cx);
                        form.takes_an_image(blue.clone(), window, cx);
                    });
                })
                .unwrap();
            until(
                cx,
                "replaced image in sidebar and old image evicted",
                |cx| {
                    let icon = sidebar_icon(cx);
                    let has_blue = icon.image.as_ref().is_some_and(|img| img.sum == blue_sum);
                    let blue_loaded = hub.read(cx).icon_by_sum(&blue_sum).is_some();
                    let red_evicted = hub.read(cx).icon_by_sum(&red_sum).is_none();
                    let letters_cleared = form.read(cx).letters.read(cx).value().is_empty();
                    (has_blue && blue_loaded && red_evicted && letters_cleared).then_some(())
                },
            )
            .await;
            assert!(
                notifications.get() > before_notify,
                "SpaceForm must be notified when the new image finishes loading"
            );
            let settled_notify = notifications.get();
            cx.update(|cx| hub.update(cx, |_, cx| cx.notify()));
            assert_eq!(
                notifications.get(),
                settled_notify,
                "SpaceForm must not re-render on unrelated hub notifications"
            );
            draws(2, window, cx).await;

            let before_reload_notify = notifications.get();
            cx.update(|cx| {
                hub.update(cx, |hub, cx| {
                    hub.forget_icons(cx);
                    hub.icons.mark_in_flight_for_test(&blue_sum);
                    let index = Box::new(hub.index.clone());
                    hub.told(
                        meh_client::link::Told::News(meh_link::api::News::All { index }),
                        cx,
                    );
                });
            });
            until(cx, "icon reloads after News::All resets in-flight", |cx| {
                hub.read(cx).icon_by_sum(&blue_sum).map(|_| ())
            })
            .await;
            assert!(
                notifications.get() > before_reload_notify,
                "SpaceForm must re-render when icon cache reloads even when SpaceSummary is unchanged"
            );

            window
                .update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        form.picks(|icon| *icon = IconOverride::default(), window, cx);
                    });
                })
                .unwrap();
            until(cx, "reset icon in sidebar and icon cache cleared", |cx| {
                let icon = sidebar_icon(cx);
                let cleared = icon.image.is_none() && icon.glyph.is_none();
                let blue_evicted = hub.read(cx).icon_by_sum(&blue_sum).is_none();
                (cleared && blue_evicted).then_some(())
            })
            .await;

            window
                .update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        let stale_rev = form.next_icon_rev();
                        form.picks(|icon| icon.glyph = Some("sparkles".into()), window, cx);
                        assert_ne!(form.icon_rev, stale_rev);
                        form.apply_picked_image(stale_rev, Ok(red.clone()), window, cx);
                        assert_eq!(
                            form.its.icon.glyph.as_deref(),
                            Some("sparkles"),
                            "stale async image picker read must not overwrite a newer icon edit"
                        );
                        assert!(
                            !form.is_uploading,
                            "stale async image picker read must not trigger an upload"
                        );
                    });
                })
                .unwrap();

            window
                .update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        form.picks(|icon| icon.tint = Some(3), window, cx);
                        form.takes_an_image(red.clone(), window, cx);
                        assert!(!form.is_uploading, "the colour has to arrive first");
                    });
                })
                .unwrap();
            until(cx, "the image that was chosen last", |cx| {
                let image = sidebar_icon(cx).image;
                let is_shown = image.is_some_and(|image| image.sum == red_sum);
                let is_settled = !hub.read(cx).board.is_changing_icon(space);
                (is_shown && is_settled && !form.read(cx).is_uploading).then_some(())
            })
            .await;
        });
    }
}
