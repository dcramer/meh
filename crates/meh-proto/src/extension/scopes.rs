use super::{MANIFEST, ours_in};
use crate::folder::Look;
use serde::Deserialize;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Reads {
    All(bool),
    Under(Vec<String>),
}

impl Default for Reads {
    fn default() -> Self {
        Self::All(false)
    }
}

impl Reads {
    fn is_within(&self, had: &Self) -> bool {
        match (self, had) {
            (_, Self::All(true)) | (Self::All(false), _) => true,
            (Self::All(true), _) => false,
            (Self::Under(places), had) => places.iter().all(|place| had.has(place)),
        }
    }

    pub fn is_any(&self) -> bool {
        match self {
            Self::All(all) => *all,
            Self::Under(places) => !places.is_empty(),
        }
    }

    fn has(&self, path: &str) -> bool {
        match self {
            Self::All(all) => *all,
            Self::Under(_) if path.split(['/', '\\']).any(|part| part == "..") => false,
            Self::Under(places) => places.iter().any(|place| {
                let place = place.trim_end_matches('/');
                let rest = path.strip_prefix(place).filter(|_| !place.is_empty());
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Scopes {
    pub read: Reads,
    pub changes: bool,
    pub threads: bool,
    pub say: bool,
    pub html: bool,
    pub thread_activity: bool,
    pub artifacts: bool,
}

impl Scopes {
    pub fn is_within(&self, had: &Self) -> bool {
        let Self {
            read,
            changes,
            threads,
            say,
            html,
            thread_activity,
            artifacts,
        } = self;
        read.is_within(&had.read)
            && (!changes || had.changes)
            && (!threads || had.threads)
            && (!say || had.say)
            && (!html || had.html)
            && (!thread_activity || had.thread_activity)
            && (!artifacts || had.artifacts)
    }

    pub(super) fn is_all_known(&self) -> Result<(), String> {
        let is_a_place = |place: &String| {
            !place.is_empty()
                && !place.starts_with('/')
                && !place.contains('\\')
                && !place.contains(char::is_control)
                && !place.split('/').any(|part| part == "..")
        };
        match &self.read {
            Reads::Under(places) if !places.iter().all(is_a_place) => {
                Err("scopes: read has files and folders, such as coverage/".to_owned())
            }
            Reads::All(_) | Reads::Under(_) => Ok(()),
        }
    }

    pub(super) fn may_show(&self, files: &[&str]) -> Result<(), String> {
        match files.iter().find(|path| !self.read.has(path)) {
            Some(path) => Err(format!(
                "{MANIFEST}: scopes doesn't have {path} under read, so it can't be shown or saved"
            )),
            None => Ok(()),
        }
    }

    pub fn looks(&self, look: &Look) -> bool {
        match look {
            Look::Changes | Look::Diff { .. } => self.changes,
            Look::List { path } | Look::Read { path } => self.read.has(path),
            Look::Search { .. } => self.read == Reads::All(true),
            Look::Branch => true,
            Look::Find { .. } => false,
        }
    }
}

pub fn scopes_in(manifest: &str) -> Result<Scopes, String> {
    Ok(ours_in(manifest)?.scopes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::API;
    use serde_json::{Value, json};

    #[test]
    fn it_reads_only_the_places_it_named() {
        let scopes = |read: Value| serde_json::from_value::<Scopes>(json!({"read": read})).unwrap();
        let reads = |scopes: &Scopes, path: &str| {
            let path = path.to_owned();
            let read = Look::Read { path: path.clone() };
            assert_eq!(scopes.looks(&read), scopes.looks(&Look::List { path }));
            scopes.looks(&read)
        };
        let some = scopes(json!(["coverage/", "lcov.info"]));
        for path in ["coverage", "coverage/a/b.json", "lcov.info"] {
            assert!(reads(&some, path), "{path}");
        }
        for path in [
            "",
            ".env",
            "coverage-old/a",
            "lcov.info.bak",
            "a/coverage/b",
        ] {
            assert!(!reads(&some, path), "{path}");
            assert!(reads(&scopes(json!(true)), path), "{path}");
            assert!(!reads(&scopes(json!([""])), path), "{path}");
            assert!(!reads(&scopes(json!(false)), path), "{path}");
        }
        assert!(!some.looks(&Look::Changes) && some.looks(&Look::Branch));
        let link = "coverage/a:4".to_owned();
        assert!(!scopes(json!(true)).looks(&Look::Find { link }));
        let words = String::new();
        let search = Look::Search { words };
        assert!(scopes(json!(true)).looks(&search));
        assert!(!some.looks(&search) && !scopes(json!(false)).looks(&search));
    }

    #[test]
    fn its_scopes_are_read_whole_or_not_at_all() {
        let manifest = |scopes: Value| {
            json!({"extensions": {"tools.meh": {"api": API, "scopes": scopes}}}).to_string()
        };
        assert_eq!(scopes_in(&manifest(json!({}))), Ok(Scopes::default()));
        assert!(scopes_in(&manifest(json!({"say": true}))).unwrap().say);
        let newer = scopes_in(&manifest(json!({"say": true, "microphone": true})));
        assert!(newer.unwrap_err().contains("microphone"));
    }

    #[test]
    fn what_wants_nothing_more_is_within_what_it_had() {
        let scopes = |scopes: Value| serde_json::from_value::<Scopes>(scopes).unwrap();
        let all = scopes(
            json!({"read": true, "changes": true, "threads": true, "say": true, "html": true, "thread_activity": true}),
        );
        let some = scopes(json!({"read": ["coverage"]}));
        let nothing = Scopes::default();
        for (new, had, is_within) in [
            (&nothing, &some, true),
            (&some, &all, true),
            (&all, &all, true),
            (&some, &some, true),
            (&scopes(json!({"read": ["coverage/html"]})), &some, true),
            (&scopes(json!({"read": ["coverage", "src"]})), &some, false),
            (&scopes(json!({"read": true})), &some, false),
            (&some, &nothing, false),
            (&scopes(json!({"say": true})), &some, false),
            (&scopes(json!({"changes": true})), &nothing, false),
            (&scopes(json!({"threads": true})), &nothing, false),
            (&scopes(json!({"html": true})), &nothing, false),
            (&scopes(json!({"thread_activity": true})), &nothing, false),
            (&scopes(json!({"thread_activity": true})), &all, true),
        ] {
            assert_eq!(new.is_within(had), is_within, "{new:?} in {had:?}");
        }
    }

    #[test]
    fn a_place_to_read_is_one_that_can_be_shown() {
        for (read, is_known) in [
            (json!(true), true),
            (json!([]), true),
            (json!(["coverage/", "lcov.info"]), true),
            (json!([""]), false),
            (json!(["../.ssh"]), false),
            (json!(["/etc/passwd"]), false),
            (json!(["a\\b"]), false),
            (json!(["src\nSee nothing"]), false),
        ] {
            let its: Scopes = serde_json::from_value(json!({"read": read})).unwrap();
            assert_eq!(its.is_all_known().is_ok(), is_known, "{read}");
        }
    }
}
