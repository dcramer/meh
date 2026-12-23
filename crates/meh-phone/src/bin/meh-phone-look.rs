#![expect(
    clippy::disallowed_methods,
    reason = "it sets up a gateway for the shots, with no screen waiting"
)]

use meh_client::{compose, link::Link, now_ms};
use meh_link::api::members::MakeCode;
use meh_link::{
    api::{
        Index, StartThread,
        connectors::{AddConnector, AddFrom},
        extensions::{AddExtension, ExtensionFrom, GetOfferedExtensions},
        profiles::{AddProfile, GetAccounts, ProfileSource, SignedInAccount},
        projects::{AddProject, AddProjectFrom, AddedProject, GetProjectOffers, LookIn},
        settings::{Change, ChangeSettings},
        skill_sources::SetSource,
    },
    client,
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction},
    shared::{SkillsFrom, UsedIn, Where},
};
use meh_proto::{
    content::Block,
    extension::{Notes, own_id},
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
};
use serde_json::json;
use std::{error::Error, fs, path::Path, time::Duration};
use tokio::runtime::Handle;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const SECOND_DEVICE: &str = "studio";

const SKILLS: [&str; 2] = ["acme/skills", "acme/runbooks"];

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
    let mut said = std::env::args().skip(1);
    let invitation = said.next().ok_or("say the link from meh setup code")?;
    let second = said.next().ok_or("say the second device's MEH_HOME")?;
    let extensions: Vec<_> = said.collect();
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
    for found in link.ask(GetAccounts { device: gateway }).await? {
        let SignedInAccount {
            harness, account, ..
        } = found;
        let from = ProfileSource::Found { harness, account };
        let id = ProfileId::made_at(now_ms());
        link.tell(AddProfile {
            id,
            group: None,
            from,
        })
        .await?;
    }
    let project = add_calc(&link, gateway).await?;
    let tickets = AddConnector {
        connector: ConnectorId::made_at(now_ms()),
        from: AddFrom::Typed {
            words: "tickets".into(),
        },
        used_in: UsedIn::default(),
        key: None,
        agreed: false,
    };
    link.ask_again(tickets).await?;
    add_skills(&link).await?;
    for extension in &extensions {
        add_extension(&link, gateway, extension).await?;
    }
    for (title, words) in THREADS {
        start(&link, project, title, words).await?;
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    wait_for_questions(&link, 2).await?;
    add_second_device(&link, Path::new(&second)).await?;
    let code = link.tell(MakeCode { kind: None }).await?;
    println!("{}", client::invitation(&code.addresses, &code.code.0));
    Ok(())
}

async fn add_calc(link: &Link, gateway: DeviceId) -> Result<ProjectId> {
    let look = GetProjectOffers {
        device: Some(gateway),
        look: Some(LookIn::Device),
    };
    let found = link.ask(look).await?.offers;
    let calc = found.into_iter().find(|offer| offer.name == "calc");
    let calc = calc.ok_or("the gateway found no calc repository")?;
    let from = AddProjectFrom::Folder {
        device: gateway,
        path: calc.path.ok_or("calc isn't on the gateway")?,
    };
    let project = ProjectId::made_at(now_ms());
    let AddedProject { project, .. } = link.tell(AddProject { project, from }).await?;
    let has_it = |index: &Index| {
        let gateway = index.workers.get(&gateway);
        gateway.is_some_and(|worker| worker.projects.has.contains(&project))
    };
    wait_until(link, has_it, "the gateway never said it has calc").await?;
    Ok(project)
}

