use super::{commands::Connector, out::Out, reach};
use crate::problem::{Problem, Result};
use meh_link::shared::{McpServer, Where};
use meh_proto::profile::Account;
use serde_json::{Value, json};

pub async fn projects(out: Out) -> Result<()> {
    let reach = reach::connect().await?;
    let index = &reach.index;
    let (mut rows, mut data) = (vec![], vec![]);
    for (id, project) in &index.state.projects {
        let open = index.threads.values();
        let open = open.filter(|it| it.project == *id && it.summary.archived.is_none());
        let (open, on) = (open.count(), index.workers.iter());
        let on = on.filter(|(_, info)| info.projects.contains(id));
        let on: Vec<_> = on.map(|(&worker, _)| reach.computer_name(worker)).collect();
        let runs_on = match &project.runs_on {
            None => Value::Null,
            Some(Where::Anywhere) => json!("anywhere"),
            Some(Where::Tag { tag }) => json!(tag),
            Some(Where::Computer { id }) => json!(reach.computer_name(*id)),
        };
        rows.push(vec![
            project.name.clone(),
            crate::words::count(open, "open thread"),
            on.join(", "),
            project.remote.clone().unwrap_or_default(),
        ]);
        data.push(json!({
            "project": id, "name": project.name, "open_threads": open, "computers": on,
            "remote": project.remote, "runs_on": runs_on,
        }));
    }
    show(out, "projects", &rows, &data);
    Ok(())
}

pub async fn profiles(out: Out) -> Result<()> {
    let reach = reach::connect().await?;
    let index = &reach.index;
    let (mut rows, mut data) = (vec![], vec![]);
    for (id, profile) in &index.state.profiles {
        let on = index.workers.iter();
        let on = on.filter(|(_, info)| info.profiles.contains(id));
        let on: Vec<_> = on.map(|(&worker, _)| reach.computer_name(worker)).collect();
        let model = profile.choice.as_ref().map(|choice| choice.model.clone());
        rows.push(vec![
            profile.name.clone(),
            profile.harness.name().to_owned(),
            account(&profile.account),
            model.clone().unwrap_or_default(),
            on.join(", "),
        ]);
        data.push(json!({
            "profile": id, "name": profile.name, "agent": profile.harness,
            "account": account(&profile.account), "model": model, "computers": on,
            "runs_on": profile.runs_on,
        }));
    }
    show(out, "profiles", &rows, &data);
    Ok(())
}

fn account(account: &Account) -> String {
    let parts = match account {
        Account::Subscription { email, plan } => [plan.clone(), email.clone()],
        Account::ChatGpt { email, .. } => [Some("ChatGPT plan".to_owned()), email.clone()],
        Account::ApiKey { ends, .. } if ends.is_empty() => [Some("API key".to_owned()), None],
        Account::ApiKey { ends, .. } => [Some(format!("API key ending in {ends}")), None],
    };
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    if parts.is_empty() {
        "subscription".to_owned()
    } else {
        parts.join(", ")
    }
}

pub async fn connectors(what: Option<Connector>, out: Out) -> Result<()> {
    if let Some(Connector::Add { .. } | Connector::Remove { .. }) = what {
        let why = "connectors are added and removed in the meh app, never from a terminal";
        return Err(Problem::refused(why).hint("Settings, Connectors in the app"));
    }
    let reach = reach::connect().await?;
    let state = &reach.index.state;
    let (mut rows, mut data) = (vec![], vec![]);
    for (id, connector) in &state.connectors {
        let users = state.projects.values();
        let users = users.filter(|project| project.connectors.contains(id));
        let users: Vec<_> = users.map(|project| project.name.clone()).collect();
        let what = server_without_secrets(&connector.server);
        let used = if users.is_empty() {
            "not used".to_owned()
        } else {
            users.join(", ")
        };
        rows.push(vec![connector.name.clone(), what.clone(), used]);
        data.push(json!({
            "connector": id, "name": connector.name, "server": what, "projects": users,
        }));
    }
    show(out, "connectors", &rows, &data);
    if rows.is_empty() {
        out.say("Add one in the app, under Settings, Connectors.");
    }
    Ok(())
}

fn server_without_secrets(server: &McpServer) -> String {
    match server {
        McpServer::Command { command, .. } => command.clone(),
        McpServer::Http { url, .. } => url.split(['?', '#']).next().unwrap_or(url).to_owned(),
    }
}

fn show(out: Out, what: &str, rows: &[Vec<String>], data: &[Value]) {
    if rows.is_empty() {
        out.say(format!("No {what} yet."));
    }
    out.table(rows);
    out.data(&data);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_is_named_without_its_key() {
        let key = Account::ApiKey {
            organization: None,
            ends: "4f2a".into(),
        };
        assert_eq!(account(&key), "API key ending in 4f2a");
        assert_eq!(account(&Account::unknown_key()), "API key");
        let plan = Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: Some("max".into()),
        };
        assert_eq!(account(&plan), "max, dana@acme.dev");
    }
}
