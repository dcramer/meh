use super::*;
use crate::api::{
    connectors::{AddConnector, AddFrom, GetOffers},
    endpoint::{Endpoint, read, write},
};
use crate::shared::ProjectScope;
use meh_proto::id::ConnectorId;

fn work() -> LegacyScope {
    LegacyScope::Group("Work".to_owned())
}

fn only_web() -> LegacyScope {
    LegacyScope::Project(ProjectId::made_at(1))
}

#[test]
fn an_older_gateway_cant_take_one_for_a_project_as_one_for_every_project() {
    #[derive(Deserialize)]
    struct Older {
        #[serde(default)]
        group: Option<String>,
    }
    let asked = |used_in: ProjectScope| {
        let asked = AddConnector {
            connector: ConnectorId::made_at(1),
            from: AddFrom::Typed {
                words: "notes".to_owned(),
            },
            used_in,
            key: None,
            agreed: false,
        };
        let body = write(&asked).unwrap().body.unwrap();
        assert_eq!(read::<AddConnector>(&[], "", &body).unwrap(), asked);
        serde_json::from_slice::<Older>(&body).map(|it| it.group)
    };
    assert_eq!(asked(LegacyScope::Every.into()).unwrap(), None);
    assert_eq!(asked(work().into()).unwrap().as_deref(), Some("Work"));
    assert!(asked(only_web().into()).is_err());
    let mut two = ProjectScope::from(only_web());
    two.turn_group("Work", true);
    assert!(asked(two).is_err());
}

#[test]
fn what_could_be_added_is_asked_for_whoever_would_get_it() {
    let mut several = ProjectScope::from(only_web());
    several.turn_group("Work & more", true);
    let one = [LegacyScope::Every, work(), only_web()].map(ProjectScope::from);
    for used_in in one.into_iter().chain([several]) {
        let asked = GetOffers {
            look: true,
            used_in,
        };
        let path = write(&asked).unwrap().path;
        let query = path.strip_prefix(GetOffers::PATH).unwrap();
        let query = query.trim_start_matches('?');
        assert_eq!(read::<GetOffers>(&[], query, &[]).unwrap(), asked, "{path}");
    }
    let by_an_older_app = read::<GetOffers>(&[], "", &[]).unwrap();
    assert_eq!(by_an_older_app, GetOffers::default());
}

#[test]
fn an_older_gateways_offer_is_still_for_its_group() {
    let read = |its: serde_json::Value| {
        let offer: crate::api::connectors::Offer = serde_json::from_value(its).unwrap();
        offer.is_for
    };
    let work = LegacyScope::Group("Work".into());
    assert_eq!(read(serde_json::json!({"group": "Work"})), Some(work));
    assert_eq!(read(serde_json::json!({"group": null})), None);
}
