use super::{
    OpenRow, added_and_removed, has_new_key, line, name, note, open_in_tab_button, quietly, row,
    section,
};
use crate::{
    overlays::then,
    shell::Shell,
    tab_drag::{DragFrom, DraggedTab},
    theme::{MONO, look},
    ui::{self, Weight},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    formatting, now_ms,
    overview::icon_or_puzzle,
    pull_request::Together,
    tabs::{Key, Tab, address, local_port},
    task_output::Says,
    workflow::WorkflowProgress,
};
use meh_link::api::threads::StopTask;
use meh_proto::{
    pr::{PULL_REQUEST_PANEL, PrId, display::PrDisplay},
    thread::State,
    ui::{Button, Does},
};
use serde::Deserialize as _;
use serde_json::{Value, json};

const INFO: &str = "info";
const DEV_SERVER: &str = "preview";
const OUTPUT_INDENT: Pixels = px(35.);

pub struct Up {
    pub name: String,
    pub about: String,
    pub since_ms: Option<u64>,
    pub opens: Option<Tab>,
    pub task: Option<String>,
}

impl Up {
    fn called(name: String) -> Self {
        Self {
            name,
            about: String::new(),
            since_ms: None,
            opens: None,
            task: None,
        }
    }
}

fn is_about(next: &Button, pr: &PrDisplay, leading: Option<&str>) -> bool {
    let named = match &next.does {
        Does::Action(action) => action.get("pr").map(PrId::deserialize),
        Does::Link(_) | Does::Prompt(_) | Does::Destination(_) => None,
    };
    match named {
        Some(named) => named.ok() == PrId::of_url(&pr.url),
        None => leading == Some(pr.url.as_str()),
    }
}

impl Shell {
    pub(super) fn what_is_up(&self, cx: &App) -> Vec<Up> {
        let threads = &self.hub.read(cx).index.threads;
        let listed = self.side.thread.and_then(|thread| threads.get(&thread));
        let background = listed.map(|listed| listed.summary.background.as_slice());
        let background = background.unwrap_or_default().iter().map(|task| Up {
            since_ms: task.since_ms,
            task: Some(task.id.clone()),
            ..Up::called(task.subject.clone())
        });
        let left = listed.map(|listed| listed.there.left.as_slice());
        let left = left.unwrap_or_default();
        let is_listed = |url: &str| left.iter().any(|its| its.port == local_port(url));
        let servers = self.side.there.tabs.iter().filter_map(|plugin| {
            let url = plugin.url.as_deref().filter(|url| !is_listed(url))?;
            Some(self.serves(url, plugin.name.clone()))
        });
        let left = left.iter().map(|its| {
            let url = its.port.map(|port| format!("http://localhost:{port}/"));
            let serves = url.map(|url| self.serves(&url, its.name.clone()));
            Up {
                since_ms: its.since_ms,
                task: Some(its.id.clone()),
                ..serves.unwrap_or_else(|| Up::called(its.name.clone()))
            }
        });
        background.chain(servers).chain(left).collect()
    }

    fn serves(&self, url: &str, name: String) -> Up {
        let port = local_port(url);
        let is_it = |page: &str| local_port(page) == port;
        let mut things = self.side.things.items.iter();
        let shown = things.find(|thing| thing.url.as_deref().is_some_and(is_it));
        let shown = shown.map(Tab::thing);
        Up {
            name: shown.as_ref().map_or(name, |tab| tab.name.clone()),
            about: address(url).to_owned(),
            since_ms: None,
            opens: Some(shown.unwrap_or_else(|| Tab::page(url))),
            task: None,
        }
    }

    pub(super) fn memory(&self) -> Option<String> {
        let info = self.side.plugin(INFO)?;
        Some(info.glance.as_ref()?.says.clone())
    }

