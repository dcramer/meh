use super::{added_and_removed, line, name, note, quietly, row, section};
use crate::{
    look::{MONO, look},
    over::then,
    shell::Shell,
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::{
    now_ms,
    printed::Says,
    pull_request::{Drawn, Together},
    tabs::{Key, Tab, address, local_port},
    words,
};
use meh_link::api::threads::StopTask;
use meh_proto::{
    pr::{PULL_REQUEST_PANEL, PrId},
    thread::State,
    ui::{Button, Does},
};
use serde_json::{Value, json};

const INFO: &str = "info";
const DEV_SERVER: &str = "preview";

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
        let servers = self.side.plugins.iter().filter_map(|plugin| {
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
        let is_it = |key: &Key| matches!(key, Key::Page(page) if local_port(page) == port);
        let mut things = self.side.things.newest_first();
        let shown = things.find(|thing| is_it(&thing.tab.key));
        let shown = shown.map(|thing| thing.tab.clone());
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
        let is_stopping = self.side.doing.as_ref().is_some_and(is_it);
        let mark = ui::working(is_stopping, Weight::Quiet, cx);
        let mark = mark.unwrap_or_else(|| ui::stop_mark(look(cx).quiet).into_any_element());
        let (id, name) = (("stop", at), format!("Stop {}", up.name));
        let task = up.task.clone();
        ui::icon_button_with(mark, id, name, &self.holes, cx)
            .mr(px(-4.))
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                match (shell.side.thread, task.clone()) {
                    (Some(thread), Some(task)) => shell.tell(StopTask { thread, task }, cx),
                    _ => shell.tell_tool(DEV_SERVER, server.clone(), window, cx),
                }
            }))
    }

    pub(super) fn render_running(&self, up: &[Up], cx: &mut Context<Self>) -> Option<AnyElement> {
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
            let since = up.since_ms.map(|since| words::ago(since, now));
            let since = since.unwrap_or_default();
            if let Some(tab) = &up.opens {
                let mut tab = tab.clone();
                tab.name.clone_from(&up.name);
                let stop = self.render_stop_running(at, up, cx);
                let row = self.render_opens(("up", at), tab, up.about.clone(), since, cx);
                return row.child(stop).into_any_element();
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
                Says::Line(line) => words.font_family(MONO).child(line),
                Says::When(when) => words.child(when),
            })
        });
        let whole = printed.filter(|_| is_open).map(|printed| {
            let lines = printed.whole.lines().map(str::to_owned);
            let lines = lines.map(|line| div().min_h(px(18.)).child(line));
            div()
                .mt(px(4.))
                .mb(px(8.))
                .p(px(10.))
                .rounded(px(8.))
                .bg(look.raise)
                .font_family(MONO)
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(look.quiet)
                .children(lines)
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
        let words = div().flex_1().min_w_0().child(title).children(latest);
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
        div().child(row).children(whole).into_any_element()
    }

    pub(super) fn render_work(
        &self,
        changes: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let look = look(cx);
        let pr = self.render_pull_request(cx);
        let changed = changes.and_then(|id| self.side.plugin(id));
        let changed = changed.filter(|plugin| plugin.glance.is_some());
        if pr.is_none() && changed.is_none() {
            return None;
        }
        let changed = changed.map(|plugin| {
            let id = plugin.id.clone();
            let glance = plugin.glance.clone().unwrap_or_default();
            line("changes", plugin.name.clone(), cx)
                .items_center()
                .h(px(36.))
                .child(ui::icon(super::icon_of(plugin)).text_color(look.quiet))
                .child(name(plugin.name.clone()))
                .child(quietly(glance.more, &look))
                .children(glance.counts.map(|counts| added_and_removed(counts, &look)))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.open_tool(&id, Value::Null, window, cx);
                }))
        });
        let next = self.side.plugin(PULL_REQUEST_PANEL);
        let next = next.and_then(|plugin| plugin.next.clone()).map(|next| {
            let weight = if next.primary {
                Weight::Main
            } else {
                Weight::Plain
            };
            let label = next.label.clone();
            let next = self.render_does(PULL_REQUEST_PANEL, label, next, weight, cx);
            div().flex().pl(px(36.)).pt(px(6.)).pb(px(8.)).child(next)
        });
        let card = div()
            .flex()
            .flex_col()
            .p(px(6.))
            .rounded(px(8.))
            .bg(look.raise)
            .children(pr)
            .children(self.render_earlier_pull_requests(cx))
            .children(changed)
            .children(next);
        Some(card.into_any_element())
    }

    fn render_earlier_pull_requests(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look(cx);
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let all = listed.and_then(|listed| Together::of(&listed.summary));
        let now = listed.and_then(|listed| Some(listed.summary.pr.as_ref()?.number));
        let all = all.into_iter().flat_map(|all| all.each);
        let earlier = all.filter(|pr| Some(pr.number) != now).map(|pr| {
            let id = SharedString::from(format!("pull-request-{}", pr.number));
            line(id, pr.says, cx)
                .items_center()
                .h(px(32.))
                .child(ui::pr(pr.icon, pr.tone, &look))
                .child(name(format!("#{}", pr.number)))
                .child(quietly(pr.status, &look))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.open_link(&pr.url, window, cx);
                }))
                .into_any_element()
        });
        earlier.collect()
    }

    fn render_pull_request(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = look(cx);
        let index = &self.hub.read(cx).index;
        let pr = index.threads.get(&self.side.thread?)?.summary.pr.clone()?;
        let card = PrId::of_url(&pr.url).and_then(|id| index.prs.get(&id));
        let title = card.map(|card| card.title.clone());
        let title = title.unwrap_or_else(|| format!("Pull request #{}", pr.number));
        let glance = self.side.plugin(PULL_REQUEST_PANEL);
        let glance = glance.and_then(|plugin| plugin.glance.clone());
        let glance = glance.unwrap_or_default();
        let drawn = Drawn::from(&pr);
        let about = match glance.more {
            more if !more.is_empty() => format!("#{} · {more}", pr.number),
            _ => format!("#{}", pr.number),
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
        let row = line("pull-request", format!("{title}, {}", drawn.says), cx)
            .items_start()
            .py(px(7.))
            .child(
                div()
                    .id("how-it-is")
                    .flex_none()
                    .mt(px(2.))
                    .tooltip(ui::tip(drawn.says.clone(), &self.holes))
                    .child(ui::pr(drawn.icon, drawn.tone, &look)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(div().truncate().text_color(look.quiet).child(about)),
            )
            .child(on_github)
            .on_click(cx.listener(|shell, _, window, cx| shell.open_pull_request(window, cx)));
        Some(row.into_any_element())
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
        let is_doing = self.side.doing.as_ref().is_some_and(is_it);
        ui::button_named(
            SharedString::from(format!("does-{tool}")),
            name,
            button.label.clone(),
            weight,
            cx,
        )
        .children(ui::working(is_doing, weight, cx))
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            let Some(question) = button.confirm.clone() else {
                return match &button.does {
                    Does::Link(url) => shell.open_link(url, window, cx),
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
