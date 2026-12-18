use meh_client::skills::{Menu, given};
use meh_link::api::Index;
use meh_proto::{id::ProjectId, skills::being_named};
use serde_json::{Value, json};

pub fn read(index: &Index, project: ProjectId, text: &str, cursor: usize) -> Value {
    let Some((place, _)) = being_named(text, cursor) else {
        return Value::Null;
    };
    let menu = Menu::of_given(text, cursor, &given(index, project));
    let choices = menu.iter().flat_map(|menu| {
        menu.choices.iter().map(|choice| {
            json!({
                "name": choice.name,
                "about": choice.about,
                "from": choice.from,
                "written": choice.written,
                "is_typed": menu.is_typed(choice),
            })
        })
    });
    let choices: Vec<_> = choices.collect();
    json!({
        "start": place.start,
        "end": place.end,
        "choices": choices,
        "likely": menu.as_ref().and_then(Menu::likely),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{KnownSkill, KnownSkills},
        shared::{Op, Project},
    };
    use meh_proto::skills::Picked;

    fn index() -> (Index, ProjectId) {
        let (mut index, project) = (Index::default(), ProjectId::made_at(1));
        index.state.projects.insert(project, Project::default());
        let on = ["ship", "ship-it"].map(str::to_owned);
        index.state.apply(Op::Skills {
            repository: "acme/skills".into(),
            picked: Some(Picked::Only(on.into())),
        });
        let skill = |name: &str| KnownSkill {
            name: name.into(),
            about: format!("What {name} is for."),
        };
        let known = KnownSkills {
            skills: ["ship", "ship-it", "shelved"].map(skill).into(),
            ..KnownSkills::default()
        };
        index.skills.insert("acme/skills".into(), known);
        (index, project)
    }

    fn names(menu: &Value) -> Vec<&str> {
        let choices = menu["choices"].as_array().expect("choices");
        let names = choices.iter().map(|choice| choice["name"].as_str());
        names.map(|name| name.expect("a name")).collect()
    }

    #[test]
    fn a_name_you_type_offers_what_you_picked_in_meh_and_where_it_goes() {
        let (index, project) = index();
        let menu = read(&index, project, "Then $ship-", 11);
        let choice = json!({
            "name": "ship-it", "about": "What ship-it is for.", "from": "acme-skills",
            "written": "$acme-skills:ship-it ", "is_typed": false,
        });
        assert_eq!(
            menu,
            json!({"start": 5, "end": 11, "choices": [choice], "likely": 0})
        );
        let menu = read(&index, project, "/sh", 3);
        assert_eq!(names(&menu), ["ship", "ship-it"], "one is switched off");
        let menu = read(&index, project, "/ship", 5);
        let typed = [0, 1].map(|at| menu["choices"][at]["is_typed"].clone());
        assert_eq!(typed, [json!(true), json!(false)]);
    }

    #[test]
    fn places_count_bytes_so_they_hold_after_any_letter() {
        let (index, project) = index();
        let text = "Ça va 🙂 /ship-";
        let menu = read(&index, project, text, text.len());
        assert_eq!((&menu["start"], &menu["end"]), (&json!(12), &json!(18)));
        assert_eq!(read(&index, project, text, 1), Value::Null, "inside Ç");
        assert_eq!(read(&index, project, text, 99), Value::Null);
    }

    #[test]
    fn enter_picks_only_what_starts_with_what_you_typed() {
        let (index, project) = index();
        let likely = |text: &str| read(&index, project, text, text.len())["likely"].clone();
        for text in ["$", "/shi", "/Ship-", "use $acme-sk"] {
            assert_eq!(likely(text), json!(0), "{text}");
        }
        let menu = read(&index, project, "Add a route for /it", 19);
        assert_eq!(names(&menu), ["ship-it"]);
        assert_eq!(menu["likely"], Value::Null);
    }

    #[test]
    fn a_name_nothing_matches_is_still_being_typed() {
        let (index, project) = index();
        let menu = read(&index, project, "/nope", 5);
        let nothing = json!({"start": 0, "end": 5, "choices": [], "likely": null});
        assert_eq!(menu, nothing);
        assert_eq!(read(&index, project, "/ship it", 8), Value::Null);
        let elsewhere = read(&index, ProjectId::made_at(2), "/", 1);
        assert_eq!(names(&elsewhere), [""; 0]);
    }
}
