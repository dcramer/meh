use crate::shell::Shell;
use gpui_kit::App;
use meh_client::extensions::Kind;
use meh_proto::{
    extension::{Kept, Ours, is_experimental, name_of, ours_in},
    profile::Harness,
};
use serde_json::Value;

pub fn in_words(all: &[String]) -> String {
    match all {
        [some @ .., last] if !some.is_empty() => format!("{} and {last}", some.join(", ")),
        _ => all.concat(),
    }
}

fn trust(so_only: &str) -> String {
    format!("Its program can do anything you can, so only {so_only} if you trust who made it.")
}

fn its_command(it: &Kept) -> Vec<(String, String)> {
    let program = it.program.iter();
    let commands = program.map(|it| ("The program".to_owned(), it.command.clone()));
    commands.collect()
}

pub fn to_let_run(it: &Kept) -> (String, Vec<(String, String)>) {
    let text = format!("Only in this thread. {}", trust("let it"));
    (text, its_command(it))
}

pub fn to_agree_to(it: &Kept) -> (String, Vec<(String, String)>) {
    let ours = ours_in(&it.manifest).ok();
    let only_a_page = ours.as_ref().filter(|ours| ours.panel.is_none());
    let everywhere = if only_a_page.is_some_and(|its| its.page_of_a_project().is_some()) {
        "You'll have it for every project. Search for it to open it."
    } else if only_a_page.is_some_and(|its| its.page_of_its_account().is_some()) {
        "Search for it to open it."
    } else {
        "You'll have it in every thread."
    };
    let text = match it.program {
        Some(_) => format!("{everywhere} {}", trust("keep it")),
        None => everywhere.to_owned(),
    };
    (text, its_command(it))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stands {
    Works,
    NeedsANewerMeh,
    NeedsANewerGateway,
    Broken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub about: String,
    pub is_experimental: bool,
    pub agent: Option<Harness>,
    pub kind: Kind,
    pub stands: Stands,
}

impl Listed {
    fn of(id: &str, kept: &Kept, has_an_older_gateway: bool) -> Self {
        let manifest: Value = serde_json::from_str(&kept.manifest).unwrap_or_default();
        let is_newer = kept.needs_a_newer_meh();
        let ours = ours_in(&kept.manifest);
        let is_drawn = |ours: &Ours| !ours.drawn_parts().is_empty();
        let lacks_views = has_an_older_gateway && ours.as_ref().is_ok_and(is_drawn);
        Self {
            id: id.to_owned(),
            name: kept.name().unwrap_or_else(|| name_of(id).to_owned()),
            icon: kept.icon().unwrap_or_else(|| "puzzle".to_owned()),
            about: manifest["description"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            is_experimental: is_experimental(&kept.manifest),
            agent: kept.agent(id),
            kind: ours.as_ref().map_or(Kind::Tool, Kind::of),
            stands: match ours {
                _ if kept.mark.is_empty() || lacks_views => Stands::NeedsANewerGateway,
                _ if is_newer => Stands::NeedsANewerMeh,
                Err(_) => Stands::Broken,
                Ok(_) => Stands::Works,
            },
        }
    }
}

impl Shell {
    pub fn listed_extensions(&self, cx: &App) -> Vec<Listed> {
        let hub = self.hub.read(cx);
        let (index, is_older) = (&hub.index, hub.board.cant_ask_for_views());
        let all = index.state.extensions.iter();
        let shown = all.filter(|(id, _)| index.state.shows(id));
        shown
            .map(|(id, kept)| Listed::of(id, kept, is_older))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::{API, Package};
    use serde_json::json;

    fn toy(name: &str, api: u32) -> Package {
        let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
            "api": api, "panel": {"name": name, "icon": "box"},
        }}});
        Package::new(manifest.to_string(), "")
    }

    #[test]
    fn a_program_is_shown_and_you_are_asked_to_trust_it() {
        let mut package = toy("Toy", API);
        let (text, commands) = to_agree_to(&Kept::without_files(&package));
        assert!(!text.contains("trust") && commands.is_empty(), "{text}");
        let servers = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
        let servers = servers.to_string().into();
        package.files.insert("mcp.json".to_owned(), servers);
        let it = Kept::without_files(&package);
        let (text, commands) = to_agree_to(&it);
        assert!(text.contains("only keep it if you trust"), "{text}");
        let [(_, command)] = &commands[..] else {
            panic!("{commands:?}")
        };
        assert_eq!(command, "node a.mjs");
        let (text, same_commands) = to_let_run(&it);
        assert!(text.contains("only let it if you trust"), "{text}");
        assert_eq!(same_commands, commands);
    }

    #[test]
    fn one_with_only_a_page_says_where_it_will_be_and_is_listed_by_its_name() {
        let with = |ours: Value| {
            let extensions = json!({"tools.meh": ours});
            let manifest = json!({"name": "toy", "description": "A toy", "extensions": extensions});
            Kept::without_files(&Package::new(manifest.to_string(), ""))
        };
        let mut page = json!({"name": "States", "icon": "columns-3"});
        let its = with(json!({"api": API, "page": page}));
        let (text, _) = to_agree_to(&its);
        assert!(text.contains("for every project"), "{text}");
        assert_eq!(Listed::of("own:toy", &its, false).name, "States");
        page["of"] = json!("account");
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer"}});
        let of_account = with(json!({"api": API, "page": page, "account": account}));
        assert_eq!(to_agree_to(&of_account).0, "Search for it to open it.");
    }

    #[test]
    fn one_that_doesnt_work_is_still_known_by_its_name_and_says_what_it_needs() {
        let asks_sentry = json!({"name": "errors", "description": "", "extensions": {"tools.meh": {
            "api": API, "panel": {"name": "Sentry", "icon": "bug"}, "scopes": {"ask": ["mcp.sentry.dev"]},
        }}});
        let errors = Package::new(asks_sentry.to_string(), "");
        let kept = |package: &Package| Kept::without_files(package);
        let from_an_older_gateway = serde_json::to_value(toy("Old", API)).unwrap();
        let old: Kept = serde_json::from_value(from_an_older_gateway).unwrap();
        for (id, its, is_older, name, stands) in [
            (
                "own:bad",
                kept(&Package::new("{", "")),
                false,
                "bad",
                Stands::Broken,
            ),
            ("own:errors", kept(&errors), false, "Sentry", Stands::Broken),
            (
                "own:toy",
                kept(&toy("Toy", API)),
                false,
                "Toy",
                Stands::Works,
            ),
            (
                "own:toy",
                kept(&toy("Toy", API)),
                true,
                "Toy",
                Stands::NeedsANewerGateway,
            ),
            (
                "own:newer",
                kept(&toy("Newer", API + 1)),
                false,
                "Newer",
                Stands::NeedsANewerMeh,
            ),
            ("own:old", old, false, "Old", Stands::NeedsANewerGateway),
        ] {
            let listed = Listed::of(id, &its, is_older);
            assert_eq!(
                (listed.name.as_str(), listed.stands),
                (name, stands),
                "{id}"
            );
        }
    }
}
