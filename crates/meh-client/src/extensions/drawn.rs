use crate::known::{Knowable, Slot};
use meh_proto::{extension::ExtensionId, ui::View};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LastDrawn {
    pub view: View,
    #[serde(default)]
    pub up: Value,
}

impl Knowable for LastDrawn {
    type Answer = Self;
}

#[derive(Serialize)]
pub struct DrawnFor<'a> {
    pub extension: ExtensionId,
    pub part: &'static str,
    pub mark: &'a str,
    pub sign_in: &'a str,
    pub sends_to: Option<(&'a str, &'a Value)>,
}

impl DrawnFor<'_> {
    pub fn slot(&self) -> Slot<LastDrawn> {
        Slot::named("Drawn", self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cache::Cache, known::Known};
    use serde_json::json;

    #[test]
    fn a_view_is_there_after_a_restart_only_for_whom_it_was_drawn() {
        let cache = Cache::memory();
        let view = View::Text {
            text: "Dana's projects".to_owned(),
        };
        let drawn = LastDrawn {
            view,
            up: Value::Null,
        };
        let place = json!({"project": 42});
        let danas = || DrawnFor {
            extension: "acme".parse().unwrap(),
            part: "settings",
            mark: "1",
            sign_in: "dana",
            sends_to: Some(("acme/shop", &place)),
        };
        Known::on(&cache).keeps(&danas().slot(), drawn.clone(), 1);
        let known = Known::on(&cache);
        let kept = |its: DrawnFor<'_>| known.seen(&its.slot(), true, false).answer;
        assert_eq!(kept(danas()).as_deref(), Some(&drawn));
        for another in [
            DrawnFor {
                sign_in: "robin",
                ..danas()
            },
            DrawnFor {
                mark: "2",
                ..danas()
            },
            DrawnFor {
                part: "page",
                ..danas()
            },
            DrawnFor {
                sends_to: None,
                ..danas()
            },
        ] {
            assert_eq!(kept(another), None);
        }
    }
}
