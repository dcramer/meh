mod pages;

use crate::{
    edge::Edge,
    hub::Status,
    look::look,
    names::Named as _,
    over::{Line, then},
    rows::needs_you,
    shell::{At, Shell, logo_with_face},
    titlebar,
    ui::{self, Lit as _, Ring as _, RingGroup, shortcut},
    zoom,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    compose, extensions, questions,
    sidebar::{self, Group, Marks, Page, Row, Section},
    skills, words,
};
use meh_link::api::threads::{
    ArchiveThread, DeleteThread, DetachThread, PinThread, RenameThread, RestoreThread,
};
use meh_proto::{id::ThreadId, thread::State};
use std::rc::Rc;

const BETWEEN: Pixels = px(1.);
const ABOVE_FIRST: Pixels = px(4.);
const ABOVE_PROJECT: Pixels = px(14.);
const LINE: Pixels = px(30.);
const SECTION_HEAD: Pixels = px(30.);
const ROW: Pixels = px(28.);
const PINNED_ROW: Pixels = px(44.);
const SUBTHREAD: Pixels = px(26.);
const BELOW_FAMILY: Pixels = px(4.);
const AROUND_WORDS: Pixels = px(7.);
const TITLE: Pixels = px(20.);
const MORE: Pixels = px(22.);
const PROJECT_BUTTONS: Pixels = px(54.);

#[derive(Clone)]
struct Dragged {
    thread: ThreadId,
    title: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        div()
            .px(px(10.))
            .py(px(5.))
            .rounded(px(6.))
            .bg(look.raise_3)
            .text_color(look.text)
            .font_family(crate::look::SANS)
            .text_size(ui::CONTROL)
            .child(self.title.clone())
    }
}

impl Shell {
    pub fn has_something_waiting(&self, page: Page, cx: &App) -> bool {
        let index = &self.hub.read(cx).index;
        match page {
            Page::Devices => self.a_device_needs_you(cx),
            Page::Extensions => extensions::one_needs_setup(index),
            Page::Skills => {
                let mut sources = skills::sources(index).into_iter();
                sources.any(|source| source.is.review.is_some())
            }
            _ => false,
        }
    }

