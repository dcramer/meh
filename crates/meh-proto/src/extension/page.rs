use super::Named;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum PageOf {
    #[default]
    Project,
    Account,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "Said")]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(with = "Said")
)]
pub struct Page {
    pub named: Named,
    pub of: PageOf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "Page"))]
struct Said {
    #[serde(default)]
    name: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    of: PageOf,
}

impl From<Said> for Page {
    fn from(Said { name, icon, of }: Said) -> Self {
        let named = Named { name, icon };
        Self { named, of }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{API, Package, ours_in};
    use serde_json::{Value, json};

    fn with_a_page(page: &Value, account: Value) -> Package {
        let its = json!({"api": API, "name": "Acme", "account": account, "page": page});
        Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
    }

    #[test]
    fn a_page_of_an_account_needs_one_and_no_settings() {
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer"}});
        let page = json!({"name": "Over time", "icon": "box", "of": "account"});
        let its = with_a_page(&page, account.clone());
        assert_eq!(its.can_be_yours(), Ok(()));
        let ours = ours_in(&its.manifest).unwrap();
        assert!(ours.reads_its_account() && ours.settings.is_none() && ours.needs_code());
        let alone = with_a_page(&page, Value::Null).is_all_known().unwrap_err();
        assert!(alone.contains("needs an account"), "{alone}");
        for (page, why) in [
            (json!({"of": "account", "every": 5}), "every"),
            (json!({"of": "device"}), "device"),
        ] {
            let said = with_a_page(&page, account.clone()).is_all_known();
            let said = said.unwrap_err();
            assert!(said.contains(why), "{said}");
        }
        let its = with_a_page(&json!({"name": "Issues"}), account);
        let page = ours_in(&its.manifest).unwrap().page.unwrap();
        assert_eq!((&*page.named.name, page.of), ("Issues", PageOf::Project));
        let why = its.can_be_yours().unwrap_err();
        assert!(why.contains("nothing uses it"), "{why}");
    }
}
