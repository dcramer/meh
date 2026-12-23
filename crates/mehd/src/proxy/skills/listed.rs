use super::TOOL;
use crate::{desk::skills::offered::Offered, packs::about::shortened};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub const LIST: &str = "skill_list";
const ON_A_PAGE: usize = 30;

pub fn tool() -> Value {
    json!({
        "name": LIST,
        "description": "Find skills from connectors and repositories, also those turned on since \
                        you started. Get one with skill_load.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "search": {
                    "type": "string",
                    "description": "Words in its name or what it's for",
                },
                "cursor": {"type": "string", "description": "From the answer before"},
            },
        },
        "annotations": {"readOnlyHint": true},
    })
}

struct Search(BTreeSet<String>);

impl Search {
    fn read(arguments: &Value) -> Self {
        let text = arguments["search"].as_str().unwrap_or_default();
        let words = text.split_whitespace().map(str::to_lowercase);
        Self(words.collect())
    }

    fn finds(&self, its: &Offered) -> bool {
        let names = [its.called(), its.asked_for_as(), its.from()].join(" ");
        let text = format!("{names} {}", its.what_for()).to_lowercase();
        self.0.iter().all(|word| text.contains(word))
    }

    fn goes_on_after(&self, last: &str) -> Value {
        let mut asks = json!({"cursor": last});
        if !self.0.is_empty() {
            let words: Vec<_> = self.0.iter().map(String::as_str).collect();
            asks["search"] = json!(words.join(" "));
        }
        asks
    }
}

pub fn told(on: &[Offered], arguments: &Value) -> String {
    let search = Search::read(arguments);
    let after = arguments["cursor"].as_str().unwrap_or_default();
    let named = on.iter().map(|its| (its.asked_for_as(), its));
    let mut found: Vec<_> = named
        .filter(|(name, its)| **name > *after && search.finds(its))
        .collect();
    found.sort_by(|(one, _), (other, _)| one.cmp(other));

    let page = &found[..found.len().min(ON_A_PAGE)];
    let mut lines = vec![];
    let mut source = String::new();
    for (name, its) in page {
        let from = its.from();
        if from != source {
            lines.push(format!("\nFrom {from}:"));
            source = from;
        }
        let words: Vec<_> = its.what_for().split_whitespace().collect();
        lines.push(match &*shortened(&words.join(" ")) {
            "" => format!("- {name}"),
            what_for => format!("- {name}: {what_for}"),
        });
    }
    let more = found.len() - page.len();
    lines.push(match page.last() {
        Some((last, _)) if more > 0 => format!(
            "\n{more} more. Go on with {}, or search for fewer.",
            search.goes_on_after(last)
        ),
        Some(_) => String::new(),
        None if !after.is_empty() => "There are no more.\n".to_owned(),
        None if search.0.is_empty() => "No skill is on.\n".to_owned(),
        None => "No skill that's on has all those words.\n".to_owned(),
    });
    lines.push(format!(
        "Only skills that are on are listed. Others can be asked for with {TOOL}, by their whole \
         name."
    ));
    lines.join("\n").trim_start().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::skills::offered::OfRepository;

    fn skill(source: &str, name: &str, about: &str) -> Offered {
        Offered::Repository(OfRepository {
            repository: source.replace('-', "/"),
            source: source.into(),
            sum: String::new(),
            name: name.into(),
            about: about.into(),
        })
    }

    fn names(said: &str) -> Vec<&str> {
        let entries = said.lines().filter_map(|line| line.strip_prefix("- "));
        let names = entries.map(|entry| entry.split_once(": ").map_or(entry, |(name, _)| name));
        names.collect()
    }

    #[test]
    fn skills_are_found_by_what_theyre_called_for_or_from() {
        let on = [
            skill("dana-skills", "ship", "Opens a pull request"),
            skill("acme-skills", "test", ""),
            skill("acme-skills", "ship", "Ships it\n- dana-skills:planted: No"),
        ];
        let said = told(&on, &json!({}));
        assert!(
            said.starts_with(
                "From the repository acme/skills:\n\
                 - acme/skills:ship: Ships it - dana-skills:planted: No\n\
                 - acme/skills:test\n\n\
                 From the repository dana/skills:\n\
                 - dana/skills:ship: Opens a pull request\n"
            ),
            "{said}"
        );
        assert!(said.ends_with("by their whole name."), "{said}");
        for (search, found) in [
            ("SHIP", &["acme/skills:ship", "dana/skills:ship"][..]),
            ("request ship", &["dana/skills:ship"]),
            ("acme/skills", &["acme/skills:ship", "acme/skills:test"]),
            ("acme-skills:test", &["acme/skills:test"]),
            ("deploy", &[]),
        ] {
            assert_eq!(names(&told(&on, &json!({"search": search}))), found);
        }
        assert!(told(&on, &json!({"search": "deploy"})).starts_with("No skill that's on has"));
        assert!(told(&[], &json!({})).starts_with("No skill is on."));
        assert!(told(&on, &json!({"cursor": "z"})).starts_with("There are no more."));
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
            let said = told(&on, &asked);
            let page = names(&said);
            assert!(page.len() <= ON_A_PAGE && said.len() < 10_000, "{said}");
            left -= page.len();
            assert!(page.iter().all(|name| seen.insert((*name).to_owned())));
            let Some((_, more)) = said.split_once(&format!("\n{left} more. Go on with ")) else {
                break;
            };
            let (cursor, _) = more.split_once(", or search").unwrap();
            asked = serde_json::from_str(cursor).unwrap();
            on.retain(|its| json!(its.asked_for_as()) != asked["cursor"]);
        }
        assert_eq!((left, seen.len()), (0, every.len()));
    }
}
