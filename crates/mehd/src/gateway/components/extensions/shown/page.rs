use super::{
    Kind, Listed, Shown,
    asking::source_of,
    button,
    devices::{Service, once_added, works_somewhere},
    permissions::{Wants, and, line},
};
use crate::now_ms;
use meh_link::{
    api::{
        Index,
        extensions::shown::{Button, Choice, Does, Gets, Page, Question, Source},
        settings::Change,
        updates::UpdateCommand,
    },
    servers::quoted,
    shared::{GITHUB, State, UsedIn},
    stops::what_turning_off_stops,
};
use meh_proto::{
    extension::{ExtensionId, Kept, is_own, ours_in},
    id::{ConnectorId, DeviceId},
    words,
};

const MOST_NAMED: usize = 3;
const EVERYWHERE: &str = "In every project";

impl Shown {
    pub(in super::super) fn page(&self, id: ExtensionId) -> Option<Page> {
        let index = &self.index;
        let kept = index.state.extensions.get(id.as_str());
        let kept = kept.filter(|_| index.state.shows(id.as_str()))?;
        let listed = Listed::of(id.as_str(), kept);
        let account = kept.account();
        let service = Service::of(index, id);
        let site = account.as_ref().map(|its| its.signs_in_at().to_owned());
        let site = site.or_else(|| service.as_ref()?.host());
        let is_told = matches!(listed.kind, Kind::Agent | Kind::Provider);
        let also: Vec<_> = account
            .iter()
            .flat_map(|its| its.also_used_at().map(str::to_owned))
            .collect();
        let wants = Wants::of(id.as_str(), kept);
        let does = wants.map(|wants| wants.asked(&index.state, None));
        let mut buttons: Vec<_> = self
            .updates()
            .filter(|it| it.offer.id == id.as_str())
            .map(|it| self.update_to(it))
            .collect();
        let source = kept.source.as_ref().map(source_of);
        let runs = source
            .as_ref()
            .and(kept.program.as_ref())
            .map(|program| program.command.clone());
        buttons.push(self.removes(id, &listed.name, source.clone(), runs.clone()));
        let its = self.where_it_runs(id);
        let its = its.map(|its| its.shown(id, self.may_change));
        let devices = its.as_ref().map_or(&[][..], |its| &its.devices);
        let agent = self.its_agent(id, devices);
        Some(Page {
            name: listed.name,
            icon: listed.icon,
            is_experimental: listed.is_experimental,
            about: site.or_else(|| is_told.then(|| listed.about.clone())),
            trouble: listed
                .stands
                .why_idle()
                .map(|says| says.words)
                .or_else(|| self.why_it_isnt_updated(id, kept)),
            buttons: buttons
                .into_iter()
                .filter_map(|button| self.if_it_may(button))
                .collect(),
            also_used_at: (!also.is_empty()).then(|| words::all(&also)),
            runs_on: its,
            gets: service.map_or_else(Vec::new, |its| self.gets(id, kept, &its)),
            options: self.options_of(kept),
            may: does.as_ref().map(|does| does.may.clone()),
            brings: does.map(|does| does.brings).unwrap_or_default(),
            once_added: once_added(index, id),
            works: works_somewhere(index, id),
            agent,
            source,
            runs,
        })
    }

    fn options_of(&self, kept: &Kept) -> Vec<Choice> {
        let all = kept.options().into_iter().filter(|_| self.may_change);
        let all = all.map(|(option, its)| Choice {
            option,
            name: its.name,
            about: its.about,
        });
        all.collect()
    }

    fn removes(
        &self,
        extension: ExtensionId,
        name: &str,
        source: Option<Source>,
        runs: Option<String>,
    ) -> Button {
        let extensions = runs.map(super::permissions::removed_program);
        let asks = Question {
            title: format!("Remove {name}?"),
            text: what_removing_does(&self.index, extension, now_ms()),
            button: "Remove".to_owned(),
            source,
            extensions: extensions.into_iter().collect(),
            ..Question::default()
        };
        Button {
            asks: Some(asks),
            ..button("Remove", "Remove".to_owned(), Does::Removes { extension })
        }
    }

