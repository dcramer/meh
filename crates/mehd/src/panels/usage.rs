use super::{Context, Panel, show};
use crate::adapter::Reply;
use crate::words::say;
use meh_link::{answer::Failure, api::family};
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
        let used = summary.map(|summary| total(&summary.usage));
        let used = used.filter(|used| *used > 0);
        Some(Tab {
            glance: used.map(|used| Glance::new(format!("{} tokens", short(used)), "")),
            ..tab
        })
    }

    fn act<'a>(&'a self, context: Context<'a>, _: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move { view(&context).await.map(show) })
    }
}

fn short(tokens: u64) -> String {
    match tokens {
        0..1_000 => tokens.to_string(),
        1_000..999_500 => format!("{}k", (tokens + 500) / 1_000),
        _ => format!("{:.2}M", tokens as f64 / 1e6),
    }
}

fn total(used: &Used) -> u64 {
    used.input + used.output + used.cache_read + used.cache_write
}

async fn view(context: &Context<'_>) -> Result<View, Failure> {
    let Context { desk, thread, .. } = *context;
    let worker = desk.worker();
    let summary = worker.summary(thread).map_err(say)?;
    let used = summary.usage;
    if total(&used) == 0 {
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
            short(used.input + used.cache_write),
            short(used.output),
            short(used.cache_read)
        ),
    });
    let turns = worker.turns(thread).map_err(say)?;
    if turns.len() > 1 {
        let values: Vec<_> = turns.iter().map(|(_, used)| total(used) as f64).collect();
        let peak = short(values.iter().copied().fold(0.0, f64::max) as u64);
        let label = format!("Tokens per turn, peaking at {peak}");
        let (first, last) = ("First turn".to_owned(), "Latest".to_owned());
        children.push(View::Bars {
            label,
            values,
            first,
            last,
        });
    }
    let all = desk
        .project_threads(worker.project(thread).map_err(say)?)
        .await?;
    let family = family(&all, thread);
    if !family.is_empty() {
        children.push(View::Heading {
            text: "By thread".to_owned(),
        });
        let row = |title: String, used: &Used| Row {
            title,
            detail: short(total(used)),
            ..Row::default()
        };
        let mut rows = vec![row(summary.title.clone(), &used)];
        for child in family {
            let child = &all[&child].summary;
            rows.push(row(child.title.clone(), &child.usage));
        }
        children.push(View::Rows { rows });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_short() {
        let shown = [999, 1_000, 38_400, 412_499, 999_700, 1_390_000].map(short);
        assert_eq!(shown, ["999", "1k", "38k", "412k", "1.00M", "1.39M"]);
    }
}
