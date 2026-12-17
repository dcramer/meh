use crate::{
    Confirm, Down, Up,
    hub::Hub,
    look::look,
    names::{self, Named as _},
    shell::{At, Shell},
    ui::{self, Lit as _, Ring as _, Weight, heading},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::{
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement as _,
    },
    *,
};
use meh_client::{
    sidebar::{self, Gone},
    words,
};
use meh_link::api::ThreadCommand;
use meh_proto::id::ThreadId;

const DRAWN_BEYOND_THE_EDGES: Pixels = px(400.);
const EMPTY: &str = "Nothing's archived. A thread comes here an hour after its pull request is merged, or when you archive it.";

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Project(String),
    Thread(Gone),
    Nothing(&'static str),
}

pub struct ArchiveList {
    hub: Entity<Hub>,
    shell: WeakEntity<Shell>,
    search: Entity<InputState>,
    rows: Vec<Row>,
    chosen: Option<ThreadId>,
    drawn_rows: ListState,
}

impl ArchiveList {
    fn new(
        hub: Entity<Hub>,
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search titles and projects"));
        cx.subscribe(&search, |list, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                list.chosen = None;
                list.show_found(cx);
                list.drawn_rows.scroll_to(ListOffset::default());
            }
        })
        .detach();
        cx.observe(&hub, |list, _, cx| list.show_found(cx)).detach();
        let mut list = Self {
            hub,
            shell,
            search,
            rows: vec![],
            chosen: None,
            drawn_rows: ListState::new(0, ListAlignment::Top, DRAWN_BEYOND_THE_EDGES),
        };
        list.show_found(cx);
        list
    }

    fn show_found(&mut self, cx: &mut Context<Self>) {
        let typed = self.search.read(cx).value();
        let found = sidebar::archived(&self.hub.read(cx).index, &typed);
        let mut rows = vec![];
        for archive in found {
            rows.push(Row::Project(archive.name));
            rows.extend(archive.threads.into_iter().map(Row::Thread));
        }
        if rows.is_empty() {
            let is_search = !typed.trim().is_empty();
            rows.push(Row::Nothing(if is_search {
                "Nothing by that name."
            } else {
                EMPTY
            }));
        }
        if rows != self.rows {
            let before = self.drawn_rows.logical_scroll_top();
            self.rows = rows;
            self.drawn_rows.reset(self.rows.len());
            self.drawn_rows.scroll_to(before);
            cx.notify();
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let threads = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(at, row)| match row {
                Row::Thread(gone) => Some((at, gone.thread)),
                Row::Project(_) | Row::Nothing(_) => None,
            });
        let threads: Vec<_> = threads.collect();
        let here = threads
            .iter()
            .position(|(_, thread)| self.chosen == Some(*thread));
        let next = match here {
            Some(at) => at.checked_add_signed(by),
            None => (by > 0).then_some(0),
        };
        if let Some((at, thread)) = next.and_then(|next| threads.get(next)) {
            self.chosen = Some(*thread);
            self.drawn_rows.scroll_to_reveal_item(*at);
            cx.notify();
        }
    }

    fn open(&self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.go(At::Thread(thread), window, cx));
        });
    }

    fn render_row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let content = match self.rows.get(at) {
            Some(Row::Project(name)) => div()
                .pt(px(if at == 0 { 4. } else { 22. }))
                .pb(px(6.))
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name.clone())
                .into_any_element(),
            Some(Row::Thread(gone)) => self.render_thread(gone, cx),
            Some(Row::Nothing(words)) => ui::quiet(*words, cx).py(px(8.)).into_any_element(),
            None => return Empty.into_any_element(),
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(div().w_full().max_w(px(748.)).px(px(24.)).child(content))
            .into_any_element()
    }

    fn render_thread(&self, gone: &Gone, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let thread = gone.thread;
        let chosen = self.chosen == Some(thread);
        let group = SharedString::from(format!("gone-{thread}"));
        let when = words::ago(gone.since_ms, meh_client::now_ms());
        let detail = match gone.pr {
            Some(pr) => format!("#{pr}, {when}"),
            None => when,
        };
        let restore = ui::button(
            SharedString::from(format!("restore-{thread}")),
            "Restore",
            Weight::Quiet,
            cx,
        )
        .on_click(cx.listener(move |list, _, _, cx| {
            cx.stop_propagation();
            let tell = |shell: &mut Shell, cx: &mut Context<Shell>| {
                shell.tell(thread, ThreadCommand::Restore, cx);
            };
            let _ = list.shell.update(cx, tell);
        }));
        div()
            .id(SharedString::from(format!("archived-{thread}")))
            .role(Role::Link)
            .named(gone.title.clone())
            .tab_index(0)
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(34.))
            .mx(px(-10.))
            .px(px(10.))
            .rounded(px(6.))
            .cursor_pointer()
            .lit(chosen.then_some(look.raise_3), look.raise_2)
            .ring(look.focus)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(gone.title.clone()),
            )
            .children(gone.kept.clone().map(|why| {
                let why = div().child(why).text_color(look.quiet);
                why.flex_none().text_size(px(12.))
            }))
            .child(
                div()
                    .flex_none()
                    .min_w(px(64.))
                    .text_right()
                    .text_size(px(12.))
                    .text_color(look.faint)
                    .when(chosen, Styled::invisible)
                    .group_hover(group.clone(), |style| style.invisible())
                    .child(detail),
            )
            .child(
                div()
                    .absolute()
                    .right(px(3.))
                    .when(!chosen, |restore| {
                        restore
                            .invisible()
                            .group_hover(group, |style| style.visible())
                    })
                    .child(restore),
            )
            .on_click(cx.listener(move |list, _, window, cx| list.open(thread, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |list, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    let at = event.position;
                    let _ = list.shell.update(cx, |shell, cx| {
                        shell.show_thread_menu(thread, at, window, cx);
                    });
                }),
            )
            .into_any_element()
    }
}

