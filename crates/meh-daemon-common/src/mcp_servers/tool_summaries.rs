use super::ServerCapabilities;
use crate::mcp::{
    Hidden,
    skills::{MOST_SKILLS, Served, each_with_a_name},
};
use meh_link::{
    api::{
        connector_skills::ListedSkill,
        tools::{Claim, ConnectorTool, ConnectorTools, Kind, Parameter},
    },
    icons::sum_of,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const FORMAT_VERSION: u32 = 4;
const MOST_TOOLS: usize = 1000;
const MOST_TAKEN: usize = 50;
const MOST_REQUIRED: usize = 200;
const MOST_CHOICES: usize = 20;
const MOST_BRANCHES: usize = 10;
const LONGEST_NAME: usize = 200;
const LONGEST_CHOICE: usize = 100;
const LONGEST_ABOUT_A_TOOL: usize = 4000;
const LONGEST_ABOUT_WHAT_IT_TAKES: usize = 500;
const LONGEST_PLACE: usize = 500;
const MOST_STEPS_TO_A_KIND: usize = 4;
const MOST_TEXT: usize = 1024 * 1024;
const MOST_WORK: usize = 8 * 1024 * 1024;
const A_LOOK: usize = 100;
const MOST_TEXT_OF_SKILLS: usize = 512 * 1024;
const LONGEST_ABOUT_A_SKILL: usize = 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSummaries {
    #[serde(rename = "way")]
    format_version: u32,
    #[serde(flatten)]
    pub tools: ConnectorTools,
}

impl ToolSummaries {
    pub fn of(learned: &ServerCapabilities, hidden: &Hidden) -> Self {
        let mut its = Reader::new(hidden);
        let (skills, are_cut) = its.skills(&learned.skills);
        let has = ConnectorTools {
            skills,
            has_more_skills: learned.has_more_skills || are_cut,
            gone_skills: learned.gone_skills.clone(),
            ..ConnectorTools::default()
        };
        its.describe(&learned.tools, has)
    }

    pub fn is_current(&self) -> bool {
        self.format_version == FORMAT_VERSION
    }

    pub fn tool_names(&self) -> Vec<String> {
        self.tools
            .tools
            .iter()
            .map(|tool| tool.name.clone())
            .collect()
    }
}

fn sums_of_files(its: &Served) -> BTreeMap<String, String> {
    let sums = its.sums().unwrap_or_default().into_iter();
    sums.map(|(path, its)| (path, its.sum)).collect()
}

struct Reader<'a> {
    hidden: &'a Hidden,
    work: usize,
    leaves_out: bool,
}

impl<'a> Reader<'a> {
    fn new(hidden: &'a Hidden) -> Self {
        Self {
            hidden,
            work: 0,
            leaves_out: false,
        }
    }

    fn describe(&mut self, definitions: &[Value], has: ConnectorTools) -> ToolSummaries {
        let named = definitions.iter().filter(|it| it["name"].is_string());
        let named: Vec<_> = named.collect();
        let mut left = MOST_TEXT;
        let tools = named.iter().take(MOST_TOOLS).map(|definition| {
            let tool = self.tool(definition);
            let size = serde_json::to_vec(&tool).map_or(usize::MAX, |its| its.len());
            match left.checked_sub(size) {
                Some(rest) => {
                    left = rest;
                    tool
                }
                None => ConnectorTool {
                    about: String::new(),
                    takes: vec![],
                    is_shortened: true,
                    ..tool
                },
            }
        });
        let tools: Vec<_> = tools.collect();
        let left_out = named.len() - tools.len();
        let whole = (&tools, left_out, &has.skills, has.has_more_skills);
        let mut whole = serde_json::to_vec(&whole).unwrap_or_default();
        if !has.gone_skills.is_empty() {
            whole.extend(serde_json::to_vec(&has.gone_skills).unwrap_or_default());
        }
        let is = ConnectorTools {
            sum: sum_of(&whole),
            tools,
            left_out,
            ..has
        };
        ToolSummaries {
            format_version: FORMAT_VERSION,
            tools: is,
        }
    }

