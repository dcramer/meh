use meh_client::{
    connectors::ToReview,
    skills::{Menu, Offers},
};
use meh_link::api::{Index, WantSkills, Whose, connector_skills::SkillToReview};
use meh_proto::skills::being_named;
use serde_json::{Value, json};
use std::ops::Range;

pub fn read(
    offers: &mut Offers,
    index: &Index,
    of: Option<Whose>,
    text: &str,
    cursor: usize,
    as_of: u64,
) -> (Value, Option<WantSkills>) {
    let named = being_named(text, cursor).zip(of);
    let naming = named
        .as_ref()
        .map(|((place, _), of)| (of.clone(), place.start));
    let want = offers.follow(naming, as_of);
    let menu = named.map(|((place, _), of)| {
        let menu = offers.menu(&of, text, cursor);
        shown(index, place, menu.as_ref())
    });
    (menu.unwrap_or_default(), want)
}

pub fn review(of: &ToReview, is: &SkillToReview) -> Value {
    let files = ToReview::files(&is.files).into_iter();
    let files = files.map(|(path, since)| json!({"path": path, "since": since}));
    json!({
        "title": of.title(),
        "about": of.about(),
        "sum": is.sum,
        "sheet": is.sheet.trim_end(),
        "files": files.collect::<Vec<_>>(),
    })
}

fn shown(index: &Index, place: Range<usize>, menu: Option<&Menu>) -> Value {
    let choices = menu.iter().flat_map(|menu| {
        menu.choices.iter().map(|choice| {
            json!({
                "name": choice.name,
                "about": choice.about,
                "from": choice.from,
                "written": choice.written,
                "is_typed": choice.is_typed,
                "review": choice.off.as_ref().map(|off| ToReview::of(index, off)),
            })
        })
    });
    let choices: Vec<_> = choices.collect();
    json!({
        "start": place.start,
        "end": place.end,
        "choices": choices,
        "likely": menu.and_then(Menu::likely),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::SkillsThere;
    use meh_proto::{
        id::{ConnectorId, ThreadId},
        skills::Skill,
    };

    fn whose() -> Whose {
        let thread = ThreadId::made_at(1);
        Whose::Thread { thread }
    }

    fn offers(of: &Whose) -> Offers {
        let mut offers = Offers::default();
        let asked = offers.follow(Some((of.clone(), 0)), 0).expect("a question");
        let skill = |name: &str| Skill {
            name: format!("acme-skills:{name}"),
            about: format!("What {name} is for."),
            ..Skill::default()
        };
        let there = SkillsThere {
            off: vec![],
            skills: ["ship", "ship-it"].map(skill).into(),
            ..SkillsThere::default()
        };
        offers.hear(asked, there);
        offers
    }

    fn read_at(text: &str, cursor: usize) -> Value {
        let of = whose();
        read(
            &mut offers(&of),
            &Index::default(),
            Some(of),
            text,
            cursor,
            0,
        )
        .0
    }

    fn names(menu: &Value) -> Vec<&str> {
        let choices = menu["choices"].as_array().expect("choices");
        let names = choices.iter().map(|choice| choice["name"].as_str());
        names.map(|name| name.expect("a name")).collect()
    }

    #[test]
    fn a_name_you_type_offers_skills_and_says_where_theyre_written() {
        let menu = read_at("Then $ship-", 11);
        let choice = json!({
            "name": "acme-skills:ship-it", "about": "What ship-it is for.", "from": "acme-skills:",
            "written": "$acme-skills:ship-it ", "is_typed": false, "review": null,
        });
        assert_eq!(
            menu,
            json!({"start": 5, "end": 11, "choices": [choice], "likely": 0})
        );
        let menu = read_at("/sh", 3);
        assert_eq!(names(&menu), ["acme-skills:ship", "acme-skills:ship-it"]);
        let menu = read_at("/ship", 5);
        let typed = [0, 1].map(|at| menu["choices"][at]["is_typed"].clone());
        assert_eq!(typed, [json!(true), json!(false)]);
    }

    #[test]
    fn one_thats_off_comes_with_what_to_review_first() {
        let (of, mut offers) = (whose(), Offers::default());
        let asked = offers.follow(Some((of.clone(), 0)), 0).expect("a question");
        let connector = ConnectorId::made_at(1);
        let there = json!({"skills": [], "is_all": true, "off": [{
            "connector": connector, "uri": "skill://triage/SKILL.md",
            "name": "tickets:triage", "has_changed": true,
        }]});
        offers.hear(asked, serde_json::from_value(there).expect("skills"));
        let (menu, _) = read(&mut offers, &Index::default(), Some(of), "$", 1, 0);
        let off = &menu["choices"][0];
        assert_eq!(off["written"], "$tickets:triage ");
        assert_eq!(off["review"]["has_changed"], true);
        let of: ToReview = serde_json::from_value(off["review"].clone()).expect("a skill");
        let is = json!({"sum": "a", "sheet": "Sort it.\n", "files": [
            {"path": "SKILL.md"}, {"path": "a.sh", "since_last_time": "new"},
        ]});
        let is = serde_json::from_value(is).expect("what's in it");
        assert_eq!(
            review(&of, &is),
            json!({
                "title": "Turn on triage again?",
                "about": "It's from tickets. Agents do what it says, and run what's in it, without asking.",
                "sum": "a", "sheet": "Sort it.",
                "files": [{"path": "SKILL.md", "since": null}, {"path": "a.sh", "since": "New"}],
            })
        );
    }

    #[test]
    fn places_count_bytes_so_they_hold_after_any_letter() {
        let text = "Ça va 🙂 /ship-";
        let menu = read_at(text, text.len());
        assert_eq!((&menu["start"], &menu["end"]), (&json!(12), &json!(18)));
        assert_eq!(read_at(text, 1), Value::Null, "inside Ç");
        assert_eq!(read_at(text, 99), Value::Null);
    }

    #[test]
    fn enter_picks_only_what_starts_with_what_you_typed() {
        let likely = |text: &str| read_at(text, text.len())["likely"].clone();
        for text in ["$", "/shi", "/Ship-", "use $acme-sk"] {
            assert_eq!(likely(text), json!(0), "{text}");
        }
        let menu = read_at("Add a route for /it", 19);
        assert_eq!(names(&menu), ["acme-skills:ship-it"]);
        assert_eq!(menu["likely"], Value::Null);
    }

    #[test]
    fn a_name_nothing_matches_is_still_being_typed() {
        let menu = read_at("/nope", 5);
        let nothing = json!({"start": 0, "end": 5, "choices": [], "likely": null});
        assert_eq!(menu, nothing);
        assert_eq!(read_at("/ship it", 8), Value::Null);
        let (one, another) = (whose(), whose());
        let (elsewhere, want) = read(
            &mut offers(&one),
            &Index::default(),
            Some(another.clone()),
            "/",
            1,
            0,
        );
        assert_eq!(names(&elsewhere), [""; 0]);
        assert_eq!(want.expect("a question").of, another);
    }
}