impl Render for ArchiveList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let search = Input::new(&self.search)
            .cleanable(true)
            .aria_label("Search archived threads");
        let rows = list(
            self.drawn_rows.clone(),
            cx.processor(|list: &mut Self, row, _, cx| list.render_row(row, cx)),
        );
        div()
            .key_context("List")
            .size_full()
            .flex()
            .flex_col()
            .text_color(look.text)
            .text_size(px(13.))
            .on_action(cx.listener(|list, _: &Up, _, cx| list.step(-1, cx)))
            .on_action(cx.listener(|list, _: &Down, _, cx| list.step(1, cx)))
            .on_action(cx.listener(|list, _: &Confirm, window, cx| {
                if let Some(chosen) = list.chosen {
                    list.open(chosen, window, cx);
                }
            }))
            .child(
                div().flex_none().w_full().flex().justify_center().child(
                    div()
                        .w_full()
                        .max_w(px(748.))
                        .px(px(24.))
                        .pt(px(28.))
                        .pb(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .child(heading("Archived"))
                        .child(names::field("Search archived threads", search)),
                ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(rows.size_full())
                    .vertical_scrollbar(&self.drawn_rows),
            )
    }
}

impl Shell {
    pub fn arrive_at_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fields.archive.is_none() {
            let (hub, shell) = (self.hub.clone(), cx.weak_entity());
            let list = cx.new(|cx| ArchiveList::new(hub, shell, window, cx));
            self.fields.archive = Some(list);
        }
    }

    pub fn focus_archive(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = &self.fields.archive {
            let search = list.read(cx).search.clone();
            search.update(cx, |field, cx| field.focus(window, cx));
        }
    }

    pub fn render_archive(&self) -> AnyElement {
        let list = self.fields.archive.clone();
        div().size_full().children(list).into_any_element()
    }
}