    fn gets(&self, id: ExtensionId, kept: &Kept, service: &Service) -> Vec<Gets> {
        let state = &self.index.state;
        let tools = kept.service.as_ref().map(|its| {
            let host = service.host().unwrap_or_default();
            let server = format!("The MCP server {}, at {host}", quoted(&its.name));
            let does = Does::ChecksTools { extension: id };
            let again = button("Check again", "Check again".to_owned(), does);
            let again = service.has_trouble().then_some(again);
            Gets {
                line: and(line("wrench", "Tools for your agents"), server),
                says: where_its_tools_are(state, id, kept, service).to_owned(),
                button: again.and_then(|again| self.if_it_may(again)),
            }
        });
        let commands = kept.commands().into_keys().map(|name| {
            let its = line("terminal", format!("The {name} command"));
            let line = and(its, about_command(&self.index, id, &name));
            match self.newest_command(id.as_str(), &name) {
                Some(version) => Gets {
                    line,
                    says: format!("{version} is out"),
                    button: self.if_it_may(updates_command(name)),
                },
                None => Gets {
                    line,
                    says: where_its_command_is(state, id, &name, service),
                    button: None,
                },
            }
        });
        let also = service.also().iter();
        let also = also.filter_map(|id| self.also_a_connector(*id));
        tools.into_iter().chain(commands).chain(also).collect()
    }

    fn also_a_connector(&self, connector: ConnectorId) -> Option<Gets> {
        let state = &self.index.state;
        let its = state.connectors.get(&connector)?;
        let limited_to = (!its.used_in.projects).then(|| its.used_in.words(state));
        let does = Does::RemovesConnector { connector };
        let name = &its.name;
        let remove = button("Remove", format!("Remove the connector {name}"), does);
        let says = line("plug", format!("You also have a {name} connector"));
        Some(Gets {
            line: match limited_to {
                Some(limited_to) => and(says, limited_to),
                None => says,
            },
            says: String::new(),
            button: self.if_it_may(remove),
        })
    }
}

fn updates_command(command: String) -> Button {
    let name = format!("Update the {command} command");
    button(
        "Update",
        name,
        Does::UpdatesCommand(UpdateCommand { command }),
    )
}

fn where_its_tools_are(
    state: &State,
    id: ExtensionId,
    kept: &Kept,
    service: &Service,
) -> &'static str {
    match kept.needs_its_account() && service.wants_sign_in.is_some() {
        true => "",
        false => where_its_used(state, id),
    }
}

fn where_its_used(state: &State, id: ExtensionId) -> &'static str {
    match state.used_in(id.into()) == Some(&UsedIn::default()) {
        true => EVERYWHERE,
        false => "",
    }
}

fn what_it_may(id: ExtensionId) -> &'static str {
    match id.as_str() {
        GITHUB => "Agents read, change and merge as you, in every repository you can",
        _ => "It can do anything your sign-in can",
    }
}

fn about_command(index: &Index, id: ExtensionId, name: &str) -> String {
    let has_its_own = |id: &DeviceId| {
        let its = index.workers.get(id);
        its.is_some_and(|its| its.extensions.own_commands.contains(name))
    };
    let devices = index.state.devices.iter();
    let own = devices.filter(|(id, _)| has_its_own(id));
    let own: Vec<_> = own.map(|(_, device)| device.name.clone()).collect();
    let all = what_it_may(id);
    match own.len() {
        0 => all.to_owned(),
        1 => format!("{all}. {} uses its own", own[0]),
        _ => format!("{all}. {} use their own", words::some(&own, MOST_NAMED)),
    }
}

fn where_its_command_is(state: &State, id: ExtensionId, name: &str, its: &Service) -> String {
    match state.whose_command(name) {
        Some(another) if another != id => {
            format!("{} brings it", state.extension_name(another.as_str()))
        }
        _ if its.wants_sign_in.is_some() => String::new(),
        _ => where_its_used(state, id).to_owned(),
    }
}

