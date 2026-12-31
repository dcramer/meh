use crate::{
    app_state::AppState,
    cards::{CardEvent, CardMenuLine, MenuRun},
    groups::line_of_new,
    icon_tiles,
    panel::image_format,
    theme::look,
    ui::{self, Holes, Ring as _, Spots, Weight},
    ui_inspector::{self, Named as _},
};
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::*;
use meh_client::{
    project_icon::{self, PROJECT_TINT_COUNT},
    space_icon::{Mark, SpaceIcon},
    spaces::{
        BRIEF_HINT, NewSpace, Owner, changes, group_of_device, groups, linkable, owners,
        runs_directly_on,
    },
};
use meh_link::{
    api::{
        SpaceSummary,
        spaces::{CreateSpace, GLYPHS, SetSpaceIcon, SpaceIconOverride, UpdateSpace, valid_name},
    },
    copy::sentence,
    pairing::Bytes,
};
use meh_proto::id::{DeviceId, ProjectId, SpaceId};
use std::{rc::Rc, sync::Arc};

const EXAMPLE_NAME: &str = "Home";
const PREVIEW: Pixels = px(40.);
const SWATCH: Pixels = px(20.);
const MOST_LETTERS: usize = 2;

pub struct Submitted;

struct Existing {
    saved: SpaceSummary,
    seen: SpaceSummary,
    seen_before_saving: SpaceSummary,
    icons_rev: u64,
    is_saving: bool,
    next_image: Option<Vec<u8>>,
}

struct Picked {
    bytes: Arc<[u8]>,
    image: Arc<Image>,
}

pub struct SpaceForm {
    hub: Entity<AppState>,
    spots: Spots,
    holes: Holes,
    its: NewSpace,
    existing: Option<Existing>,
    is_promoting: bool,
    name: Entity<InputState>,
    letters: Entity<InputState>,
    brief: Entity<TextareaState>,
    picked: Option<Picked>,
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

fn glyph_name(glyph: &str) -> String {
    let first = glyph.split('-').next().unwrap_or(glyph);
    let mut letters = first.chars();
    let start = letters.next().map(|it| it.to_ascii_uppercase());
    start.into_iter().chain(letters).collect()
}

impl SpaceForm {
    pub fn to_create(
        its: NewSpace,
        around: (Entity<AppState>, Spots, Holes),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(its, None, false, around, window, cx)
    }

    pub fn to_promote(
        its: NewSpace,
        around: (Entity<AppState>, Spots, Holes),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(its, None, true, around, window, cx)
    }

    pub fn to_change(
        space: SpaceId,
        its: &SpaceSummary,
        around: (Entity<AppState>, Spots, Holes),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let existing = Existing {
            saved: its.clone(),
            seen: its.clone(),
            seen_before_saving: its.clone(),
            icons_rev: around.0.read(cx).icons_rev(),
            is_saving: false,
            next_image: None,
        };
        let its = NewSpace::of(space, its);
        Self::new(its, Some(existing), false, around, window, cx)
    }

