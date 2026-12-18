use super::{Context, Panel};
use crate::adapter::Reply;
use crate::words::say;
use meh_link::answer::Failure;
use meh_proto::ui::{Button, Shown, Tab, View};
use serde_json::{Value, json};

pub struct Info;

impl Panel for Info {
    fn id(&self) -> &'static str {
        "info"
    }

    fn name(&self) -> &'static str {
        "Info"
    }

    fn icon(&self) -> &'static str {
        "info"
    }

    fn tab(&self, _: &Context<'_>, tab: Tab) -> Option<Tab> {
        Some(Tab { below: true, ..tab })
    }

    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move {
            let Context { desk, thread, .. } = context;
            let mut toast = None;
            if action["do"] == "stop" {
                crate::processes::stop_soon(thread).await;
                toast = Some("Stopped everything it was running".to_owned());
            }
            let summary = desk.worker().summary(thread).map_err(say)?;
            let local = desk.worker().local(thread).map_err(say)?;
            let state = desk.state();
            let name = |id| {
                state
                    .devices
                    .get(id)
                    .map_or("this device", |d| d.name.as_str())
            };
            let computer = name(&desk.own()).to_owned();
            let profile = state.profiles.get(&summary.profile);
            let effort = summary
                .choice
                .effort
                .map(|effort| format!(", {effort} effort"));
            let id = summary.choice.model;
            let model = profile.map_or(id.clone(), |it| desk.model_name(it.harness, &id));
            let model = format!("{model}{}", effort.unwrap_or_default());
            let sandbox = format!("Off. The agent can do what your user can on {computer}.");
            let folder = if local.removed {
                "Cleaned up. Send a message to bring it back.".to_owned()
            } else {
                local.worktree.path.display().to_string()
            };
            let mut rows = vec![
                (
                    "Profile".to_owned(),
                    profile.map_or_else(|| "Removed".to_owned(), |it| it.name.clone()),
                ),
                ("Model".to_owned(), model),
                ("Runs on".to_owned(), computer),
                ("Folder".to_owned(), folder),
                ("Sandbox".to_owned(), sandbox),
            ];
            if !local.is_chat {
                rows.insert(3, ("Branch".to_owned(), local.worktree.branch));
            }
            let using = meh_telemetry::blocking(move || crate::processes::memory(thread));
            let using = using.await.map_err(say)?;
            if using > 0 {
                rows.push(("Memory".to_owned(), format!("{} MB", using / 1_000_000)));
            }
            rows.extend(local.port.map(|port| ("Port".to_owned(), port.to_string())));
            let question = "Stop its dev servers and anything else it left running?";
            let stop =
                Button::new("Stop what it's running", json!({"do": "stop"})).confirm(question);
            let children = vec![
                View::Facts { rows },
                View::Buttons {
                    buttons: vec![stop],
                },
            ];
            Ok(Shown {
                view: View::Column { children },
                toast,
            })
        })
    }
}
