use super::offers::Offer;
use meh_proto::extension::{CODE, Package};

const APP: &str = "MEH_SENTRY_APP";
const BUILT_IN: Option<&str> = option_env!("MEH_SENTRY_APP");

pub fn sentrys_app() -> String {
    read(BUILT_IN.unwrap_or_default())
}

fn read(text: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let is_one = text != "none" && text.chars().all(is_plain);
    if is_one {
        text.to_owned()
    } else {
        String::new()
    }
}

pub(super) fn all(sentrys_app: &str) -> Vec<Offer> {
    let [mut sentry] = packages!["sentry"["mcp.json", "tools.meh/main.ts"]];
    sentry.manifest = sentry.manifest.replace(APP, sentrys_app).into();
    let sentry = Offer::shipped(sentry).expect("a test reads what ships");
    vec![sentry]
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::extensions::Yours;
    use meh_proto::extension::Kept;

    #[test]
    fn its_client_is_filled_in_and_a_build_without_one_still_has_it() {
        let [with, without] = ["c1", ""].map(|app| all(app).remove(0));
        assert_eq!((&*with.id, &*without.id), ("sentry", "sentry"));
        assert_ne!(with.mark, without.mark);
        let account = |offer: &Offer| Kept::without_files(&offer.package).account().unwrap();
        assert_eq!(account(&with).client(), "c1");
        assert!(!account(&without).can_sign_in());
        assert!(account(&without).is_what_was_signed_in_to(&account(&with)));
        with.package.is_all_known().unwrap();
        assert!(with.package.fits());
        let shown = with.shown(Yours::Current);
        assert_eq!((&*shown.name, &*shown.icon), ("Sentry", "sentry"));
        assert!(!with.package.manifest.contains(APP));
    }

    #[test]
    fn a_build_has_a_client_or_says_that_it_has_none() {
        for (text, app) in [
            ("c1-a.b_c", "c1-a.b_c"),
            ("none", ""),
            ("", ""),
            ("a\"b", ""),
        ] {
            assert_eq!(read(text), app, "{text}");
        }
    }
}
