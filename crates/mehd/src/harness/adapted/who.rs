use super::protocol::{SignedIn, Who};
use crate::runner::{AdapterSpec, SignInSpec};
use meh_proto::profile::Account;

const LONGEST: usize = 320;

fn is_plain(text: &str) -> bool {
    let is_fine = (1..=LONGEST).contains(&text.trim().len());
    is_fine && !text.contains(char::is_control)
}

fn is_all_plain(its: &SignedIn) -> bool {
    let organization = its.organization.iter();
    let names = organization.flat_map(|its| {
        let name = Some(&its.name).filter(|name| !name.is_empty());
        [Some(&its.id), name]
    });
    let mut said = its.email.iter().chain(&its.plan).chain(names.flatten());
    said.all(|its| is_plain(its))
}

pub fn read(
    said: Option<Who>,
    by: &AdapterSpec,
    as_it_is: bool,
) -> Result<Option<Account>, String> {
    let odd = |why: &str| Err(format!("{}'s adapter {why}", by.name));
    match said {
        None => Ok(None),
        Some(Who::SetUpWith(way)) if as_it_is => match by.ways.contains(&way) {
            true => Ok(Some(Account::OnDevice { way })),
            false => odd("named a way to pay that its extension doesn't know"),
        },
        Some(Who::SignedIn(its)) if !as_it_is => {
            if !is_all_plain(&its) {
                return odd("said something odd about who's signed in");
            }
            let is_nameless = its.email.is_none() && its.organization.is_none();
            if is_nameless && !by.one_a_device && !by.in_a_sandbox {
                return odd("didn't say who's signed in");
            }
            Ok(Some(Account::Subscription {
                email: its.email,
                plan: its.plan,
                organization: its.organization,
            }))
        }
        Some(_) => odd("answered for another way to sign in"),
    }
}

pub fn is_who_pays(sign_in: &SignInSpec, found: Option<&Account>) -> bool {
    let Some(expected) = &sign_in.who else {
        return true;
    };
    let lacks_one = expected.organization().is_some();
    found.is_some_and(|found| expected.is(found) && !(lacks_one && found.organization().is_none()))
}

