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
