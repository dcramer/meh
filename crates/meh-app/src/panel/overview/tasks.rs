use super::{
    has_new_key,
    parts::{OverviewRow, OverviewSection, dot, list, section_action, section_toggle},
    tab_id,
};
use crate::{
    overlays::then,
    shell::Shell,
    tab_drag::{DragFrom, DraggedTab},
    theme::{MONO, look},
    ui::{self, Unavailable as _, Weight},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    client_state::Ended,
    formatting, now_ms,
    overview::icon_or_puzzle,
    pull_request::Together,
    tabs::{Key, Tab, address, local_port},
    task_output::Says,
    workflow::WorkflowProgress,
};
use meh_link::api::threads::StopTask;
use meh_proto::{
    id::ThreadId,
    pr::{PULL_REQUEST_PANEL, PrId, display::PrDisplay},
    thread::State,
    ui::{Button, Does, Tab as Plugin},
};
use serde::Deserialize as _;
use serde_json::{Value, json};

const INFO: &str = "info";
const DEV_SERVER: &str = "preview";
const OUTPUT_INDENT: Pixels = px(36.);
const MOST_RUNNING: usize = 5;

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

    fn id(&self) -> String {
        let opens = self.opens.as_ref().map(|tab| tab_id(&tab.key));
        let its = self.task.clone().or(opens);
        its.unwrap_or_else(|| self.name.clone())
    }
}

fn dragged_pull_request(
    pr: &PrDisplay,
    leading: Option<&str>,
    has_each: bool,
    has_several: bool,
) -> Option<Value> {
    let id = PrId::of_url(&pr.url).filter(|_| has_each);
    match id {
        Some(id) if has_several => Some(json!({ "pr": id })),
        _ if leading == Some(pr.url.as_str()) => Some(Value::Null),
        _ => None,
    }
}

