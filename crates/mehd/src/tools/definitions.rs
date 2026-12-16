use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    LongText,
    FileContents,
    OneOf(&'static [&'static str]),
    List,
    Number,
    Flag,
}

#[derive(Clone, Copy, Debug)]
pub struct Argument {
    pub name: &'static str,
    pub about: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub positional: bool,
    pub short: Option<char>,
}

#[derive(Clone, Copy, Debug)]
pub struct Tool {
    pub name: &'static str,
    pub command: &'static [&'static str],
    pub about: &'static str,
    pub arguments: &'static [Argument],
}

const fn argument(name: &'static str, kind: Kind, about: &'static str) -> Argument {
    Argument {
        name,
        about,
        kind,
        required: false,
        positional: false,
        short: None,
    }
}

const fn text(name: &'static str, about: &'static str) -> Argument {
    argument(name, Kind::Text, about)
}

impl Argument {
    const fn required(self) -> Self {
        Self {
            required: true,
            ..self
        }
    }

    const fn positional(self) -> Self {
        Self {
            positional: true,
            ..self.required()
        }
    }

    const fn short(self, short: char) -> Self {
        Self {
            short: Some(short),
            ..self
        }
    }

    pub fn option(&self) -> &'static str {
        match self.kind {
            Kind::List => self.name.strip_suffix('s').unwrap_or(self.name),
            _ => self.name,
        }
    }

    fn schema(&self) -> Value {
        let kind = match self.kind {
            Kind::Text | Kind::LongText | Kind::FileContents | Kind::OneOf(_) => "string",
            Kind::List => "array",
            Kind::Number => "integer",
            Kind::Flag => "boolean",
        };
        let mut schema = json!({"type": kind, "description": self.about});
        match self.kind {
            Kind::OneOf(all) => schema["enum"] = json!(all),
            Kind::List => schema["items"] = json!({"type": "string"}),
            _ => {}
        }
        schema
    }
}

impl Tool {
    fn schema(&self) -> Value {
        let all = self.arguments.iter();
        let properties: Map<_, _> = all.map(|one| (one.name.to_owned(), one.schema())).collect();
        let required: Vec<_> = self.arguments.iter().filter(|one| one.required).collect();
        let required: Vec<_> = required.iter().map(|one| one.name).collect();
        let schema = json!({"type": "object", "properties": properties, "required": required});
        json!({"name": self.name, "description": self.about, "inputSchema": schema})
    }
}

