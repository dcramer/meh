use crate::{
    connectors::{Runs, Serving},
    desk::Desk,
    habitat::{Taken, Wants},
    mcp::Refusal,
    words::say,
};
use meh_proto::id::ThreadId;
use serde::Deserialize;
use serde_json::Value;

pub const TAKES: &str = "tools.meh/takes";

#[derive(Default, Deserialize)]
#[serde(default)]
struct Takes {
    files: Vec<String>,
    addresses: Vec<String>,
}

pub struct Prepared {
    pub params: Value,
    _until_its_answered: Vec<Taken>,
}

fn given<'a>(params: &'a mut Value, name: &str) -> Result<Option<&'a mut String>, Refusal> {
    match params["arguments"].get_mut(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(its)) => Ok(Some(its).filter(|its| !its.is_empty())),
        Some(_) => Err(format!("{name} has to be text").into()),
    }
}

pub async fn prepare(
    desk: &Desk,
    thread: ThreadId,
    (serving, tool): (&Serving, &Value),
    mut params: Value,
) -> Result<Prepared, Refusal> {
    let mut taken = vec![];
    if serving.runs == Runs::OnTheDevice {
        let takes = tool["_meta"].get(TAKES).cloned();
        let takes = takes.map(serde_json::from_value).transpose();
        let Takes { files, addresses } = takes.map_err(say)?.unwrap_or_default();
        for name in files {
            let Some(path) = given(&mut params, &name)? else {
                continue;
            };
            let habitat = desk.worker().habitat(thread).map_err(say)?;
            let its = habitat.take_out(path.clone(), Wants::AN_APP).await;
            let its = its.map_err(say)?.map_err(|why| why.about(path))?;
            *path = its.path().to_string_lossy().into_owned();
            taken.push(its);
        }
        for name in addresses {
            if let Some(address) = given(&mut params, &name)? {
                desk.may_open(thread, address).await?;
            }
        }
    }
    Ok(Prepared {
        params,
        _until_its_answered: taken,
    })
}
