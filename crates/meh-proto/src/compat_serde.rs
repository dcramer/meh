mod preserve_unknown;

pub use preserve_unknown::{PreserveUnknown, UnknownEntries};

use crate::{
    compact_events::Skipped,
    event::{Event, EventKind},
};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;
use std::{cell::Cell, collections::BTreeMap};

pub fn double_option<'de, D, T>(from: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(from).map(Some)
}

pub fn known<'de, D, K, V>(from: D) -> Result<BTreeMap<K, V>, D::Error>
where
    D: Deserializer<'de>,
    K: DeserializeOwned + Ord,
    V: DeserializeOwned,
{
    lenient(|| lenient_de::known(from))
}

pub fn if_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    from: D,
) -> Result<Option<T>, D::Error> {
    lenient(|| lenient_de::if_known(from))
}

pub fn those_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    from: D,
) -> Result<Vec<T>, D::Error> {
    lenient(|| lenient_de::those_known(from))
}

thread_local! {
    static IS_AN_APP: Cell<bool> = const { Cell::new(false) };
}

struct Before(bool);

impl Drop for Before {
    fn drop(&mut self) {
        IS_AN_APP.set(self.0);
    }
}

pub fn lenient<T>(read: impl FnOnce() -> T) -> T {
    let _before = Before(IS_AN_APP.replace(true));
    read()
}

pub mod lenient_de {
    use super::*;
    use serde::de::Error;

    fn read<T: DeserializeOwned>(said: Value) -> serde_json::Result<Option<T>> {
        match serde_json::from_value(said) {
            Err(_) if IS_AN_APP.get() => Ok(None),
            read => read.map(Some),
        }
    }

    fn that_read<T: DeserializeOwned>(all: Vec<Value>) -> serde_json::Result<Vec<T>> {
        all.into_iter()
            .filter_map(|one| read(one).transpose())
            .collect()
    }

    fn each_that_reads<K: DeserializeOwned + Ord, V, W>(
        all: BTreeMap<String, V>,
        value: impl Fn(V) -> serde_json::Result<Option<W>>,
    ) -> serde_json::Result<BTreeMap<K, W>> {
        let one = |(key, its)| Ok(read(Value::String(key))?.zip(value(its)?));
        all.into_iter()
            .filter_map(|its| one(its).transpose())
            .collect()
    }

    pub fn double_option<'de, D, T>(from: D) -> Result<Option<Option<T>>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        Option::<T>::deserialize(from).map(Some)
    }

    pub fn known<'de, D, K, V>(from: D) -> Result<BTreeMap<K, V>, D::Error>
    where
        D: Deserializer<'de>,
        K: DeserializeOwned + Ord,
        V: DeserializeOwned,
    {
        each_that_reads(BTreeMap::deserialize(from)?, read).map_err(Error::custom)
    }

    pub fn those_known_of_each<'de, D, K, V>(from: D) -> Result<BTreeMap<K, Vec<V>>, D::Error>
    where
        D: Deserializer<'de>,
        K: DeserializeOwned + Ord,
        V: DeserializeOwned,
    {
        let each = |its| that_read(its).map(Some);
        each_that_reads(BTreeMap::deserialize(from)?, each).map_err(Error::custom)
    }

    pub fn those_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(
        from: D,
    ) -> Result<Vec<T>, D::Error> {
        that_read(Vec::deserialize(from)?).map_err(Error::custom)
    }

    pub fn or<'de, D: Deserializer<'de>, T: DeserializeOwned>(
        from: D,
        unknown: T,
    ) -> Result<T, D::Error> {
        let read = read(Value::deserialize(from)?).map_err(Error::custom)?;
        Ok(read.unwrap_or(unknown))
    }

    pub fn if_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(
        from: D,
    ) -> Result<Option<T>, D::Error> {
        or(from, None)
    }

    pub fn or_usual<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
        from: D,
    ) -> Result<T, D::Error> {
        or(from, T::default())
    }

    fn in_its_place(said: &Value) -> serde_json::Result<Event> {
        match Event::deserialize(said) {
            Err(_) if IS_AN_APP.get() => Place::deserialize(said).map(Event::from),
            read => read,
        }
    }

    pub fn event<'de, D: Deserializer<'de>>(from: D) -> Result<Event, D::Error> {
        in_its_place(&Value::deserialize(from)?).map_err(Error::custom)
    }

    pub fn events<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Event>, D::Error> {
        let all = Vec::<Value>::deserialize(from)?;
        let all: serde_json::Result<_> = all.iter().map(in_its_place).collect();
        all.map_err(Error::custom)
    }
}

#[derive(Deserialize)]
struct Place {
    seq: u64,
    at_ms: u64,
    kind: String,
    #[serde(default)]
    last: u64,
}

impl From<Place> for Event {
    fn from(its: Place) -> Self {
        let kind = match its.kind == "skipped" && its.last >= its.seq {
            true => EventKind::Skipped(Skipped {
                last: its.last,
                ..Skipped::default()
            }),
            false => EventKind::Unknown,
        };
        Self {
            seq: its.seq,
            at_ms: its.at_ms,
            kind,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pr::{PrCard, PrId};

    #[derive(Deserialize)]
    struct Several {
        #[serde(deserialize_with = "lenient_de::known")]
        one_each: BTreeMap<PrId, PrCard>,
        #[serde(deserialize_with = "lenient_de::those_known_of_each")]
        some_each: BTreeMap<PrId, Vec<u32>>,
    }

    #[test]
    fn an_app_leaves_out_an_entry_it_cant_read_and_nobody_else_does() {
        let card =
            |state: &str| serde_json::json!({"number": 1, "url": "", "title": "", "state": state});
        let several = serde_json::json!({
            "one_each": {"acme/api#1": card("open"), "from later": card("open"), "acme/api#2": card("later")},
            "some_each": {"acme/api#1": [1, "later", 2], "from later": [1]},
        });
        assert!(Several::deserialize(&several).is_err());
        let Several {
            one_each,
            some_each,
        } = lenient(|| Several::deserialize(&several)).unwrap();
        assert!(Several::deserialize(&several).is_err());
        let first: PrId = "acme/api#1".parse().unwrap();
        assert!(one_each.keys().eq([&first]));
        assert_eq!(some_each, [(first, vec![1, 2])].into());
    }

    #[test]
    fn double_option_distinguishes_omitted_null_and_value() {
        #[derive(Debug, PartialEq, Eq, Deserialize)]
        struct Patch {
            #[serde(default, deserialize_with = "double_option")]
            icon: Option<Option<String>>,
        }
        let omitted: Patch = serde_json::from_str("{}").unwrap();
        let cleared: Patch = serde_json::from_str(r#"{"icon":null}"#).unwrap();
        let set: Patch = serde_json::from_str(r#"{"icon":"star"}"#).unwrap();
        assert_eq!(omitted.icon, None);
        assert_eq!(cleared.icon, Some(None));
        assert_eq!(set.icon, Some(Some("star".to_owned())));
    }
}
