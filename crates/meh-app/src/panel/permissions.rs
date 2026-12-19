use crate::{look::look, ui};
use gpui_kit::*;
use meh_extensions::{API, Extension};
use meh_link::api::extensions::OfferedExtension;
use meh_proto::extension::{Needs, Program, Reads, Scopes};
use serde::Deserialize as _;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Wants {
    scopes: Scopes,
    runs: Option<String>,
    checks: bool,
}

impl From<&Extension> for Wants {
    fn from(it: &Extension) -> Self {
        Self {
            scopes: it.is.scopes.clone(),
            runs: it.program.as_ref().map(Program::words),
            checks: !it.is.tags.is_empty(),
        }
    }
}

impl Wants {
    pub fn of_an_offer(offer: &OfferedExtension) -> Option<Self> {
        let scopes = match &offer.scopes {
            Value::Null => Some(Scopes::default()),
            scopes => Scopes::deserialize(scopes).ok(),
        };
        let (runs, checks) = (offer.runs.clone(), !offer.tags.is_empty());
        let knows_needs = |needs: &String| Needs::named(needs).is_some();
        let is_known = offer.api <= API && offer.needs.iter().all(knows_needs);
        scopes.filter(|_| is_known).map(|scopes| Self {
            scopes,
            runs,
            checks,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Permission {
    Program(String),
    Tags,
    ReadAll,
    ReadSome(Vec<String>),
    Changes,
    Say,
}

impl Permission {
    fn all(
        Wants {
            scopes,
            runs,
            checks,
        }: Wants,
    ) -> Vec<Self> {
        let Scopes { read, changes, say } = &scopes;
        let reads = match read {
            Reads::All(true) => Some(Self::ReadAll),
            Reads::Under(places) if read.is_any() => Some(Self::ReadSome(places.clone())),
            Reads::All(false) | Reads::Under(_) => None,
        };
        let mut all = Vec::new();
        let checks = checks && runs.is_some();
        all.extend(runs.map(Self::Program));
        all.extend(checks.then_some(Self::Tags));
        all.extend(reads);
        all.extend(changes.then_some(Self::Changes));
        all.extend(say.then_some(Self::Say));
        all
    }

    fn icon(&self) -> &'static str {
        match self {
            Self::Program(_) => "square-terminal",
            Self::Tags => "tag",
            Self::ReadAll | Self::ReadSome(_) => "file-text",
            Self::Changes => "diff",
            Self::Say => "message-square",
        }
    }

    fn words(&self) -> (String, Option<String>) {
        let only = |words: &str| (words.to_owned(), None);
        match self {
            Self::Program(_) => only("Run a program that gives your agents tools"),
            Self::Tags => only("See information about your devices"),
            Self::ReadAll => only("Read any file in a thread's worktree"),
            Self::ReadSome(places) => (
                "Read some files in a thread's worktree".to_owned(),
                Some(places.join(", ")),
            ),
            Self::Changes => only("See what a thread changed"),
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
    pub fn of(it: impl Into<Wants>) -> Self {
        let all = Permission::all(it.into()).into_iter();
        Self {
            title: "Permissions".to_owned(),
            all: all.map(|it| (it, false)).collect(),
        }
    }

    pub fn since(it: impl Into<Wants>, had: impl Into<Wants>) -> Self {
        let it = it.into();
        Self {
            all: marked(Permission::all(it.clone()), &Permission::all(had.into())),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logos::Assets;
    use std::prelude::v1::test;

    fn all(scopes: &Scopes, runs: Option<String>) -> Vec<Permission> {
        let scopes = scopes.clone();
        let checks = false;
        Permission::all(Wants {
            scopes,
            runs,
            checks,
        })
    }

    fn said(scopes: &Scopes, runs: bool) -> Vec<String> {
        let all = all(scopes, runs.then(|| "node server.mjs".to_owned())).into_iter();
        all.map(|it| match it.words() {
            (words, Some(which)) => format!("{words}: {which}"),
            (words, None) => words,
        })
        .collect()
    }

    #[test]
    fn everything_one_can_do_has_a_row() {
        assert!(said(&Scopes::default(), false).is_empty());
        let all = Scopes {
            read: Reads::All(true),
            changes: true,
            say: true,
        };
        assert_eq!(
            said(&all, true),
            [
                "Run a program that gives your agents tools",
                "Read any file in a thread's worktree",
                "See what a thread changed",
                "Send messages and start threads",
            ]
        );
        for it in super::Permission::all(Wants {
            scopes: all,
            runs: Some("node server.mjs".to_owned()),
            checks: true,
        }) {
            let path = format!("icons/{}.svg", it.icon());
            assert!(matches!(Assets.load(&path), Ok(Some(_))), "{path}");
        }
    }

    #[test]
    fn what_an_update_adds_or_changes_is_marked() {
        let all = |say: bool, runs: &str| {
            let scopes = Scopes {
                changes: true,
                say,
                ..Scopes::default()
            };
            let (runs, checks) = (Some(runs.to_owned()), false);
            Permission::all(Wants {
                scopes,
                runs,
                checks,
            })
        };
        let had = all(false, "node server.mjs");
        let new = |now| {
            let marked = marked(now, &had).into_iter().filter(|(_, is_new)| *is_new);
            marked.map(|(it, _)| it).collect::<Vec<_>>()
        };
        assert_eq!(new(had.clone()), []);
        assert_eq!(new(all(true, "node server.mjs")), [Permission::Say]);
        let other = "node other.mjs";
        assert_eq!(
            new(all(false, other)),
            [Permission::Program(other.to_owned())]
        );
    }

    #[test]
    fn what_its_author_wrote_never_reads_as_mehs_words() {
        let scopes = Scopes {
            read: Reads::Under(vec!["coverage/".into(), "lcov.info".into()]),
            ..Scopes::default()
        };
        let read = "Read some files in a thread's worktree: coverage/, lcov.info";
        assert_eq!(said(&scopes, false), [read]);
    }
}