fn is_about(next: &Button, pr: &PrDisplay, leading: Option<&str>) -> bool {
    let named = match &next.does {
        Does::Action(action) => action.get("pr").map(PrId::deserialize),
        Does::Link(_)
        | Does::Prompt(_)
        | Does::Destination(_)
        | Does::Copy(_)
        | Does::SignIn(_)
        | Does::Unknown => None,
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
            Some(self.serves(url, plugin.name.clone(), cx))
        });
        let left = left.iter().map(|its| {
            let url = its.port.map(|port| format!("http://localhost:{port}/"));
            let serves = url.map(|url| self.serves(&url, its.name.clone(), cx));
            Up {
                since_ms: its.since_ms,
                task: Some(its.id.clone()),
                ..serves.unwrap_or_else(|| Up::called(its.name.clone()))
            }
        });
        let mut all: Vec<_> = background.chain(servers).chain(left).collect();
        all.sort_by_key(|up| up.opens.is_none());
        all
    }

    fn serves(&self, url: &str, name: String, cx: &App) -> Up {
        let port = local_port(url);
        let is_it = |page: &str| local_port(page) == port;
        let mut things = self.side.things.items.iter();
        let shown = things.find(|thing| thing.url.as_deref().is_some_and(is_it));
        let shown = shown.map(Tab::thing);
        Up {
            name: shown.as_ref().map_or(name, |tab| self.tab_title(tab, cx)),
            about: self
                .local_host(cx)
                .map_or_else(|| address(url).to_owned(), |host| host.short_address(url)),
            since_ms: None,
            opens: Some(shown.unwrap_or_else(|| Tab::page(url))),
            task: None,
        }
    }

    pub(super) fn memory(&self) -> Option<String> {
        let info = self.side.plugin(INFO)?;
        Some(info.glance.as_ref()?.says.clone())
    }

    pub(super) fn is_stopping(&self, up: &Up) -> bool {
        match (self.side.thread, &up.task) {
            (Some(thread), Some(task)) => self.side.stopping.contains(&(thread, task.clone())),
            _ => {
                let stop = stop_server().does;
                self.side.does(|doing| doing.does == stop)
            }
        }
    }

    pub(super) fn stop_task(&mut self, thread: ThreadId, task: String, cx: &mut Context<Self>) {
        let its = (thread, task.clone());
        self.side.stopping.insert(its.clone());
        let ended = self.hub.update(cx, |hub, cx| {
            hub.tell_and_hear(StopTask { thread, task }.into(), cx)
        });
        cx.spawn(async move |shell, cx| {
            let ended = ended.await;
            let _ = shell.update(cx, |shell, cx| shell.stop_ended(&its, ended, cx));
        })
        .detach();
        cx.notify();
    }

    pub(super) fn stop_ended(
        &mut self,
        its: &(ThreadId, String),
        ended: Ended,
        cx: &mut Context<Self>,
    ) {
        if ended == Ended::Refused && self.side.stopping.remove(its) {
            cx.notify();
        }
    }

    fn render_stop_running(&self, up: &Up, cx: &mut Context<Self>) -> Stateful<Div> {
        let is_stopping = self.is_stopping(up);
        let mark = ui::working(is_stopping, cx);
        let mark = mark.unwrap_or_else(|| ui::stop_mark(look(cx).quiet).into_any_element());
        let id = SharedString::from(format!("stop-{}", up.id()));
        let name = match is_stopping {
            true => format!("Stopping {}", up.name),
            false => format!("Stop {}", up.name),
        };
        let task = up.task.clone();
        ui::icon_button_with(mark, id, name, &self.holes, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                cx.stop_propagation();
                match (shell.side.thread, task.clone()) {
                    (Some(thread), Some(task)) => shell.stop_task(thread, task, cx),
                    _ => shell.tell_tool(DEV_SERVER, stop_server(), window, cx),
                }
            },
        ))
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
        let shows_all = self.side.shows_all_running;
        let mut hidden = up.iter().skip(MOST_RUNNING);
        let hidden_has_new = hidden.any(|up| {
            let opens = up.opens.as_ref();
            opens.is_some_and(|tab| has_new_key(new_items, &tab.key))
        });
        let memory = self.memory().map(|memory| {
            ui::row_note(memory, &look(cx))
                .line_height(px(16.))
                .font_features(ui::even_digits())
                .into_any_element()
        });
        let toggle = (up.len() > MOST_RUNNING).then(|| {
            let toggle = match shows_all {
                true => section_toggle("fewer-running", "Show fewer".to_owned(), false, cx),
                false => {
                    let says = format!("All {}", up.len());
                    section_action("all-running", says, hidden_has_new, cx)
                }
            };
            toggle
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.side.shows_all_running = !shell.side.shows_all_running;
                    cx.notify();
                }))
                .into_any_element()
        });
        let most = if shows_all { up.len() } else { MOST_RUNNING };
        let now = now_ms();
        let rows = up.iter().take(most).map(|up| {
            let since = up.since_ms.map(|since| formatting::ago(since, now));
            let since = since.unwrap_or_default();
            match &up.opens {
                Some(tab) => {
                    let is_new = has_new_key(new_items, &tab.key);
                    self.render_page_that_runs(up, tab, since, is_new, window, cx)
                }
                None => self.render_task(up, since, cx),
            }
        });
        let rows = rows.collect();
        let section = OverviewSection::new("Running").count(up.len());
        Some(section.action(memory).action(toggle).rows(rows).render(cx))
    }

    fn render_page_that_runs(
        &self,
        up: &Up,
        tab: &Tab,
        since: String,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut tab = tab.clone();
        tab.name.clone_from(&up.name);
        let id = SharedString::from(format!("up-{}", up.id()));
        let row = OverviewRow::new(id, up.name.clone())
            .icon(&tab.icon, cx)
            .detail(up.about.clone())
            .meta(is_new.then(|| dot(look(cx).news)))
            .note(since, cx)
            .action(Some(self.render_stop_running(up, cx)))
            .pressable(cx);
        self.opens_tab(row, tab, window, cx).into_any_element()
    }

    fn render_task(&self, up: &Up, since: String, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let page = self.page.read(cx);
        let printed = up.task.as_deref().and_then(|task| page.printed(task));
        let task = up.task.clone().filter(|_| printed.is_some());
        let is_open = task
            .as_ref()
            .is_some_and(|it| self.side.prints.contains(it));
        let latest = printed.and_then(|printed| {
            Some(match printed.says(is_open, now_ms())? {
                Says::Line(line) => line,
                Says::When(when) => when,
            })
        });
        let workflow = up.task.as_deref().and_then(|task| page.workflow(task));
        let progress = workflow.and_then(WorkflowProgress::summary);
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
                .pr(px(ui::LIST_ROW_SIDES))
                .font_family(MONO)
                .text_size(ui::text::NOTE)
                .line_height(px(18.))
                .text_color(look.quiet)
                .children(command)
                .child(div().children(lines))
        });
        let id = SharedString::from(format!("up-{}", up.id()));
        let row = OverviewRow::new(id, up.name.clone())
            .mark(ui::mark(State::Working, false, &look, cx))
            .beside_name(task.is_some().then(|| ui::fold_chevron(is_open, &look)))
            .line(latest.unwrap_or_default(), cx)
            .line(progress.unwrap_or_default(), cx)
            .note(since, cx)
            .action(Some(self.render_stop_running(up, cx)));
        let row = match task {
            Some(task) => row
                .pressable(cx)
                .aria_expanded(is_open)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if !shell.side.prints.remove(&task) {
                        shell.side.prints.insert(task.clone());
                    }
                    cx.notify();
                })),
            None => row.still(cx),
        };
        div().child(row).children(output).into_any_element()
    }

    pub(super) fn render_work(
        &self,
        changes: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prs = self.side.thread.and_then(|it| self.pull_requests(it, cx));
        let next = self.side.plugin(PULL_REQUEST_PANEL);
        let next = next.and_then(|plugin| plugin.next.clone());
        let changed = changes.and_then(|id| self.side.plugin(id));
        let changed = changed.filter(|plugin| plugin.glance.is_some());
        let Some(prs) = prs else {
            let row = self.render_changes(changed?, next, window, cx);
            return Some(list([row.into_any_element()]).into_any_element());
        };
        let (mut rows, all) = self.render_pull_requests(&prs, next, window, cx);
        rows.extend(changed.map(|plugin| self.render_changes(plugin, None, window, cx)));
        let rows = rows
            .into_iter()
            .map(IntoElement::into_any_element)
            .collect();
        let section = OverviewSection::new("Pull requests").count(prs.each.len());
        Some(section.action(all).rows(rows).render(cx))
    }

    fn render_changes(
        &self,
        plugin: &Plugin,
        next: Option<Button>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let glance = plugin.glance.clone().unwrap_or_default();
        let counts = glance.counts;
        let counts = counts.map(|counts| ui::added_and_removed(counts, &look(cx)));
        let row = OverviewRow::new("changes", plugin.name.clone())
            .icon(icon_or_puzzle(&plugin.icon), cx)
            .detail(glance.more)
            .meta(counts);
        let row = match next {
            Some(next) => row.below(self.render_next(next, cx)),
            None => row,
        };
        self.opens_tool(row.pressable(cx), plugin, window, cx)
    }

    fn drag_for_pull_request(
        &self,
        pr: &PrDisplay,
        leading: Option<&str>,
        has_several: bool,
        window: &Window,
        cx: &App,
    ) -> Option<DraggedTab> {
        if self.hub.read(cx).index.state.github_is_off() {
            return None;
        }
        let has_each = self.has_each_pull_request(cx);
        let initial_at = dragged_pull_request(pr, leading, has_each, has_several)?;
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
            Some(initial_at),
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
        next: Option<Button>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Vec<Stateful<Div>>, Option<AnyElement>) {
        let threads = &self.hub.read(cx).index.threads;
        let listed = self.side.thread.and_then(|thread| threads.get(&thread));
        let leading = listed.and_then(|listed| listed.summary.pr.as_ref());
        let leading = leading.map(|pr| pr.url.clone());
        let leading = leading.as_deref();
        let has_several = listed.is_some_and(|it| it.summary.pull_requests().nth(1).is_some());
        let (few, more) = all.at_a_glance();
        let rows = few.iter().enumerate().map(|(at, pr)| {
            let row = match at {
                0 => {
                    let next = next.clone().filter(|next| is_about(next, pr, leading));
                    self.first_pull_request(pr, next, cx)
                }
                _ => pull_request_row(pr, &self.holes, cx),
            };
            let drag = self.drag_for_pull_request(pr, leading, has_several, window, cx);
            let url = pr.url.clone();
            row.pressable(cx)
                .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                    let expanded = event.modifiers().secondary(cx);
                    shell.open_pull_request_where(&url, expanded, window, cx);
                }))
                .when_some(drag, |row, drag| {
                    row.on_drag(drag, self.tab_drag_constructor(cx))
                })
        });
        let rows = rows.collect();
        let more = more.map(|says| {
            let drag = self.drag_for_all_pull_requests(window, cx);
            section_action("all-pull-requests", says, false, cx)
                .on_click(cx.listener(|shell, event: &ClickEvent, window, cx| {
                    shell.open_pull_requests_where(event.modifiers().secondary(cx), window, cx);
                }))
                .when_some(drag, |action, drag| {
                    action.on_drag(drag, self.tab_drag_constructor(cx))
                })
                .into_any_element()
        });
        (rows, more)
    }

    fn first_pull_request(
        &self,
        pr: &PrDisplay,
        next: Option<Button>,
        cx: &mut Context<Self>,
    ) -> OverviewRow {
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
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.open_link(&url, window, cx);
        }));
        let row = pull_request(pr, &self.holes, cx)
            .line(about, cx)
            .action(Some(on_github));
        match next {
            Some(next) => row.below(self.render_next(next, cx)),
            None => row,
        }
    }

    fn render_next(&self, button: Button, cx: &mut Context<Self>) -> AnyElement {
        let weight = match button.primary {
            true => Weight::Main,
            false => Weight::Plain,
        };
        let is_it = |doing: &Button| doing.does == button.does;
        let is_doing = self.side.does(is_it);
        ui::button("does-next", button.label.clone(), weight, cx)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .unavailable(is_doing, weight, cx)
            .children(ui::working(is_doing, cx))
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
                        Does::Destination(_) | Does::SignIn(_) | Does::Unknown => {}
                        Does::Copy(text) => {
                            #[expect(
                                clippy::disallowed_methods,
                                reason = "toast shows it was copied"
                            )]
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            shell.done_unseen("Copied", cx);
                        }
                        Does::Action(_) => {
                            shell.tell_tool(PULL_REQUEST_PANEL, button.clone(), window, cx)
                        }
                    };
                };
                let (label, button) = (button.label.clone(), button.clone());
                let run = then(
                    move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                        shell.tell_tool(PULL_REQUEST_PANEL, button.clone(), window, cx);
                    },
                );
                shell.confirm(question, "", &label, run, window, cx);
            }))
            .map(|button| div().flex().pt(px(8.)).pb(px(2.)).child(button))
            .into_any_element()
    }
}