    fn render_stop_running(&self, at: usize, up: &Up, cx: &mut Context<Self>) -> Stateful<Div> {
        let server = Button::new("Stop", json!({"do": "stop"}));
        let is_it = |doing: &Button| up.task.is_none() && doing.does == server.does;
        let is_stopping = self.side.does(is_it);
        let mark = ui::working(is_stopping, Weight::Quiet, cx);
        let mark = mark.unwrap_or_else(|| ui::stop_mark(look(cx).quiet).into_any_element());
        let (id, name) = (("stop", at), format!("Stop {}", up.name));
        let task = up.task.clone();
        ui::icon_button_with(mark, id, name, &self.holes, cx)
            .mr(px(-4.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                match (shell.side.thread, task.clone()) {
                    (Some(thread), Some(task)) => shell.tell(StopTask { thread, task }, cx),
                    _ => shell.tell_tool(DEV_SERVER, server.clone(), window, cx),
                }
            }))
    }

    pub(super) fn render_running(
        &self,
        up: &[Up],
        new_items: &[Tab],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if up.is_empty() {
            return None;
        }
        let look = look(cx);
        let now = now_ms();
        let head = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(24.))
            .child(ui::label("Running", cx).flex_1())
            .children(self.memory().map(|memory| note(memory, &look)));
        let rows = up.iter().enumerate().map(|(at, up)| {
            let since = up.since_ms.map(|since| formatting::ago(since, now));
            let since = since.unwrap_or_default();
            if let Some(tab) = &up.opens {
                let mut tab = tab.clone();
                tab.name.clone_from(&up.name);
                let is_new = has_new_key(new_items, &tab.key);
                let stop = self.render_stop_running(at, up, cx).into_any_element();
                let row = self.render_opens(
                    ("up", at),
                    OpenRow {
                        tab,
                        more: up.about.clone(),
                        when: since,
                        is_new,
                        trailing: Some(stop),
                    },
                    window,
                    cx,
                );
                return row.into_any_element();
            }
            self.render_task(at, up, since, cx)
        });
        Some(section(head, rows.collect()))
    }

    fn render_task(&self, at: usize, up: &Up, since: String, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let page = self.page.read(cx);
        let printed = up.task.as_deref().and_then(|task| page.printed(task));
        let task = up.task.clone().filter(|_| printed.is_some());
        let is_open = task
            .as_ref()
            .is_some_and(|it| self.side.prints.contains(it));
        let latest = printed.and_then(|printed| {
            let words = div().truncate().text_size(px(12.)).text_color(look.quiet);
            Some(match printed.says(is_open, now_ms())? {
                Says::Line(line) => words.child(line),
                Says::When(when) => words.child(when),
            })
        });
        let workflow = up.task.as_deref().and_then(|task| page.workflow(task));
        let progress = workflow.and_then(WorkflowProgress::summary);
        let progress = progress.map(|line| {
            div()
                .truncate()
                .text_size(px(12.))
                .text_color(look.quiet)
                .child(line)
        });
        let output = printed.filter(|_| is_open).map(|printed| {
            let count = printed.output.lines().count();
            let lines = printed.output.lines().enumerate().map(|(at, line)| {
                let line = div().min_h(px(18.)).child(line.to_owned());
                line.when(at + 1 == count, |line| line.text_color(look.text))
            });
            let command = printed.command.clone();
            let command = command.map(|command| div().truncate().child(command.replace('\n', " ")));
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .mb(px(8.))
                .pl(OUTPUT_INDENT)
                .pr(px(7.))
                .font_family(MONO)
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(look.quiet)
                .children(command)
                .child(div().children(lines))
        });
        let mark = div()
            .flex()
            .flex_none()
            .w(px(16.))
            .h(px(20.))
            .items_center()
            .justify_center()
            .child(ui::mark(State::Working, false, &look, cx));
        let arrow = task.is_some().then(|| {
            let icon = if is_open {
                "chevron-down"
            } else {
                "chevron-right"
            };
            ui::icon(icon).size(px(12.)).text_color(look.faint)
        });
        let title = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(div().min_w_0().truncate().child(up.name.clone()))
            .children(arrow);
        let words = div()
            .flex_1()
            .min_w_0()
            .child(title)
            .children(latest)
            .children(progress);
        let id = ("up", at);
        let base = match task {
            Some(task) => line(id, up.name.clone(), cx)
                .aria_expanded(is_open)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if !shell.side.prints.remove(&task) {
                        shell.side.prints.insert(task.clone());
                    }
                    cx.notify();
                })),
            None => row(id),
        };
        let row = base
            .items_start()
            .py(px(6.))
            .child(mark)
            .child(words)
            .child(note(since, &look))
            .child(self.render_stop_running(at, up, cx).my(px(-4.)));
        div().child(row).children(output).into_any_element()
    }

    pub(super) fn render_work(
        &self,
        changes: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let look = look(cx);
        let prs = self.side.thread.and_then(|it| self.pull_requests(it, cx));
        let next = self.side.plugin(PULL_REQUEST_PANEL);
        let mut next = next.and_then(|plugin| plugin.next.clone());
        let prs = prs.map(|all| self.render_pull_requests(&all, &mut next, window, cx));
        let changed = changes.and_then(|id| self.side.plugin(id));
        let changed = changed.filter(|plugin| plugin.glance.is_some());
        if prs.is_none() && changed.is_none() {
            return None;
        }
        let changed = changed.map(|plugin| {
            let id = plugin.id.clone();
            let id_tab = id.clone();
            let glance = plugin.glance.clone().unwrap_or_default();
            let group = SharedString::from("changes");
            let to_tab = open_in_tab_button("changes-tab", group.clone(), &self.holes, cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    shell.open_tool_where(&id_tab, Value::Null, true, window, cx);
                }));
            let counts = glance.counts.map(|counts| {
                added_and_removed(counts, &look).group_hover(group.clone(), |s| s.invisible())
            });
            let drag = self.make_dragged_tab(
                self.plugin_tab(plugin),
                DragFrom::Overview,
                None,
                None,
                window,
                cx,
            );
            line("changes", plugin.name.clone(), cx)
                .relative()
                .group(group)
                .items_center()
                .h(px(36.))
                .child(ui::icon(icon_or_puzzle(&plugin.icon)).text_color(look.quiet))
                .child(name(plugin.name.clone()))
                .child(quietly(glance.more, &look))
                .children(counts)
                .child(
                    div()
                        .absolute()
                        .right(px(4.))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(to_tab),
                )
                .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                    shell.open_tool_where(
                        &id,
                        Value::Null,
                        event.modifiers().secondary(cx),
                        window,
                        cx,
                    );
                }))
                .when_some(drag, |row, drag| {
                    row.on_drag(drag, self.tab_drag_constructor(cx))
                })
        });
        let next = next.filter(|_| prs.is_none());
        let next = next.map(|next| {
            let next = self.render_next(next, cx);
            div().flex().pl(px(36.)).pt(px(6.)).pb(px(8.)).child(next)
        });
        let between = (prs.is_some() && changed.is_some())
            .then(|| div().h(px(1.)).mx(px(7.)).my(px(6.)).bg(look.line));
        let card = div()
            .flex()
            .flex_col()
            .p(px(6.))
            .rounded(px(8.))
            .bg(look.ink)
            .children(prs.into_iter().flatten())
            .children(between)
            .children(changed)
            .children(next);
        Some(card.into_any_element())
    }

    fn render_next(&self, next: Button, cx: &mut Context<Self>) -> AnyElement {
        let weight = match next.primary {
            true => Weight::Main,
            false => Weight::Plain,
        };
        let label = next.label.clone();
        self.render_does(PULL_REQUEST_PANEL, label, next, weight, cx)
    }

    fn drag_for_pull_request(
        &self,
        pr: &PrDisplay,
        is_leading: bool,
        has_several: bool,
        window: &Window,
        cx: &App,
    ) -> Option<DraggedTab> {
        if self.hub.read(cx).index.state.github_is_off() {
            return None;
        }
        let id = PrId::of_url(&pr.url).filter(|_| self.has_each_pull_request(cx));
        let initial_at = match id {
            Some(id) if has_several => Some(json!({ "pr": id })),
            _ if is_leading => Some(Value::Null),
            _ => return None,
        };
        let label = self
            .side
            .plugin(PULL_REQUEST_PANEL)
            .map_or_else(|| "Pull request".to_owned(), |plugin| plugin.name.clone());
        let tab = Tab::new(
            Key::Tool(PULL_REQUEST_PANEL.to_owned()),
            label,
            "git-pull-request",
        );
        let mut drag = self.make_dragged_tab(
            tab,
            DragFrom::Overview,
            initial_at,
            Some(format!("#{} {}", pr.number, pr.title)),
            window,
            cx,
        )?;
        drag.pr = Some((pr.icon, pr.tone));
        Some(drag)
    }

    fn drag_for_all_pull_requests(&self, window: &Window, cx: &App) -> Option<DraggedTab> {
        if self.hub.read(cx).index.state.github_is_off() {
            return None;
        }
        let label = self
            .side
            .plugin(PULL_REQUEST_PANEL)
            .map_or_else(|| "Pull requests".to_owned(), |plugin| plugin.name.clone());
        let tab = Tab::new(
            Key::Tool(PULL_REQUEST_PANEL.to_owned()),
            label,
            "git-pull-request",
        );
        self.make_dragged_tab(tab, DragFrom::Overview, Some(Value::Null), None, window, cx)
    }

    fn render_pull_requests(
        &self,
        all: &Together,
        next: &mut Option<Button>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = look(cx);
        let threads = &self.hub.read(cx).index.threads;
        let listed = self.side.thread.and_then(|thread| threads.get(&thread));
        let leading = listed.and_then(|listed| listed.summary.pr.as_ref());
        let leading = leading.map(|pr| pr.url.clone());
        let has_several = listed.is_some_and(|it| it.summary.pull_requests().nth(1).is_some());
        let (first, more) = all.at_a_glance();
        let rows = first.iter().enumerate().map(|(at, pr)| match at {
            0 => self.render_leading(
                pr,
                next.take_if(|next| is_about(next, pr, leading.as_deref())),
                has_several,
                window,
                cx,
            ),
            _ => {
                let group = SharedString::from(format!("pr-row-{}", pr.url));
                let url_tab = pr.url.clone();
                let to_tab = open_in_tab_button(
                    SharedString::from(format!("pr-tab-{}", pr.url)),
                    group.clone(),
                    &self.holes,
                    cx,
                )
                .bg(look.raise_2)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    shell.open_pull_request_where(&url_tab, true, window, cx);
                }));
                let is_leading = leading.as_deref() == Some(pr.url.as_str());
                let drag = self.drag_for_pull_request(pr, is_leading, has_several, window, cx);
                let row = render_pull_request_row(pr, &self.holes, cx)
                    .relative()
                    .group(group)
                    .child(
                        div()
                            .absolute()
                            .right(px(4.))
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .child(to_tab),
                    );
                let url = pr.url.clone();
                let open = cx.listener(move |shell, event: &ClickEvent, window, cx| {
                    shell.open_pull_request_where(
                        &url,
                        event.modifiers().secondary(cx),
                        window,
                        cx,
                    );
                });
                row.on_click(open)
                    .when_some(drag, |row, drag| {
                        row.on_drag(drag, self.tab_drag_constructor(cx))
                    })
                    .into_any_element()
            }
        });
        let mut rows: Vec<_> = rows.collect();
        rows.extend(more.map(|more| {
            let drag = self.drag_for_all_pull_requests(window, cx);
            line("more-pull-requests", more.clone(), cx)
                .items_center()
                .h(px(32.))
                .child(div().flex_none().size(px(16.)))
                .child(quietly(more, &look))
                .child(
                    ui::icon("chevron-right")
                        .size(px(12.))
                        .text_color(look.faint),
                )
                .on_click(cx.listener(|shell, event: &ClickEvent, window, cx| {
                    shell.open_pull_requests_where(event.modifiers().secondary(cx), window, cx);
                }))
                .when_some(drag, |row, drag| {
                    row.on_drag(drag, self.tab_drag_constructor(cx))
                })
                .into_any_element()
        }));
        rows
    }

    fn render_leading(
        &self,
        pr: &PrDisplay,
        next: Option<Button>,
        has_several: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let glance = self.side.plugin(PULL_REQUEST_PANEL);
        let glance = glance.and_then(|plugin| plugin.glance.clone());
        let its_number = format!("#{}", pr.number);
        let glance = glance.filter(|glance| glance.says == its_number);
        let about = match glance.map(|glance| glance.more) {
            Some(more) if !more.is_empty() => format!("{its_number} · {more}"),
            _ => its_number,
        };
        let url = pr.url.clone();
        let on_github = ui::icon_button(
            "on-github",
            "square-arrow-out-up-right",
            "Open on GitHub",
            &self.holes,
            cx,
        )
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.open_link(&url, window, cx);
        }));
        let next = next.map(|next| div().flex().pt(px(8.)).child(self.render_next(next, cx)));
        let url_tab = pr.url.clone();
        let group = SharedString::from("pull-request-lead");
        let to_tab = open_in_tab_button("pull-request-tab", group.clone(), &self.holes, cx)
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.open_pull_request_where(&url_tab, true, window, cx);
            }));
        let drag = self.drag_for_pull_request(pr, true, has_several, window, cx);
        let url = pr.url.clone();
        line("pull-request", format!("{}, {}", pr.title, pr.says), cx)
            .group(group)
            .items_start()
            .py(px(7.))
            .child(
                div()
                    .id("how-it-is")
                    .flex_none()
                    .mt(px(2.))
                    .tooltip(ui::tip(pr.says.clone(), &self.holes))
                    .child(ui::pr(pr.icon, pr.tone, &look)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(pr.title.clone()),
                    )
                    .child(div().truncate().text_color(look.quiet).child(about))
                    .children(next),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .child(to_tab)
                    .child(on_github),
            )
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                shell.open_pull_request_where(&url, event.modifiers().secondary(cx), window, cx);
            }))
            .when_some(drag, |row, drag| {
                row.on_drag(drag, self.tab_drag_constructor(cx))
            })
            .into_any_element()
    }

    fn render_does(
        &self,
        tool: &'static str,
        name: impl Into<SharedString>,
        button: Button,
        weight: Weight,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_it = |doing: &Button| doing.does == button.does;
        let is_doing = self.side.does(is_it);
        ui::button_named(
            SharedString::from(format!("does-{tool}")),
            name,
            button.label.clone(),
            weight,
            cx,
        )
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(ui::working(is_doing, weight, cx))
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            let Some(question) = button.confirm.clone() else {
                return match &button.does {
                    Does::Link(url) => shell.open_link(url, window, cx),
                    Does::Prompt(prompt) => {
                        let text = meh_proto::ui::html_page::sanitize_prompt(&prompt.text);
                        if !text.trim().is_empty() {
                            shell.open_prompt_from_page(text, None, None, window, cx);
                        }
                    }
                    Does::Destination(_) => {}
                    Does::Action(_) => shell.tell_tool(tool, button.clone(), window, cx),
                };
            };
            let (label, button) = (button.label.clone(), button.clone());
            let run = then(
                move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    shell.tell_tool(tool, button.clone(), window, cx);
                },
            );
            shell.confirm(question, "", &label, run, window, cx);
        }))
        .into_any_element()
    }
}

pub(crate) fn render_pull_request_row(
    pr: &PrDisplay,
    holes: &ui::Holes,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let id = |of: &str| SharedString::from(format!("{of}-{}", pr.url));
    line(id("pull-request"), format!("{}, {}", pr.title, pr.says), cx)
        .items_center()
        .h(px(32.))
        .child(
            div()
                .id(id("how-it-is"))
                .flex_none()
                .tooltip(ui::tip(pr.says.clone(), holes))
                .child(ui::pr(pr.icon, pr.tone, &look)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(pr.title.clone()),
        )
        .child(
            note(format!("#{}", pr.number), &look)
                .text_color(look.quiet)
                .font_features(ui::even_digits()),
        )
}
