use super::{
    ExtensionKind, ExtensionSummary, ExtensionViewModel, button,
    devices::{ServiceStatus, is_usable, post_add_step},
    permissions::{RequestedPermissions, append_detail, permission_line},
    prompts::git_source_info,
};
use crate::now_ms;
use meh_link::{
    api::{
        Index,
        extensions::view_model::{
            Button, Choice, ChosenServer, ExtensionAction, ExtensionPageView, Gets,
        },
        permissions::{Question, Source},
        settings::Change,
        updates::UpdateCommand,
    },
    disruption::what_turning_off_stops,
    servers::quoted,
    shared::{GITHUB, ProjectScope, State},
};
use meh_proto::{
    extension::{ExtensionId, InstalledExtension, Origin, is_own, ours_in},
    formatting,
    id::{ConnectorId, DeviceId},
};

const MAX_NAMED_DEVICES: usize = 3;
const ALL_PROJECTS_LABEL: &str = "In every project";

impl ExtensionViewModel {
    pub(in super::super) fn page(&self, id: ExtensionId) -> Option<ExtensionPageView> {
        let index = &self.index;
        let kept = index.state.extensions.get(id.as_str());
        let kept = kept.filter(|_| index.state.shows(id.as_str()))?;
        let summary = ExtensionSummary::from_kept(id.as_str(), kept);
        let account = kept.account();
        let service = ServiceStatus::for_extension(index, id);
        let site = account
            .as_ref()
            .map(|account| account.signs_in_at().to_owned())
            .or_else(|| kept.only_host());
        let show_description =
            matches!(summary.kind, ExtensionKind::Agent | ExtensionKind::Provider);
        let also: Vec<_> = account
            .iter()
            .flat_map(|account| account.also_used_at().map(str::to_owned))
            .collect();
        let permissions = RequestedPermissions::from_kept(id.as_str(), kept);
        let asked = permissions.map(|permissions| permissions.to_asked(&index.state, None));
        let mut buttons: Vec<_> = self
            .available_updates()
            .filter(|entry| entry.offer.id == id.as_str())
            .map(|entry| self.update_button(entry))
            .collect();
        let source = kept.source.as_ref().map(git_source_info);
        let runs = source
            .as_ref()
            .and(kept.program.as_ref())
            .map(|program| program.command.clone());
        buttons.push(self.remove_button(id, &summary.name, source.clone(), runs.clone()));
        let placement = self.device_placement(id);
        let placement = placement.map(|placement| placement.into_wire(id, self.can_manage));
        let devices = placement.as_ref().map_or(&[][..], |p| &p.devices);
        let agent = self.agent_section(id, devices);
        Some(ExtensionPageView {
            name: summary.name,
            icon: summary.icon,
            is_experimental: summary.is_experimental,
            about: site.or_else(|| show_description.then(|| summary.about.clone())),
            trouble: summary
                .compatibility
                .status_message()
                .map(|status| status.words)
                .or_else(|| self.update_blocked_reason(id, kept)),
            buttons: buttons
                .into_iter()
                .filter_map(|button| self.if_admin(button))
                .collect(),
            also_used_at: (!also.is_empty()).then(|| formatting::all(&also)),
            runs_on: placement,
            gets: service.map_or_else(Vec::new, |service| self.provided_items(id, kept, &service)),
            options: self.extension_options(kept),
            server: self.chosen_server(id, kept),
            may: asked.as_ref().map(|asked| asked.may.clone()),
            brings: asked.map(|asked| asked.brings).unwrap_or_default(),
            once_added: post_add_step(index, id),
            works: is_usable(index, id),
            agent,
            source,
            runs,
        })
    }

    fn chosen_server(&self, id: ExtensionId, kept: &InstalledExtension) -> Option<ChosenServer> {
        let usual = self.usual_hosts.get(id.as_str()).cloned();
        let usual = usual.filter(|_| self.can_manage && kept.origin() == Origin::Meh)?;
        let host = kept.only_host()?;
        let signs_in = kept.account().is_some();
        Some(ChosenServer {
            host,
            usual,
            signs_in,
        })
    }

    fn extension_options(&self, kept: &InstalledExtension) -> Vec<Choice> {
        let all = kept.options().into_iter().filter(|_| self.can_manage);
        let all = all.map(|(option, info)| Choice {
            option,
            name: info.name,
            about: info.about,
        });
        all.collect()
    }

    fn remove_button(
        &self,
        extension: ExtensionId,
        name: &str,
        source: Option<Source>,
        runs: Option<String>,
    ) -> Button {
        let extensions = runs.map(super::permissions::removed_program);
        let asks = Question {
            title: format!("Remove {name}?"),
            text: removal_warning(&self.index, extension, now_ms()),
            button: "Remove".to_owned(),
            source,
            extensions: extensions.into_iter().collect(),
            ..Question::default()
        };
        Button {
            asks: Some(asks),
            ..button(
                "Remove",
                "Remove".to_owned(),
                ExtensionAction::Removes { extension },
            )
        }
    }

