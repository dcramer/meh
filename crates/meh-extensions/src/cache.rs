use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

pub const MAX_KEY_BYTES: usize = 256;
pub const MAX_VALUE_BYTES: usize = 512 * 1024;
pub const MAX_TTL_MS: u64 = 30 * 24 * 60 * 60 * 1000;
pub const MAX_ENTRIES_PER_NAMESPACE: usize = 512;
pub const MAX_BYTES_PER_NAMESPACE: usize = 8 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_OPS_PER_RENDER: u32 = 256;
pub const MAX_READ_BYTES_PER_RENDER: usize = 4 * 1024 * 1024;
pub const MAX_WRITE_BYTES_PER_RENDER: usize = 4 * 1024 * 1024;
pub const ACCESS_TOUCH_INTERVAL_MS: u64 = 60_000;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum CacheAsk {
    CacheGet {
        key: String,
    },
    CacheSet {
        key: String,
        value: Value,
        #[serde(default)]
        ttl_ms: Option<u64>,
    },
    CacheAdd {
        key: String,
        value: Value,
        #[serde(default)]
        ttl_ms: Option<u64>,
    },
    CacheDelete {
        key: String,
    },
    CacheClear {
        #[serde(default)]
        prefix: Option<String>,
    },
}

#[derive(Clone, Debug, Default)]
pub struct CacheBudget {
    ops: u32,
    read_bytes: usize,
    write_bytes: usize,
}

impl CacheBudget {
    pub fn charge_op(&mut self) -> Result<(), String> {
        if self.ops >= MAX_OPS_PER_RENDER {
            return Err(format!(
                "it can call the cache {MAX_OPS_PER_RENDER} times at most for each drawing"
            ));
        }
        self.ops += 1;
        Ok(())
    }

    pub fn charge_read(&mut self, bytes: usize) -> Result<(), String> {
        let next = self.read_bytes.saturating_add(bytes);
        if next > MAX_READ_BYTES_PER_RENDER {
            return Err(format!(
                "cache reads exceeded {} KB for one drawing",
                MAX_READ_BYTES_PER_RENDER / 1024
            ));
        }
        self.read_bytes = next;
        Ok(())
    }

    pub fn charge_write(&mut self, bytes: usize) -> Result<(), String> {
        let next = self.write_bytes.saturating_add(bytes);
        if next > MAX_WRITE_BYTES_PER_RENDER {
            return Err(format!(
                "cache writes exceeded {} KB for one drawing",
                MAX_WRITE_BYTES_PER_RENDER / 1024
            ));
        }
        self.write_bytes = next;
        Ok(())
    }
}

pub fn validate_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("cache key can't be empty".to_owned());
    }
    if key.len() > MAX_KEY_BYTES {
        return Err(format!("cache key can't exceed {MAX_KEY_BYTES} bytes"));
    }
    if key.as_bytes().contains(&0) {
        return Err("cache key can't contain NUL bytes".to_owned());
    }
    Ok(())
}

pub fn validate_prefix(prefix: &str) -> Result<(), String> {
    if prefix.len() > MAX_KEY_BYTES {
        return Err(format!("cache prefix can't exceed {MAX_KEY_BYTES} bytes"));
    }
    if prefix.as_bytes().contains(&0) {
        return Err("cache prefix can't contain NUL bytes".to_owned());
    }
    Ok(())
}

pub fn validate_ttl(ttl_ms: Option<u64>) -> Result<Option<u64>, String> {
    match ttl_ms {
        None => Ok(None),
        Some(ms) if (1..=MAX_TTL_MS).contains(&ms) => Ok(Some(ms)),
        Some(_) => Err(format!(
            "cache ttl_ms must be between 1 and {MAX_TTL_MS} milliseconds"
        )),
    }
}

pub fn serialize_value(value: &Value) -> Result<String, String> {
    let text = serde_json::to_string(value).map_err(|err| err.to_string())?;
    if text.len() > MAX_VALUE_BYTES {
        return Err(format!(
            "cache value can't exceed {} KB",
            MAX_VALUE_BYTES / 1024
        ));
    }
    Ok(text)
}