    fn render_pages(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let pages =
            Page::ALL.into_iter().map(|page| {
                let on = self.at.page() == Some(page) && !self.shows_trouble;
                let waits = self.has_something_waiting(page, cx);
                div()
                    .id(page.name())
                    .role(Role::Link)
                    .named(page.name())
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(11.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_color(if on { look.text } else { look.quiet })
                    .lit(on.then_some(look.pick), look.hover)
                    .ring(look.focus)
                    .child(div().flex_1().child(page.name()))
                    .children(waits.then(|| needs_you(cx)))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.go(At::Settings(page), window, cx)
                    }))
            });
        let pages: Vec<_> = pages.collect();
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.widths(window).sidebar()))
            .h_full()
            .bg(look.rail)
            .text_size(ui::CONTROL)
            .child(self.render_sidebar_head(window, cx))
            .child(
                div().px(px(8.)).pb(px(10.)).child(
                    line(
                        "threads-again",
                        "arrow-left",
                        "Back to threads",
                        "",
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|shell, _, window, cx| shell.leave_settings(window, cx))),
                ),
            )
            .child(
                div()
                    .id("pages")
                    .role(Role::Navigation)
                    .flex()
                    .flex_col()
                    .gap(BETWEEN)
                    .px(px(8.))
                    .children(pages),
            )
            .child(div().flex_1())
            .children(self.render_trouble_line(cx))
            .child(div().h(px(8.)))
            .child(self.render_edge(Edge::Sidebar, cx))
            .into_any_element()
    }

    pub fn listed(&mut self, cx: &App) -> Vec<Section> {
        let hub = self.hub.read(cx);
        self.showing.open = self.at.thread();
        self.showing.unsent = hub.not_sent();
        sidebar::sections(&hub.index, &self.showing, meh_client::now_ms())
    }

    pub fn render_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let settings = self.at.page().is_some();
        if settings {
            return self.render_pages(window, cx);
        }
        let sections = self.listed(cx);
        let hub = self.hub.read(cx);
        let has_pinned = sections
            .first()
            .is_some_and(|section| section.group == Group::Pinned);
        let empty =
            hub.index.state.real_projects().next().is_none() && hub.status == Status::Online;
        let new = matches!(self.at, At::New(_)) && !self.shows_trouble;
        let is_cut_off = self.is_disconnected(cx);
        let mut working_ids = Vec::new();
        if !is_cut_off {
            for section in &sections {
                if section
                    .hides
                    .is_some_and(|hidden| hidden.state == State::Working && hidden.is_working)
                {
                    let sid = section_id(section.group);
                    working_ids.push(SharedString::from(format!("fold-{sid}")).into());
                }
                for row in &section.rows {
                    if row.state == State::Working && row.is_working {
                        working_ids
                            .push(SharedString::from(format!("thread-{}", row.thread)).into());
                    }
                }
            }
        }
        let rings = RingGroup {
            items: Rc::new(working_ids),
            spots: self.spots.clone(),
            container: "threads",
        };
        let mut list = div()
            .id("threads")
            .role(Role::Navigation)
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .pb(px(12.));
        let pages = self.render_pages_of_extensions(cx);
        let has_pages = pages.is_some();
        list = list.children(pages);
        if !has_pinned && cx.has_active_drag() && self.held_edge(cx).is_none() {
            let drop = div().child(self.render_drop_to_pin(cx));
            list = list.child(self.places.label("drop", drop, cx));
        }
        if empty {
            list = list.child(
                line("add-project", "folder-plus", "Add a project", "", false, cx)
                    .on_click(cx.listener(|shell, _, window, cx| shell.add_project(window, cx))),
            );
        }
        for (index, section) in sections.into_iter().enumerate() {
            let first = index == 0 && !has_pages && !empty;
            list = list.child(self.render_section(section, first, &rings, cx));
        }
        let list = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.spots.record("threads".into()))
            .child(list);
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.widths(window).sidebar()))
            .h_full()
            .bg(look.rail)
            .text_size(ui::CONTROL)
            .child(self.render_sidebar_head(window, cx))
            .child(
                div().px(px(8.)).child(
                    line("new", "plus", "New thread", &shortcut("N"), new, cx)
                        .on_click(cx.listener(|shell, _, window, cx| shell.new_thread(window, cx))),
                ),
            )
            .child(list)
            .children(self.render_trouble_line(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .p(px(8.))
                    .pr(px(10.))
                    .child(
                        line("settings", "settings", "Settings", "", settings, cx)
                            .flex_1()
                            .on_click(cx.listener(|shell, _, window, cx| {
                                shell.go(At::Settings(Page::General), window, cx)
                            })),
                    )
                    .child(self.render_activity_button(cx))
                    .child(self.render_bell(cx)),
            )
            .child(self.render_edge(Edge::Sidebar, cx))
            .into_any_element()
    }

    fn render_sidebar_head(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let jump = format!("Jump to anything, {}", shortcut("K"));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(titlebar::HEADER))
            .pl(zoom::room_for_lights(window, px(14.), cx))
            .pr(px(10.))
            .child(logo_with_face(self.hub.read(cx).trouble_line().is_some(), cx).flex_1())
            .child(
                ui::icon_button("jump", "search", jump, &self.holes, cx)
                    .occlude()
                    .on_click(cx.listener(|shell, _, window, cx| shell.show_jump(window, cx))),
            )
            .child(self.render_sidebar_toggle(window, cx))
    }

    fn render_trouble_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let trouble = hub.trouble_line()?;
        if self.at == At::Nothing && !matches!(hub.status, Status::TooOld) {
            return None;
        }
        let waiting = hub.board.waiting();
        let right = if waiting > 0 {
            format!("{waiting} unsent")
        } else {
            self.trouble_since(cx).unwrap_or_default()
        };
        let look = look(cx);
        let icon_color = if trouble.is_warning {
            look.needs_you
        } else {
            look.failed
        };
        let words = SharedString::from(trouble.words);
        let line = div()
            .id("trouble")
            .role(Role::Button)
            .named(words.clone())
            .tab_index(0)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(LINE)
            .px(AROUND_WORDS)
            .rounded(px(6.))
            .cursor_pointer()
            .lit(self.shows_trouble.then_some(look.pick), look.hover)
            .ring(look.focus)
            .child(ui::icon(trouble.icon).text_color(icon_color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(look.text)
                    .child(words),
            )
            .when(!right.is_empty(), |it| {
                it.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(look.faint)
                        .font_features(ui::even_digits())
                        .child(right),
                )
            })
            .on_click(cx.listener(|shell, _, window, cx| shell.show_trouble(window, cx)));
        Some(div().px(px(8.)).pt(px(6.)).child(line).into_any_element())
    }

    fn render_drop_to_pin(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look(cx);
        div()
            .mt(px(8.))
            .h(px(34.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .bg(look.pick)
            .text_color(look.quiet)
            .child("Drop here to pin")
            .drag_over::<Dragged>(move |style, _, _, _| style.bg(look.raise_3))
            .on_drop(cx.listener(|shell, dragged: &Dragged, window, cx| {
                shell.drop_row(dragged.thread, true, window, cx)
            }))
    }

    fn render_section(
        &self,
        section: Section,
        is_first: bool,
        rings: &RingGroup,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = look(cx);
        let shown_in = section.group;
        let id = section_id(shown_in);
        let is_pinned = shown_in == Group::Pinned;
        let name = if is_pinned {
            let heading = div()
                .flex()
                .items_center()
                .h(SECTION_HEAD)
                .px(AROUND_WORDS)
                .text_size(px(15.))
                .text_color(look.text)
                .font_weight(FontWeight::SEMIBOLD)
                .child(div().min_w_0().truncate().child(section.name.clone()));
            self.places.label(format!("name-{id}"), heading, cx)
        } else {
            let heading = self
                .render_section_name(&id, &section, rings, cx)
                .text_size(px(15.))
                .text_color(look.text)
                .font_weight(FontWeight::SEMIBOLD);
            self.places.label(format!("name-{id}"), heading, cx)
        };
        div()
            .id(SharedString::from(format!("rows-{id}")))
            .flex()
            .flex_col()
            .gap(BETWEEN)
            .mt(if is_first { ABOVE_FIRST } else { ABOVE_PROJECT })
            .child(name)
            .children(section.rows.into_iter().map(|row| {
                let is_pin = is_pinned && row.is_top();
                self.render_row(row, is_pin, rings, cx)
            }))
            .drag_over::<Dragged>(move |style, _, _, _| style.bg(look.pick))
            .on_drop(cx.listener(move |shell, dragged: &Dragged, window, cx| {
                shell.drop_row(dragged.thread, is_pinned, window, cx)
            }))
    }

    fn render_section_name(
        &self,
        id: &str,
        section: &Section,
        rings: &RingGroup,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = look(cx);
        let group = SharedString::from(format!("section-{id}"));
        let fold_id = SharedString::from(format!("fold-{id}"));
        let is_folded = section.is_folded;
        let does = if is_folded { "Unfold" } else { "Fold" };
        let hides = section.hides;
        let says = hides.map(|hidden| format!(", {}", hidden.says));
        let says = says.unwrap_or_default();
        let is_cut_off = self.is_disconnected(cx);
        let mark = hides.map(|hidden| {
            let mark_id = format!("mark-{id}");
            let (state, is_working) = (hidden.state, hidden.is_working && !is_cut_off);
            let wave = (state == State::Working && is_working)
                .then(|| (fold_id.clone().into(), rings.clone()));
            in_marks(ui::live_mark_in_group(
                state, is_working, mark_id, wave, &self.news, &look, cx,
            ))
            .ml_auto()
        });
        let name = |arrow: Option<&'static str>| {
            let arrow = arrow.map(|name| ui::icon(name).size(px(12.)).text_color(look.faint));
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .gap(px(4.))
                .pl(AROUND_WORDS)
                .child(div().min_w_0().truncate().child(section.name.clone()))
                .children(arrow)
        };
        let at_rest = name(is_folded.then_some("chevron-right"))
            .pr(px(7.))
            .children(mark)
            .group_hover(group.clone(), |style| style.invisible());
        let pointed_at = name(Some(if is_folded {
            "chevron-right"
        } else {
            "chevron-down"
        }))
        .right(PROJECT_BUTTONS)
        .invisible()
        .group_hover(group.clone(), |style| style.visible());
        let shown_in = section.group;
        let more = shown_in.project().map(|project| {
            let name = SharedString::from(format!("more-{id}"));
            ui::icon_button(name, "ellipsis", "Project settings", &self.holes, cx)
                .size(px(24.))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    shell.go(At::Project(project), window, cx)
                }))
        });
        let starts = match shown_in {
            Group::Chats => "New chat".to_owned(),
            _ => format!("New thread in {}", section.name),
        };
        let new = ui::icon_button(
            SharedString::from(format!("new-in-{id}")),
            "plus",
            starts,
            &self.holes,
            cx,
        );
        div()
            .group(group.clone())
            .relative()
            .h(SECTION_HEAD)
            .child(self.spots.record(fold_id.clone().into()))
            .child(
                div()
                    .id(fold_id)
                    .role(Role::Button)
                    .named(format!("{does} {}{says}", section.name))
                    .tab_index(0)
                    .relative()
                    .size_full()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .ring(look.focus)
                    .child(at_rest)
                    .child(pointed_at)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.fold(shown_in, cx))),
            )
            .child(
                div()
                    .absolute()
                    .right(px(3.))
                    .top(px(3.))
                    .flex()
                    .invisible()
                    .group_hover(group, |style| style.visible())
                    .children(more)
                    .child(
                        new.size(px(24.))
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                cx.stop_propagation();
                                match shown_in.project() {
                                    Some(project) => shell.go(At::New(Some(project)), window, cx),
                                    None => shell.new_chat(window, cx),
                                }
                            })),
                    ),
            )
    }

    fn fold(&mut self, group: Group, cx: &mut Context<Self>) {
        let its: Vec<_> = match group {
            Group::Chats => self.hub.read(cx).index.state.chats().collect(),
            _ => group.project().into_iter().collect(),
        };
        let folded = &mut self.showing.folded;
        let is_folded = its.iter().any(|id| folded.contains(id));
        for id in its {
            match is_folded {
                true => folded.remove(&id),
                false => folded.insert(id),
            };
        }
        let folded = folded.clone();
        self.keep(cx, |kept| kept.folded = folded);
    }

    fn render_row(
        &self,
        row: Row,
        is_pin: bool,
        rings: &RingGroup,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let thread = row.thread;
        let key = thread.to_string();
        let selected = self.at == At::Thread(thread) && !self.shows_trouble;
        let group = SharedString::from(format!("row-{key}"));
        let title = SharedString::from(row.title.clone());
        let within = row.project.as_ref();
        let within = within.map(|project| format!(", in {project}"));
        let within = within.unwrap_or_default();
        let state = match row.says {
            "" => String::new(),
            says => format!(", {says}"),
        };
        let is_for_you = row.state.is_for_you();
        let tip = row
            .project
            .clone()
            .map(|project| ui::tip_in_list(project, &self.holes));
        let id = SharedString::from(format!("thread-{key}"));
        let own = id.clone();
        let is_cut_off = self.is_disconnected(cx);
        let is_working = row.is_working && !is_cut_off;
        let wave =
            (row.state == State::Working && is_working).then(|| (id.clone().into(), rings.clone()));
        let mark = in_marks(ui::live_mark_in_group(
            row.state,
            is_working,
            format!("mark-{key}"),
            wave,
            &self.news,
            &look,
            cx,
        ))
        .h(TITLE);
        let beside_project =
            (!row.is_top())
                .then(|| row.project.clone())
                .flatten()
                .map(|project| {
                    div()
                        .flex_initial()
                        .min_w_0()
                        .max_w(px(96.))
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(look.faint)
                        .child(project)
                });
        let (pr, detail) = (row.pr.as_ref(), row.detail.clone());
        let detail = (pr.is_some() || !detail.is_empty()).then(|| {
            div()
                .flex_none()
                .text_size(px(12.))
                .font_weight(FontWeight::NORMAL)
                .text_color(look.faint)
                .font_features(ui::even_digits())
                .flex()
                .items_center()
                .gap(px(5.))
                .children(pr.map(|pr| ui::pr(pr.icon, pr.tone, &look).size(px(12.))))
                .when(!detail.is_empty(), |it| it.child(detail))
        });
        let more_id = SharedString::from(format!("menu-{key}"));
        let more = ui::icon_button(more_id, "ellipsis", "More", &self.holes, cx)
            .size(MORE)
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                let at = shell.spots.menu(own.clone());
                shell.show_thread_menu(thread, at, window, cx);
                shell.menu_is_of(thread);
            }));
        let has_menu = self.has_menu_of(thread);
        let at_rest = |it: Div| {
            if has_menu {
                it.invisible()
            } else {
                it.group_hover(group.clone(), |style| style.invisible())
            }
        };
        let pointed_at = |it: Div| {
            if has_menu {
                it
            } else {
                it.invisible()
                    .group_hover(group.clone(), |style| style.visible())
            }
        };
        let pinned_project = is_pin
            .then(|| row.project.clone())
            .flatten()
            .map(|project| {
                div()
                    .h(px(16.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(look.quiet)
                    .truncate()
                    .child(project)
            });
        let line = div()
            .id(id.clone())
            .role(Role::Link)
            .named(format!("{}{within}{state}", row.title))
            .tab_index(0)
            .group(group.clone())
            .relative()
            .flex()
            .when(is_pin, |it| it.items_start().pt(px(4.)))
            .when(!is_pin, |it| it.items_center())
            .gap(px(8.))
            .h(height(&row, is_pin))
            .px(AROUND_WORDS)
            .rounded(px(6.))
            .cursor_pointer()
            .text_size(if row.is_top() { ui::CONTROL } else { px(13.5) })
            .text_color(if selected || is_for_you {
                look.text
            } else if row.is_top() {
                look.thread
            } else {
                look.quiet
            })
            .when(is_for_you, |line| line.font_weight(FontWeight::SEMIBOLD))
            .lit(selected.then_some(look.pick), look.hover)
            .when(has_menu && !selected, |line| line.bg(look.hover))
            .ring(look.focus)
            .child(self.spots.record(id.clone().into()))
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(TITLE)
                            .child(at_rest(
                                div().flex_1().min_w_0().truncate().child(title.clone()),
                            ))
                            .children(beside_project.map(at_rest))
                            .children(detail.map(at_rest))
                            .child(pointed_at(
                                div()
                                    .flex()
                                    .items_center()
                                    .min_w_0()
                                    .absolute()
                                    .left_0()
                                    .right(MORE)
                                    .h(TITLE)
                                    .child(div().min_w_0().truncate().child(title.clone())),
                            ))
                            .child(pointed_at(
                                div()
                                    .absolute()
                                    .right(px(-3.))
                                    .top((TITLE - MORE) / 2.)
                                    .child(more),
                            )),
                    )
                    .children(pinned_project),
            )
            .when_some(tip, |line, tip| line.tooltip(tip))
            .on_key_down(cx.listener(move |shell, event: &KeyDownEvent, window, cx| {
                let pressed = &event.keystroke;
                if pressed.key == "menu" || (pressed.key == "f10" && pressed.modifiers.shift) {
                    cx.stop_propagation();
                    let at = shell.spots.menu(id.clone());
                    shell.show_thread_menu(thread, at, window, cx);
                    shell.menu_is_of(thread);
                }
            }))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.go(At::Thread(thread), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    shell.show_thread_menu(thread, event.position, window, cx);
                    shell.menu_is_of(thread);
                }),
            )
            .when(row.is_top(), |line| {
                line.on_drag(Dragged { thread, title }, |dragged, _, _, cx| {
                    cx.new(|_| dragged.clone())
                })
            });
        let ends = !row.is_top() && !row.goes_on;
        let row = div().when(ends, |it| it.pb(BELOW_FAMILY)).child(line);
        self.places
            .row(thread.to_string(), row, look.rail, cx)
            .into_any_element()
    }

    fn drop_row(
        &mut self,
        thread: ThreadId,
        pinned: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.places
            .dropped(thread.to_string(), window.mouse_position());
        self.pin(thread, pinned, cx);
    }

    pub fn pin(&mut self, thread: ThreadId, pinned: bool, cx: &mut Context<Self>) {
        self.tell(PinThread { thread, pinned }, cx);
    }

    pub fn show_thread_menu(
        &mut self,
        thread: ThreadId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let Some(listed) = hub.index.threads.get(&thread) else {
            return;
        };
        let (title, pinned, archived, has_expired) = (
            listed.summary.title.clone(),
            listed.summary.pinned,
            listed.summary.archived.is_some(),
            listed.summary.has_expired(),
        );
        let can_set_a_goal = compose::can_set_a_goal(&hub.index, listed);
        let online = hub.index.device(listed.worker).is_online();
        let worker = hub.device_name(listed.worker);
        let rename = title.clone();
        let marks = Marks::of(listed).map(|marks| {
            Line::new(marks.words(), move |shell: &mut Self, _, cx| match marks {
                Marks::Read => shell.read(thread, cx),
                Marks::Unread => shell.leave_unread(thread, cx),
            })
        });
        let mut lines = vec![
            Line::new(if pinned { "Unpin" } else { "Pin" }, move |shell, _, cx| {
                shell.pin(thread, !pinned, cx)
            })
            .by_key('p'),
            Line::new("Rename", move |shell, window, cx| {
                shell.ask_for(
                    "Rename this thread",
                    &rename,
                    "Rename",
                    move |shell, title, _, cx| {
                        shell.tell(
                            RenameThread {
                                thread,
                                title,
                                was: None,
                            },
                            cx,
                        );
                    },
                    window,
                    cx,
                );
            })
            .by_key('r'),
            Line::new("Copy link", move |shell, _, cx| {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the menu is gone, so a toast says it"
                )]
                cx.write_to_clipboard(ClipboardItem::new_string(meh_client::link_to(thread)));
                shell.done_unseen("Copied the link", cx);
            })
            .by_key('c'),
            Line::new("Open in new window", move |_, _, cx| {
                Self::open_beside(At::Thread(thread), cx)
            })
            .by_key('o'),
            Line::default(),
        ];
        if meh_client::parent(&hub.index, thread).is_some() && !has_expired {
            let detach = Line::new("Make top-level", move |shell: &mut Self, _, cx| {
                shell.tell(DetachThread { thread, was: None }, cx)
            });
            lines.insert(2, detach.by_key('m'));
        }
        if can_set_a_goal {
            let sets = Line::new("Set a goal", move |shell: &mut Self, window, cx| {
                shell.set_goal(thread, window, cx)
            });
            lines.insert(2, sets.by_key('g'));
        }
        if let Some(marks) = marks {
            lines.insert(1, marks.by_key('u'));
        }
        let away = if archived {
            Line::new("Restore", move |shell, _, cx| {
                shell.tell(RestoreThread { thread }, cx)
            })
        } else {
            let asks = sidebar::archiving_stops(&hub.index, thread).is_some();
            let name = if asks { "Archive…" } else { "Archive" };
            Line::new(name, move |shell, window, cx| {
                shell.archive_or_ask(thread, window, cx);
            })
        };
        if !has_expired {
            lines.push(away.by_key('a'));
        }
        let below = meh_link::api::family(&hub.index.threads, thread).len() as u64;
        let is_chat = hub.index.state.is_for_chats(listed.project);
        let what = match below {
            0 => "Its conversation".to_owned(),
            1 => "It and its subthread".to_owned(),
            _ => format!("It and its {}", words::count(below, "subthread")),
        };
        let commits = questions::commits_after_deleting(&hub.index, thread);
        let when = if online {
            String::new()
        } else {
            format!(", once {worker} is back online")
        };
        if !has_expired {
            lines.push(Line::default());
        }
        lines.push(Line {
            danger: true,
            key: Some('d'),
            ..Line::new("Delete…", move |shell, window, cx| {
                shell.confirm_removal(
                    format!("Delete “{title}”?"),
                    if is_chat {
                        format!("{what} and its files are gone for good{when}.")
                    } else {
                        format!(
                            "{what} and anything not committed are gone for good{when}. {commits}"
                        )
                    },
                    vec![],
                    "Delete thread",
                    then(move |shell, window, cx| {
                        shell.put_away(DeleteThread { thread }, window, cx);
                    }),
                    window,
                    cx,
                );
            })
        });
        let mut every = self.pull_request_lines(thread, cx);
        if !every.is_empty() {
            every.push(Line::default());
        }
        every.extend(lines);
        self.show_menu(at, every, window, cx);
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
}

