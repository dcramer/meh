use crate::link::{Link, forget_this_app};
use meh_link::{
    api::{ErrorCode, devices::GetIndex},
    client::{Client, ClientError, Paired},
    keys::DeviceKey,
    trust_alert::how_to_settle,
};
use std::time::Duration;

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const RETRY_TIMEOUT: Duration = Duration::from_secs(20);

enum Membership {
    OtherGateway,
    Trusted(Paired),
    InDoubt,
    Removed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Connected {
    SameDevice(Paired),
    NewDevice(Paired),
}

pub async fn connect(
    current: Option<&Link>,
    addresses: Vec<String>,
    new_key: &DeviceKey,
    pairing: impl Future<Output = Result<Paired, String>>,
) -> Result<Connected, String> {
    let Some(link) = current else {
        return Ok(Connected::NewDevice(pairing.await?));
    };
    let found = membership(link, addresses, PROBE_TIMEOUT).await?;
    if let Membership::Trusted(paired) = found {
        return Ok(Connected::SameDevice(paired));
    }
    let paired = pairing.await?;
    if !link.paired().is_same_gateway(&paired) {
        return Ok(Connected::NewDevice(paired));
    }
    let found = match found {
        Membership::OtherGateway => membership(link, paired.addresses.clone(), RETRY_TIMEOUT).await,
        found => Ok(found),
    };
    let connected = match found {
        Ok(Membership::Trusted(same)) => Ok(Connected::SameDevice(same)),
        Ok(Membership::Removed) => return Ok(Connected::NewDevice(paired)),
        Ok(Membership::InDoubt) => match must_be_trusted(&paired, new_key).await {
            Ok(()) => return Ok(Connected::NewDevice(paired)),
            Err(why) => Err(why),
        },
        Ok(Membership::OtherGateway) => Err(format!(
            "the connection to {} was lost. Try again with a new link",
            paired.gateway_name
        )),
        Err(why) => Err(why),
    };
    let _ = forget_this_app(paired, new_key.clone()).await;
    connected
}

async fn membership(
    link: &Link,
    addresses: Vec<String>,
    timeout: Duration,
) -> Result<Membership, String> {
    let Some(current) = link.remote() else {
        return Ok(Membership::OtherGateway);
    };
    let candidate = Paired {
        addresses,
        ..current.paired().clone()
    };
    let client = Client::new(candidate, current.key().clone()).map_err(|e| e.to_string())?;
    let Ok(Ok(_)) = tokio::time::timeout(timeout, client.reachable_address()).await else {
        return Ok(Membership::OtherGateway);
    };
    let answer = client.ask(GetIndex::OURS).await;
    let mut paired = current.paired().clone();
    paired.addresses = current.addresses();
    if let Some(address) = client.addresses().into_iter().next() {
        paired.is_now_at(address);
    }
    match answer {
        Ok(index) => {
            let device = index.state.devices.get(&paired.device);
            let in_doubt = device.is_some_and(|device| !device.concerns.is_empty());
            Ok(match in_doubt {
                true => Membership::InDoubt,
                false => Membership::Trusted(paired),
            })
        }
        Err(ClientError::TooOld | ClientError::Unreadable(_)) => Ok(Membership::Trusted(paired)),
        Err(ClientError::Moved(to)) => Ok(Membership::Trusted(paired.with(&to))),
        Err(ClientError::Refused {
            code: ErrorCode::NotPaired | ErrorCode::Suspended,
            ..
        }) => Ok(Membership::Removed),
        Err(error) => Err(error.to_string()),
    }
}

async fn must_be_trusted(paired: &Paired, key: &DeviceKey) -> Result<(), String> {
    let index = async {
        Client::new(paired.clone(), key.clone())?
            .ask(GetIndex::OURS)
            .await
    };
    let index = index
        .await
        .map_err(|error: ClientError| error.to_string())?;
    let device = index.state.devices.get(&paired.device);
    if device.is_some_and(|device| device.concerns.is_empty()) {
        return Ok(());
    }
    let apps = index.state.device_names(index.may_answer.iter().copied());
    let next = how_to_settle(&apps, &paired.gateway_name);
    Err(format!("there's still a question about this app. {next}"))
}