pub fn prefix_upper_bound(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(last) = chars.pop() {
        if last == char::MAX {
            continue;
        }
        let next = match last as u32 {
            0xD7FF => '\u{E000}',
            code => char::from_u32(code + 1)?,
        };
        chars.push(next);
        return Some(chars.into_iter().collect());
    }
    None
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[derive(Clone, Debug)]
struct Entry {
    value: Value,
    bytes: usize,
    expires_ms: Option<u64>,
    access_seq: u64,
}

#[derive(Clone, Debug, Default)]
pub struct MemoryCache {
    entries: BTreeMap<String, Entry>,
    total_bytes: usize,
    next_seq: u64,
}

impl MemoryCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn run(
        &mut self,
        ask: &CacheAsk,
        mut budget: Option<&mut CacheBudget>,
        now_ms: u64,
    ) -> Result<Value, String> {
        if let Some(budget) = budget.as_deref_mut() {
            budget.charge_op()?;
        }
        match ask {
            CacheAsk::CacheGet { key } => {
                validate_key(key)?;
                let expired = self
                    .entries
                    .get(key)
                    .is_some_and(|e| e.expires_ms.is_some_and(|exp| exp <= now_ms));
                if expired {
                    self.remove_entry(key);
                    return Ok(json!({ "hit": false }));
                }
                let Some(entry) = self.entries.get_mut(key) else {
                    return Ok(json!({ "hit": false }));
                };
                if let Some(budget) = budget {
                    budget.charge_read(entry.bytes)?;
                }
                self.next_seq += 1;
                entry.access_seq = self.next_seq;
                let value = entry.value.clone();
                Ok(json!({ "hit": true, "value": value }))
            }
            CacheAsk::CacheSet { key, value, ttl_ms } => {
                self.store((key, value, *ttl_ms), false, budget, now_ms)?;
                Ok(Value::Null)
            }
            CacheAsk::CacheAdd { key, value, ttl_ms } => {
                let added = self.store((key, value, *ttl_ms), true, budget, now_ms)?;
                Ok(json!({ "added": added }))
            }
            CacheAsk::CacheDelete { key } => {
                validate_key(key)?;
                self.remove_entry(key);
                Ok(Value::Null)
            }
            CacheAsk::CacheClear { prefix } => {
                match prefix.as_deref() {
                    None | Some("") => {
                        self.entries.clear();
                        self.total_bytes = 0;
                    }
                    Some(prefix) => {
                        validate_prefix(prefix)?;
                        let remove: Vec<String> = self
                            .entries
                            .keys()
                            .filter(|k| k.starts_with(prefix))
                            .cloned()
                            .collect();
                        for key in remove {
                            self.remove_entry(&key);
                        }
                    }
                }
                Ok(Value::Null)
            }
        }
    }

    fn store(
        &mut self,
        (key, value, ttl_ms): (&str, &Value, Option<u64>),
        only_if_absent: bool,
        budget: Option<&mut CacheBudget>,
        now_ms: u64,
    ) -> Result<bool, String> {
        validate_key(key)?;
        let ttl_ms = validate_ttl(ttl_ms)?;
        let bytes = key.len() + serialize_value(value)?.len();
        if let Some(budget) = budget {
            budget.charge_write(bytes)?;
        }
        self.purge_expired(now_ms);
        if only_if_absent && self.entries.contains_key(key) {
            return Ok(false);
        }
        self.remove_entry(key);
        self.next_seq += 1;
        let entry = Entry {
            value: value.clone(),
            bytes,
            expires_ms: ttl_ms.map(|ttl| now_ms.saturating_add(ttl)),
            access_seq: self.next_seq,
        };
        self.entries.insert(key.to_owned(), entry);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.evict_if_needed(key);
        Ok(true)
    }

    fn remove_entry(&mut self, key: &str) {
        if let Some(old) = self.entries.remove(key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
    }

    fn purge_expired(&mut self, now_ms: u64) {
        let expired: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, e)| e.expires_ms.is_some_and(|exp| exp <= now_ms))
            .map(|(k, _)| k.clone())
            .collect();
        for key in expired {
            self.remove_entry(&key);
        }
    }

    fn evict_if_needed(&mut self, keep: &str) {
        while self.entries.len() > MAX_ENTRIES_PER_NAMESPACE
            || self.total_bytes > MAX_BYTES_PER_NAMESPACE
        {
            let oldest = self
                .entries
                .iter()
                .filter(|(k, _)| k.as_str() != keep)
                .min_by_key(|(k, e)| (e.access_seq, k.as_str()))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(key) => self.remove_entry(&key),
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_upper_bound_handles_ascii_utf8_surrogate_and_max_chars() {
        assert_eq!(prefix_upper_bound("foo").as_deref(), Some("fop"));
        assert_eq!(
            prefix_upper_bound("a\u{007f}").as_deref(),
            Some("a\u{0080}")
        );
        assert_eq!(
            prefix_upper_bound("a\u{d7ff}").as_deref(),
            Some("a\u{e000}")
        );
        assert_eq!(prefix_upper_bound("a\u{10ffff}").as_deref(), Some("b"));
        assert_eq!(prefix_upper_bound("\u{10ffff}"), None);
        assert_eq!(prefix_upper_bound(""), None);

        let keys = [
            "a",
            "a%",
            "a_",
            "a\u{007f}",
            "a\u{007f}x",
            "a\u{0080}",
            "a\u{d7ff}",
            "a\u{d7ff}z",
            "a\u{e000}",
            "a\u{10ffff}",
            "a\u{10ffff}!",
            "b",
        ];
        for prefix in [
            "a",
            "a%",
            "a_",
            "a\u{007f}",
            "a\u{d7ff}",
            "a\u{10ffff}",
            "\u{10ffff}",
        ] {
            let upper = prefix_upper_bound(prefix);
            for key in keys {
                let in_range = key >= prefix && upper.as_deref().is_none_or(|hi| key < hi);
                assert_eq!(
                    in_range,
                    key.starts_with(prefix),
                    "prefix={prefix:?} key={key:?} upper={upper:?}"
                );
            }
        }
    }

    #[test]
    fn memory_cache_distinguishes_null_from_miss_and_enforces_ttl_prefix_and_lru() {
        let mut cache = MemoryCache::new();
        assert_eq!(
            cache
                .run(&CacheAsk::CacheGet { key: "k".into() }, None, 100)
                .unwrap(),
            json!({ "hit": false })
        );
        cache
            .run(
                &CacheAsk::CacheSet {
                    key: "k".into(),
                    value: Value::Null,
                    ttl_ms: Some(50),
                },
                None,
                100,
            )
            .unwrap();
        assert_eq!(
            cache
                .run(&CacheAsk::CacheGet { key: "k".into() }, None, 149)
                .unwrap(),
            json!({ "hit": true, "value": null })
        );
        assert_eq!(
            cache
                .run(&CacheAsk::CacheGet { key: "k".into() }, None, 150)
                .unwrap(),
            json!({ "hit": false })
        );

        for k in ["ov|a", "ov|b", "dt|a", "ov%x"] {
            cache
                .run(
                    &CacheAsk::CacheSet {
                        key: k.into(),
                        value: json!(k),
                        ttl_ms: None,
                    },
                    None,
                    200,
                )
                .unwrap();
        }
        cache
            .run(
                &CacheAsk::CacheClear {
                    prefix: Some("ov|".into()),
                },
                None,
                200,
            )
            .unwrap();
        assert_eq!(
            cache
                .run(&CacheAsk::CacheGet { key: "ov|a".into() }, None, 200)
                .unwrap(),
            json!({ "hit": false })
        );
        assert_eq!(
            cache
                .run(&CacheAsk::CacheGet { key: "ov%x".into() }, None, 200)
                .unwrap(),
            json!({ "hit": true, "value": "ov%x" })
        );
        assert_eq!(
            cache
                .run(&CacheAsk::CacheGet { key: "dt|a".into() }, None, 200)
                .unwrap(),
            json!({ "hit": true, "value": "dt|a" })
        );
    }
}
