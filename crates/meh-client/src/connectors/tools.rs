use meh_link::{
    api::{
        connectors::ConnectorPage,
        tools::{Claim, ConnectorTool, ConnectorTools, Kind, Parameter},
    },
    text_sanitize,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tools {
    sum: String,
    pub all: Vec<Tool>,
    pub left_out: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tool {
    pub name: String,
    pub in_brief: String,
    pub details: Option<Details>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    pub about: String,
    pub claims: Claim,
    pub takes: Vec<Taken>,
    pub is_shortened: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Taken {
    pub name: String,
    pub is: String,
    pub about: String,
    pub choices: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Only {
    #[default]
    All,
    Reads,
    Changes,
    Unsaid,
}

impl Tools {
    pub fn named(page: &ConnectorPage) -> Self {
        let all = page.tools.iter().map(|name| Tool {
            name: text_sanitize::on_one_line(name),
            ..Tool::default()
        });
        Self {
            sum: String::new(),
            all: all.collect(),
            left_out: 0,
        }
    }

    pub fn are_of(&self, page: &ConnectorPage) -> bool {
        match page.described.is_empty() {
            false => self.sum == page.described,
            true => !self.sum.is_empty() && self.are_named_as(&page.tools),
        }
    }

    fn are_named_as(&self, names: &[String]) -> bool {
        let names = names.iter().map(|name| text_sanitize::on_one_line(name));
        self.left_out == 0 && self.all.iter().map(|tool| tool.name.clone()).eq(names)
    }

    pub fn count(&self) -> usize {
        self.all.len() + self.left_out
    }

    pub fn that_can_change(&self) -> usize {
        let all = self.all.iter();
        all.filter(|tool| tool.is(Only::Changes)).count()
    }

    pub fn how_many_can_change(&self) -> Option<String> {
        match self.that_can_change() {
            0 => None,
            1 => Some("1 listed as changing data".to_owned()),
            its => Some(format!("{its} listed as changing data")),
        }
    }

    pub fn kinds(&self) -> Vec<Only> {
        let kinds = [Only::Reads, Only::Changes, Only::Unsaid];
        let has = |kind: &Only| self.all.iter().any(|tool| tool.is(*kind));
        let kinds: Vec<_> = kinds.into_iter().filter(has).collect();
        match kinds.len() {
            0 | 1 => vec![],
            _ => [Only::All].into_iter().chain(kinds).collect(),
        }
    }
}

impl From<&ConnectorTools> for Tools {
    fn from(its: &ConnectorTools) -> Self {
        Self {
            sum: its.sum.clone(),
            all: its.tools.iter().cloned().map(Tool::from).collect(),
            left_out: its.left_out,
        }
    }
}

impl From<ConnectorTool> for Tool {
    fn from(its: ConnectorTool) -> Self {
        let about = text_sanitize::lines(&its.about).trim().to_owned();
        Self {
            name: text_sanitize::on_one_line(&its.name),
            in_brief: text_sanitize::on_one_line(about.lines().next().unwrap_or_default()),
            details: Some(Details {
                about,
                claims: its.claims,
                takes: its.takes.into_iter().map(Taken::from).collect(),
                is_shortened: its.is_shortened,
            }),
        }
    }
}

impl From<Parameter> for Taken {
    fn from(its: Parameter) -> Self {
        let kind = match its.kind {
            Kind::Text => "text",
            Kind::Number => "number",
            Kind::YesOrNo => "yes or no",
            Kind::List => "list",
            Kind::Object => "object",
            Kind::Unsaid => "",
        };
        let is = [kind, if its.is_optional { "optional" } else { "" }];
        let choices = its
            .choices
            .iter()
            .map(|choice| text_sanitize::on_one_line(choice));
        Self {
            name: text_sanitize::on_one_line(&its.name),
            is: is
                .into_iter()
                .filter(|it| !it.is_empty())
                .collect::<Vec<_>>()
                .join(", "),
            about: text_sanitize::lines(&its.about).trim().to_owned(),
            choices: choices.collect::<Vec<_>>().join(", "),
        }
    }
}

impl Tool {
    pub fn is(&self, only: Only) -> bool {
        let claims = self.details.as_ref().map(|its| its.claims);
        match only {
            Only::All => true,
            Only::Reads => claims == Some(Claim::OnlyReads),
            Only::Changes => matches!(claims, Some(Claim::OnlyAdds | Claim::Destructive)),
            Only::Unsaid => claims == Some(Claim::Nothing),
        }
    }

    pub fn tag(&self) -> Option<&'static str> {
        match self.details.as_ref()?.claims {
            Claim::OnlyAdds => Some("Adds"),
            Claim::Destructive => Some("Destructive"),
            Claim::OnlyReads | Claim::Nothing => None,
        }
    }
}

impl Details {
    pub fn says(&self, server: &str) -> String {
        match self.claims {
            Claim::OnlyReads => format!("{server} lists this tool as read-only."),
            Claim::OnlyAdds => format!("{server} lists this tool as only adding data."),
            Claim::Destructive => {
                format!("{server} lists this tool as able to overwrite or delete data.")
            }
            Claim::Nothing => format!("{server} doesn't specify whether this tool changes data."),
        }
    }
}

impl Only {
    pub fn words(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Reads => "Only read",
            Self::Changes => "Can change",
            Self::Unsaid => "Doesn't say",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, claims: Claim) -> ConnectorTool {
        ConnectorTool {
            name: name.into(),
            claims,
            ..ConnectorTool::default()
        }
    }

    fn tools(tools: Vec<ConnectorTool>) -> Tools {
        (&ConnectorTools {
            sum: "a".into(),
            tools,
            ..ConnectorTools::default()
        })
            .into()
    }

    #[test]
    fn what_a_server_says_of_a_tool_is_plain_text() {
        let its = ConnectorTool {
            about: "\n Finds\u{202e} an issue.\t\n\nUse\u{200b} it first.".into(),
            takes: vec![Parameter {
                name: "sta\u{7}tus".into(),
                kind: Kind::Text,
                about: "Which\none".into(),
                is_optional: true,
                choices: vec!["op\nen".into(), "closed".into()],
            }],
            ..tool("find\u{200b}\nissue", Claim::OnlyReads)
        };
        let its = Tool::from(its);
        assert_eq!(
            (&*its.name, &*its.in_brief),
            ("find issue", "Finds an issue.")
        );
        let details = its.details.unwrap();
        assert_eq!(details.about, "Finds an issue.\n\nUse it first.");
        let taken = Taken {
            name: "status".into(),
            is: "text, optional".into(),
            about: "Which\none".into(),
            choices: "op en, closed".into(),
        };
        assert_eq!(details.takes, [taken]);
        assert_eq!(
            details.says("Sentry"),
            "Sentry lists this tool as read-only."
        );
        assert_eq!(Taken::from(Parameter::default()).is, "");
    }

    #[test]
    fn kinds_are_only_offered_when_they_differ() {
        let reads = || tool("a", Claim::OnlyReads);
        assert_eq!(tools(vec![reads(), reads()]).kinds(), []);
        let mixed = tools(vec![
            reads(),
            tool("b", Claim::OnlyAdds),
            tool("c", Claim::Destructive),
        ]);
        assert_eq!(mixed.kinds(), [Only::All, Only::Reads, Only::Changes]);
        assert_eq!(mixed.that_can_change(), 2);
        let tags: Vec<_> = mixed.all.iter().map(Tool::tag).collect();
        assert_eq!(tags, [None, Some("Adds"), Some("Destructive")]);
        let says = |at: usize| mixed.all[at].details.as_ref().unwrap().says("Sentry");
        assert_eq!(says(1), "Sentry lists this tool as only adding data.");
        assert_eq!(
            says(2),
            "Sentry lists this tool as able to overwrite or delete data."
        );
    }

    #[test]
    fn a_tool_nobody_described_yet_claims_nothing() {
        let named = Tool {
            name: "find".into(),
            ..Tool::default()
        };
        assert!(named.is(Only::All) && !named.is(Only::Unsaid));
        assert_eq!(named.tag(), None);
    }

    #[test]
    fn an_older_meh_that_looked_last_doesnt_hide_what_the_gateway_knows() {
        let page = |described: &str, names: &[&str]| ConnectorPage {
            described: described.into(),
            tools: names.iter().map(ToString::to_string).collect(),
            ..ConnectorPage::default()
        };
        let mut its = tools(vec![tool("a", Claim::OnlyReads), tool("b", Claim::Nothing)]);
        assert!(its.are_of(&page("a", &["a", "b"])));
        assert!(its.are_of(&page("", &["a", "b"])));
        assert!(!its.are_of(&page("", &["a"])) && !its.are_of(&page("", &["a", "c"])));
        assert!(
            !its.are_of(&page("b", &["a", "b"])),
            "it was told something else"
        );
        let named = Tools::named(&page("", &["a"]));
        assert!(!named.are_of(&page("", &["a"])));
        its.left_out = 3;
        assert_eq!(its.count(), 5);
        assert!(!its.are_of(&page("", &["a", "b"])));
    }
}
