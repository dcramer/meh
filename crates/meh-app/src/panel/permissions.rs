use super::extensions::{in_words, services};
use crate::{look::look, ui};
use gpui_kit::*;
use meh_extensions::Extension;
use meh_link::popular::service_name;
use meh_proto::extension::{May, Program, Reads};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Permission {
    Program(String),
    ReadAll,
    ReadSome(Vec<String>),
    Changes,
    Service(String),
    PassOn(String),
    Say,
}

impl Permission {
    fn of(it: &Extension) -> Vec<Self> {
        Self::all(&it.is.may, it.program.as_ref().map(Program::words))
    }

    fn all(may: &May, runs: Option<String>) -> Vec<Self> {
        let May {
            read,
            changes,
            say,
            ask,
        } = may;
        let reads = match read {
            Reads::All(true) => Some(Self::ReadAll),
            Reads::Under(places) if read.is_any() => Some(Self::ReadSome(places.clone())),
            Reads::All(false) | Reads::Under(_) => None,
        };
        let passes_on = !ask.is_empty() && (*changes || read.is_any());
        let mut all = Vec::new();
        all.extend(runs.map(Self::Program));
        all.extend(reads);
        all.extend(changes.then_some(Self::Changes));
        all.extend(ask.iter().cloned().map(Self::Service));
        all.extend(passes_on.then(|| Self::PassOn(services(may))));
        all.extend(say.then_some(Self::Say));
        all
    }

    fn icon(&self) -> &'static str {
        match self {
            Self::Program(_) => "square-terminal",
            Self::ReadAll | Self::ReadSome(_) => "file-text",
            Self::Changes => "diff",
            Self::Service(_) => "globe",
            Self::PassOn(_) => "upload",
            Self::Say => "message-square",
        }
    }

    fn words(&self) -> (String, Option<String>) {
        let only = |words: &str| (words.to_owned(), None);
        match self {
            Self::Program(_) => only("Run a program that gives your agents tools"),
            Self::ReadAll => only("Read any file in a thread's worktree"),
            Self::ReadSome(places) => (
                "Read some files in a thread's worktree".to_owned(),
                Some(places.join(", ")),
            ),
            Self::Changes => only("See what a thread changed"),
            Self::Service(host) => match service_name(host) {
                "GitHub" => only("Read what you can see on GitHub"),
                name if name == host => (
                    "Read what you can see in another service".to_owned(),
                    Some(host.clone()),
                ),
                name => (format!("Read what you can see in {name}"), None),
            },
            Self::PassOn(to) => (format!("Send what it reads here to {to}"), None),
            Self::Say => only("Send messages and start threads"),
        }
    }
}

fn marked(all: Vec<Permission>, had: &[Permission]) -> Vec<(Permission, bool)> {
    let all = all.into_iter();
    all.map(|it| {
        let is_new = !had.contains(&it);
        (it, is_new)
    })
    .collect()
}

pub struct Permissions {
    title: String,
    all: Vec<(Permission, bool)>,
}

impl Permissions {
    pub fn of(it: &Extension) -> Self {
        let all = Permission::of(it).into_iter();
        Self {
            title: "Permissions".to_owned(),
            all: all.map(|it| (it, false)).collect(),
        }
    }

    pub fn since(it: &Extension, had: &Extension) -> Self {
        Self {
            all: marked(Permission::of(it), &Permission::of(had)),
            ..Self::of(it)
        }
    }

    pub fn titled(self, title: String) -> Self {
        Self { title, ..self }
    }

    pub fn render(&self, cx: &App) -> AnyElement {
        let rows = self.all.iter().map(|(permission, is_new)| {
            let (words, which) = permission.words();
            let icon = ui::icon(permission.icon()).text_color(look(cx).quiet);
            let words = div()
                .flex_1()
                .min_w_0()
                .line_height(px(20.))
                .child(words)
                .children(which.map(|which| ui::quiet(which, cx).text_size(px(12.))));
            div()
                .flex()
                .gap(px(10.))
                .child(icon.mt(px(2.)))
                .child(words)
                .children(is_new.then(|| ui::tag("New", false, cx)))
        });
        let rows: Vec<_> = rows.collect();
        let none = rows
            .is_empty()
            .then(|| ui::quiet("None", cx).line_height(px(20.)));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .pt(px(6.))
            .pb(px(6.))
            .child(ui::quiet(self.title.clone(), cx).text_size(px(12.)))
            .children(rows)
            .children(none)
            .into_any_element()
    }
}

pub fn names(all: &[&Extension]) -> String {
    let names = all.iter().map(|it| it.is.shown_as().name.clone());
    in_words(&names.collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logos::Assets;
    use meh_proto::extension::GITHUB;
    use std::prelude::v1::test;

    fn said(may: &May, runs: bool) -> Vec<String> {
        let all = Permission::all(may, runs.then(|| "node server.mjs".to_owned())).into_iter();
        all.map(|it| match it.words() {
            (words, Some(which)) => format!("{words}: {which}"),
            (words, None) => words,
        })
        .collect()
    }

    #[test]
    fn everything_one_may_do_has_a_row() {
        assert!(said(&May::default(), false).is_empty());
        let all = May {
            read: Reads::All(true),
            changes: true,
            say: true,
            ask: vec![GITHUB.to_owned(), "mcp.sentry.dev".to_owned()],
        };
        assert_eq!(
            said(&all, true),
            [
                "Run a program that gives your agents tools",
                "Read any file in a thread's worktree",
                "See what a thread changed",
                "Read what you can see on GitHub",
                "Read what you can see in Sentry",
                "Send what it reads here to GitHub and Sentry",
                "Send messages and start threads",
            ]
        );
        for it in Permission::all(&all, Some("node server.mjs".to_owned())) {
            let path = format!("icons/{}.svg", it.icon());
            assert!(matches!(Assets.load(&path), Ok(Some(_))), "{path}");
        }
    }

    #[test]
    fn what_an_update_adds_or_changes_is_marked() {
        let all = |ask: &[&str], runs: &str| {
            let may = May {
                changes: true,
                ask: ask.iter().map(|to| (*to).to_owned()).collect(),
                ..May::default()
            };
            Permission::all(&may, Some(runs.to_owned()))
        };
        let had = all(&[], "node server.mjs");
        let new = |now| {
            let marked = marked(now, &had).into_iter().filter(|(_, is_new)| *is_new);
            marked.map(|(it, _)| it).collect::<Vec<_>>()
        };
        assert_eq!(new(had.clone()), []);
        assert_eq!(
            new(all(&[GITHUB], "node server.mjs")),
            [
                Permission::Service(GITHUB.to_owned()),
                Permission::PassOn("GitHub".to_owned())
            ]
        );
        let other = "node other.mjs";
        assert_eq!(
            new(all(&[], other)),
            [Permission::Program(other.to_owned())]
        );
    }

    #[test]
    fn what_its_author_wrote_never_reads_as_mehs_words() {
        let may = May {
            read: Reads::Under(vec!["coverage/".into(), "lcov.info".into()]),
            ..May::default()
        };
        let read = "Read some files in a thread's worktree: coverage/, lcov.info";
        assert_eq!(said(&may, false), [read]);
        let may = May {
            ask: vec!["mcp.acme.dev".to_owned()],
            ..May::default()
        };
        let asks = "Read what you can see in another service: mcp.acme.dev";
        assert_eq!(said(&may, false), [asks]);
    }
}
