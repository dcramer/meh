use meh_proto::id::ThreadId;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

const BAGGAGE: &str = "baggage";
const CONVERSATION: &str = "gen_ai.conversation.id";
const PARENT: &str = "gen_ai.conversation.parent_id";
const ID_BYTES: usize = 16;

fn id_for(connector: &str, thread: ThreadId) -> String {
    let digest = Sha256::digest(format!("{connector} {thread}"));
    let bytes = digest.iter().take(ID_BYTES);
    bytes.fold(String::new(), |mut id, byte| {
        let _ = write!(id, "{byte:02x}");
        id
    })
}

pub fn named_in(
    mut params: Value,
    connector: &str,
    thread: ThreadId,
    parent: Option<ThreadId>,
) -> Value {
    let named = [(CONVERSATION, Some(thread)), (PARENT, parent)];
    let own = named
        .into_iter()
        .filter_map(|(key, its)| Some(format!("{key}={}", id_for(connector, its?))));
    let own: Vec<_> = own.collect();
    let given = params["_meta"][BAGGAGE].as_str().unwrap_or_default();
    let is_other = |entry: &&str| {
        let key = entry.split(['=', ';']).next().unwrap_or_default().trim();
        !key.is_empty() && key != CONVERSATION && key != PARENT
    };
    let kept = given
        .split(',')
        .filter(is_other)
        .chain(own.iter().map(String::as_str));
    params["_meta"][BAGGAGE] = json!(kept.collect::<Vec<_>>().join(","));
    params
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_can_tell_threads_apart_but_not_match_them_with_another_service() {
        let (one, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let id = |connector, thread| {
            let named = named_in(json!({"name": "find"}), connector, thread, None);
            named["_meta"][BAGGAGE].as_str().unwrap().to_owned()
        };
        assert_eq!(id("a", one), id("a", one));
        assert_ne!(id("a", one), id("a", other));
        assert_ne!(id("a", one), id("b", one));
        assert!(!id("a", one).contains(&one.to_string()));
    }

    #[test]
    fn what_an_agent_sent_along_stays() {
        let thread = ThreadId::made_at(1);
        let meta = json!({"threadId": "t", "baggage": "a=1;p=2, gen_ai.conversation.id=old,gen_ai.conversation.parent_id=old"});
        let named = named_in(json!({"_meta": meta}), "a", thread, None);
        let own = id_for("a", thread);
        let meta = json!({"threadId": "t", "baggage": format!("a=1;p=2,{CONVERSATION}={own}")});
        assert_eq!(named["_meta"], meta);
        let odd = named_in(json!({"_meta": null}), "a", thread, None);
        assert_eq!(odd["_meta"][BAGGAGE], format!("{CONVERSATION}={own}"));
    }

    #[test]
    fn a_subthread_names_its_parent_by_the_id_that_the_parent_calls_with() {
        let (parent, child) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let named = named_in(json!({}), "a", child, Some(parent));
        let (own, above) = (id_for("a", child), id_for("a", parent));
        let expected = format!("{CONVERSATION}={own},{PARENT}={above}");
        assert_eq!(named["_meta"][BAGGAGE], expected);
    }
}