    fn provided_items(
        &self,
        id: ExtensionId,
        kept: &InstalledExtension,
        service: &ServiceStatus,
    ) -> Vec<Gets> {
        let state = &self.index.state;
        let tools = kept.service.as_ref().map(|svc| {
            let server = format!("The MCP server {}, at {}", quoted(&svc.name), svc.host());
            let does = ExtensionAction::ChecksTools { extension: id };
            let retry = button("Check again", "Check again".to_owned(), does);
            let retry = service.has_errors().then_some(retry);
            Gets {
                line: append_detail(permission_line("wrench", "Tools for your agents"), server),
                says: tools_scope_label(state, id, kept, service).to_owned(),
                button: retry.and_then(|retry| self.if_admin(retry)),
            }
        });
        let commands = kept.commands().into_keys().map(|name| {
            let label = permission_line("terminal", format!("The {name} command"));
            let line = append_detail(label, command_description(&self.index, id, &name));
            match self.newest_command(id.as_str(), &name) {
                Some(version) => Gets {
                    line,
                    says: format!("{version} is available"),
                    button: self.if_admin(update_command_button(name)),
                },
                None => Gets {
                    line,
                    says: command_scope_label(state, id, &name, service),
                    button: None,
                },
            }
        });
        let extra = service.extra_connectors().iter();
        let extra = extra.filter_map(|id| self.duplicate_connector_item(*id));
        tools.into_iter().chain(commands).chain(extra).collect()
    }

    fn duplicate_connector_item(&self, connector: ConnectorId) -> Option<Gets> {
        let state = &self.index.state;
        let entry = state.connectors.get(&connector)?;
        let limited_to = (!entry.used_in.projects).then(|| entry.used_in.words(state));
        let does = ExtensionAction::RemovesConnector { connector };
        let name = &entry.name;
        let remove = button("Remove", format!("Remove the connector {name}"), does);
        let label = permission_line(
            meh_proto::icons::CONNECTOR,
            format!("You also have a {name} connector"),
        );
        Some(Gets {
            line: match limited_to {
                Some(limited_to) => append_detail(label, limited_to),
                None => label,
            },
            says: String::new(),
            button: self.if_admin(remove),
        })
    }
}

fn update_command_button(command: String) -> Button {
    let name = format!("Update the {command} command");
    button(
        "Update",
        name,
        ExtensionAction::UpdatesCommand(UpdateCommand { command }),
    )
}

fn tools_scope_label(
    state: &State,
    id: ExtensionId,
    kept: &InstalledExtension,
    service: &ServiceStatus,
) -> &'static str {
    match kept.needs_its_account() && service.sign_in_prompt.is_some() {
        true => "",
        false => usage_scope_label(state, id),
    }
}

fn usage_scope_label(state: &State, id: ExtensionId) -> &'static str {
    match state.used_in(id.into()) == Some(&ProjectScope::default()) {
        true => ALL_PROJECTS_LABEL,
        false => "",
    }
}

fn command_capability_note(id: ExtensionId) -> &'static str {
    match id.as_str() {
        GITHUB => "Agents have the same access to your repositories as you, including merging",
        _ => "It has the same access as your account",
    }
}

fn command_description(index: &Index, id: ExtensionId, name: &str) -> String {
    let uses_own_binary = |id: &DeviceId| {
        let worker = index.workers.get(id);
        worker.is_some_and(|worker| worker.extensions.own_commands.contains(name))
    };
    let devices = index.state.devices.iter();
    let own = devices.filter(|(id, _)| uses_own_binary(id));
    let own: Vec<_> = own.map(|(_, device)| device.name.clone()).collect();
    let note = command_capability_note(id);
    match own.len() {
        0 => note.to_owned(),
        1 => format!("{note}. {} uses its own version", own[0]),
        _ => format!(
            "{note}. {} use their own versions",
            formatting::some(&own, MAX_NAMED_DEVICES)
        ),
    }
}

fn command_scope_label(
    state: &State,
    id: ExtensionId,
    name: &str,
    service: &ServiceStatus,
) -> String {
    match state.whose_command(name) {
        Some(other) if other != id => {
            format!("Provided by {}", state.extension_name(other.as_str()))
        }
        _ if service.sign_in_prompt.is_some() => String::new(),
        _ => usage_scope_label(state, id).to_owned(),
    }
}