fn stop_server() -> Button {
    Button::new("Stop", json!({"do": "stop"}))
}

pub(crate) fn render_pull_request_row(
    pr: &PrDisplay,
    holes: &ui::Holes,
    cx: &App,
) -> Stateful<Div> {
    pull_request_row(pr, holes, cx)
        .without_actions()
        .pressable(cx)
}

fn pull_request_row(pr: &PrDisplay, holes: &ui::Holes, cx: &App) -> OverviewRow {
    pull_request(pr, holes, cx).note(format!("#{}", pr.number), cx)
}

fn pull_request(pr: &PrDisplay, holes: &ui::Holes, cx: &App) -> OverviewRow {
    let id = |of: &str| SharedString::from(format!("{of}-{}", pr.url));
    let mark = div()
        .id(id("how-it-is"))
        .tooltip(ui::tip(pr.says.clone(), holes))
        .child(ui::pr(pr.icon, pr.tone, &look(cx)));
    OverviewRow::new(id("pull-request"), pr.title.clone())
        .says(format!("{}, {}", pr.title, pr.says))
        .mark(mark)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::{Checks, PrState, PrStatus, PullRequest};
    use std::prelude::v1::test;

    #[test]
    fn dragging_the_first_pull_request_opens_that_one() {
        let of = |number: u64| {
            PrDisplay::from(&PullRequest {
                node: String::new(),
                title: String::new(),
                number,
                url: format!("https://github.com/acme/calc/pull/{number}"),
                state: PrState::Open,
                checks: Checks::None,
                changes_requested: false,
                status: PrStatus::Open,
            })
        };
        let (failing, leading) = (of(7), of(9));
        let drags = |pr: &PrDisplay, has_each: bool| {
            dragged_pull_request(pr, Some(&leading.url), has_each, true)
        };
        assert_eq!(drags(&leading, false), Some(Value::Null));
        assert_eq!(
            drags(&failing, false),
            None,
            "an older gateway only opens the leading one, so this would open another"
        );
        let its_own = Some(json!({ "pr": PrId::of_url(&failing.url).unwrap() }));
        assert_eq!(drags(&failing, true), its_own);
    }

    #[test]
    fn what_runs_is_known_by_its_task_or_page() {
        let task = Up {
            task: Some("t1".into()),
            opens: Some(Tab::page("http://localhost:3000/")),
            ..Up::called("web".into())
        };
        assert_eq!(task.id(), "t1");
        let page = Up { task: None, ..task };
        assert_eq!(
            page.id(),
            tab_id(&Key::Page("http://localhost:3000/".into()))
        );
        assert_eq!(Up::called("web".into()).id(), "web");
    }
}