fn what_removing_does(index: &Index, id: ExtensionId, now_ms: u64) -> String {
    let kept = index.state.extensions.get(id.as_str());
    let kind = kept.and_then(|kept| ours_in(&kept.manifest).ok());
    let kind = kind.map(|ours| Kind::of(&ours));
    let is_offered = !is_own(id.as_str()) || kept.is_some_and(|kept| kept.release.is_some());
    let extension = id.to_string();
    let stops = what_turning_off_stops(index, &Change::RemoveExtension { extension }, now_ms);
    let what = match kind {
        _ if kept.is_some_and(|it| it.source.is_some()) => {
            "This removes it from all your devices, with its sign-in, notes and settings."
        }
        _ if !is_offered => "It goes for good, with its notes, from all your devices.",
        Some(Kind::Agent) if stops.is_some() => "Your profiles stay.",
        Some(Kind::Agent) => "Your profiles stay, and you can add it back.",
        Some(Kind::Provider) => "Your keys stay, and you can add it back.",
        _ if index.state.accounts.contains_key(&id) => {
            "This signs you out and forgets its settings. You can add it back."
        }
        _ => "This forgets its settings. You can add it back.",
    };
    let all = stops.as_deref().into_iter().chain([what]);
    all.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{
            WorkerInfo,
            connectors::{ConnectorState, WayIn},
            extensions::ExtensionsThere,
        },
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };
    use meh_proto::extension::Package;
    use serde_json::json;

    #[test]
    fn removing_one_says_what_goes_and_if_it_can_come_back() {
        let mut index = Index::default();
        let says = |index: &Index, id: &str| what_removing_does(index, id.parse().unwrap(), 1);
        let mut keeps = |id: &str, manifest: &str, release: Option<&str>| {
            let mut kept = Kept::without_files(&Package::new(manifest.to_owned(), ""));
            kept.release = release.map(str::to_owned);
            index.state.extensions.insert(id.to_owned(), kept);
        };
        keeps("codex", meh_bundle::manifest("codex"), Some("1.0.0"));
        keeps("own:mine", "{}", None);
        keeps("own:web", "{}", Some("1.0.0"));
        assert!(says(&index, "own:mine").contains("for good"));
        assert!(says(&index, "codex").starts_with("Your profiles stay"));
        let back = "This forgets its settings. You can add it back.";
        assert_eq!(says(&index, "own:web"), back);
        let web = "own:web".parse().unwrap();
        index.state.accounts.insert(web, Default::default());
        assert!(says(&index, "own:web").contains("signs you out"));
    }

    fn signed_in() -> ConnectorState {
        let way_in = WayIn::SignedIn {
            who: None,
            since_ms: None,
        };
        ConnectorState {
            way_in,
            ..ConnectorState::default()
        }
    }

    fn is(index: &mut Index, id: ExtensionId, way_in: WayIn) {
        let its = index.services.entry(id.to_string()).or_default();
        its.way_in = way_in;
    }

    fn brings_acme(
        index: &mut Index,
        id: &str,
        on_since_ms: u64,
        url: Option<&str>,
    ) -> ExtensionId {
        let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": "0a".repeat(32)}});
        let mut account = json!({
            "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token",
            "client": "c1", "hosts": {"acme.dev": "Bearer"},
        });
        if url.is_none() {
            account["commands"] = json!({"acme": {"version": "1.2.3", "get": get}});
        }
        let ours = json!({"api": 11, "name": id.to_uppercase(), "account": account});
        let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
        let mut package = Package::new(manifest.to_string(), "");
        if let Some(url) = url {
            let servers = json!({"mcpServers": {"acme": {"type": "http", "url": url}}});
            let servers = servers.to_string().into();
            package.files.insert("mcp.json".to_owned(), servers);
        }
        let mut kept = Kept::without_files(&package);
        kept.on_since_ms = on_since_ms;
        index.state.extensions.insert(id.to_owned(), kept);
        id.parse().unwrap()
    }

    #[test]
    fn it_says_who_gets_an_extensions_tools_and_that_nobody_does_before_a_sign_in() {
        let mut index = Index::default();
        let id = brings_acme(&mut index, "own:acme", 1, Some("https://acme.dev/mcp"));
        let says = |index: &Index, id: ExtensionId| {
            let kept = &index.state.extensions[id.as_str()];
            let service = Service::of(index, id).unwrap();
            where_its_tools_are(&index.state, id, kept, &service)
        };
        is(&mut index, id, WayIn::NotSignedIn);
        assert_eq!(says(&index, id), "");
        index.services.insert(id.to_string(), signed_in());
        assert_eq!(says(&index, id), "In every project");
        is(&mut index, id, WayIn::Expired { who: None });
        assert_eq!(says(&index, id), "");
        let elsewhere = "https://mcp.other.dev/mcp";
        let elsewhere = brings_acme(&mut index, "own:else", 1, Some(elsewhere));
        is(&mut index, elsewhere, WayIn::Nothing);
        assert_eq!(
            says(&index, elsewhere),
            "In every project",
            "it needs no sign-in"
        );
    }

    #[test]
    fn one_with_only_a_command_says_who_gets_it() {
        let mut index = Index::default();
        let id = brings_acme(&mut index, "own:b", 1, None);
        let says = |index: &Index, id: ExtensionId| {
            let service = Service::of(index, id).unwrap();
            where_its_command_is(&index.state, id, "acme", &service)
        };
        is(&mut index, id, WayIn::NotSignedIn);
        assert_eq!(says(&index, id), "", "nobody can use it yet");
        index.services.insert(id.to_string(), signed_in());
        assert_eq!(says(&index, id), "", "where it's used says it");
        let mut everywhere = index.clone();
        let used_in = &mut everywhere.state.extensions_used_in;
        used_in.insert(id.to_string(), UsedIn::default());
        assert_eq!(says(&everywhere, id), "In every project");
        let mut removed = index.clone();
        removed.state.extensions_off.insert(id.to_string());
        assert!(Service::of(&removed, id).is_none());
        is(&mut index, id, WayIn::Expired { who: None });
        assert_eq!(says(&index, id), "");
        let later = brings_acme(&mut index, "own:a", 2, None);
        is(&mut index, later, WayIn::NotSignedIn);
        assert_eq!(says(&index, later), "OWN:B brings it");
        index.state.extensions_off.insert("own:b".to_owned());
        assert_eq!(says(&index, later), "", "it's its own now");
    }

    #[test]
    fn a_command_says_which_devices_use_their_own() {
        let mut index = Index::default();
        let has = |index: &mut Index, at: u64, name: &str| {
            let id = DeviceId::made_at(at);
            let key = DeviceKey::generate().public();
            let device = Device::new(name.to_owned(), DeviceKind::Computer, key);
            index.state.devices.insert(id, device);
            let extensions = ExtensionsThere {
                own_commands: ["sentry".to_owned()].into(),
                ..ExtensionsThere::default()
            };
            let info = WorkerInfo {
                extensions,
                ..WorkerInfo::default()
            };
            index.workers.insert(id, info);
        };
        let [sentry, github] = ["sentry", GITHUB].map(|id| id.parse().unwrap());
        let all = "It can do anything your sign-in can";
        assert_eq!(about_command(&index, sentry, "sentry"), all);
        has(&mut index, 1, "atlas");
        assert_eq!(
            about_command(&index, sentry, "sentry"),
            format!("{all}. atlas uses its own")
        );
        let its = "Agents read, change and merge as you, in every repository you can";
        assert_eq!(about_command(&index, github, "gh"), its);
        has(&mut index, 2, "gpu-01");
        let both = format!("{all}. atlas and gpu-01 use their own");
        assert_eq!(about_command(&index, sentry, "sentry"), both);
    }
}
