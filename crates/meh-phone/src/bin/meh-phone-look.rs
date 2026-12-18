#![expect(
    clippy::disallowed_methods,
    reason = "it sets up a gateway for the shots, with no screen waiting"
)]

use meh_client::{compose, link::Link, now_ms, setup};
use meh_link::{
    api::{FoundAccount, FoundRepository, Index, StartThread, for_worker},
    client,
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction},
    shared::{McpServer, Op, Where},
};
use meh_proto::{
    content::Block,
    id::{ConnectorId, DeviceId, ProjectId, ThreadId},
};
use std::{error::Error, time::Duration};
use tokio::runtime::Handle;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const THREADS: [(&str, &str); 5] = [
    (
        "Fix add so the tests pass",
        "The test for add fails. Fix it",
    ),
    (
        "Add a subtract function",
        "Add subtract to calc, with a test",
    ),
    (
        "Port calc to Rust",
        "long: port calc to Rust, keeping the tests",
    ),
    ("Deploy the docs", "fail: deploy the docs to the site"),
    ("Explain what calc does", "quick: explain what calc.py does"),
];

#[tokio::main]
async fn main() -> Result<()> {
    let invitation = std::env::args()
        .nth(1)
        .ok_or("say the link from meh setup code")?;
    let (addresses, code) = client::read_invitation(&invitation).ok_or("that isn't a link")?;
    let code: Code = code.ok_or("the link has no code")?;
    let address = addresses.first().ok_or("the link has no address")?;
    let key = DeviceKey::generate();
    let introduction = Introduction {
        id: DeviceId::made_at(now_ms()),
        key: key.public(),
        name: "pretend script".into(),
        kind: DeviceKind::Script,
    };
    let (paired, _) = client::pair(address, &code, false, introduction).await?;
    let link = Link::new(paired, key, Handle::current())?;
    let index = link.index().await?;
    let gateway = index
        .state
        .devices
        .iter()
        .find(|(_, device)| device.gateway.is_some())
        .map(|(id, _)| *id)
        .ok_or("the gateway isn't among the devices")?;
    let accounts: Vec<FoundAccount> = link
        .ask_worker(gateway, for_worker::FindAccounts {})
        .await?;
    link.change(setup::profiles_for(&accounts, &index.state))
        .await?;
    let project = add_calc(&link, gateway).await?;
    let tickets = Op::Connector {
        id: ConnectorId::made_at(now_ms()),
        name: "tickets".into(),
        server: McpServer::Command {
            command: "tickets".into(),
            args: vec![],
            secrets: vec![],
        },
    };
    link.change(vec![tickets]).await?;
    for (title, words) in THREADS {
        start(&link, project, title, words).await?;
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    wait_for_questions(&link, 2).await?;
    let code = link.new_code().await?;
    println!("{}", client::invitation(&code.addresses, &code.code));
    Ok(())
}

async fn add_calc(link: &Link, gateway: DeviceId) -> Result<ProjectId> {
    let found: Vec<FoundRepository> = link
        .ask_worker(gateway, for_worker::FindRepositories {})
        .await?;
    let calc = found
        .iter()
        .find(|repository| repository.name == "calc")
        .ok_or("the gateway found no calc repository")?;
    let index = link.index().await?;
    let (project, ops) = setup::project_for("calc", calc.remote.as_deref(), &index.state);
    link.change(ops).await?;
    let checkout = for_worker::Checkout {
        project,
        path: calc.path.clone(),
    };
    link.ask_worker(gateway, checkout).await?;
    Ok(project)
}

async fn start(link: &Link, project: ProjectId, title: &str, words: &str) -> Result<()> {
    let index = link.index().await?;
    let usual = compose::Start::usual(&index, project, None);
    let profile = usual
        .profile
        .ok_or("no profile can start threads in calc")?;
    let start = StartThread {
        id: ThreadId::made_at(now_ms()),
        on: usual.on.unwrap_or(Where::Anywhere),
        project,
        profile,
        choice: compose::choice(&index, project, profile, &[]),
        content: vec![Block::Text { text: words.into() }],
        parent: None,
        sender: None,
        title: Some(title.into()),
    };
    link.start_thread(start).await?;
    Ok(())
}

async fn wait_for_questions(link: &Link, wanted: usize) -> Result<Index> {
    for _ in 0..240 {
        let index = link.index().await?;
        let asking = index
            .threads
            .values()
            .filter(|listed| listed.summary.question.is_some())
            .count();
        if asking >= wanted {
            return Ok(index);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err("the pretend agents asked nothing within a minute".into())
}