pub fn may_be_who_pays(sign_in: &SignInSpec, found: Option<&Account>) -> bool {
    let (Some(expected), Some(found)) = (&sign_in.who, found) else {
        return found.is_some();
    };
    let cant_tell = matches!(
        found,
        Account::Subscription {
            email: None,
            organization: None,
            ..
        }
    );
    cant_tell || expected.is_exactly(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::profile::Organization;
    use serde_json::{Value, json};

    fn adapter(one_a_device: bool) -> AdapterSpec {
        AdapterSpec {
            name: "Acme".to_owned(),
            one_a_device,
            ways: ["ACME_TOKEN".to_owned()].into(),
            ..AdapterSpec::default()
        }
    }

    fn said(who: Value) -> Option<Who> {
        serde_json::from_value(who).unwrap()
    }

    #[test]
    fn an_account_needs_something_to_tell_it_apart() {
        let read = |who, one| read(said(who), &adapter(one), false);
        let nameless = json!({"signed_in": {"plan": "Pro"}});
        assert!(read(nameless.clone(), false).is_err());
        assert!(read(nameless, true).unwrap().is_some());
        let company = json!({"signed_in": {"organization": {"id": "o1", "name": "Acme"}}});
        assert!(read(company, false).unwrap().is_some());
        let nameless = json!({"signed_in": {"organization": {"id": "o1"}}});
        assert!(read(nameless, false).unwrap().is_some());
        let without_an_id = json!({"signed_in": {"organization": {"id": "", "name": "Acme"}}});
        assert!(read(without_an_id, false).is_err());
        assert_eq!(read(Value::Null, false), Ok(None));
        for odd in ["", " ", "a\nb", &"a".repeat(400)] {
            assert!(
                read(json!({"signed_in": {"email": odd}}), false).is_err(),
                "{odd:?}"
            );
        }
    }

    #[test]
    fn it_answers_for_the_way_it_was_asked_about() {
        let way = |way: &str| said(json!({"set_up_with": way}));
        let known = read(way("ACME_TOKEN"), &adapter(false), true);
        assert_eq!(known, Ok(Some(Account::on_device("ACME_TOKEN"))));
        assert!(read(way("OTHER"), &adapter(false), true).is_err());
        assert!(read(way("ACME_TOKEN"), &adapter(false), false).is_err());
        let person = said(json!({"signed_in": {"email": "dana@acme.dev"}}));
        assert!(read(person, &adapter(false), true).is_err());
    }

    #[test]
    fn only_the_profiles_own_account_pays() {
        let account = |email: &str, id: Option<&str>| Account::Subscription {
            email: Some(email.to_owned()),
            plan: None,
            organization: id.map(|id| Organization {
                id: id.to_owned(),
                name: String::new(),
            }),
        };
        let pays = |expected: Account, found: Option<Account>| {
            let sign_in = SignInSpec {
                who: Some(expected),
                ..SignInSpec::default()
            };
            is_who_pays(&sign_in, found.as_ref())
        };
        let (dana, at_acme) = (
            account("dana@acme.dev", None),
            account("dana@acme.dev", Some("a")),
        );
        assert!(pays(dana.clone(), Some(dana.clone())));
        assert!(pays(dana.clone(), Some(at_acme.clone())));
        assert!(
            !pays(at_acme.clone(), Some(dana)),
            "which plan pays isn't known"
        );
        assert!(!pays(
            at_acme.clone(),
            Some(account("dana@acme.dev", Some("b")))
        ));
        assert!(!pays(
            at_acme.clone(),
            Some(account("sam@acme.dev", Some("a")))
        ));
        assert!(!pays(at_acme, None));
        let (one, other) = (Account::on_device("a"), Account::on_device("b"));
        assert!(!pays(one, Some(other)));
        assert!(is_who_pays(&SignInSpec::default(), None));
    }

    #[test]
    fn a_sign_in_for_sandboxes_is_of_the_same_company_or_none() {
        let of = |company: Option<&str>| Account::Subscription {
            email: Some("dana@acme.dev".to_owned()),
            plan: None,
            organization: company.map(|id| Organization {
                id: id.to_owned(),
                name: String::new(),
            }),
        };
        assert!(of(None).is_exactly(&of(None)));
        assert!(of(Some("o1")).is_exactly(&of(Some("o1"))));
        for (expected, found) in [
            (None, Some("o1")),
            (Some("o1"), None),
            (Some("o1"), Some("o2")),
        ] {
            assert!(
                !of(expected).is_exactly(&of(found)),
                "{expected:?} {found:?}"
            );
        }
    }

    #[test]
    fn in_a_sandbox_what_it_says_may_not_be_somebody_else() {
        let its = |who: Value| {
            let by = AdapterSpec {
                in_a_sandbox: true,
                ..adapter(false)
            };
            read(said(who), &by, false).unwrap()
        };
        let expected = its(json!({"signed_in": {"email": "dana@acme.dev",
            "organization": {"id": "o1"}}}));
        let sign_in = SignInSpec {
            who: expected.clone(),
            ..SignInSpec::default()
        };
        let may_pay = |who: Value| may_be_who_pays(&sign_in, its(who).as_ref());
        for fine in [
            json!({"signed_in": {}}),
            json!({"signed_in": {"plan": "Pro"}}),
            json!({"signed_in": {"email": "Dana@acme.dev", "organization": {"id": "o1"}}}),
        ] {
            assert!(may_pay(fine.clone()), "{fine}");
        }
        for odd in [
            Value::Null,
            json!({"signed_in": {"email": "sam@acme.dev"}}),
            json!({"signed_in": {"email": "dana@acme.dev"}}),
            json!({"signed_in": {"organization": {"id": "o1"}}}),
            json!({"signed_in": {"email": "dana@acme.dev", "organization": {"id": "o2"}}}),
        ] {
            assert!(!may_pay(odd.clone()), "{odd}");
        }
    }
}
