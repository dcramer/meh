use super::{Context, Panel, show};
use crate::adapter::Reply;
use crate::words::{say, tokens};
use meh_link::answer::Failure;
use meh_proto::{
    event::Usage as Used,
    profile::Account,
    ui::{Glance, Row, Shown, Tab, View},
};
use serde_json::Value;

pub struct Usage;

impl Panel for Usage {
    fn id(&self) -> &'static str {
        "usage"
    }

    fn name(&self) -> &'static str {
        "Usage"
    }

    fn icon(&self) -> &'static str {
        "gauge"
    }

    fn tab(&self, context: &Context<'_>, tab: Tab) -> Option<Tab> {
        let summary = context.desk.worker().summary(context.thread).ok();
        let used = summary.map(|summary| summary.usage.total());
        let used = used.filter(|used| *used > 0);
        Some(Tab {
            glance: used.map(|used| Glance::new(format!("{} tokens", tokens(used)), "")),
            ..tab
        })
    }

    fn act<'a>(&'a self, context: Context<'a>, _: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move { view(&context).await.map(show) })
    }
}

async fn view(context: &Context<'_>) -> Result<View, Failure> {
    let Context { desk, thread, .. } = *context;
    let worker = desk.worker();
    let summary = worker.summary(thread).map_err(say)?;
    let kept = desk.thread_used(thread).await?;
    let used: Used = kept.turns.iter().copied().sum();
    if used.total() == 0 {
        let (title, text) = ("Nothing used yet", "Tokens show up after the first turn.");
        return Ok(View::Nothing {
            title: title.into(),
            text: text.into(),
        });
    }
    let state = desk.state();
    let profile = state.profiles.get(&summary.profile);
    let mut children = vec![];
    children.push(View::Text {
        text: format!(
            "{} in, {} out, {} read from cache.",
            tokens(used.input + used.cache_write),
            tokens(used.output),
            tokens(used.cache_read)
        ),
    });
    if kept.turns.len() > 1 {
        let values: Vec<_> = kept.turns.iter().map(|used| used.total() as f64).collect();
        let peak = tokens(values.iter().copied().fold(0.0, f64::max) as u64);
        let label = format!("Tokens per turn, peaking at {peak}");
        let (first, last) = ("First turn".to_owned(), "Latest".to_owned());
        children.push(View::Bars {
            label,
            values,
            first,
            last,
        });
    }
    if !kept.below.is_empty() {
        children.push(View::Heading {
            text: "By thread".to_owned(),
        });
        let row = |title: String, used: &Used| Row {
            title,
            detail: tokens(used.total()),
            ..Row::default()
        };
        let (there, deleted): (Vec<_>, Vec<_>) =
            kept.below.iter().partition(|below| below.title.is_some());
        let mut rows = vec![row(summary.title.clone(), &used)];
        for below in there {
            rows.push(row(below.title.clone().unwrap_or_default(), &below.usage));
        }
        if !deleted.is_empty() {
            let all: Used = deleted.iter().map(|below| below.usage).sum();
            rows.push(row("Deleted threads".to_owned(), &all));
        }
        children.push(View::rows(rows));
    }
    if let (Some(micros), Some(profile)) = (used.cost_micros, profile) {
        let dollars = micros as f64 / 1e6;
        let text = match &profile.account {
            Account::ApiKey { .. } => format!("${dollars:.2}, billed to this API key."),
            Account::AgentPlatform { project, .. } => {
                format!("${dollars:.2}, billed to {project} on Google Cloud.")
            }
            account if account.pays_per_use() => {
                format!("${dollars:.2}, billed to the account this device uses.")
            }
            _ => format!(
                "${dollars:.2} at API prices, as reported by the agent. Not billed: this profile \
                 uses a subscription."
            ),
        };
        children.push(View::Quiet { text });
    }
    Ok(View::Column { children })
}
