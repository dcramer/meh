#![expect(clippy::disallowed_methods, reason = "it has no screen")]

use meh_client::{compose, link::Link, now_ms};
use meh_link::{
    api::{
        StartThread,
        profiles::{AddProfile, GetAccounts, ProfileSource, SignedInAccount},
        projects::{AddProject, AddProjectFrom, AddedProject},
        threads::{ListEvents, SendMessage},
    },
    client::{self, Paired},
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction},
    shared::Where,
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    extension::ExtensionMetadata,
    id::{DeviceId, MessageId, ProfileId, ProjectId, ThreadId},
};
use std::{error::Error, fs, path::Path, time::Duration};
use tokio::runtime::Handle;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "meh-verify <folder> pair <link> | index | start <device> <repository> <words> | say <thread> <words> | events <thread> <after>";

#[tokio::main]
async fn main() -> Result<()> {
    let said: Vec<_> = std::env::args().skip(1).collect();
    let said: Vec<_> = said.iter().map(String::as_str).collect();
    let (folder, asked) = said.split_first().ok_or(USAGE)?;
    let folder = Path::new(folder);
    if let ["pair", invitation] = asked {
        return pair(folder, invitation).await;
    }
    let paired: Paired = serde_json::from_slice(&fs::read(folder.join("paired.json"))?)?;
    let key = DeviceKey::load_or_create(&folder.join("device.key"))?;
    let link = Link::new(paired, key, Handle::current())?;
    match asked {
        ["index"] => println!("{}", serde_json::to_string(&link.index().await?)?),
        ["start", device, repository, words] => {
            println!("{}", start(&link, device, repository, words).await?);
        }
        ["events", thread, after] => {
            let thread = thread.parse().map_err(|_| "that isn't a thread")?;
            println!("{}", events(&link, thread, after.parse()?).await?);
        }
        ["say", thread, words] => {
            let message = SendMessage {
                thread: thread.parse().map_err(|_| "that isn't a thread")?,
                id: MessageId::made_at(now_ms()),
                content: vec![Block::Text {
                    text: (*words).into(),
                }],
                seen: None,
                reply_to: None,
            };
            link.tell(message).await?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

async fn events(link: &Link, thread: ThreadId, after: u64) -> Result<String> {
    let (mut all, mut next) = (vec![], Some(after));
    while let Some(after) = next {
        let asked = ListEvents {
            thread,
            after,
            limit: None,
            whole: true,
            widgets: false,
        };
        let found = link.ask(asked).await?;
        all.extend(found.items);
        next = found.next;
    }
    Ok(serde_json::to_string(&all)?)
}

async fn pair(folder: &Path, invitation: &str) -> Result<()> {
    let (addresses, code) = client::read_invitation(invitation).ok_or("that isn't a link")?;
    let code: Code = code.ok_or("the link has no code")?;
    let address = addresses.first().ok_or("the link has no address")?;
    fs::create_dir_all(folder)?;
    let key = DeviceKey::renew(&folder.join("device.key"))?;
    let introduction = Introduction {
        id: DeviceId::made_at(now_ms()),
        key: key.public(),
        name: "verify".into(),
        kind: DeviceKind::Script,
    };
    let (paired, _) = client::pair(address, &code, introduction).await?;
    Ok(fs::write(
        folder.join("paired.json"),
        serde_json::to_vec(&paired)?,
    )?)
}

async fn start(link: &Link, device: &str, repository: &str, words: &str) -> Result<ThreadId> {
    let state = link.index().await?.state;
    let mut devices = state.devices.iter();
    let device = devices.find_map(|(id, its)| (its.name == device).then_some(*id));
    let device = device.ok_or("there's no device of that name")?;
    if state.profiles.is_empty() {
        for found in link.ask(GetAccounts { device }).await? {
            let SignedInAccount {
                harness, account, ..
            } = found;
            let from = ProfileSource::Found { harness, account };
            let id = ProfileId::made_at(now_ms());
            let group = None;
            link.tell(AddProfile { id, group, from }).await?;
        }
    }
    let from = AddProjectFrom::Folder {
        device,
        path: repository.into(),
    };
    let project = ProjectId::made_at(now_ms());
    let AddedProject { project, .. } = link.tell(AddProject { project, from }).await?;
    let (profile, choice) = can_start(link, device, project).await?;
    let id = ThreadId::made_at(now_ms());
    let start = StartThread {
        id,
        on: Where::Computer { id: device },
        target: project.into(),
        profile,
        choice,
        content: vec![Block::Text { text: words.into() }],
        parent: None,
        sender: None,
        artifact: None,
        title: None,
        notes: ExtensionMetadata::new(),
        message: None,
        may_wait: false,
        habitat: None,
        prompt_source: None,
    };
    link.tell(start).await?;
    Ok(id)
}

async fn can_start(
    link: &Link,
    device: DeviceId,
    project: ProjectId,
) -> Result<(ProfileId, ModelChoice)> {
    for _ in 0..120 {
        let index = link.index().await?;
        let worker = index.workers.get(&device);
        if worker.is_some_and(|worker| worker.projects.has.contains(&project)) {
            let usual = compose::Start::usual(&index, project, None);
            if let Some(found) = usual.profile.zip(usual.choice(&index, project)) {
                return Ok(found);
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err("no profile can start threads in that repository there".into())
}
