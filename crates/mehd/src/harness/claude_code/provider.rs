use crate::{processes::Environment, runner::SignInSpec};
use meh_link::api::agents::EVERY_DEVICE_TAKES;
use std::{cmp::Reverse, collections::BTreeSet};

pub const KEY: &str = "ANTHROPIC_AUTH_TOKEN";
const ADDRESS: &str = "ANTHROPIC_BASE_URL";
const HEADERS: &str = "ANTHROPIC_CUSTOM_HEADERS";
const SMALLEST_FIRST: [&str; 4] = ["haiku", "sonnet", "opus", "fable"];

pub fn variables(sign_in: &SignInSpec, picked: Option<&str>) -> Option<Environment> {
    let its = sign_in.provider.as_ref()?;
    let newest = SMALLEST_FIRST.map(|family| (family, newest_of(family, &its.models)));
    let smallest = newest.iter().find_map(|(_, model)| *model);
    let picked = picked.filter(|id| !id.trim().is_empty() && *id != EVERY_DEVICE_TAKES);
    let otherwise = picked.or(smallest);
    let models = newest.into_iter().filter_map(|(family, model)| {
        let name = format!("ANTHROPIC_DEFAULT_{}_MODEL", family.to_uppercase());
        Some((name, model.or(otherwise)?.to_owned()))
    });
    let way = [(ADDRESS, &its.api), (KEY, &its.key)];
    let way = way.map(|(name, value)| (name.to_owned(), value.clone()));
    let headers = its.headers.iter();
    let headers: Vec<_> = headers.map(|(name, is)| format!("{name}: {is}")).collect();
    let headers = (!headers.is_empty()).then(|| (HEADERS.to_owned(), headers.join("\n")));
    Some(way.into_iter().chain(models).chain(headers).collect())
}

fn newest_of<'a>(family: &str, turned_on: &'a BTreeSet<String>) -> Option<&'a str> {
    let is_one = |id: &&String| id.split(['-', '/']).any(|part| part == family);
    let its = turned_on.iter().filter(is_one).map(String::as_str);
    its.max_by_key(|id| (version_in(id), Reverse(id.len())))
}

fn version_in(id: &str) -> Vec<u32> {
    let numbers = id.split(|c: char| !c.is_ascii_digit());
    let short = numbers.filter(|number| (1..=3).contains(&number.len()));
    short.filter_map(|number| number.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::ProviderSpec;

    fn with(models: &[&str], picked: Option<&str>) -> Environment {
        let sign_in = SignInSpec {
            provider: Some(ProviderSpec {
                api: "https://models.acme.dev/api".to_owned(),
                key: "the-key".to_owned(),
                models: models.iter().map(|id| (*id).to_owned()).collect(),
                ..ProviderSpec::default()
            }),
            ..SignInSpec::default()
        };
        variables(&sign_in, picked).unwrap()
    }

    #[test]
    fn claude_code_only_gets_models_that_are_on_also_for_what_it_does_beside_the_thread() {
        let opus = "anthropic/claude-opus-5.6";
        let on = [
            opus,
            "anthropic/claude-opus-5.6-fast",
            "anthropic/claude-opus-5.10",
            "anthropic/claude-haiku-5.5",
            "anthropic/claude-3.7-sonnet",
        ];
        let its = with(&on, Some(opus));
        assert_eq!(its["ANTHROPIC_DEFAULT_OPUS_MODEL"], on[2]);
        assert_eq!(its["ANTHROPIC_DEFAULT_HAIKU_MODEL"], on[3]);
        assert_eq!(its["ANTHROPIC_DEFAULT_SONNET_MODEL"], on[4]);
        assert_eq!(its["ANTHROPIC_DEFAULT_FABLE_MODEL"], opus, "none is on");
        assert_eq!(its[ADDRESS], "https://models.acme.dev/api");
        assert_eq!(its[KEY], "the-key");
        for none in [None, Some(""), Some("default")] {
            assert_eq!(with(&on[..2], none)["ANTHROPIC_DEFAULT_HAIKU_MODEL"], opus);
            assert_eq!(with(&[], none).len(), 2);
        }
        assert_eq!(variables(&SignInSpec::default(), None), None);
    }

    #[test]
    fn a_provider_that_wants_a_session_is_told_one() {
        let provider = ProviderSpec {
            headers: [("x-acme-session".to_owned(), "a1".to_owned())].into(),
            ..ProviderSpec::default()
        };
        let sign_in = SignInSpec {
            provider: Some(provider),
            ..SignInSpec::default()
        };
        assert_eq!(
            variables(&sign_in, None).unwrap()[HEADERS],
            "x-acme-session: a1"
        );
        assert!(!with(&[], None).contains_key(HEADERS));
    }
}