    fn new(
        its: NewSpace,
        existing: Option<Existing>,
        is_promoting: bool,
        (hub, spots, holes): (Entity<AppState>, Spots, Holes),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (name, label) = (its.name.clone(), its.icon.base.label.clone());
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
        let brief = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(BRIEF_HINT)
                .auto_grow(4, 10)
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
            cx.subscribe_in(&brief, window, |form, field, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    form.its.brief = field.read(cx).value().to_string();
                    form.trouble = None;
                    cx.notify();
                }
            }),
        ];
        Self {
            hub,
            spots,
            holes,
            its,
            existing,
            is_promoting,
            name,
            letters,
            brief,
            picked: None,
            icon_rev: 0,
            is_uploading: false,
            is_renaming: false,
            trouble: None,
            _watching: watching,
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn types(&mut self, name: &str, brief: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name
            .update(cx, |field, cx| field.set_value(name.to_owned(), window, cx));
        self.brief.update(cx, |field, cx| {
            field.set_value(brief.to_owned(), window, cx)
        });
        self.its.brief = brief.to_owned();
        self.typed_name(cx);
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn focus_brief(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.brief.update(cx, |field, cx| field.focus(window, cx));
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn brief_value(&self, cx: &App) -> String {
        self.brief.read(cx).value().to_string()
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
    pub fn shows_icon_and_brief(&self) -> (bool, bool) {
        (
            !self.is_promoting,
            self.existing.is_none() && !self.is_promoting,
        )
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

    pub fn picture(&self) -> Option<Arc<[u8]>> {
        self.picked.as_ref().map(|its| its.bytes.clone())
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
        let Some(now) = index.spaces.get(&self.its.id) else {
            return;
        };
        let icons_changed = existing.icons_rev != icons_rev;
        existing.icons_rev = icons_rev;
        if existing.seen == *now {
            if icons_changed {
                cx.notify();
            }
            return;
        }
        existing.seen = now.clone();
        if !existing.is_saving {
            self.merges_what_was_seen(window, cx);
        } else if icons_changed {
            cx.notify();
        }
    }

    fn merges_what_was_seen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(existing) = &self.existing {
            let before = NewSpace::of(self.its.id, &existing.saved);
            self.merges(&before, existing.seen.clone(), window, cx);
        }
    }

    fn begins_saving(&mut self) {
        self.trouble = None;
        if let Some(existing) = &mut self.existing {
            existing.seen_before_saving = existing.seen.clone();
            existing.is_saving = true;
        }
    }

    fn ends_saving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(existing) = &mut self.existing else {
            return;
        };
        existing.is_saving = false;
        let next_image = existing.next_image.take();
        if existing.seen != existing.seen_before_saving {
            self.merges_what_was_seen(window, cx);
        }
        match next_image {
            Some(bytes) => self.uploads(bytes, window, cx),
            None => self.saves(window, cx),
        }
        cx.notify();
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
        let clears_letters = its.icon.base.label.is_none()
            && its.icon.base.image.is_some()
            && !self.letters.read(cx).value().is_empty();
        if clears_letters
            || (its.icon.base.label != self.its.icon.base.label
                && !is_typing(&self.letters, window, cx))
        {
            let label = its.icon.base.label.clone().unwrap_or_default();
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
        self.its.icon.base.label = letters;
        self.trouble = None;
        cx.notify();
    }

    fn letters_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.its.icon.base.label.clone().unwrap_or_default();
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
        self.its.icon.base.image = None;
        self.picked = None;
        if let Some(existing) = &mut self.existing {
            existing.next_image = None;
        }
    }

    fn picks(
        &mut self,
        change: impl FnOnce(&mut SpaceIconOverride),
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
        let Some(existing) = self.existing.as_ref().filter(|its| !its.is_saving) else {
            return;
        };
        let sent = self.its.clone();
        let changes = changes(&existing.saved, &sent);
        if changes.is_empty() {
            return;
        }
        self.begins_saving();
        let space = self.its.id;
        let updates = UpdateSpace { space, changes };
        let doing = self.hub.update(cx, |hub, cx| hub.does(updates, cx));
        cx.spawn_in(window, async move |form, cx| {
            let ended = doing.ended().await;
            let heard = form.update_in(cx, |form, window, cx| match ended {
                Some(Ok(now)) => {
                    form.merges(&sent, (*now).clone(), window, cx);
                    form.ends_saving(window, cx);
                }
                ended => {
                    form.goes_back(&sent, window, cx);
                    form.ends_saving(window, cx);
                    form.trouble = ended.and_then(Result::err).map(|why| why.words());
                }
            });
            if heard.is_ok() {
                doing.is_heard();
            }
        })
        .detach();
        cx.notify();
    }

    fn goes_back(&mut self, sent: &NewSpace, window: &mut Window, cx: &mut Context<Self>) {
        let space = self.its.id;
        let now = self
            .hub
            .read(cx)
            .index
            .spaces
            .get(&space)
            .cloned()
            .or_else(|| {
                self.existing
                    .as_ref()
                    .map(|existing| existing.saved.clone())
            });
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
            return self.uploads(bytes, window, cx);
        }
        let Some(format) = image_format(&bytes) else {
            self.trouble = Some("That isn't a PNG, JPEG, GIF or WebP image.".to_owned());
            return;
        };
        self.picked = Some(Picked {
            image: Arc::new(Image::from_bytes(format, bytes.clone())),
            bytes: bytes.into(),
        });
    }

    fn uploads(&mut self, bytes: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(existing) = self.existing.as_mut().filter(|its| its.is_saving) {
            existing.next_image = Some(bytes);
            return;
        }
        let sent = self.its.clone();
        self.begins_saving();
        let sets = SetSpaceIcon {
            space: self.its.id,
            bytes: Bytes(bytes),
        };
        self.is_uploading = true;
        let doing = self.hub.update(cx, |hub, cx| hub.does(sets, cx));
        cx.spawn_in(window, async move |form, cx| {
            let ended = doing.ended().await;
            let heard = form.update_in(cx, |form, window, cx| {
                form.is_uploading = false;
                if let Some(Ok(icon)) = &ended
                    && let Some(existing) = &mut form.existing
                {
                    let now = SpaceSummary {
                        icon: Some(SpaceIconOverride::from_image((**icon).clone())),
                        ..existing.seen.clone()
                    };
                    existing.seen_before_saving = existing.seen.clone();
                    form.merges(&sent, now, window, cx);
                }
                form.ends_saving(window, cx);
                if let Some(Err(why)) = ended {
                    form.trouble = Some(why.words());
                }
            });
            if heard.is_ok() {
                doing.is_heard();
            }
        })
        .detach();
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
        let hub = self.hub.clone();
        let (projects, mut icons) = {
            let index = &hub.read(cx).index;
            (
                linkable(index, self.its.group.as_ref()),
                project_icon::all(&index.state.projects),
            )
        };
        let left = projects
            .into_iter()
            .filter(|(id, _)| !self.its.linked_projects.contains(id));
        let lines = left.map(|(id, name)| {
            let mut line = Self::line(name, false, cx, move |form, window, cx| {
                form.toggles(id, window, cx)
            });
            line.project_icon = icons.remove(&id);
            line
        });
        let lines = lines.collect();
        self.offers("projects", "space-projects", lines, cx);
    }

    fn toggles(&mut self, project: ProjectId, window: &mut Window, cx: &mut Context<Self>) {
        self.its.toggle_project(project);
        self.saves(window, cx);
        cx.notify();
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

    fn render_preview(&self, shown: &SpaceIcon, cx: &App) -> AnyElement {
        if let Some(picked) = &self.picked {
            let picture = img(ImageSource::Image(picked.image.clone()));
            return picture
                .size(PREVIEW)
                .flex_none()
                .rounded(icon_tiles::tile_radius(PREVIEW))
                .object_fit(ObjectFit::Cover)
                .into_any_element();
        }
        icon_tiles::space_tile(shown, PREVIEW, self.hub.read(cx), cx).into_any_element()
    }

    fn render_icon(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.is_promoting {
            return None;
        }
        let look = look(cx);
        let name = self.name.read(cx).value();
        let name = Some(name.trim()).filter(|name| !name.is_empty());
        let shown = SpaceIcon::preview(name.unwrap_or(EXAMPLE_NAME), Some(&self.its.icon));
        let has_image = self.picked.is_some() || matches!(shown.mark(), Mark::Image(_));
        let preview = self.render_preview(&shown, cx);
        let swatches = (0..PROJECT_TINT_COUNT).map(|tint| {
            let (ground, _) = look.project_tint(tint);
            let on = !has_image && shown.tint == tint;
            div()
                .id(("space-tint", usize::from(tint)))
                .role(Role::Button)
                .named(format!("Icon colour {}", tint + 1))
                .aria_selected(on)
                .tab_index(0)
                .size(SWATCH)
                .rounded_full()
                .bg(ground)
                .cursor_pointer()
                .ring(look.focus)
                .border_2()
                .border_color(if on { look.text } else { ground })
                .on_click(cx.listener(move |form, _, window, cx| {
                    form.picks(|icon| icon.base.tint = Some(tint), window, cx)
                }))
        });
        let swatches: Vec<_> = swatches.collect();
        let glyphs = GLYPHS.into_iter().map(|glyph| {
            let on = !has_image && shown.glyph == Some(glyph);
            let id = SharedString::from(format!("space-glyph-{glyph}"));
            ui::icon_toggle(id, glyph, glyph_name(glyph), on, &self.holes, cx).on_click(
                cx.listener(move |form, _, window, cx| {
                    let glyph = (!on).then(|| glyph.to_owned());
                    form.picks(|icon| icon.glyph = glyph, window, cx)
                }),
            )
        });
        let glyphs: Vec<_> = glyphs.collect();
        let letters = ui::input(&self.letters).aria_label("Icon letters");
        let letters = div()
            .w(px(52.))
            .child(ui_inspector::field("Icon letters", letters));
        let words = if has_image { "Replace…" } else { "Image…" };
        let image = ui::button("space-image", words, Weight::Plain, cx)
            .children(ui::working(self.is_uploading, Weight::Plain, cx))
            .on_click(cx.listener(|form, _, window, cx| form.chooses_an_image(window, cx)));
        let is_own = self.picked.is_some() || !self.its.icon.is_empty();
        let reset = is_own.then(|| {
            ui::button("space-icon-reset", "Reset", Weight::Quiet, cx)
                .text_color(look.quiet)
                .on_click(cx.listener(|form, _, window, cx| {
                    form.letters
                        .update(cx, |field, cx| field.set_value("", window, cx));
                    form.picks(|icon| *icon = SpaceIconOverride::default(), window, cx)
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
                                .ml(px(-6.))
                                .flex()
                                .flex_wrap()
                                .gap(px(2.))
                                .children(glyphs),
                        )
                        .child(div().flex().gap(px(4.)).child(image).children(reset)),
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
        let look = look(cx);
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let projects = linkable(index, self.its.group.as_ref());
        if projects.is_empty() && self.its.linked_projects.is_empty() {
            return None;
        }
        let icons = project_icon::all(&index.state.projects);
        let (linked, left): (Vec<_>, Vec<_>) = projects
            .into_iter()
            .partition(|(id, _)| self.its.linked_projects.contains(id));
        let tags = linked.into_iter().map(|(id, name)| {
            let off = SharedString::from(format!("unlink-{id}"));
            let off = ui::tag_off(off, format!("Unlink {name}"), cx)
                .on_click(cx.listener(move |form, _, window, cx| form.toggles(id, window, cx)));
            let tile = icons
                .get(&id)
                .map(|icon| icon_tiles::project_tile_sized(icon, px(14.), hub, cx));
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .h(px(22.))
                .pl(px(if tile.is_some() { 4. } else { 7. }))
                .pr(px(4.))
                .rounded(ui::corner::SMALL)
                .bg(look.raise_3)
                .text_color(look.text)
                .text_size(ui::text::NOTE)
                .children(tile)
                .child(div().min_w_0().truncate().child(name))
                .child(off)
        });
        let tags: Vec<_> = tags.collect();
        let add = (!left.is_empty()).then(|| {
            div()
                .relative()
                .child(
                    ui::button("link-project", "Link a project…", Weight::Quiet, cx)
                        .text_color(look.quiet)
                        .on_click(cx.listener(|form, _, _, cx| form.offers_projects(cx))),
                )
                .child(self.spots.record("space-projects".into()))
        });
        Some(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(div().font_weight(FontWeight::MEDIUM).child("Projects"))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap(px(6.))
                        .children(tags)
                        .children(add),
                )
                .into_any_element(),
        )
    }

    fn render_brief(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = look(cx);
        (self.existing.is_none() && !self.is_promoting).then(|| {
            let field = Textarea::new(&self.brief)
                .bordered(false)
                .text_size(ui::text::CONTROL)
                .bg(look.raise_2)
                .aria_label("Brief");
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(ui::label("Brief", cx))
                .child(ui_inspector::field("Brief", field))
                .into_any_element()
        })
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
            .children(self.render_brief(cx))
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

    #[test]
    fn every_glyph_has_a_name_people_can_read() {
        assert_eq!(glyph_name("flask-conical"), "Flask");
        assert_eq!(glyph_name("house"), "House");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod window_tests {
    use super::*;
    use crate::linux::mock_shell::{draws, runs_in_a_window, until};
    use meh_client_mock::Scenario;
    use meh_link::api::spaces::SpaceChange;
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
                    let around = (hub.clone(), Spots::default(), Holes::default());
                    let form = SpaceForm::to_change(space, &its, around, window, cx);
                    form.focus_name(window, cx);
                    form
                })
            });
            let form = form.unwrap();
            let is_named = |name: &'static str, cx: &App| {
                let form = form.read(cx);
                let existing = form.existing.as_ref().unwrap();
                let there = &hub.read(cx).index.spaces[&space].name;
                (form.its.name == name && there == name && !existing.is_saving).then_some(())
            };
            let leaves = |cx: &mut AsyncApp| {
                let left = window.update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        form.names_it(window, cx);
                        let is_saving = form.existing.as_ref().unwrap().is_saving;
                        (form.name.read(cx).value().to_string(), is_saving)
                    })
                });
                left.unwrap()
            };

            let theirs = UpdateSpace {
                space,
                changes: vec![SpaceChange::Name {
                    name: "House".into(),
                }],
            };
            cx.update(|cx| hub.update(cx, |hub, cx| drop(hub.does(theirs, cx))));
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
            until(cx, "your name", |cx| is_named("Home lab", cx)).await;
            assert_eq!(leaves(cx), ("Home lab".to_owned(), false));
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
                        let around = (hub.clone(), Spots::default(), Holes::default());
                        SpaceForm::to_change(space, &its, around, window, cx)
                    })
                })
                .unwrap();

            let notifications = std::rc::Rc::new(std::cell::Cell::new(0usize));
            let count = notifications.clone();
            let _watch = cx.update(|cx| cx.observe(&form, move |_, _| count.set(count.get() + 1)));

            let sidebar_icon = |cx: &mut App| {
                shell.update(cx, |shell, cx| {
                    shell
                        .listed(cx)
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
                                icon.base.tint = Some(4);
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
                    .base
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
                        form.picks(|icon| *icon = SpaceIconOverride::default(), window, cx);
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
                        let before_name = form.its.name.clone();
                        let mut sent = form.its.clone();
                        sent.name = "Failed rename".to_owned();
                        form.its.name = "Failed rename".to_owned();
                        form.its.icon.base.tint = Some(2);
                        form.goes_back(&sent, window, cx);
                        assert_eq!(
                            form.its.name, before_name,
                            "the failed field reverts to server state"
                        );
                        assert_eq!(
                            form.its.icon.base.tint,
                            Some(2),
                            "queued edit made while failed save was in flight must survive goes_back()"
                        );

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
        });
    }
}
