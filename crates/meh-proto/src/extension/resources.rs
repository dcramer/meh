use serde::Deserialize;
use std::collections::BTreeMap;

pub const MAX_RESOURCES: usize = 4;
const LONGEST_NAME: usize = 32;
pub const LONGEST_URI: usize = 200;
const REPOSITORY: &str = "{repository}";

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Resources(BTreeMap<String, String>);

impl Resources {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub fn is_valid_repository(repository: &str) -> bool {
        repository
            .split_once('/')
            .is_some_and(|(owner, name)| is_a_segment(owner) && is_a_segment(name))
    }

    pub fn for_repository(&self, repository: &str) -> Option<BTreeMap<String, String>> {
        let filled = |(id, uri): (&String, &String)| {
            let uri = uri.replacen(REPOSITORY, repository, 1);
            (id.clone(), uri)
        };
        Self::is_valid_repository(repository).then(|| self.0.iter().map(filled).collect())
    }

    pub(super) fn is_all_known(&self) -> Result<(), String> {
        if self.0.len() > MAX_RESOURCES {
            return Err(format!(
                "resources can have at most {MAX_RESOURCES} entries"
            ));
        }
        for (id, uri) in &self.0 {
            if !is_an_id(id) {
                return Err(format!(
                    "resources: {id} isn't a name of small letters, digits and _"
                ));
            }
            check_uri(uri).map_err(|why| format!("resources.{id} {why}"))?;
        }
        Ok(())
    }
}

fn is_an_id(id: &str) -> bool {
    id.len() <= LONGEST_NAME
        && id.starts_with(|first: char| first.is_ascii_lowercase())
        && id
            .chars()
            .all(|it| it.is_ascii_lowercase() || it.is_ascii_digit() || it == '_')
}

fn is_a_segment(its: &str) -> bool {
    !its.is_empty()
        && !its.chars().all(|it| it == '.')
        && its
            .chars()
            .all(|it| it.is_ascii_alphanumeric() || matches!(it, '-' | '_' | '.'))
}

fn check_uri(uri: &str) -> Result<(), String> {
    if uri.len() > LONGEST_URI || !uri.chars().all(|it| it.is_ascii_graphic()) {
        return Err(format!(
            "has to be at most {LONGEST_URI} letters, without spaces"
        ));
    }
    let (scheme, rest) = uri.split_once("://").unwrap_or_default();
    let is_a_scheme = scheme.starts_with(|first: char| first.is_ascii_lowercase())
        && scheme
            .chars()
            .all(|it| it.is_ascii_lowercase() || it.is_ascii_digit() || matches!(it, '+' | '-'));
    let without = rest.replacen(REPOSITORY, "", 1);
    if !is_a_scheme || without == rest || without.contains(['{', '}']) {
        return Err(format!(
            "has to be a URI with {REPOSITORY} in it once, such as acme://board/{REPOSITORY}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::extension::{API, Package, ours_in};
    use serde_json::{Value, json};

    fn package(resources: Value) -> Package {
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer"}});
        let ours = json!({"api": API, "name": "Toy", "icon": "box", "panel": {},
            "account": account, "resources": resources});
        Package::new(json!({"extensions": {"tools.meh": ours}}).to_string(), "")
    }

    #[test]
    fn a_resource_is_a_uri_with_the_repository_in_it_once() {
        for (uri, is_fine) in [
            ("acme://board/{repository}", true),
            ("acme://{repository}/board?short=1", true),
            ("acme://board", false),
            ("acme://{repository}/{repository}", false),
            ("acme://board/{repository}/{thread}", false),
            ("board/{repository}", false),
            ("acme://a board/{repository}", false),
        ] {
            let its = package(json!({"board": uri})).is_all_known();
            assert_eq!(its.is_ok(), is_fine, "{uri}: {its:?}");
        }
        for odd in ["Board", "", "a-board", "1"] {
            let its = package(json!({odd: "acme://board/{repository}"}));
            assert!(its.is_all_known().is_err(), "{odd}");
        }
        let many = (0..5).map(|at| (format!("r{at}"), json!("acme://{repository}")));
        assert!(
            package(Value::Object(many.collect()))
                .is_all_known()
                .is_err()
        );
    }

    #[test]
    fn only_a_plain_repository_is_put_in() {
        let its = package(json!({"board": "acme://board/{repository}"}));
        let resources = ours_in(&its.manifest).unwrap().resources;
        let filled = resources.for_repository("acme/rocket.js").unwrap();
        assert_eq!(filled["board"], "acme://board/acme/rocket.js");
        for odd in [
            "acme",
            "acme/a/b",
            "acme/..",
            "acme/a?b",
            "acme/{repository}",
            "/a",
            "acme/",
        ] {
            assert_eq!(resources.for_repository(odd), None, "{odd}");
        }
    }

    #[test]
    fn resources_need_a_panel_and_an_account() {
        let its = package(json!({"board": "acme://board/{repository}"}));
        for part in ["panel", "account"] {
            let mut manifest: Value = serde_json::from_str(&its.manifest).unwrap();
            let ours = manifest["extensions"]["tools.meh"].as_object_mut().unwrap();
            ours.remove(part);
            let why = Package::new(manifest.to_string(), "").is_all_known();
            assert!(
                why.unwrap_err().contains("a panel and an account"),
                "{part}"
            );
        }
    }
}
