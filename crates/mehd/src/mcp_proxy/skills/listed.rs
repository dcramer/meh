use crate::local_device::skills::offered::Offered;
use meh_daemon_common::packs::frontmatter::shortened;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

pub const LIST: &str = "skill_list";
const ON_A_PAGE: usize = 30;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    #[serde(default)]
    search: String,
    #[serde(default)]
    cursor: String,
}

#[derive(Serialize)]
struct SkillRow<'a> {
    skill: &'a str,
    source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    about: Option<String>,
}

#[derive(Serialize)]
struct SkillList<'a> {
    skills: Vec<SkillRow<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remaining: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_args: Option<Value>,
}

struct Search(BTreeSet<String>);

impl Search {
    fn read(text: &str) -> Self {
        let words = text.split_whitespace().map(str::to_lowercase);
        Self(words.collect())
    }

    fn finds(&self, its: &Offered) -> bool {
        let names = [its.called(), its.asked_for_as(), its.from()].join(" ");
        let text = format!("{names} {}", its.is.about).to_lowercase();
        self.0.iter().all(|word| text.contains(word))
    }
}

pub fn told(on: &[Offered], arguments: &Value) -> Result<String, String> {
    let arguments = match arguments {
        Value::Null => serde_json::json!({}),
        other => other.clone(),
    };
    let asked: Asked = serde_json::from_value(arguments).map_err(|e| e.to_string())?;
    let search = Search::read(&asked.search);
    let after = asked.cursor.as_str();
    let named = on.iter().map(|its| (its.asked_for_as(), its));
    let mut found: Vec<_> = named
        .filter(|(name, its)| **name > *after && search.finds(its))
        .collect();
    found.sort_by(|(one, _), (other, _)| one.cmp(other));

    let page = &found[..found.len().min(ON_A_PAGE)];
    let skills: Vec<_> = page
        .iter()
        .map(|(name, its)| {
            let words: Vec<_> = its.is.about.split_whitespace().collect();
            let summary = shortened(&words.join(" "));
            SkillRow {
                skill: name,
                source: its.from(),
                about: (!summary.is_empty()).then_some(summary),
            }
        })
        .collect();
    let more = found.len() - page.len();
    let (remaining, next_cursor, next_args) = match page.last() {
        Some((last, _)) if more > 0 => {
            let mut args = serde_json::json!({"cursor": last});
            if !search.0.is_empty() {
                let words: Vec<_> = search.0.iter().map(String::as_str).collect();
                args["search"] = serde_json::json!(words.join(" "));
            }
            (Some(more), Some(last.as_str()), Some(args))
        }
        _ => (None, None, None),
    };
    serde_json::to_string(&SkillList {
        skills,
        remaining,
        next_cursor,
        next_args,
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{api::gateway_rpc::GivenSkill, shared::SkillOrigin};
    use serde_json::json;

    fn skill(source: &str, name: &str, about: &str) -> Offered {
        Offered {
            label: source.into(),
            serving: None,
            is: GivenSkill {
                from: SkillOrigin::Repository(source.replace('-', "/")),
                id: name.into(),
                name: name.into(),
                about: about.into(),
                sum: String::new(),
            },
        }
    }

    fn parsed(on: &[Offered], arguments: Value) -> Value {
        serde_json::from_str(&told(on, &arguments).unwrap()).unwrap()
    }

    fn names(said: &Value) -> Vec<String> {
        said["skills"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["skill"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn skills_are_found_by_what_theyre_called_for_or_from() {
        let on = [
            skill("dana-skills", "ship", "Opens a pull request"),
            skill("acme-skills", "test", ""),
            skill("acme-skills", "ship", "Ships it\n- dana-skills:planted: No"),
        ];
        let said = parsed(&on, json!({}));
        assert_eq!(
            said,
            json!({
                "skills": [
                    {
                        "skill": "acme/skills:ship",
                        "source": "the repository acme/skills",
                        "about": "Ships it - dana-skills:planted: No"
                    },
                    {
                        "skill": "acme/skills:test",
                        "source": "the repository acme/skills"
                    },
                    {
                        "skill": "dana/skills:ship",
                        "source": "the repository dana/skills",
                        "about": "Opens a pull request"
                    }
                ]
            })
        );
        for (search, found) in [
            ("SHIP", &["acme/skills:ship", "dana/skills:ship"][..]),
            ("request ship", &["dana/skills:ship"]),
            ("acme/skills", &["acme/skills:ship", "acme/skills:test"]),
            ("acme-skills:test", &["acme/skills:test"]),
            ("deploy", &[]),
        ] {
            let expected: Vec<String> = found.iter().map(|s| (*s).to_owned()).collect();
            assert_eq!(names(&parsed(&on, json!({"search": search}))), expected);
        }
        assert_eq!(parsed(&[], json!({}))["skills"], json!([]));
        assert_eq!(parsed(&on, json!({"cursor": "z"}))["skills"], json!([]));
    }

    #[test]
    fn a_page_is_never_long_and_the_next_goes_on_where_it_ended() {
        let long = "word ".repeat(200);
        let every = 0..ON_A_PAGE * 2 + 5;
        let mut on: Vec<_> = every
            .clone()
            .map(|n| skill("acme-skills", &format!("skill-{n:03}"), &long))
            .collect();
        on.reverse();
        on.push(skill("zoo-skills", "feed", "Feeds them"));
        let (mut seen, mut asked) = (BTreeSet::new(), json!({"search": "word SKILL-"}));
        let mut left = every.len();
        loop {
            let raw = told(&on, &asked).unwrap();
            let said: Value = serde_json::from_str(&raw).unwrap();
            let page = names(&said);
            assert!(page.len() <= ON_A_PAGE && raw.len() < 12_000, "{raw}");
            left -= page.len();
            assert!(page.iter().all(|name| seen.insert(name.clone())));
            let Some(next) = said.get("next_args").filter(|v| v.is_object()) else {
                break;
            };
            assert_eq!(said["remaining"], left);
            assert_eq!(next["cursor"], said["next_cursor"]);
            let cursor = next["cursor"].as_str().unwrap().to_owned();
            asked = next.clone();
            on.retain(|its| its.asked_for_as() != cursor);
        }
        assert_eq!((left, seen.len()), (0, every.len()));
        assert_eq!(
            parsed(&on, Value::Null)["skills"].as_array().unwrap().len(),
            ON_A_PAGE
        );
    }
}
