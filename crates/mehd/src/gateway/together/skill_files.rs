use crate::gateway::{
    Gateway, Result,
    components::{connectors, skills},
    shared::access::Caller,
};

pub async fn skill_files(gateway: Gateway, caller: Caller, sum: String) -> Result<Vec<u8>> {
    match connectors::skill_for(&gateway, &caller, &sum).await? {
        Some(written) => Ok(written),
        None => skills::pack_for(gateway, caller, sum).await,
    }
}