    fn skills(&mut self, all: &[Served]) -> (Vec<ListedSkill>, bool) {
        let mut left = MOST_TEXT_OF_SKILLS;
        let some = &all[..all.len().min(MOST_SKILLS)];
        let names = each_with_a_name(some).into_iter();
        let mut names: BTreeMap<_, _> = names.map(|(name, its)| (&*its.uri, name)).collect();
        let kept = some.iter().filter_map(|its| {
            let name = names.remove(&*its.uri)?;
            let skill = ListedSkill {
                uri: its.uri.clone(),
                name,
                about: self.kept_of(its.about(), LONGEST_ABOUT_A_SKILL),
                sum: its.sum(),
                files: sums_of_files(its),
            };
            let size = serde_json::to_vec(&skill).map_or(usize::MAX, |its| its.len());
            left = left.checked_sub(size)?;
            Some(skill)
        });
        let mut kept: Vec<_> = kept.collect();
        kept.sort_by(|a, b| a.name.cmp(&b.name));
        let are_cut = kept.len() < all.len();
        (kept, are_cut)
    }

    fn tool(&mut self, definition: &Value) -> ConnectorTool {
        self.leaves_out = false;
        let name = self.text(&definition["name"], LONGEST_NAME);
        let claims = claims(&definition["annotations"]);
        let (mut about, mut takes) = (String::new(), vec![]);
        if self.work < MOST_WORK {
            about = self.text(&definition["description"], LONGEST_ABOUT_A_TOOL);
            takes = self.takes(&definition["inputSchema"]);
        } else {
            self.leaves_out = true;
        }
        ConnectorTool {
            name,
            about,
            takes,
            claims,
            is_shortened: self.leaves_out,
        }
    }

    fn takes(&mut self, schema: &Value) -> Vec<Parameter> {
        let Some(properties) = schema["properties"].as_object() else {
            return vec![];
        };
        let required = self.some_of(&schema["required"], MOST_REQUIRED).iter();
        let required: Vec<_> = required.filter_map(Value::as_str).collect();
        let mut known = BTreeSet::new();
        let first = required.into_iter().filter(|name| known.insert(*name));
        let first = first.filter_map(|name| properties.get_key_value(name));
        let first: Vec<_> = first.take(MOST_TAKEN).collect();
        let others = properties
            .iter()
            .filter(|(name, _)| !known.contains(name.as_str()));
        let others = others.take(MOST_TAKEN - first.len());
        let others = others.map(|(name, its)| (name, its, true));
        let all = first.iter().map(|(name, its)| (*name, *its, false));
        let all: Vec<_> = all.chain(others).collect();
        self.leaves_out |= properties.len() > all.len();
        let all = all.into_iter();
        all.map(|(name, its, is_optional)| self.parameter(name, its, is_optional, schema))
            .collect()
    }

    fn parameter(
        &mut self,
        name: &str,
        its: &Value,
        is_optional: bool,
        schema: &Value,
    ) -> Parameter {
        let is = self.what_it_is(its, schema);
        let about = [its, is].map(|it| &it["description"]);
        let about = about.into_iter().find(|about| about.is_string());
        Parameter {
            name: self.kept_of(name, LONGEST_NAME),
            kind: self.kind(is),
            about: self.text(about.unwrap_or_default(), LONGEST_ABOUT_WHAT_IT_TAKES),
            is_optional,
            choices: self.choices(is),
        }
    }

    fn what_it_is<'v>(&mut self, its: &'v Value, schema: &'v Value) -> &'v Value {
        let mut is = its;
        for _ in 0..MOST_STEPS_TO_A_KIND {
            let either = ["anyOf", "oneOf", "allOf"].map(|key| &is[key]);
            let either = either.into_iter().find(|either| either.is_array());
            let within = is["$ref"].as_str().and_then(|to| to.strip_prefix('#'));
            let next = match (within, either) {
                (Some(within), _) if within.len() > LONGEST_PLACE => None,
                (Some(within), _) => schema.pointer(within),
                (None, Some(either)) => self.only_one_of(either, |it| it["type"] == "null"),
                (None, None) => None,
            };
            let Some(next) = next else { break };
            is = next;
        }
        is
    }

    fn kind(&mut self, is: &Value) -> Kind {
        let one = match &is["type"] {
            several @ Value::Array(_) => self.only_one_of(several, |it| *it == "null"),
            one => Some(one),
        };
        match one.and_then(Value::as_str) {
            Some("string") => Kind::Text,
            Some("number" | "integer") => Kind::Number,
            Some("boolean") => Kind::YesOrNo,
            Some("array") => Kind::List,
            Some("object") => Kind::Object,
            None if is["enum"][0].is_string() => Kind::Text,
            _ => Kind::Unsaid,
        }
    }

