use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;
use std::collections::BTreeMap;

pub fn known<'de, D, K, V>(from: D) -> Result<BTreeMap<K, V>, D::Error>
where
    D: Deserializer<'de>,
    K: Deserialize<'de> + Ord,
    V: DeserializeOwned,
{
    let all = BTreeMap::<K, Value>::deserialize(from)?;
    let read = |(key, value)| Some((key, serde_json::from_value(value).ok()?));
    Ok(all.into_iter().filter_map(read).collect())
}

pub fn if_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    from: D,
) -> Result<Option<T>, D::Error> {
    let said = Option::<Value>::deserialize(from)?;
    Ok(said.and_then(|said| serde_json::from_value(said).ok()))
}

pub fn those_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    from: D,
) -> Result<Vec<T>, D::Error> {
    let said = Vec::<Value>::deserialize(from)?.into_iter();
    Ok(said
        .filter_map(|one| serde_json::from_value(one).ok())
        .collect())
}