fn section_id(group: Group) -> String {
    match group {
        Group::Pinned => "pinned".to_owned(),
        Group::Project(project) => project.to_string(),
        Group::Chats => "chats".to_owned(),
    }
}

fn height(row: &Row, is_pin: bool) -> Pixels {
    if is_pin {
        PINNED_ROW
    } else if row.is_top() {
        ROW
    } else {
        SUBTHREAD
    }
}

fn in_marks(mark: AnyElement) -> Div {
    div()
        .w(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(mark)
}

fn line(
    id: impl Into<ElementId>,
    icon: &'static str,
    title: impl Into<SharedString>,
    right: &str,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let (look, title) = (look(cx), title.into());
    div()
        .id(id)
        .role(Role::Button)
        .named(title.clone())
        .tab_index(0)
        .flex()
        .items_center()
        .gap(px(8.))
        .h(LINE)
        .px(px(7.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_color(if on { look.text } else { look.quiet })
        .lit(on.then_some(look.pick), look.hover)
        .ring(look.focus)
        .child(ui::icon(icon).text_color(look.quiet))
        .child(div().min_w_0().truncate().child(title))
        .when(!right.is_empty(), |line| {
            line.child(
                div()
                    .ml_auto()
                    .text_color(look.faint)
                    .text_size(px(12.))
                    .child(right.to_owned()),
            )
        })
}
