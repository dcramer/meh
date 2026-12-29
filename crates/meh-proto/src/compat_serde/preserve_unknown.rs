use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned, ser::Error};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    ops::{Deref, DerefMut},
};

pub trait UnknownEntries: Default {
    type Later: Default + Serialize + DeserializeOwned;

    fn sorted(all: Self::Later) -> (Self, Self::Later);
    fn added_to(&self, later: Self::Later) -> serde_json::Result<Self::Later>;
}

impl<K, V> UnknownEntries for BTreeMap<K, V>
where
    K: Serialize + DeserializeOwned + Ord,
    V: Serialize + DeserializeOwned,
{
    type Later = BTreeMap<String, Value>;

    fn sorted(all: Self::Later) -> (Self, Self::Later) {
        let (mut known, mut later) = (Self::new(), BTreeMap::new());
        for (key, its) in all {
            let read = K::deserialize(Value::String(key.clone())).and_then(|key| {
                let its = V::deserialize(&its)?;
                Ok((key, its))
            });
            match read {
                Ok((key, its)) => drop(known.insert(key, its)),
                Err(_) => drop(later.insert(key, its)),
            }
        }
        (known, later)
    }

    fn added_to(&self, mut later: Self::Later) -> serde_json::Result<Self::Later> {
        let known = serde_json::from_value::<Self::Later>(serde_json::to_value(self)?)?;
        later.extend(known);
        Ok(later)
    }
}

impl<T: Serialize + DeserializeOwned> UnknownEntries for Vec<T> {
    type Later = Vec<Value>;

    fn sorted(all: Self::Later) -> (Self, Self::Later) {
        let (mut known, mut later) = (Self::new(), vec![]);
        for its in all {
            match T::deserialize(&its) {
                Ok(its) => known.push(its),
                Err(_) => later.push(its),
            }
        }
        (known, later)
    }

    fn added_to(&self, later: Self::Later) -> serde_json::Result<Self::Later> {
        let known = self.iter().map(serde_json::to_value);
        known.chain(later.into_iter().map(Ok)).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreserveUnknown<T: UnknownEntries> {
    known: T,
    later: T::Later,
}

impl<T: UnknownEntries> PreserveUnknown<T> {
    pub fn into_known(self) -> T {
        self.known
    }
}

impl<K: ToString, V> PreserveUnknown<BTreeMap<K, V>>
where
    BTreeMap<K, V>: UnknownEntries<Later = BTreeMap<String, Value>>,
{
    pub fn is_from_later(&self, key: &K) -> bool {
        self.later.contains_key(&key.to_string())
    }

    pub fn has_one_from_later(&mut self, key: &K) {
        self.later.insert(key.to_string(), Value::Null);
    }
}

impl<T: UnknownEntries> Deref for PreserveUnknown<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.known
    }
}

impl<T: UnknownEntries> DerefMut for PreserveUnknown<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.known
    }
}

impl<T: UnknownEntries> From<T> for PreserveUnknown<T> {
    fn from(known: T) -> Self {
        let later = T::Later::default();
        Self { known, later }
    }
}

impl<K, V, const N: usize> From<[(K, V); N]> for PreserveUnknown<BTreeMap<K, V>>
where
    K: Ord,
    BTreeMap<K, V>: UnknownEntries,
{
    fn from(known: [(K, V); N]) -> Self {
        BTreeMap::from(known).into()
    }
}

impl<'a, T: UnknownEntries> IntoIterator for &'a PreserveUnknown<T>
where
    &'a T: IntoIterator,
{
    type Item = <&'a T as IntoIterator>::Item;
    type IntoIter = <&'a T as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        self.known.into_iter()
    }
}

impl<T: UnknownEntries + Serialize> Serialize for PreserveUnknown<T>
where
    T::Later: Clone + PartialEq,
{
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        if self.later == T::Later::default() {
            return self.known.serialize(to);
        }
        let all = self.known.added_to(self.later.clone());
        all.map_err(S::Error::custom)?.serialize(to)
    }
}

impl<'de, T: UnknownEntries> Deserialize<'de> for PreserveUnknown<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let (known, later) = T::sorted(T::Later::deserialize(from)?);
        Ok(Self { known, later })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{id::ProfileId, profile::Harness};
    use serde_json::json;

    #[test]
    fn what_a_later_version_added_is_left_alone_and_kept() {
        let (first, second) = (ProfileId::made_at(1), ProfileId::made_at(2));
        let said = json!({
            first.to_string(): "codex",
            second.to_string(): {"from": "later"},
        });
        let mut all: PreserveUnknown<BTreeMap<ProfileId, Harness>> =
            serde_json::from_value(said.clone()).unwrap();
        assert!(all.keys().eq([&first]));
        assert!(all.is_from_later(&second) && !all.is_from_later(&first));
        assert_eq!(serde_json::to_value(&all).unwrap(), said);

        all.insert(second, Harness::Codex);
        let saved = serde_json::to_value(&all).unwrap();
        assert_eq!(saved[second.to_string()], "codex");

        let said = json!(["codex", "from_later"]);
        let all: PreserveUnknown<Vec<Harness>> = serde_json::from_value(said.clone()).unwrap();
        assert_eq!(*all, [Harness::Codex]);
        assert_eq!(serde_json::to_value(&all).unwrap(), said);
    }
}