fn removal_warning(index: &Index, id: ExtensionId, now_ms: u64) -> String {
    let kept = index.state.extensions.get(id.as_str());
    let kind = kept.and_then(|kept| ours_in(&kept.manifest).ok());
    let kind = kind.map(|ours| ExtensionKind::from_manifest(&ours));
    let is_offered = !is_own(id.as_str()) || kept.is_some_and(|kept| kept.release.is_some());
    let extension = id.to_string();
    let stops = what_turning_off_stops(index, &Change::RemoveExtension { extension }, now_ms);
    let consequence = match kind {
        _ if kept.is_some_and(|entry| entry.source.is_some()) => {
            "This removes it from all your devices, with its sign-in, notes and settings."
        }
        _ if !is_offered => {
            "This permanently deletes the extension and its notes from all your devices."
        }
        Some(ExtensionKind::Agent) if stops.is_some() => "Your profiles stay.",
        Some(ExtensionKind::Agent) => "Your profiles stay, and you can add it back.",
        Some(ExtensionKind::Provider) => "Your keys stay, and you can add it back.",
        _ if index.state.accounts.contains_key(&id) => {
            "This signs you out and deletes its settings. You can add it back."
        }
        _ => "This deletes its settings. You can add it back.",
    };
    let all = stops.as_deref().into_iter().chain([consequence]);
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
    fn removal_warning_reflects_origin_and_reinstallability() {
        let mut index = Index::default();
        let warn = |index: &Index, id: &str| removal_warning(index, id.parse().unwrap(), 1);
        let mut install = |id: &str, manifest: &str, release: Option<&str>| {
            let mut kept =
                InstalledExtension::without_files(&Package::new(manifest.to_owned(), ""));
            kept.release = release.map(str::to_owned);
            index.state.extensions.insert(id.to_owned(), kept);
        };
        install("codex", meh_bundle::manifest("codex"), Some("1.0.0"));
        install("own:mine", "{}", None);
        install("own:web", "{}", Some("1.0.0"));
        assert!(warn(&index, "own:mine").contains("permanently"));
        assert!(warn(&index, "codex").starts_with("Your profiles stay"));
        let back = "This deletes its settings. You can add it back.";
        assert_eq!(warn(&index, "own:web"), back);
        let web = "own:web".parse().unwrap();
        index.state.accounts.insert(web, Default::default());
        assert!(warn(&index, "own:web").contains("signs you out"));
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

    fn set_way_in(index: &mut Index, id: ExtensionId, way_in: WayIn) {
        let service = index.services.entry(id.to_string()).or_default();
        service.way_in = way_in;
    }

    fn install_acme(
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
        let mut kept = InstalledExtension::without_files(&package);
        kept.on_since_ms = on_since_ms;
        index.state.extensions.insert(id.to_owned(), kept);
        id.parse().unwrap()
    }

    #[test]
    fn tools_scope_label_stays_empty_until_required_sign_in_succeeds() {
        let mut index = Index::default();
        let id = install_acme(&mut index, "own:acme", 1, Some("https://acme.dev/mcp"));
        let label = |index: &Index, id: ExtensionId| {
            let kept = &index.state.extensions[id.as_str()];
            let service = ServiceStatus::for_extension(index, id).unwrap();
            tools_scope_label(&index.state, id, kept, &service)
        };
        set_way_in(&mut index, id, WayIn::NotSignedIn);
        assert_eq!(label(&index, id), "");
        index.services.insert(id.to_string(), signed_in());
        assert_eq!(label(&index, id), "In every project");
        set_way_in(&mut index, id, WayIn::Expired { who: None });
        assert_eq!(label(&index, id), "");
        let other_host = "https://mcp.other.dev/mcp";
        let other = install_acme(&mut index, "own:else", 1, Some(other_host));
        set_way_in(&mut index, other, WayIn::Nothing);
        assert_eq!(
            label(&index, other),
            "In every project",
            "it needs no sign-in"
        );
    }

    #[test]
    fn command_scope_label_handles_sign_in_and_conflicting_owners() {
        let mut index = Index::default();
        let id = install_acme(&mut index, "own:b", 1, None);
        let label = |index: &Index, id: ExtensionId| {
            let service = ServiceStatus::for_extension(index, id).unwrap();
            command_scope_label(&index.state, id, "acme", &service)
        };
        set_way_in(&mut index, id, WayIn::NotSignedIn);
        assert_eq!(label(&index, id), "", "nobody can use it yet");
        index.services.insert(id.to_string(), signed_in());
        assert_eq!(label(&index, id), "", "where it's used says it");
        let mut everywhere = index.clone();
        let used_in = &mut everywhere.state.extensions_used_in;
        used_in.insert(id.to_string(), ProjectScope::default());
        assert_eq!(label(&everywhere, id), "In every project");
        set_way_in(&mut index, id, WayIn::Expired { who: None });
        assert_eq!(label(&index, id), "");
        let later = install_acme(&mut index, "own:a", 2, None);
        set_way_in(&mut index, later, WayIn::NotSignedIn);
        assert_eq!(label(&index, later), "Provided by OWN:B");
        index.state.extensions_off.insert("own:b".to_owned());
        assert_eq!(label(&index, later), "", "it's its own now");
    }

    #[test]
    fn command_description_lists_devices_with_local_binary() {
        let mut index = Index::default();
        let add_device = |index: &mut Index, at: u64, name: &str| {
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
        let default_note = "It has the same access as your account";
        assert_eq!(command_description(&index, sentry, "sentry"), default_note);
        add_device(&mut index, 1, "atlas");
        assert_eq!(
            command_description(&index, sentry, "sentry"),
            format!("{default_note}. atlas uses its own version")
        );
        let github_note =
            "Agents have the same access to your repositories as you, including merging";
        assert_eq!(command_description(&index, github, "gh"), github_note);
        add_device(&mut index, 2, "gpu-01");
        let both = format!("{default_note}. atlas and gpu-01 use their own versions");
        assert_eq!(command_description(&index, sentry, "sentry"), both);
    }
}
