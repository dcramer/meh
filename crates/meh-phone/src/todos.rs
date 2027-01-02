use crate::{sign_ins, thread_info::device_icon as icon};
use meh_client::{
    harness::agent_icon,
    icons,
    notifications::{self, History},
    todos::{self, Logo, Row},
};
use meh_link::{
    api::{Index, sign_ins::SignInTo, todos::What},
    shared::ToolOwner,
};
use meh_phone_api::{Proof, ProofLine, ProofMark, Todo};
use meh_proto::id::DeviceId;

const IN_THE_BROWSER: &str = "Finish in your browser";

pub fn drawing(index: &Index, logo: &Logo) -> String {
    match logo {
        Logo::Agent(harness) => agent_icon(*harness),
        Logo::Extension(icon) => icon.clone(),
        Logo::Site(_) => icons::CONNECTOR.to_owned(),
        Logo::Extensions => icons::EXTENSIONS.to_owned(),
        Logo::Device(device) => icon(index, *device).to_owned(),
        Logo::Devices => icons::DEVICE.to_owned(),
        Logo::Key => icons::SIGN_IN.to_owned(),
        Logo::Warning => icons::WARNING.to_owned(),
    }
}

fn signs_in_to(row: &Row) -> Option<SignInTo> {
    row.whats.first().and_then(|what| what.sign_in())
}

pub fn view(
    index: &Index,
    own: DeviceId,
    manages: bool,
    in_browser: Option<ToolOwner>,
    history: Option<&History>,
    now: u64,
) -> Vec<Todo> {
    let rows = todos::rows(index, own).into_iter();
    let rows = rows.filter(|row| history.is_none_or(|all| all.shows(row)));
    let rows = rows.map(|row| {
        let to = signs_in_to(&row);
        let there = in_browser.map(|connector| SignInTo::Connector { connector });
        let is_in_browser = to.is_some() && to == there;
        let actions = match row.whats.as_slice() {
            [What::Device { device, about }] => {
                crate::devices::question_actions(index, own, *device, *about)
            }
            _ => vec![],
        };
        let can_answer_in_settings = actions.is_empty()
            && !row.whats.is_empty()
            && row.whats.iter().all(|what| {
                matches!(
                    what,
                    What::Device {
                        about: meh_link::trust_alert::TrustAlert::Joined
                            | meh_link::trust_alert::TrustAlert::CopiedKey,
                        ..
                    }
                )
            })
            && index.may_answer.contains(&own);
        let copied_key = history.zip(row.copied_key());
        let proof = copied_key.map(|(all, of)| all.copied_key(of, now));
        Todo {
            icon: drawing(index, &row.logo),
            is_warning: row.logo == Logo::Warning,
            sign_in: to.filter(|_| manages).map(sign_ins::id),
            in_browser: is_in_browser,
            can_wait: row.can_wait(),
            actions,
            open_devices: can_answer_in_settings,
            proof: proof_rows(proof.unwrap_or_default()),
            key: row.key,
            words: match is_in_browser {
                true => IN_THE_BROWSER.to_owned(),
                false => row.words,
            },
        }
    });
    rows.collect()
}

pub fn proof_rows(all: Vec<notifications::Proof>) -> Vec<Proof> {
    let rows = all.into_iter().map(|its| Proof {
        name: its.name,
        word: its.word,
        text: its.text.into_iter().map(proof_line).collect(),
    });
    rows.collect()
}

fn proof_line(line: notifications::Text) -> ProofLine {
    ProofLine {
        mark: match line.mark {
            notifications::Mark::Added => ProofMark::Added,
            notifications::Mark::Removed => ProofMark::Removed,
            notifications::Mark::Same => ProofMark::Same,
        },
        text: line.text,
    }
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
    use meh_client_mock::{Mock, Pacing, Scenario};
    use serde_json::{Value, json};

    #[tokio::test]
    async fn a_phone_has_a_button_for_what_it_can_do_and_says_the_rest() {
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        let index = link.index().await.unwrap();
        let own = DeviceId::made_at(9);
        let shown = |what: &str, in_browser| {
            let view = json!(view(&index, own, true, in_browser, None, 0));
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
        let to_read = view(&index, own, false, None, None, 0);
        assert_eq!(to_read.len(), words.len());
        assert!(to_read.iter().all(|row| row.sign_in.is_none()));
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
        for icon in [
            icons::CONNECTOR,
            icons::EXTENSIONS,
            icons::WARNING,
            icons::SIGN_IN,
            icons::DEVICE,
            "key",
        ] {
            crate::tests::assert_drawing(icon);
        }
    }
}
