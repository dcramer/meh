use crate::gateway::{
    Gateway, Result,
    components::{extensions, threads, views},
    shared::access::Caller,
};
use meh_extensions::WidgetStep;
use meh_link::api::threads::{EventList, ListEvents};
use meh_proto::{
    event::{Event, EventKind, StepMcpSource},
    extension::ours_in,
    id::ThreadId,
    widget::Widget,
};
use std::{collections::BTreeMap, time::Duration};

const WIDGET_DEADLINE: Duration = Duration::from_secs(2);

pub async fn list_events(gateway: Gateway, caller: Caller, asked: ListEvents) -> Result<EventList> {
    list_events_with_deadline(gateway, caller, asked, WIDGET_DEADLINE).await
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
        list.widgets = render_step_widgets(&gateway, thread, &list.items, deadline).await;
    }
    Ok(list)
}

async fn render_step_widgets(
    gateway: &Gateway,
    thread: ThreadId,
    items: &[Event],
    deadline: Duration,
) -> BTreeMap<u64, Widget> {
    let mut rendered = BTreeMap::new();
    for event in items {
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
        match tokio::time::timeout(deadline, render).await {
            Ok(Ok(Ok(Some(widget)))) => {
                rendered.insert(event.seq, widget);
            }
            Ok(Ok(Ok(None))) => {}
            Ok(Ok(Err(why))) => {
                tracing::warn!(
                    extension = %ext_for_log,
                    tool = %mcp.tool,
                    error = %why,
                    "tool widget render failed"
                );
            }
            Ok(Err(error)) => {
                tracing::warn!(
                    extension = %ext_for_log,
                    tool = %mcp.tool,
                    error = %error,
                    "tool widget render task failed"
                );
            }
            Err(_) => {
                tracing::warn!(
                    extension = %ext_for_log,
                    tool = %mcp.tool,
                    "tool widget render timed out"
                );
            }
        }
    }
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::{Adds, Bench, Laptop, Worker, hello, summary};
    use meh_link::api::{Scope, WorkerInfo, order::What, settings::Change};
    use meh_proto::{
        brief::Brief,
        content::Block,
        event::{Step, StepKind, StepMcp, StepStatus},
        extension::{Package, SERVERS, own_id},
        id::{ProfileId, ProjectId},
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
                brief: gone.then_some(Brief {
                    is_gone: true,
                    ..Brief::default()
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
            let order = worker.is_asked(|what| matches!(what, What::Read(_))).await;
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
        let _hold_widget_2 = widget_turns.for_a_look(&ext_id).await.unwrap();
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
            let order = worker.is_asked(|what| matches!(what, What::Read(_))).await;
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

        gateway
            .set(Change::TurnExtension {
                extension: ext_id.clone(),
                on: false,
            })
            .unwrap();
        let disabled = ask_one(&mut worker, event, true).await;
        assert!(disabled.widgets.is_empty());
    }
}
