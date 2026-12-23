use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageOf {
    #[default]
    Project,
    Account,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Page {
    pub name: String,
    pub icon: String,
    pub of: PageOf,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{Kept, Package, ours_in};
    use serde_json::{Value, json};

    fn with_a_page_of_its_account(also: Value) -> Package {
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer"}});
        let page = json!({"name": "Over time", "icon": "box", "of": "account"});
        let mut its = json!({"api": 3, "name": "Acme", "account": account, "page": page});
        let also = also.as_object().unwrap().clone();
        its.as_object_mut().unwrap().extend(also);
        Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
    }

    #[test]
    fn a_page_of_an_account_needs_one_and_no_settings() {
        let its = with_a_page_of_its_account(json!({}));
        assert_eq!(its.can_be_yours(), Ok(()));
        let ours = ours_in(&its.manifest).unwrap();
        assert!(ours.reads_its_account() && !ours.settings && ours.needs_code());
        for (also, why) in [
            (json!({"account": null}), "needs an account"),
            (json!({"api": 2}), r#""api": 3"#),
            (json!({"page": {"of": "account", "every": 5}}), "every"),
            (json!({"page": {"of": "device"}}), "device"),
        ] {
            let said = with_a_page_of_its_account(also).is_all_known().unwrap_err();
            assert!(said.contains(why), "{said}");
        }
        let of_a_project = json!({"page": {"name": "Issues"}});
        let its = with_a_page_of_its_account(of_a_project);
        let page = ours_in(&its.manifest).unwrap().page.unwrap();
        assert_eq!((&*page.name, page.of), ("Issues", PageOf::Project));
        let why = its.can_be_yours().unwrap_err();
        assert!(why.contains("nothing uses it"), "{why}");
    }

    #[test]
    fn an_older_meh_gets_no_page_of_an_account_but_every_other_one() {
        let older = |also: Value| {
            let its = with_a_page_of_its_account(also);
            let kept = Kept::without_files(&its).with_files_of(&its);
            kept.as_known_to(2)
        };
        assert_eq!(older(json!({})), None, "nothing is left of it");
        let kept = older(json!({"settings": true})).unwrap();
        assert!(kept.has_settings() && ours_in(&kept.manifest).unwrap().page.is_none());
        let kept = older(json!({"settings": true, "page": {"name": "Issues"}}));
        assert!(ours_in(&kept.unwrap().manifest).unwrap().page.is_some());
    }
}
