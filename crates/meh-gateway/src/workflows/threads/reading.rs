use crate::{
    Gateway, Result,
    components::{
        extensions,
        threads::{self, EnrichFuture, WidgetBatch, WidgetEnricher},
        views,
    },
    shared::{
        access::Caller,
        api::{Goes, Listener, asks_about},
    },
};
use meh_extensions::WidgetStep;
use meh_link::api::{
    ThreadNews, TurnPage, gateway_rpc,
    threads::{EventList, FollowThread, ListEvents, ListTurns},
};
use meh_proto::{
    event::{Event, EventKind, StepMcpSource, StepStatus},
    extension::ours_in,
    id::ThreadId,
};
use std::{collections::BTreeMap, sync::Arc, time::Duration};

const WIDGET_DEADLINE: Duration = Duration::from_secs(2);
const MAX_PAGE_WIDGET_STEPS: usize = 32;

struct GatewayWidgets;

impl WidgetEnricher for GatewayWidgets {
    fn for_turns(
        &self,
        gateway: Gateway,
        caller: Caller,
        thread: ThreadId,
        first: u64,
        last: u64,
    ) -> EnrichFuture<WidgetBatch> {
        Box::pin(async move {
            widgets_in_range(&gateway, &caller, thread, first, last, WIDGET_DEADLINE).await
        })
    }

    fn for_event(
        &self,
        gateway: Gateway,
        thread: ThreadId,
        event: Event,
    ) -> EnrichFuture<WidgetBatch> {
        Box::pin(async move {
            let EventKind::Step(step) = &event.kind else {
                return WidgetBatch {
                    widgets: BTreeMap::new(),
                    complete: true,
                };
            };
            if step.status == StepStatus::Running || step.mcp.is_none() {
                return WidgetBatch {
                    widgets: BTreeMap::new(),
                    complete: true,
                };
            }
            render_step_widgets(
                &gateway,
                thread,
                std::slice::from_ref(&event),
                WIDGET_DEADLINE,
            )
            .await
        })
    }
}

pub async fn list_events(gateway: Gateway, caller: Caller, asked: ListEvents) -> Result<EventList> {
    list_events_with_deadline(gateway, caller, asked, WIDGET_DEADLINE).await
}

pub async fn list_turns(gateway: Gateway, caller: Caller, asked: ListTurns) -> Result<TurnPage> {
    let thread = asked.thread;
    let wants_widgets = asked.widgets;
    let mut page = threads::list_turns(gateway.clone(), caller.clone(), asked).await?;
    if wants_widgets && let (Some(first), Some(last)) = (page.turns.first(), page.turns.last()) {
        let batch = widgets_in_range(
            &gateway,
            &caller,
            thread,
            first.first,
            last.last,
            WIDGET_DEADLINE,
        )
        .await;
        page.widgets = batch.widgets;
        page.widgets_complete = batch.complete;
    }
    Ok(page)
}

pub async fn follow_thread(
    gateway: Gateway,
    caller: Caller,
    asked: FollowThread,
    listener: Listener<ThreadNews>,
) -> Result<Goes> {
    let enricher: Option<Arc<dyn WidgetEnricher>> = asked
        .widgets
        .then(|| Arc::new(GatewayWidgets) as Arc<dyn WidgetEnricher>);
    threads::follow_thread_with(gateway, caller, asked, listener, enricher).await
}

fn enabled_widget_tools(gateway: &Gateway, thread: ThreadId) -> BTreeMap<String, Vec<String>> {
    let tools = gateway.with(|core| {
        let view = core.view();
        let listed = view.index().threads.get(&thread)?;
        let state = &view.index().state;
        let mut tools = BTreeMap::new();
        for extension_id in state.extensions.keys() {
            if !state.has_on(extension_id) || !state.uses(listed.project, extension_id) {
                continue;
            }
            let Some(package) = extensions::package(&view, extension_id) else {
                continue;
            };
            let Ok(ours) = ours_in(&package.manifest) else {
                continue;
            };
            if !ours.widgets.is_empty() {
                tools.insert(extension_id.clone(), ours.widgets);
            }
        }
        Some(tools)
    });
    tools.unwrap_or_default()
}

