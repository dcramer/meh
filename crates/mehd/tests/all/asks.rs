use meh_gateway::Gateway;
use meh_link::{
    api::{
        Hidden,
        connectors::{
            AddConnector, AddFrom, ChangeConnector, RemoveConnector, SetConnectorKey, TryConnector,
        },
        extensions::{AddExtension, ExtensionFrom, TurnOption},
        members::{RemoveDevice, ResumeDevice, SettleQuestion, SuspendDevice},
        profiles::{AddProfile, GetAccounts, ProfileSource, RemoveProfile},
        projects::{AddProject, AddProjectFrom, RemoveProject},
        settings::{Change, ChangeSettings, Named},
    },
    client::{Client, ClientError, Paired},
    pairing::Bytes,
    shared::{McpServer, ProjectScope},
    trust_alert::TrustAlert,
};
use meh_proto::{
    extension::Package,
    id::{ConnectorId, DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
};
use mehd::local_device::LocalDevice;
use std::path::Path;

const ENDS_AT_ONCE: &str = "true";

#[derive(Clone, Debug)]
pub enum Asks {
    Set(Change),
    Project {
        id: ProjectId,
        name: String,
    },
    Cloned {
        id: ProjectId,
        name: String,
        remote: String,
    },
    Profile {
        id: ProfileId,
        harness: Harness,
        account: Account,
    },
    Connector {
        id: ConnectorId,
        name: String,
        server: McpServer,
    },
    Extension(Package),
    RemoveDevice(DeviceId),
    RemoveProject(ProjectId),
    RemoveProfile(ProfileId),
    RemoveConnector(ConnectorId),
    Suspend(DeviceId),
    Resume(DeviceId),
    Settle(DeviceId, TrustAlert),
}

async fn sets(app: &Client, change: Change) -> Result<(), ClientError> {
    let changes = vec![change];
    app.ask(ChangeSettings { changes }).await
}

impl Asks {
    pub async fn by(self, app: &Client) -> Result<(), ClientError> {
        match self {
            Self::Set(change) => sets(app, change).await,
            Self::Project { id, name } => {
                let remote = format!("https://git.invalid/{id}/{name}.git");
                clones(app, id, name, remote).await
            }
            Self::Cloned { id, name, remote } => clones(app, id, name, remote).await,
            Self::Profile {
                id,
                harness,
                account,
            } => {
                let from = ProfileSource::Found { harness, account };
                let group = None;
                app.ask(AddProfile { id, group, from }).await.map(drop)
            }
            Self::Connector { id, name, server } => connects(app, id, name, server).await,
            Self::Extension(package) => {
                let from = ExtensionFrom::Tried { package };
                let agrees_to = None;
                let adds = AddExtension { from, agrees_to };
                app.ask(adds).await.map(drop)
            }
            Self::RemoveDevice(device) => app.ask(RemoveDevice { device }).await,
            Self::RemoveProject(project) => app.ask(RemoveProject { project }).await,
            Self::RemoveProfile(profile) => app.ask(RemoveProfile { profile }).await,
            Self::RemoveConnector(connector) => app.ask(RemoveConnector { connector }).await,
            Self::Suspend(device) => app.ask(SuspendDevice { device }).await,
            Self::Resume(device) => {
                let since_ms = None;
                app.ask(ResumeDevice { device, since_ms }).await
            }
            Self::Settle(device, question) => {
                let since_ms = None;
                let settles = SettleQuestion {
                    device,
                    question,
                    since_ms,
                };
                app.ask(settles).await
            }
        }
    }
}

async fn clones(
    app: &Client,
    project: ProjectId,
    name: String,
    remote: String,
) -> Result<(), ClientError> {
    let from = AddProjectFrom::Remote { remote };
    app.ask(AddProject { project, from }).await?;
    let of = Named::Project(project);
    sets(app, Change::Name { of, name }).await
}

async fn connects(
    app: &Client,
    connector: ConnectorId,
    name: String,
    server: McpServer,
) -> Result<(), ClientError> {
    let words = match &server {
        McpServer::Http { url, .. } => url.clone(),
        McpServer::Command { .. } => ENDS_AT_ONCE.to_owned(),
    };
    let asked = AddConnector {
        connector,
        from: AddFrom::Typed { words },
        used_in: ProjectScope::default(),
        key: None,
        agreed: false,
    };
    app.ask(asked).await?;
    if server.is_on_the_device() {
        app.ask(TryConnector {
            connector: connector.into(),
        })
        .await?;
    }
    let of = Named::Connector(connector);
    sets(app, Change::Name { of, name }).await?;
    app.ask(ChangeConnector { connector, server }).await
}

pub fn itself(gateway: &Gateway, address: String) -> Client {
    let (own, key) = (gateway.id(), gateway.key().clone());
    let paired = Paired {
        device: own,
        gateway: own,
        gateway_key: key.public(),
        gateway_name: "atlas".into(),
        addresses: vec![address],
        certificate: Bytes(gateway.certificate().fingerprint().to_vec()),
    };
    Client::new(paired, key).unwrap()
}

pub async fn change(app: &Client, all: impl IntoIterator<Item = Asks>) {
    for asked in all {
        asked.by(app).await.unwrap();
    }
}

pub async fn turns_auto_fix_on(app: &Client, local_device: &LocalDevice) {
    let turns_on = TurnOption {
        extension: "github".parse().unwrap(),
        option: "auto_fix".into(),
        on: true,
    };
    app.ask(turns_on).await.unwrap();
    let is_on = async || local_device.state().fixes_pull_requests();
    meh_testing::until(is_on, |is_on| *is_on).await;
}

pub async fn sets_key(app: &Client, connector: ConnectorId, name: &str, value: &str) {
    let (name, value) = (name.to_owned(), Hidden(value.to_owned()));
    let sets = SetConnectorKey {
        connector,
        name,
        value,
    };
    app.ask(sets).await.unwrap();
}

pub async fn finds_accounts(app: &Client, device: DeviceId) {
    app.ask(GetAccounts { device }).await.unwrap();
}

pub async fn checks_out(app: &Client, device: DeviceId, project: ProjectId, path: &Path) {
    let path = path.display().to_string();
    let from = AddProjectFrom::Folder { device, path };
    let added = app.ask(AddProject { project, from }).await.unwrap();
    assert_eq!(added.project, project);
}