    fn choices(&mut self, is: &Value) -> Vec<String> {
        let among = [&is["enum"], &is["items"]["enum"]];
        let Some(among) = among.into_iter().find(|among| among.is_array()) else {
            return vec![];
        };
        let mut all = vec![];
        for it in self.some_of(among, MOST_CHOICES) {
            match it {
                Value::Null => {}
                Value::String(it) => all.push(self.kept_of(it, LONGEST_CHOICE)),
                Value::Number(_) | Value::Bool(_) => all.push(it.to_string()),
                Value::Array(_) | Value::Object(_) => self.leaves_out = true,
            }
        }
        if among.as_array().is_some_and(|all| all.len() > MOST_CHOICES) {
            self.leaves_out = true;
            all.push("…".into());
        }
        all
    }

    fn only_one_of<'v>(
        &mut self,
        all: &'v Value,
        is_nothing: impl Fn(&Value) -> bool,
    ) -> Option<&'v Value> {
        let some = self.some_of(all, MOST_BRANCHES);
        let is_all = all.as_array().is_some_and(|all| all.len() == some.len());
        let mut some = some.iter().filter(|it| !is_nothing(it));
        let one = some.next().filter(|_| is_all);
        one.filter(|_| some.next().is_none())
    }

    fn some_of<'v>(&mut self, all: &'v Value, most: usize) -> &'v [Value] {
        let all = all.as_array().map_or(&[][..], Vec::as_slice);
        let some = &all[..all.len().min(most)];
        self.work += A_LOOK * some.len();
        some
    }

    fn text(&mut self, value: &Value, longest: usize) -> String {
        self.kept_of(value.as_str().unwrap_or_default().trim(), longest)
    }

    fn kept_of(&mut self, text: &str, longest: usize) -> String {
        let start = self.hidden.out_of_at_most(text, longest);
        self.work += A_LOOK + start.read;
        self.leaves_out |= start.is_cut;
        start.text
    }
}

