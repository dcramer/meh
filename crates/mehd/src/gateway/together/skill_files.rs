use crate::gateway::{Gateway, Result, components::skills, shared::access::Caller};

pub async fn skill_files(gateway: Gateway, caller: Caller, sum: String) -> Result<Vec<u8>> {
    skills::skill_for(gateway, caller, sum).await
}