async fn widgets_in_range(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    first: u64,
    last: u64,
    deadline: Duration,
) -> WidgetBatch {
    let tools = enabled_widget_tools(gateway, thread);
    if tools.is_empty() || first > last {
        return WidgetBatch {
            widgets: BTreeMap::new(),
            complete: true,
        };
    }
    let ask = gateway_rpc::WidgetSteps {
        thread,
        first,
        last,
        tools,
        limit: MAX_PAGE_WIDGET_STEPS,
    };
    let until = tokio::time::Instant::now() + deadline;
    let reply = match tokio::time::timeout_at(until, asks_about(gateway, caller, thread, ask)).await
    {
        Ok(Ok(reply)) => reply,
        Ok(Err(error)) => {
            tracing::debug!(
                "gen_ai.conversation.id" = %thread,
                error = %error,
                "skipped turn widget enrichment"
            );
            return WidgetBatch {
                widgets: BTreeMap::new(),
                complete: false,
            };
        }
        Err(_) => {
            tracing::warn!(
                "gen_ai.conversation.id" = %thread,
                "timed out fetching steps for turn widgets"
            );
            return WidgetBatch {
                widgets: BTreeMap::new(),
                complete: false,
            };
        }
    };
    let remaining = until.saturating_duration_since(tokio::time::Instant::now());
    if reply.events.is_empty() {
        return WidgetBatch {
            widgets: BTreeMap::new(),
            complete: reply.complete,
        };
    }
    if remaining.is_zero() {
        return WidgetBatch {
            widgets: BTreeMap::new(),
            complete: false,
        };
    }
    let batch = render_step_widgets(gateway, thread, &reply.events, remaining).await;
    WidgetBatch {
        widgets: batch.widgets,
        complete: reply.complete && batch.complete,
    }
}

async fn list_events_with_deadline(
    gateway: Gateway,
    caller: Caller,
    asked: ListEvents,
    deadline: Duration,
) -> Result<EventList> {
    let thread = asked.thread;
    let wants_widgets = asked.whole && asked.widgets;
    let mut list = threads::list_events(gateway.clone(), caller, asked).await?;
    if wants_widgets {
        list.widgets = render_step_widgets(&gateway, thread, &list.items, deadline)
            .await
            .widgets;
    }
    Ok(list)
}

