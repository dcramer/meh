use crate::{sign_ins, view::icon};
use meh_client::{
    harness::agent_icon,
    notifications::History,
    todos::{self, Logo, Row},
};
use meh_link::{
    api::{Index, sign_ins::SignInTo, todos::What},
    shared::Whose,
};
use meh_proto::id::DeviceId;
use serde_json::{Value, json};

const IN_THE_BROWSER: &str = "Finish in your browser";
const A_SERVICE: &str = "plug";
const EXTENSIONS: &str = "puzzle";
const WARNING: &str = "triangle-alert";
const KEY: &str = "key-round";

fn mark(index: &Index, row: &Row) -> String {
    match (&row.logo, &row.whats[..]) {
        (Logo::Site(_), [What::SignIn(_)]) => A_SERVICE.to_owned(),
        (logo, _) => drawing(index, logo),
    }
}

pub fn drawing(index: &Index, logo: &Logo) -> String {
    match logo {
        Logo::Agent(harness) => agent_icon(*harness),
        Logo::Extension(icon) => icon.clone(),
        Logo::Site(_) | Logo::Extensions => EXTENSIONS.to_owned(),
        Logo::Device(device) => icon(index, *device).to_owned(),
        Logo::Devices => "server".to_owned(),
        Logo::Key => KEY.to_owned(),
        Logo::Warning => WARNING.to_owned(),
    }
}

fn signs_in_to(row: &Row) -> Option<SignInTo> {
    row.whats.first().and_then(|what| what.sign_in())
}

pub fn view(
    index: &Index,
    own: DeviceId,
    in_browser: Option<Whose>,
    history: Option<&History>,
    now: u64,
) -> Value {
    let rows = todos::rows(index, own).into_iter();
    let rows = rows.filter(|row| history.is_none_or(|all| all.shows(row)));
    let rows = rows.map(|row| {
        let to = signs_in_to(&row);
        let there = in_browser.map(|connector| SignInTo::Connector { connector });
        let is_in_browser = to.is_some() && to == there;
        json!({
            "key": row.key,
            "words": if is_in_browser { IN_THE_BROWSER } else { &row.words },
            "icon": mark(index, &row),
            "is_warning": row.logo == Logo::Warning,
            "sign_in": to.map(sign_ins::id),
            "in_browser": is_in_browser,
            "can_wait": row.can_wait(),
            "proof": history.zip(row.copied_key()).map(|(all, of)| all.copied_key(of, now)),
        })
    });
    rows.collect()
}

pub fn whats(index: &Index, own: DeviceId, key: &str) -> Vec<What> {
    let mut rows = todos::rows(index, own).into_iter();
    rows.find(|row| row.key == key)
        .map(|row| row.whats)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::mock::{Mock, Pacing, Scenario};
    use std::path::Path;

    #[tokio::test]
    async fn a_phone_has_a_button_for_what_it_can_do_and_says_the_rest() {
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        let index = link.index().await.unwrap();
        let own = DeviceId::made_at(9);
        let shown = |what: &str, in_browser| {
            let view = view(&index, own, in_browser, None, 0);
            let rows = view.as_array().unwrap().iter();
            rows.map(|row| row[what].clone()).collect::<Vec<_>>()
        };
        let words = [
            "studio joined",
            "Work Claude is signed out on studio",
            "Linear needs a sign-in",
        ];
        assert_eq!(shown("words", None), words);
        assert_eq!(shown("icon", None)[1..], ["agent-claude", "plug"]);
        let signs_in: Vec<_> = shown("sign_in", None)
            .iter()
            .map(Value::is_string)
            .collect();
        assert_eq!(signs_in, [false, true, true]);
        let to = shown("sign_in", None)[2].clone();
        let Some(SignInTo::Connector { connector }) = sign_ins::named(to.as_str().unwrap()) else {
            panic!("a connector: {to}");
        };
        assert_eq!(shown("words", Some(connector))[2], IN_THE_BROWSER);
        assert_eq!(shown("in_browser", Some(connector)), [false, false, true]);
        assert_eq!(whats(&index, own, "joined").len(), 1);
    }

    #[test]
    fn the_phone_has_every_mark_it_names() {
        let icons = Path::new(env!("CARGO_MANIFEST_DIR"));
        let icons = icons.join("../../ios/Meh/Assets.xcassets/Icons");
        for icon in [A_SERVICE, EXTENSIONS, WARNING, KEY, "server", "key"] {
            let drawing = icons.join(format!("{icon}.imageset/{icon}.svg"));
            assert!(drawing.exists(), "{icon} isn't in the phone's icons");
        }
    }
}
