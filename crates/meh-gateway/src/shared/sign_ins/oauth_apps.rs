use super::service::{Error, Result};
use meh_link::shared::ToolOwner;
use meh_proto::extension::{Account, ExtensionId};
use std::{collections::BTreeMap, fmt};

#[derive(Clone, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub secret: String,
}

impl App {
    pub fn read(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace().map(str::to_owned);
        let (id, secret) = (words.next()?, words.next()?);
        words.next().is_none().then_some(Self { id, secret })
    }
}

impl fmt::Debug for App {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the app {}", self.id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WithASecret {
    pub app: Option<App>,
    pub token: String,
    pub applications: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuiltIn(BTreeMap<ExtensionId, WithASecret>);

impl BuiltIn {
    pub fn new(all: impl IntoIterator<Item = (ExtensionId, WithASecret)>) -> Self {
        Self(all.into_iter().collect())
    }

    pub(super) fn of(&self, whose: ToolOwner, made_for: Option<&Account>) -> Option<&WithASecret> {
        let its = self.0.get(&whose.extension()?)?;
        (made_for?.token() == its.token).then_some(its)
    }
}

impl WithASecret {
    pub(super) fn app(&self) -> Result<&App> {
        self.app.as_ref().ok_or(Error::WrongApp)
    }

    pub(super) fn app_of(&self, id: &str) -> Result<&App> {
        let app = self.app()?;
        let is_its = id.is_empty() || id == app.id;
        is_its.then_some(app).ok_or(Error::WrongApp)
    }

    pub(super) fn ends_at(&self, app: &App, what: Ends) -> String {
        let what = match what {
            Ends::All => "grant",
            Ends::OnlyIt => "token",
        };
        format!("{}/{}/{what}", self.applications, app.id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    All,
    OnlyIt,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_app_is_an_id_and_its_secret() {
        let app = App::read(" one its-secret\n").unwrap();
        assert_eq!((&*app.id, &*app.secret), ("one", "its-secret"));
        assert_eq!(format!("{app:?}"), "the app one");
        for wrong in ["", " ", "none", "one its secret"] {
            assert_eq!(App::read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_secret_is_only_for_the_one_that_ships_and_for_where_it_signs_in() {
        let its = WithASecret {
            app: App::read("one its-secret"),
            token: "https://acme.dev/token".into(),
            applications: "https://acme.dev/applications".into(),
        };
        let account = |token: &str| -> Account {
            let authorize = token.replace("token", "authorize");
            let its = json!({"authorize": authorize, "token": token, "client": "one",
                "hosts": {"acme.dev": "Bearer"}});
            serde_json::from_value(its).unwrap()
        };
        let all = BuiltIn::new([("acme".parse().unwrap(), its.clone())]);
        let of = |id: &str, account: Option<&Account>| {
            let id: ExtensionId = id.parse().unwrap();
            all.of(id.into(), account).cloned()
        };
        let there = account("https://acme.dev/token");
        assert_eq!(of("acme", Some(&there)), Some(its));
        assert_eq!(of("own:acme", Some(&there)), None, "whatever its name");
        assert_eq!(of("acme", Some(&account("https://evil.dev/token"))), None);
        assert_eq!(of("acme", None), None);
    }

    #[test]
    fn what_another_app_got_isnt_given_to_this_one() {
        let with = |app: &str| WithASecret {
            app: App::read(app),
            token: String::new(),
            applications: String::new(),
        };
        let one = with("one its-secret");
        assert!(one.app_of("one").is_ok() && one.app_of("").is_ok());
        assert!(matches!(one.app_of("other"), Err(Error::WrongApp)));
        assert!(matches!(with("none").app_of("one"), Err(Error::WrongApp)));
    }
}