async fn render_step_widgets(
    gateway: &Gateway,
    thread: ThreadId,
    items: &[Event],
    deadline: Duration,
) -> WidgetBatch {
    let until = tokio::time::Instant::now() + deadline;
    let mut rendered = BTreeMap::new();
    let mut complete = true;
    for event in items.iter().rev() {
        if tokio::time::Instant::now() >= until {
            complete = false;
            break;
        }
        let EventKind::Step(step) = &event.kind else {
            continue;
        };
        if step.brief.is_some_and(|brief| brief.is_gone) {
            continue;
        }
        let Some(mcp) = &step.mcp else {
            continue;
        };
        let resolved = gateway.with(|core| {
            let view = core.view();
            let listed = view.index().threads.get(&thread)?;
            let state = &view.index().state;
            let extension_id = match &mcp.source {
                StepMcpSource::Service {
                    extension,
                    installation,
                } => {
                    if state.installation(extension).unwrap_or_default() != installation.as_str() {
                        return None;
                    }
                    extension.as_str()
                }
                StepMcpSource::Extension { extension, mark } => {
                    let kept = state.extensions.get(extension)?;
                    if kept.mark != *mark {
                        return None;
                    }
                    extension.as_str()
                }
                StepMcpSource::Server { .. } | StepMcpSource::Unknown => return None,
            };
            if !state.has_on(extension_id) || !state.uses(listed.project, extension_id) {
                return None;
            }
            let mark = state.extensions.get(extension_id)?.mark.clone();
            let package = extensions::package(&view, extension_id)?;
            let ours = ours_in(&package.manifest).ok()?;
            if !ours.widgets.iter().any(|name| name == &mcp.tool) {
                return None;
            }
            Some((
                extension_id.to_owned(),
                mark,
                package,
                views::widget_runtime(&view),
            ))
        });
        let Some((extension_id, mark, package, runtime)) = resolved else {
            continue;
        };
        let input = WidgetStep::from_step(mcp.tool.clone(), step);
        let ext_for_log = extension_id.clone();
        let render = async move {
            let Some(turn) = runtime.turns.clone().for_a_look(&extension_id).await else {
                return Ok(Ok(None));
            };
            meh_telemetry::blocking(move || {
                let _turn = turn;
                let ext = runtime.load(&extension_id, &mark, &package)?;
                ext.render_widget(&input)
            })
            .await
        };
        match tokio::time::timeout_at(until, render).await {
            Ok(Ok(Ok(Some(widget)))) => {
                rendered.insert(event.seq, widget);
            }
            Ok(Ok(Ok(None))) => {}
            Ok(Ok(Err(why))) => {
                complete = false;
                tracing::warn!(
                    extension = %ext_for_log,
                    tool = %mcp.tool,
                    error = %why,
                    "tool widget render failed"
                );
            }
            Ok(Err(error)) => {
                complete = false;
                tracing::warn!(
                    extension = %ext_for_log,
                    tool = %mcp.tool,
                    error = %error,
                    "tool widget render task failed"
                );
            }
            Err(_) => {
                complete = false;
                tracing::warn!(
                    extension = %ext_for_log,
                    tool = %mcp.tool,
                    "tool widget render timed out"
                );
            }
        }
    }
    WidgetBatch {
        widgets: rendered,
        complete,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_harness::{Adds, Bench, Laptop, Worker, hello, summary};
    use meh_link::api::{Scope, WorkerInfo, gateway_rpc::GatewayRequest, settings::Change};
    use meh_proto::{
        content::Block,
        event::{Step, StepKind, StepMcp, StepStatus},
        extension::{Package, SERVERS, own_id},
        id::{ProfileId, ProjectId},
        step_summary::StepSummary,
        widget::WidgetBlock,
    };
    use serde_json::json;

    #[tokio::test]
    async fn list_events_renders_tool_widgets_only_when_requested_and_enabled() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let mut worker = Worker::joins(gateway, 2);
        let app = Laptop::joins(gateway).id;
        let thread = ThreadId::made_at(10);
        let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
        gateway
            .set(Adds::Project {
                id: project,
                name: "demo".into(),
            })
            .unwrap();
        worker.reports(
            gateway,
            hello(
                WorkerInfo::default(),
                [(thread, (project, summary(profile)))],
            ),
        );

        let ext_id = own_id("toy-widgets");
        let manifest = json!({
            "name": "toy-widgets",
            "description": "Toy widgets",
            "extensions": {"tools.meh": {
                "api": 20,
                "name": "Toy",
                "icon": "box",
                "widgets": ["get_item", "broken"],
            }}
        })
        .to_string();
        let code = r#"import { extension, ui } from "meh";
export default extension({
  widgets: {
    get_item(step) {
      if (step.status !== "done") return;
      const text = step.content.find((b) => b.type === "text")?.text ?? "";
      return ui.column(
        ui.heading(`Item ${text}`),
        ui.facts({ Tool: step.tool }),
        ui.buttons(ui.link("Open", "https://acme.dev/items/1")),
      );
    },
    broken() {
      throw new Error("boom");
    },
  },
});"#;
        let mut package = Package::new(manifest, code);
        package.files.insert(
            SERVERS.to_owned(),
            json!({"mcpServers": {"toy": {"type": "http", "url": "https://mcp.acme.dev/mcp"}}})
                .to_string()
                .into(),
        );
        let installed_mark = package.mark();
        gateway.keeps(&ext_id, package);

        let caller = || gateway.lets_in(app, &[Scope::Read]).unwrap();
        let make_event_with = |seq: u64, tool: &str, gone: bool, source: StepMcpSource| Event {
            seq,
            at_ms: 100,
            kind: EventKind::Step(Step {
                id: format!("s{seq}"),
                kind: StepKind::Other,
                subject: format!("toy_{tool}"),
                status: StepStatus::Done,
                files: vec![],
                result: vec![Block::text("42")],
                helper: None,
                tool: Some(format!("mcp__meh_connectors__toy_{tool}")),
                brief: gone.then_some(StepSummary {
                    is_gone: true,
                    ..StepSummary::default()
                }),
                about: None,
                mcp: Some(Box::new(StepMcp {
                    source,
                    tool: tool.into(),
                    input: None,
                })),
            }),
        };
        let service_source = |installation: &str| StepMcpSource::Service {
            extension: ext_id.clone(),
            installation: installation.into(),
        };
        let make_event =
            |seq: u64, tool: &str, gone: bool| make_event_with(seq, tool, gone, service_source(""));

        let ask_one = async |worker: &mut Worker, event: Event, widgets: bool| {
            let task = tokio::spawn(list_events(
                gateway.clone(),
                caller(),
                ListEvents {
                    thread,
                    after: event.seq - 1,
                    limit: Some(1),
                    whole: true,
                    widgets,
                },
            ));
            let order = worker
                .is_asked(|what| matches!(what, GatewayRequest::Read(_)))
                .await;
            worker.answers(gateway, order, &[event]);
            task.await.unwrap().unwrap()
        };

        let event = make_event(5, "get_item", false);
        let plain = ask_one(&mut worker, event.clone(), false).await;
        assert!(plain.widgets.is_empty());
        assert_eq!(plain.items, std::slice::from_ref(&event));

        let enriched = ask_one(&mut worker, event.clone(), true).await;
        assert_eq!(enriched.items, std::slice::from_ref(&event));
        let widget = enriched.widgets.get(&5).unwrap();
        assert_eq!(widget.title, "Item 42");
        assert_eq!(
            widget.link.as_ref().map(|l| l.url.as_str()),
            Some("https://acme.dev/items/1")
        );
        assert_eq!(
            widget.blocks,
            vec![WidgetBlock::Facts {
                rows: vec![("Tool".into(), "get_item".into())],
                code: vec![],
            }]
        );

        let wrong_installation = ask_one(
            &mut worker,
            make_event_with(9, "get_item", false, service_source("old-installation")),
            true,
        )
        .await;
        assert!(wrong_installation.widgets.is_empty());

        let wrong_mark = ask_one(
            &mut worker,
            make_event_with(
                10,
                "get_item",
                false,
                StepMcpSource::Extension {
                    extension: ext_id.clone(),
                    mark: "other-mark".into(),
                },
            ),
            true,
        )
        .await;
        assert!(wrong_mark.widgets.is_empty());

        let matching_mark = ask_one(
            &mut worker,
            make_event_with(
                11,
                "get_item",
                false,
                StepMcpSource::Extension {
                    extension: ext_id.clone(),
                    mark: installed_mark,
                },
            ),
            true,
        )
        .await;
        assert!(matching_mark.widgets.contains_key(&11));

        let (page_turns, widget_turns) = gateway.with(|core| {
            let view = core.view();
            let state = view.mine::<views::State>();
            (state.turns.clone(), state.widget_turns.clone())
        });
        let _hold_page_1 = page_turns.clone().for_a_look(&ext_id).await.unwrap();
        let _hold_page_2 = page_turns.for_a_look(&ext_id).await.unwrap();
        let not_blocked_by_pages = ask_one(&mut worker, event.clone(), true).await;
        assert!(not_blocked_by_pages.widgets.contains_key(&5));

        let _hold_widget_1 = widget_turns.clone().for_a_look(&ext_id).await.unwrap();
        let _hold_widget_2 = widget_turns.clone().for_a_look(&ext_id).await.unwrap();
        let timed_out = {
            let task = tokio::spawn(list_events_with_deadline(
                gateway.clone(),
                caller(),
                ListEvents {
                    thread,
                    after: event.seq - 1,
                    limit: Some(1),
                    whole: true,
                    widgets: true,
                },
                Duration::from_millis(20),
            ));
            let order = worker
                .is_asked(|what| matches!(what, GatewayRequest::Read(_)))
                .await;
            worker.answers(gateway, order, std::slice::from_ref(&event));
            task.await.unwrap().unwrap()
        };
        assert_eq!(timed_out.items, std::slice::from_ref(&event));
        assert!(timed_out.widgets.is_empty());
        drop((_hold_widget_1, _hold_widget_2, _hold_page_1, _hold_page_2));

        let gone = ask_one(&mut worker, make_event(6, "get_item", true), true).await;
        assert!(gone.widgets.is_empty());

        let undeclared = ask_one(&mut worker, make_event(7, "other_tool", false), true).await;
        assert!(undeclared.widgets.is_empty());

        let broken = ask_one(&mut worker, make_event(8, "broken", false), true).await;
        assert!(broken.widgets.is_empty());

        let mut page_summary = summary(profile);
        page_summary.seq = 10;
        let turn_page = TurnPage {
            summary: page_summary,
            turns: vec![meh_proto::compact_events::Turn {
                first: 1,
                last: 10,
                events: vec![],
                checked_out: None,
            }],
            before: None,
            widgets: BTreeMap::new(),
            widgets_complete: false,
        };
        let widget_reply = gateway_rpc::WidgetStepsReply {
            events: vec![event.clone()],
            complete: true,
        };
        let list_task = tokio::spawn(list_turns(
            gateway.clone(),
            caller(),
            ListTurns {
                thread,
                before: None,
                limit: Some(5),
                widgets: true,
            },
        ));
        let turns_order = worker
            .is_asked(|what| matches!(what, GatewayRequest::Turns(_)))
            .await;
        worker.answers(gateway, turns_order, &turn_page);
        let steps_order = worker
            .is_asked(|what| matches!(what, GatewayRequest::WidgetSteps(_)))
            .await;
        worker.answers(gateway, steps_order, &widget_reply);
        let loaded_turns = list_task.await.unwrap().unwrap();
        assert!(loaded_turns.widgets_complete);
        assert_eq!(
            loaded_turns.widgets.get(&5).map(|w| w.title.as_str()),
            Some("Item 42")
        );

        let fallback_task = tokio::spawn(list_turns(
            gateway.clone(),
            caller(),
            ListTurns {
                thread,
                before: None,
                limit: Some(5),
                widgets: true,
            },
        ));
        let turns_order = worker
            .is_asked(|what| matches!(what, GatewayRequest::Turns(_)))
            .await;
        worker.answers(gateway, turns_order, &turn_page);
        let steps_order = worker
            .is_asked(|what| matches!(what, GatewayRequest::WidgetSteps(_)))
            .await;
        worker.refuses(gateway, steps_order, "unsupported".into());
        let fallback_turns = fallback_task.await.unwrap().unwrap();
        assert_eq!(fallback_turns.turns.len(), 1);
        assert!(fallback_turns.widgets.is_empty());
        assert!(!fallback_turns.widgets_complete);

        let (_until_out, session) = tokio::sync::watch::channel(());
        let headers = axum::http::HeaderMap::new();
        let followed = crate::shared::api::listens(
            (
                gateway.clone(),
                caller(),
                FollowThread {
                    thread,
                    after: 0,
                    turns: Some(5),
                    widgets: true,
                    widgets_after: None,
                },
            ),
            session,
            &headers,
            follow_thread,
        )
        .await
        .unwrap();
        let turns_order = worker
            .is_asked(|what| matches!(what, GatewayRequest::Turns(_)))
            .await;
        worker.answers(gateway, turns_order, &turn_page);
        let read_order = worker
            .is_asked(|what| matches!(what, GatewayRequest::Read(_)))
            .await;
        worker.answers(gateway, read_order, &Vec::<Event>::new());

        let mut body = followed.into_body().into_data_stream();
        let mut buf = String::new();
        let next_news = async |body: &mut axum::body::BodyDataStream, buf: &mut String| {
            loop {
                if let Some(pos) = buf.find("\n\n") {
                    let frame = buf[..pos].to_owned();
                    buf.drain(..pos + 2);
                    if let Some(data) = frame.lines().find_map(|line| line.strip_prefix("data: ")) {
                        return serde_json::from_str::<ThreadNews>(data).unwrap();
                    }
                    continue;
                }
                let chunk = meh_testing::soon(std::future::poll_fn(|cx| {
                    futures_core::Stream::poll_next(std::pin::Pin::new(&mut *body), cx)
                }))
                .await
                .unwrap()
                .unwrap();
                buf.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        };

        let first = next_news(&mut body, &mut buf).await;
        assert!(matches!(first, ThreadNews::Turns { .. }), "{first:?}");
        let second = next_news(&mut body, &mut buf).await;
        assert_eq!(second, ThreadNews::CaughtUp);

        let steps_order = worker
            .is_asked(|what| matches!(what, GatewayRequest::WidgetSteps(_)))
            .await;
        worker.answers(gateway, steps_order, &widget_reply);
        let page_widgets = next_news(&mut body, &mut buf).await;
        let ThreadNews::Widgets {
            widgets,
            complete,
            range,
        } = page_widgets
        else {
            panic!("expected Widgets news, got {page_widgets:?}");
        };
        assert!(complete);
        assert_eq!(range, Some((1, 10)));
        assert_eq!(widgets.get(&5).map(|w| w.title.as_str()), Some("Item 42"));

        let _hold_1 = widget_turns.clone().for_a_look(&ext_id).await.unwrap();
        let _hold_2 = widget_turns.clone().for_a_look(&ext_id).await.unwrap();
        let live_event = make_event(11, "get_item", false);
        worker.reports(
            gateway,
            meh_link::api::Report::Event {
                thread,
                event: live_event,
            },
        );
        let live_news = next_news(&mut body, &mut buf).await;
        let ThreadNews::Event { event: brief } = live_news else {
            panic!(
                "expected Event news immediately even while widget slots are held, got {live_news:?}"
            );
        };
        assert_eq!(brief.seq, 11);
        drop((_hold_1, _hold_2));

        let live_widgets = next_news(&mut body, &mut buf).await;
        let ThreadNews::Widgets {
            widgets,
            complete,
            range,
        } = live_widgets
        else {
            panic!("expected live Widgets news, got {live_widgets:?}");
        };
        assert!(complete);
        assert_eq!(range, Some((11, 11)));
        assert_eq!(widgets.get(&11).map(|w| w.title.as_str()), Some("Item 42"));
        drop(body);

        let (_until_out_2, session_2) = tokio::sync::watch::channel(());
        let recovered = crate::shared::api::listens(
            (
                gateway.clone(),
                caller(),
                FollowThread {
                    thread,
                    after: 10,
                    turns: Some(5),
                    widgets: true,
                    widgets_after: Some(0),
                },
            ),
            session_2,
            &headers,
            follow_thread,
        )
        .await
        .unwrap();
        let read_order = worker
            .is_asked(|what| matches!(what, GatewayRequest::Read(_)))
            .await;
        worker.answers(gateway, read_order, &Vec::<Event>::new());
        let mut recovered_body = recovered.into_body().into_data_stream();
        let mut recovered_buf = String::new();
        assert_eq!(
            next_news(&mut recovered_body, &mut recovered_buf).await,
            ThreadNews::CaughtUp
        );
        let steps_order = worker
            .is_asked(|what| matches!(what, GatewayRequest::WidgetSteps(_)))
            .await;
        worker.answers(gateway, steps_order, &widget_reply);
        let recovered_widgets = next_news(&mut recovered_body, &mut recovered_buf).await;
        let ThreadNews::Widgets {
            widgets,
            complete,
            range,
        } = recovered_widgets
        else {
            panic!("expected recovered Widgets news, got {recovered_widgets:?}");
        };
        assert!(complete);
        assert_eq!(range, Some((1, 10)));
        assert_eq!(widgets.get(&5).map(|w| w.title.as_str()), Some("Item 42"));

        gateway
            .set(Change::TurnExtension {
                extension: ext_id.clone(),
                on: false,
            })
            .unwrap();
        let disabled = ask_one(&mut worker, event.clone(), true).await;
        assert!(disabled.widgets.is_empty());
    }
}
