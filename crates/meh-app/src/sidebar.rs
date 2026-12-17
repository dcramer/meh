use crate::{
    hub::{Hub, Status},
    look::{Look, look},
    names::Named as _,
    over::{Line, then},
    rows::needs_you,
    shell::{At, Shell, room_for_lights, wordmark},
    ui::{self, Lit as _, Ring as _, shortcut},
    updates::Standing,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    compose, connectors,
    sidebar::{self, Group, Page, Row, Section},
    words,
};
use meh_link::api::ThreadCommand;
use meh_proto::{id::ThreadId, thread::Mark};

pub const WIDTH: f32 = 280.;

const BETWEEN: Pixels = px(2.);
const MORE: Pixels = px(22.);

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
            .text_size(px(13.))
            .child(self.title.clone())
    }
}

impl Shell {
    fn has_something_waiting(&self, page: Page, cx: &App) -> bool {
        let index = &self.hub.read(cx).index;
        let mut profiles = index.state.profiles.keys();
        match page {
            Page::Profiles => profiles.any(|id| compose::needs_sign_in(index, *id)),
            Page::Connectors => {
                let mut connectors = connectors::rows(index).into_iter();
                connectors.any(|connector| connector.wants_sign_in.is_some())
            }
            Page::Devices => self.a_device_needs_you(cx),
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
                    .when(on, |row| row.font_weight(FontWeight::SEMIBOLD))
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
            .flex()
            .flex_col()
            .flex_none()
            .w(px(WIDTH))
            .h_full()
            .bg(look.rail)
            .text_size(px(13.))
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
            .into_any_element()
    }

    pub fn render_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let settings = self.at.page().is_some();
        if settings {
            return self.render_pages(window, cx);
        }
        let hub = self.hub.read(cx);
        self.showing.open = match self.at {
            At::Thread(thread) => Some(thread),
            _ => None,
        };
        let sections = sidebar::sections(&hub.index, &self.showing);
        let has_pinned = sections
            .iter()
            .any(|section| section.group == Group::Pinned);
        let empty = hub.index.state.projects.is_empty() && hub.status == Status::Online;
        let ready = matches!(hub.updates.standing, Standing::Ready(_));
        let new = matches!(self.at, At::New(_)) && !self.shows_trouble;
        let mut list = div()
            .id("threads")
            .role(Role::Navigation)
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .pb(px(12.));
        let mut pins = !has_pinned && cx.has_active_drag();
        for section in sections {
            if section.group != Group::Now && std::mem::take(&mut pins) {
                let drop = div().child(self.render_drop_to_pin(cx));
                list = list.child(self.places.label("drop", drop, cx));
            }
            list = list.child(self.render_section(section, cx));
        }
        if empty {
            list = list.child(
                line("add-project", "folder-plus", "Add a project", "", false, cx)
                    .on_click(cx.listener(|shell, _, window, cx| shell.add_project(window, cx))),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(WIDTH))
            .h_full()
            .bg(look.rail)
            .text_size(px(13.))
            .child(self.render_sidebar_head(window, cx))
            .child(
                div().px(px(8.)).pb(px(4.)).child(
                    line("new", "plus", "New thread", &shortcut("N"), new, cx)
                        .on_click(cx.listener(|shell, _, window, cx| shell.new_thread(window, cx))),
                ),
            )
            .child(list)
            .children(ready.then(|| {
                div().px(px(8.)).pt(px(6.)).child(
                    line("restart", "rotate-cw", "Restart to update", "", false, cx).on_click(
                        cx.listener(|shell, _, _, cx| shell.hub.update(cx, Hub::restart_to_update)),
                    ),
                )
            }))
            .children(self.render_trouble_line(cx))
            .child(
                div().px(px(8.)).pt(px(6.)).child(
                    line(
                        "settings",
                        "settings",
                        "Settings",
                        &shortcut(","),
                        settings,
                        cx,
                    )
                    .on_click(cx.listener(|shell, _, window, cx| {
                        shell.go(At::Settings(Page::General), window, cx)
                    })),
                ),
            )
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
            .h(px(48.))
            .pl(room_for_lights(window, px(17.)))
            .pr(px(8.))
            .child(div().flex_1().child(wordmark()))
            .child(
                ui::icon_button("jump", "search", jump, &self.holes, cx)
                    .on_click(cx.listener(|shell, _, window, cx| shell.show_jump(window, cx))),
            )
            .child(self.render_sidebar_toggle(cx))
    }

    fn render_trouble_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = self.trouble(cx).filter(|_| self.at != At::Nothing)?;
        let line = line("trouble", "unplug", words, "", self.shows_trouble, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.show_trouble(window, cx)));
        Some(div().px(px(8.)).pt(px(6.)).child(line).into_any_element())
    }

    fn render_drop_to_pin(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look(cx);
        div()
            .mt(px(6.))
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

    fn render_section(&self, section: Section, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look(cx);
        let shown_in = section.group;
        let project = shown_in.project();
        let id = match shown_in {
            Group::Now => "now".to_owned(),
            Group::Pinned => "pinned".to_owned(),
            Group::Project(project) => project.to_string(),
        };
        let holes = self.holes.clone();
        let group = SharedString::from(format!("section-{id}"));
        let name = div()
            .group(group.clone())
            .flex()
            .items_center()
            .h(px(28.))
            .mt(px(14.))
            .pl(px(9.))
            .pr(px(3.))
            .text_color(look.quiet)
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(section.name.clone()),
            )
            .when_some(project, |name, project| {
                let new = ui::icon_button(
                    SharedString::from(format!("new-in-{id}")),
                    "plus",
                    format!("New thread in {}", section.name),
                    &holes,
                    cx,
                );
                let more = ui::icon_button(
                    SharedString::from(format!("more-{id}")),
                    "ellipsis",
                    "Project settings",
                    &holes,
                    cx,
                );
                name.child(
                    div()
                        .flex()
                        .invisible()
                        .group_hover(group, |style| style.visible())
                        .child(more.size(px(24.)).on_click(cx.listener(
                            move |shell, _, window, cx| shell.go(At::Project(project), window, cx),
                        )))
                        .child(new.size(px(24.)).on_click(cx.listener(
                            move |shell, _, window, cx| {
                                shell.go(At::New(Some(project)), window, cx)
                            },
                        ))),
                )
            });
        let archived = section.archived;
        div()
            .id(SharedString::from(format!("rows-{id}")))
            .flex()
            .flex_col()
            .gap(BETWEEN)
            .child(self.places.label(format!("name-{id}"), name, cx))
            .children(
                section
                    .rows
                    .into_iter()
                    .map(|row| self.render_row(row, shown_in, cx)),
            )
            .when_some(project.filter(|_| archived > 0), |list, project| {
                let shown = self.showing.archived.contains(&project);
                let words = if shown {
                    "Hide archived".into()
                } else {
                    format!("{archived} archived")
                };
                let line = div().child(
                    div()
                        .id(SharedString::from(format!("archived-{id}")))
                        .role(Role::Button)
                        .named(words.clone())
                        .tab_index(0)
                        .h(px(26.))
                        .pl(px(31.))
                        .rounded(px(6.))
                        .ring(look.focus)
                        .flex()
                        .items_center()
                        .text_color(look.faint)
                        .text_size(px(12.))
                        .cursor_pointer()
                        .hover(|style| style.text_color(look.text))
                        .child(words)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            if !shell.showing.archived.remove(&project) {
                                shell.showing.archived.insert(project);
                            }
                            cx.notify();
                        })),
                );
                list.child(self.places.label(format!("archived-{id}"), line, cx))
            })
            .when(shown_in != Group::Now, |rows| {
                rows.drag_over::<Dragged>(move |style, _, _, _| style.bg(look.pick))
                    .on_drop(cx.listener(move |shell, dragged: &Dragged, window, cx| {
                        shell.drop_row(dragged.thread, project.is_none(), window, cx)
                    }))
            })
    }

    fn render_row(&self, row: Row, shown_in: Group, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let thread = row.thread;
        let key = thread.to_string();
        let selected = self.at == At::Thread(thread) && !self.shows_trouble;
        let group = SharedString::from(format!("row-{key}"));
        let title = SharedString::from(row.title.clone());
        let state = match row.mark {
            Mark::NeedsYou => ", needs you",
            Mark::Running if row.background.is_some() => ", running in the background",
            Mark::Running => ", running",
            Mark::Failed => ", failed",
            Mark::Done => ", done",
            Mark::Paused => ", paused",
            Mark::Waiting => ", waiting",
            Mark::Idle => "",
        };
        let lasted = row
            .background
            .and_then(|background| background.lasted(meh_client::now_ms()))
            .map(|lasted| {
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(look.faint)
                    .child(lasted)
            });
        let (beside_title, beside_news) = match row.news {
            Some(_) => (None, lasted),
            None => (lasted, None),
        };
        let own = SharedString::from(format!("menu-{key}"));
        let more = ui::more(own.clone(), &self.spots, &self.holes, cx)
            .size(MORE)
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                let at = shell.spots.menu(own.clone());
                shell.show_thread_menu(thread, at, window, cx);
            }));
        let folded = (row.folded > 0 || row.unfolded).then(|| {
            let words = if row.unfolded {
                "Fold finished".into()
            } else {
                format!("{} finished", words::count(row.folded as u64, "subthread"))
            };
            self.render_folded(thread, &key, words, cx)
        });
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
        let line = div()
            .id(SharedString::from(format!("thread-{key}")))
            .role(Role::Link)
            .named(format!("{}{state}", row.title))
            .tab_index(0)
            .group(group.clone())
            .relative()
            .flex()
            .gap(px(8.))
            .map(|line| match (&row.news, row.subthread) {
                (Some(_), _) => line.items_start().pt(px(6.)).pb(px(7.)),
                (None, true) => line.items_center().h(px(28.)),
                (None, false) => line.items_center().h(px(32.)),
            })
            .pl(if row.subthread { px(26.) } else { px(7.) })
            .pr(px(7.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_color(if !selected && (row.subthread || row.mark == Mark::Done) {
                look.quiet
            } else {
                look.text
            })
            .when(selected, |line| line.font_weight(FontWeight::SEMIBOLD))
            .lit(selected.then_some(look.pick), look.hover)
            .when(has_menu && !selected, |line| line.bg(look.hover))
            .ring(look.focus)
            .when(row.subthread, |line| line.child(branch(&look)))
            .child(
                div()
                    .w(px(16.))
                    .h(px(19.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(ui::live_mark(
                        row.mark,
                        row.background.is_some(),
                        format!("mark-{key}"),
                        &self.news,
                        &look,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(19.))
                            .child(at_rest(
                                div().flex_1().min_w_0().truncate().child(title.clone()),
                            ))
                            .child(at_rest(
                                div()
                                    .flex_none()
                                    .max_w(px(80.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(look.faint)
                                    .child(row.detail.clone()),
                            ))
                            .children(beside_title.map(at_rest))
                            .child(pointed_at(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right(MORE)
                                    .truncate()
                                    .child(title.clone()),
                            ))
                            .child(pointed_at(
                                div()
                                    .absolute()
                                    .right(px(-3.))
                                    .top((px(19.) - MORE) / 2.)
                                    .child(more),
                            )),
                    )
                    .children(row.news.clone().map(|news| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(18.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(look.quiet)
                            .child(div().flex_1().min_w_0().truncate().child(news))
                            .children(beside_news)
                    })),
            )
            .on_click(
                cx.listener(move |shell, _, window, cx| shell.go(At::Thread(thread), window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    shell.show_thread_menu(thread, event.position, window, cx);
                }),
            )
            .when(!row.subthread && shown_in != Group::Now, |line| {
                line.on_drag(Dragged { thread, title }, |dragged, _, _, cx| {
                    cx.new(|_| dragged.clone())
                })
            });
        let row = div().child(line).children(folded);
        self.places
            .row(thread.to_string(), row, look.rail, cx)
            .into_any_element()
    }

    fn render_folded(
        &self,
        thread: ThreadId,
        key: &str,
        words: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        div()
            .id(SharedString::from(format!("fold-{key}")))
            .role(Role::Button)
            .named(words.clone())
            .tab_index(0)
            .h(px(24.))
            .pl(px(50.))
            .relative()
            .rounded(px(6.))
            .ring(look.focus)
            .child(branch(&look))
            .flex()
            .items_center()
            .text_color(look.faint)
            .text_size(px(12.))
            .cursor_pointer()
            .hover(|style| style.text_color(look.text))
            .child(words)
            .on_click(cx.listener(move |shell, _, _, cx| {
                if !shell.showing.unfolded.remove(&thread) {
                    shell.showing.unfolded.insert(thread);
                }
                cx.notify();
            }))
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
        self.tell(thread, ThreadCommand::Pin { pinned }, cx);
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
        let (title, pinned, archived) = (
            listed.summary.title.clone(),
            listed.summary.pinned,
            listed.summary.archived.is_some(),
        );
        let online = sidebar::is_online(&hub.index, listed);
        let worker = hub.device_name(listed.worker);
        let rename = title.clone();
        let mut lines = vec![
            Line::new(if pinned { "Unpin" } else { "Pin" }, move |shell, _, cx| {
                shell.pin(thread, !pinned, cx)
            }),
            Line::new("Rename", move |shell, window, cx| {
                shell.ask_for(
                    "Rename this thread",
                    &rename,
                    "Rename",
                    move |shell, title, _, cx| {
                        shell.tell(thread, ThreadCommand::Rename { title }, cx);
                    },
                    window,
                    cx,
                );
            }),
            Line::new("Copy link", move |shell, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(meh_client::link_to(thread)));
                shell.toast("Copied the link", None, cx);
            }),
            Line::new("Open in new window", move |_, _, cx| {
                Self::open(Some(At::Thread(thread)), cx)
            }),
            Line::default(),
        ];
        lines.push(if archived {
            Line::new("Restore", move |shell, _, cx| {
                shell.tell(thread, ThreadCommand::Restore, cx)
            })
        } else {
            Line::new("Archive", move |shell, _, cx| shell.archive(thread, cx))
        });
        let below = meh_link::api::family(&hub.index.threads, thread).len() as u64;
        let (what, branch) = match below {
            0 => ("Its conversation".to_owned(), "Its branch stays"),
            1 => ("It and its subthread".to_owned(), "Their branches stay"),
            _ => (
                format!("It and its {}", words::count(below, "subthread")),
                "Their branches stay",
            ),
        };
        let when = if online {
            "right away".into()
        } else {
            format!("once {worker} is back online")
        };
        lines.push(Line::default());
        lines.push(Line {
            danger: true,
            ..Line::new("Delete…", move |shell, window, cx| {
                shell.confirm_removal(
                    format!("Delete “{title}”?"),
                    format!("{what} and anything not committed go for good, {when}. {branch} in the repository."),
                    vec![],
                    "Delete thread",
                    then(move |shell, window, cx| {
                        shell.tell(thread, ThreadCommand::Delete, cx);
                        if shell.at == At::Thread(thread) {
                            shell.new_thread(window, cx);
                        }
                    }),
                    window,
                    cx,
                );
            })
        });
        self.show_menu(at, lines, window, cx);
        self.menu_is_of(thread);
    }

    pub fn archive(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.tell(thread, ThreadCommand::Archive, cx);
        let undo = then(
            move |shell: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                shell.tell(thread, ThreadCommand::Restore, cx);
            },
        );
        self.toast("Archived", Some(undo), cx);
    }
}

fn branch(look: &Look) -> Div {
    div()
        .absolute()
        .left(px(15.))
        .top(px(-1.) - BETWEEN)
        .bottom(px(-1.))
        .w(px(1.))
        .bg(look.line)
}

fn line(
    id: &'static str,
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
        .h(px(32.))
        .px(px(7.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_color(if on { look.text } else { look.quiet })
        .lit(on.then_some(look.pick), look.hover)
        .ring(look.focus)
        .child(ui::icon(icon).text_color(look.quiet))
        .child(div().flex_1().child(title))
        .child(
            div()
                .text_color(look.faint)
                .text_size(px(12.))
                .child(right.to_owned()),
        )
}
