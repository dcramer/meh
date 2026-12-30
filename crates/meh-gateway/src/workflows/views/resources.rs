use super::context::{Given, Of, target_of};
use crate::{
    Gateway,
    components::{connectors, views},
};
use meh_extensions::ResourceRead;
use meh_proto::extension::{ExtensionId, shortened};
use serde_json::Value;
use std::collections::BTreeMap;

const LARGEST: usize = 256 * 1024;
const LONGEST_FAILURE: usize = 300;

fn parsed(answer: &Value) -> Result<Value, String> {
    let content = answer["contents"].as_array().and_then(|all| all.first());
    let text = content.and_then(|its| its["text"].as_str());
    let text = text.ok_or("it answered without text")?;
    if text.len() > LARGEST {
        return Err("it answered with too much".to_owned());
    }
    let mime = content.and_then(|its| its["mimeType"].as_str());
    let mime = mime
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default();
    match mime == "application/json" || mime.ends_with("+json") {
        true => serde_json::from_str(text).map_err(|_| "it answered with broken JSON".to_owned()),
        false => Ok(text.into()),
    }
}

pub async fn read(gateway: &Gateway, given: &Given, of: Of) -> BTreeMap<String, ResourceRead> {
    let mut all = BTreeMap::new();
    let target = gateway.with(|core| target_of(&core.view(), of));
    let Some((id, target)) = given.id.parse::<ExtensionId>().ok().zip(target) else {
        return all;
    };
    let cache = gateway.with(|core| core.view().mine::<views::State>().resources.clone());
    for (name, uri) in &given.resources {
        let reads = || async {
            let still = |view: &crate::View| given.is_still(view, of);
            let answer = connectors::read_resource(gateway, (id, target), &still, uri).await;
            let read = answer
                .map_err(|why| why.message)
                .and_then(|its| parsed(&its));
            read.map_or_else(
                |why| ResourceRead::Failed(shortened(&why, LONGEST_FAILURE)),
                ResourceRead::Data,
            )
        };
        let read = cache.read(&given.from, uri, reads).await;
        all.insert(name.clone(), read);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_is_read_and_other_text_stays_text() {
        let answer = |mime: &str, text: &str| json!({"contents": [{"uri": "a://b", "mimeType": mime, "text": text}]});
        assert_eq!(parsed(&answer("application/json", "[1]")), Ok(json!([1])));
        let with_charset = answer("application/json; charset=utf-8", "[1]");
        assert_eq!(parsed(&with_charset), Ok(json!([1])));
        assert_eq!(parsed(&answer("text/plain", "[1]")), Ok(json!("[1]")));
        assert!(parsed(&answer("application/json", "[")).is_err());
        assert!(parsed(&answer("text/plain", &"a".repeat(LARGEST + 1))).is_err());
        assert!(parsed(&json!({"contents": [{"uri": "a://b", "blob": "aa"}]})).is_err());
        assert!(parsed(&json!({})).is_err());
    }
}