fn claims(annotations: &Value) -> Claim {
    let says = |hint: &str| annotations[hint].as_bool();
    match (says("readOnlyHint"), says("destructiveHint")) {
        (Some(true), _) => Claim::OnlyReads,
        (None, None) => Claim::Nothing,
        (_, Some(false)) => Claim::OnlyAdds,
        (_, Some(true) | None) => Claim::Destructive,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn described(definitions: &[Value]) -> ConnectorTools {
        Reader::new(&Hidden::default())
            .describe(definitions, ConnectorTools::default())
            .tools
    }

    fn one(definition: &Value) -> ConnectorTool {
        described(std::slice::from_ref(definition)).tools.remove(0)
    }

    #[test]
    fn a_tool_is_told_by_what_it_does_and_takes() {
        let issue = one(&json!({
            "name": "update_issue",
            "description": "  Change an issue.\n\nUse it to resolve one. ",
            "annotations": {"readOnlyHint": false, "destructiveHint": false},
            "inputSchema": {
                "type": "object",
                "required": ["issue", "status"],
                "$defs": {"Status": {"type": "string", "enum": ["resolved", "ignored"]}},
                "properties": {
                    "assignee": {"anyOf": [{"type": "string"}, {"type": "null"}], "description": "Who"},
                    "count": {"type": ["integer", "null"]},
                    "issue": {"type": "string", "description": "Its short ID"},
                    "loud": {"type": "boolean"},
                    "odd": {"type": ["string", "number"]},
                    "status": {"$ref": "#/$defs/Status", "description": "What it becomes"},
                    "tags": {"type": "array", "items": {"enum": ["a", 1]}},
                    "within": {"type": "object"},
                },
            },
        }));
        assert_eq!(issue.about, "Change an issue.\n\nUse it to resolve one.");
        assert_eq!(issue.claims, Claim::OnlyAdds);
        assert!(!issue.is_shortened);
        let takes = |name: &str| issue.takes.iter().find(|its| its.name == name).unwrap();
        let first: Vec<_> = issue.takes[..2].iter().map(|its| &its.name).collect();
        assert_eq!(first, ["issue", "status"], "what it needs comes first");
        assert_eq!(takes("status").choices, ["resolved", "ignored"]);
        assert_eq!(takes("status").about, "What it becomes");
        assert_eq!(takes("tags").choices, ["a", "1"]);
        assert_eq!(takes("assignee").about, "Who");
        let kinds = [
            ("assignee", Kind::Text),
            ("count", Kind::Number),
            ("loud", Kind::YesOrNo),
            ("odd", Kind::Unsaid),
            ("status", Kind::Text),
            ("tags", Kind::List),
            ("within", Kind::Object),
        ];
        for (name, kind) in kinds {
            assert_eq!(takes(name).kind, kind, "{name}");
        }
        assert!(takes("loud").is_optional && !takes("issue").is_optional);
    }

    #[test]
    fn only_what_the_server_says_is_a_claim() {
        let claims = |hints: Value| one(&json!({"name": "a", "annotations": hints})).claims;
        assert_eq!(claims(json!({"readOnlyHint": true})), Claim::OnlyReads);
        let both = json!({"readOnlyHint": true, "destructiveHint": true});
        assert_eq!(claims(both), Claim::OnlyReads);
        for (hints, claim) in [
            (json!({"readOnlyHint": false}), Claim::Destructive),
            (
                json!({"readOnlyHint": false, "destructiveHint": true}),
                Claim::Destructive,
            ),
            (
                json!({"readOnlyHint": false, "destructiveHint": false}),
                Claim::OnlyAdds,
            ),
            (json!({"destructiveHint": true}), Claim::Destructive),
            (json!({"destructiveHint": false}), Claim::OnlyAdds),
            (json!({"idempotentHint": true}), Claim::Nothing),
        ] {
            assert_eq!(claims(hints.clone()), claim, "{hints}");
        }
        assert_eq!(claims(json!({"readOnlyHint": "yes"})), Claim::Nothing);
        assert_eq!(claims(json!({"title": "A"})), Claim::Nothing);
        assert_eq!(claims(Value::Null), Claim::Nothing);
    }

    #[test]
    fn odd_definitions_are_no_trouble() {
        let itself = json!({
            "name": "loop",
            "inputSchema": {"properties": {"a": {"$ref": "#/properties/a"}, "b": 7, "c": true}},
        });
        assert_eq!(one(&itself).takes.len(), 3);
        for schema in [json!(null), json!("no"), json!({"properties": [1]})] {
            let odd = one(&json!({"name": "a", "description": 4, "inputSchema": schema}));
            assert_eq!(odd.takes, []);
        }
        assert_eq!(
            described(&[json!({"title": "nameless"}), json!(3)]).tools,
            []
        );
    }

    #[test]
    fn however_much_a_server_says_it_stays_small() {
        let long = "é".repeat(LONGEST_ABOUT_A_TOOL + 1);
        let many: serde_json::Map<_, _> = (0..=MOST_TAKEN)
            .map(|at| {
                (
                    format!("{at}{long}"),
                    json!({"description": long, "enum": vec![&long; MOST_CHOICES + 1]}),
                )
            })
            .collect();
        let tool = json!({"name": long, "description": long, "inputSchema": {"properties": many}});
        let its = one(&tool);
        assert_eq!(its.name.chars().count(), LONGEST_NAME + 1);
        assert_eq!(its.about.chars().count(), LONGEST_ABOUT_A_TOOL + 1);
        assert_eq!(its.takes.len(), MOST_TAKEN);
        assert_eq!(its.takes[0].choices.len(), MOST_CHOICES + 1);
        assert_eq!(its.takes[0].choices.last().unwrap(), "…");
        assert!(its.is_shortened);
        let all = described(&vec![tool; 20]);
        assert_eq!(all.tools.len(), 20);
        let last = all.tools.last().unwrap();
        assert!(last.about.is_empty() && last.is_shortened, "only its name");
        assert!(serde_json::to_vec(&all).unwrap().len() < MOST_TEXT + 20 * 1024);
    }

    #[test]
    fn its_sum_changes_only_with_what_is_shown() {
        let sum = |about: &str, internal: u8| {
            described(&[json!({"name": "a", "description": about, "_meta": internal})]).sum
        };
        assert_eq!(sum("Finds", 1), sum("Finds", 2));
        assert_ne!(sum("Finds", 1), sum("Looks", 1));
        assert!(!described(&[]).sum.is_empty(), "having none is known too");
    }

    #[test]
    fn a_bigger_schema_is_no_more_work() {
        let work = |size: usize| {
            let names: Vec<_> = (0..size).map(|at| format!("field-{at}")).collect();
            let field = json!({"$ref": "#/$defs/it"});
            let fields: serde_json::Map<_, _> = names
                .iter()
                .map(|name| (name.clone(), field.clone()))
                .collect();
            let schema = json!({
                "required": names,
                "properties": fields,
                "$defs": {"it": {
                    "enum": vec![Value::Null; size],
                    "type": vec!["null"; size],
                    "description": "a".repeat(size),
                }},
            });
            let branches =
                json!({"properties": {"a": {"anyOf": vec![json!({"type": "null"}); size]}}});
            let tools =
                [schema, branches].map(|schema| json!({"name": "a", "inputSchema": schema}));
            let hidden = Hidden::new([&"sk-12345678".to_owned()], None);
            let mut reader = Reader::new(&hidden);
            assert!(
                reader
                    .describe(&tools, ConnectorTools::default())
                    .tools
                    .tools[0]
                    .is_shortened
            );
            reader.work
        };
        assert_eq!(work(1_000), work(20_000));
        assert!(work(1_000) < 500_000);
    }

    #[test]
    fn many_big_tools_are_only_named_once_it_has_been_enough() {
        let key: String = (0..125u8).map(|at| sum_of(&[at])).collect();
        let hidden = Hidden::new([&key], None);
        let tool = json!({"name": "find", "description": key.repeat(4)});
        let mut reader = Reader::new(&hidden);
        let tools = reader
            .describe(&vec![tool; MOST_TOOLS], ConnectorTools::default())
            .tools
            .tools;
        assert_eq!(tools.len(), MOST_TOOLS);
        assert!(!tools[0].about.is_empty());
        let last = tools.last().unwrap();
        assert!(last.name == "find" && last.about.is_empty() && last.is_shortened);
        assert!(reader.work < 2 * MOST_WORK);
    }

    #[test]
    fn no_part_of_a_key_is_told_wherever_it_is() {
        let key = "sk-abcdefghijklmnop".to_owned();
        let across = |longest: usize| format!("{}{key} and more", "x".repeat(longest - 9));
        let its = Reader::new(&Hidden::new([&key], None)).describe(
            &[json!({
                "name": format!("find_{key}"),
                "description": across(LONGEST_ABOUT_A_TOOL),
                "inputSchema": {"properties": {
                    format!("as {key}"): {
                        "description": across(LONGEST_ABOUT_WHAT_IT_TAKES),
                        "enum": [across(LONGEST_CHOICE), format!("key={key}")],
                    },
                    across(LONGEST_NAME): {"default": key},
                }},
            })],
            ConnectorTools::default(),
        );
        let told = serde_json::to_string(&its).unwrap();
        assert!(!told.contains("sk-") && !told.contains("abc"), "{told}");
        assert_eq!(its.tool_names(), ["find_•••"]);
        assert_eq!(its.tools.tools[0].takes[0].choices[1], "key=•••");
    }

    #[test]
    fn whatever_is_left_out_is_said() {
        let is_shortened = |more: Value| {
            let mut tool = json!({"name": "a", "description": "b"});
            tool.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            one(&tool).is_shortened
        };
        let long = "a".repeat(5_000);
        let taking = |it: Value| json!({"inputSchema": {"properties": {"a": it}}});
        assert!(!is_shortened(taking(json!({"enum": [null, "b", 1]}))));
        for more in [
            json!({"name": long}),
            json!({"description": long}),
            taking(json!({"description": long})),
            taking(json!({"enum": [long]})),
            taking(json!({"enum": vec!["a"; MOST_CHOICES + 1]})),
            taking(json!({"enum": [{"a": 1}]})),
        ] {
            assert!(is_shortened(more));
        }
        let many = described(&vec![json!({"name": "a"}); MOST_TOOLS + 7]);
        assert_eq!((many.tools.len(), many.left_out), (MOST_TOOLS, 7));
        assert_ne!(
            many.sum,
            described(&vec![json!({"name": "a"}); MOST_TOOLS + 8]).sum
        );
    }

    #[test]
    fn a_skill_thats_gone_is_told_as_something_new() {
        let with = |gone: &[&str]| {
            let has = ConnectorTools {
                gone_skills: gone.iter().map(|its| (*its).to_owned()).collect(),
                ..ConnectorTools::default()
            };
            Reader::new(&Hidden::default()).describe(&[], has).tools
        };
        let gone = with(&["skill://tidy/SKILL.md"]);
        assert_eq!(gone.gone_skills.len(), 1);
        assert_ne!(gone.sum, with(&[]).sum);
    }

    #[test]
    fn what_is_saved_is_only_right_for_the_way_it_was_made() {
        let its = Reader::new(&Hidden::default()).describe(
            &[json!({
                "name": "find",
                "description": "Finds",
                "annotations": {"readOnlyHint": true},
                "inputSchema": {"properties": {"a": {"type": "string", "enum": ["b"]}}},
            })],
            ConnectorTools::default(),
        );
        assert!(its.is_current());
        assert_eq!(
            (FORMAT_VERSION, &its.tools.sum[..16]),
            (4, "4a10d2937837d71b")
        );
    }
}