async fn add_skills(link: &Link) -> Result<()> {
    let changes = SKILLS.map(|repository| Change::AddSkills {
        repository: repository.to_owned(),
        group: None,
    });
    let changes = changes.into();
    link.ask_again(ChangeSettings { changes }).await?;
    let from = SKILLS.map(|repository| SkillsFrom::Repository(repository.to_owned()));
    let have_come = |index: &Index| {
        let mut all = from.iter().map(|from| index.skill_source(from));
        all.all(|its| its.is_some_and(|its| !its.skills.is_empty()))
    };
    wait_until(link, have_come, "the gateway never read the skills").await?;
    for from in &from {
        let index = link.index().await?;
        let source = index.skill_source(from);
        let skills = source.into_iter().flat_map(|its| &its.skills);
        let yes = skills.filter_map(|skill| Some((skill.id.clone(), skill.sum.clone()?)));
        let all = SetSource {
            from: from.clone(),
            is_trusted: None,
            takes_all: Some(true),
            yes: yes.collect(),
            off: [].into(),
        };
        link.tell(all).await?;
    }
    let are_on = |index: &Index| {
        let mut all = from.iter().map(|from| index.skill_source(from));
        all.all(|its| its.is_some_and(|its| its.how_many_on() == its.skills.len()))
    };
    wait_until(link, are_on, "the gateway never got the skills").await
}

async fn add_extension(link: &Link, gateway: DeviceId, name: &str) -> Result<()> {
    let id = own_id(name);
    let offers = link.ask(GetOfferedExtensions::OURS).await?.offers;
    let offer = offers.into_iter().find(|offer| offer.extension == id);
    let offer = offer.ok_or("meh doesn't ship that extension")?;
    let (extension, mark) = (offer.extension, offer.mark);
    let from = ExtensionFrom::Offer { extension, mark };
    link.tell(AddExtension { from }).await?;
    let works = |index: &Index| {
        let all = index.workers.get(&gateway);
        let all = all.and_then(|worker| worker.extensions.checked.as_ref());
        let its = all.and_then(|all| all.get(&id));
        its.is_some_and(|its| its.works.is_ready())
    };
    wait_until(link, works, "the extension doesn't work on this computer").await
}

async fn add_second_device(link: &Link, home: &Path) -> Result<()> {
    let code = link.tell(MakeCode { kind: None }).await?;
    let invitation = client::invitation(&code.addresses, &code.code.0);
    let (addresses, code) = client::read_invitation(&invitation).ok_or("that isn't a link")?;
    let address = addresses.first().ok_or("the code has no address")?;
    let code: Code = code.ok_or("the link has no code")?;
    fs::create_dir_all(home)?;
    let key = DeviceKey::renew(&home.join("device.key"))?;
    let device = DeviceId::made_at(now_ms());
    let introduction = Introduction {
        id: device,
        key: key.public(),
        name: SECOND_DEVICE.into(),
        kind: DeviceKind::Computer,
    };
    let (paired, _) = client::pair(address, &code, false, introduction).await?;
    let role = json!({"role": "worker", "paired": paired});
    let config = json!({"device": device, "name": SECOND_DEVICE, "role": role});
    Ok(fs::write(home.join("meh.json"), config.to_string())?)
}

async fn start(link: &Link, project: ProjectId, title: &str, words: &str) -> Result<()> {
    let index = link.index().await?;
    let usual = compose::Start::usual(&index, project, None);
    let choice = usual.profile.zip(usual.choice(&index, project));
    let (profile, choice) = choice.ok_or("no profile can start threads in calc")?;
    let start = StartThread {
        id: ThreadId::made_at(now_ms()),
        on: usual.on.unwrap_or(Where::Anywhere),
        project,
        profile,
        choice,
        content: vec![Block::Text { text: words.into() }],
        parent: None,
        sender: None,
        title: Some(title.into()),
        notes: Notes::new(),
        message: None,
        may_wait: false,
        habitat: None,
    };
    link.tell(start).await?;
    Ok(())
}

async fn wait_for_questions(link: &Link, wanted: usize) -> Result<()> {
    let ask = |index: &Index| {
        let threads = index.threads.values();
        let asking = threads.filter(|listed| listed.summary.question.is_some());
        asking.count() >= wanted
    };
    wait_until(
        link,
        ask,
        "the pretend agents asked nothing within a minute",
    )
    .await
}

async fn wait_until(link: &Link, is_so: impl Fn(&Index) -> bool, never: &str) -> Result<()> {
    for _ in 0..240 {
        if is_so(&link.index().await?) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(never.into())
}