const THREAD: Argument = text(
    "thread",
    "Its name, the start of its ID, or its pull request, such as #482",
)
.positional();

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "thread_start",
        command: &["thread", "start"],
        about: "Start another agent on a separate piece of work, in its own worktree branched from \
                your last commit. Commit first if it needs your changes.",
        arguments: &[
            argument(
                "prompt",
                Kind::LongText,
                "Everything it needs to know. It can't see this conversation",
            )
            .positional(),
            text("title", "A few words"),
            text("profile", "Defaults to yours"),
            text("model", "Defaults to yours"),
            text("effort", "Defaults to yours"),
            text(
                "on",
                "A computer, a tag such as gpu, or anywhere. Defaults to this computer",
            ),
        ],
    },
    Tool {
        name: "computers",
        command: &["computer", "list"],
        about: "List computers that could run a subthread in this project, with their tags.",
        arguments: &[text("tag", "Only ones with this tag")],
    },
    Tool {
        name: "thread_send",
        command: &["thread", "send"],
        about: "Send a message to a thread in this project.",
        arguments: &[
            THREAD,
            argument("message", Kind::LongText, "What to say").positional(),
        ],
    },
    Tool {
        name: "wait",
        command: &["wait"],
        about: "Wait for threads, your pull request's checks or review, or some time. Returns at \
                once: end your turn, and what happens comes as your next message. Never poll or \
                sleep.",
        arguments: &[
            argument(
                "for",
                Kind::OneOf(&["threads", "checks", "review", "time"]),
                "Defaults to threads",
            ),
            argument("threads", Kind::List, "All of these, by name"),
            text(
                "deadline",
                "How long at most, or for time, how long. Such as 30m or 2h. Default 1h, at most \
                 a day",
            ),
        ],
    },
    Tool {
        name: "thread_read",
        command: &["thread", "read"],
        about: "Read a thread's state, latest messages and changed files.",
        arguments: &[
            THREAD,
            argument("limit", Kind::Number, "How many messages. Default 3"),
        ],
    },
    Tool {
        name: "thread_list",
        command: &["thread", "list"],
        about: "List the threads you started, or every open thread in this project.",
        arguments: &[argument(
            "scope",
            Kind::OneOf(&["children", "project"]),
            "Defaults to children, the ones you started",
        )],
    },
    Tool {
        name: "thread_stop",
        command: &["thread", "stop"],
        about: "Interrupt a thread you started.",
        arguments: &[THREAD],
    },
    Tool {
        name: "ask_user",
        command: &["ask"],
        about: "Ask the person to decide something only they can. Returns at once: the answer \
                comes as a message, maybe hours later. Never ask for passwords or keys.",
        arguments: &[
            text(
                "question",
                "One question, with what they need to know to answer it",
            )
            .positional(),
            argument("choices", Kind::List, "What they can choose from. Up to 9").short('c'),
            argument(
                "pick",
                Kind::Number,
                "The choice you'd make, counting from 1",
            ),
        ],
    },
    Tool {
        name: "reply",
        command: &["reply"],
        about: "Give the person your answer. They see replies first, and the rest of what you \
                write only if they look. Without one, your last message is your answer.",
        arguments: &[argument(
            "message",
            Kind::LongText,
            "What they need to know, in Markdown",
        )
        .positional()],
    },
    Tool {
        name: "notify",
        command: &["notify"],
        about: "Leave a one-line note in the conversation, without waiting for anything.",
        arguments: &[text("message", "One sentence").positional()],
    },
    Tool {
        name: "show",
        command: &["show"],
        about: "Show something in the conversation. Tables are CSV. Charts are \
                {\"type\": \"bar\" or \"line\", \"labels\": [...], \"series\": [{\"name\", \
                \"values\"}]}.",
        arguments: &[
            argument("content", Kind::FileContents, "What to show").positional(),
            argument(
                "kind",
                Kind::OneOf(&["markdown", "table", "chart", "html"]),
                "Defaults to markdown, or what the file's name says",
            ),
            text("title", "A few words"),
        ],
    },
    Tool {
        name: "preview",
        command: &["preview"],
        about: "Open a page in the person's Preview panel. Run your dev server on $PORT first.",
        arguments: &[text("url", "A URL, or a port on this computer").positional()],
    },
    Tool {
        name: "pr_open",
        command: &["pr", "open"],
        about: "Push your branch and open a pull request for it. Use this instead of git push or \
                gh.",
        arguments: &[
            text("title", "Title").required(),
            argument("body", Kind::LongText, "Description, in Markdown").required(),
            argument(
                "ready",
                Kind::Flag,
                "Ready for review. Without this it's a draft",
            ),
        ],
    },
    Tool {
        name: "pr_status",
        command: &["pr", "status"],
        about: "Read your pull request's checks, reviews and comments.",
        arguments: &[],
    },
];

pub fn definitions() -> Value {
    TOOLS.iter().map(Tool::schema).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_short_description() {
        assert_eq!(TOOLS.len(), 14);
        for tool in TOOLS {
            assert!(tool.about.len() < 220, "{}", tool.name);
        }
    }

    #[test]
    fn a_tool_looks_the_way_mcp_wants() {
        let all = definitions();
        let ask = all.as_array().unwrap().iter();
        let ask = ask.clone().find(|tool| tool["name"] == "ask_user").unwrap();
        assert_eq!(ask["inputSchema"]["required"], json!(["question"]));
        let choices = &ask["inputSchema"]["properties"]["choices"];
        assert_eq!(choices["type"], "array");
        assert_eq!(choices["items"], json!({"type": "string"}));
        let wait = &all.as_array().unwrap()[3]["inputSchema"]["properties"];
        assert_eq!(wait["for"]["enum"][1], "checks");
    }
}
