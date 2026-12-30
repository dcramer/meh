pub const MEH: &str = "meh";
pub const CONNECTORS: &str = "meh_connectors";
pub const CONNECTORS_BEFORE: &str = "connectors";
pub const SPACES: &str = "meh_spaces";
pub const ARTIFACTS: &str = "meh_artifacts";
pub const AUTOMATIONS: &str = "meh_automations";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InProcessServer {
    Spaces,
    Artifacts,
    Automations,
}

impl InProcessServer {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Spaces => SPACES,
            Self::Artifacts => ARTIFACTS,
            Self::Automations => AUTOMATIONS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltInServerKind {
    Core,
    Connectors,
    InProcess(InProcessServer),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltInServer {
    pub name: &'static str,
    pub kind: BuiltInServerKind,
    pub eager_in_harnesses: bool,
    pub telemetry_tool_names: bool,
    pub reserve_plain_name: bool,
}

pub const BUILT_IN_SERVERS: &[BuiltInServer] = &[
    BuiltInServer {
        name: AUTOMATIONS,
        kind: BuiltInServerKind::InProcess(InProcessServer::Automations),
        eager_in_harnesses: true,
        telemetry_tool_names: true,
        reserve_plain_name: true,
    },
    BuiltInServer {
        name: CONNECTORS,
        kind: BuiltInServerKind::Connectors,
        eager_in_harnesses: false,
        telemetry_tool_names: false,
        reserve_plain_name: false,
    },
    BuiltInServer {
        name: ARTIFACTS,
        kind: BuiltInServerKind::InProcess(InProcessServer::Artifacts),
        eager_in_harnesses: false,
        telemetry_tool_names: true,
        reserve_plain_name: true,
    },
    BuiltInServer {
        name: SPACES,
        kind: BuiltInServerKind::InProcess(InProcessServer::Spaces),
        eager_in_harnesses: true,
        telemetry_tool_names: true,
        reserve_plain_name: true,
    },
    BuiltInServer {
        name: MEH,
        kind: BuiltInServerKind::Core,
        eager_in_harnesses: true,
        telemetry_tool_names: true,
        reserve_plain_name: true,
    },
];

pub fn built_in_server(name: &str) -> Option<&'static BuiltInServer> {
    BUILT_IN_SERVERS.iter().find(|server| server.name == name)
}

pub fn is_built_in_server(name: &str) -> bool {
    built_in_server(name).is_some()
}

pub fn in_process_server(name: &str) -> Option<InProcessServer> {
    match built_in_server(name)?.kind {
        BuiltInServerKind::InProcess(server) => Some(server),
        BuiltInServerKind::Core | BuiltInServerKind::Connectors => None,
    }
}

pub fn in_process_servers() -> impl Iterator<Item = InProcessServer> {
    BUILT_IN_SERVERS
        .iter()
        .filter_map(|server| match server.kind {
            BuiltInServerKind::InProcess(server) => Some(server),
            BuiltInServerKind::Core | BuiltInServerKind::Connectors => None,
        })
}

pub fn is_eager_mcp_server(name: &str) -> bool {
    built_in_server(name).is_some_and(|server| server.eager_in_harnesses)
}

pub fn is_telemetry_built_in_tool(tool: &str) -> bool {
    let Some(rest) = tool.strip_prefix("mcp__") else {
        return false;
    };
    let Some((server, tool_name)) = rest.split_once("__") else {
        return false;
    };
    !tool_name.is_empty()
        && built_in_server(server).is_some_and(|server| server.telemetry_tool_names)
}

pub fn parse_prefixed_tool(name: &str) -> Option<(&'static str, &str)> {
    let name = name.strip_prefix("mcp_")?;
    let (server, tool) = BUILT_IN_SERVERS.iter().find_map(|server| {
        let tool = name.strip_prefix(server.name)?.strip_prefix('_')?;
        Some((server.name, tool))
    })?;
    (!tool.is_empty()).then_some((server, tool))
}

pub fn reserved_names() -> impl Iterator<Item = &'static str> {
    BUILT_IN_SERVERS
        .iter()
        .map(|server| server.name)
        .chain(std::iter::once(CONNECTORS_BEFORE))
}

pub fn is_reserved_plain_name(name: &str) -> bool {
    name == CONNECTORS_BEFORE
        || built_in_server(name).is_some_and(|server| server.reserve_plain_name)
}

pub fn is_reserved_server_name(name: &str) -> bool {
    name == CONNECTORS_BEFORE || is_built_in_server(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn registry_is_ordered_longest_prefix_first_without_collisions() {
        let mut seen = BTreeSet::new();
        for server in BUILT_IN_SERVERS {
            assert!(!server.name.is_empty());
            assert!(
                server
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
                "unexpected built-in server name: {}",
                server.name
            );
            assert!(
                seen.insert(server.name),
                "duplicate built-in server name: {}",
                server.name
            );
            assert_ne!(server.name, CONNECTORS_BEFORE);
            if let BuiltInServerKind::InProcess(kind) = server.kind {
                assert_eq!(kind.name(), server.name);
            }
        }
        for pair in BUILT_IN_SERVERS.windows(2) {
            assert!(
                pair[0].name.len() >= pair[1].name.len(),
                "BUILT_IN_SERVERS must be ordered longest-first: {} before {}",
                pair[0].name,
                pair[1].name
            );
        }
        for (i, earlier) in BUILT_IN_SERVERS.iter().enumerate() {
            for later in &BUILT_IN_SERVERS[i + 1..] {
                assert!(
                    !later.name.starts_with(earlier.name),
                    "{} must come after {} to avoid prefix shadowing",
                    earlier.name,
                    later.name
                );
            }
        }
    }

    #[test]
    fn parse_prefixed_tool_matches_every_built_in_server_without_shadowing() {
        for (raw, expected) in [
            ("mcp_meh_user_ask", Some((MEH, "user_ask"))),
            ("mcp_meh_skill_list", Some((MEH, "skill_list"))),
            (
                "mcp_meh_connectors_linear_find",
                Some((CONNECTORS, "linear_find")),
            ),
            (
                "mcp_meh_spaces_space_update",
                Some((SPACES, "space_update")),
            ),
            (
                "mcp_meh_artifacts_artifact_create",
                Some((ARTIFACTS, "artifact_create")),
            ),
            (
                "mcp_meh_automations_automation_report",
                Some((AUTOMATIONS, "automation_report")),
            ),
            ("mcp_meh_", None),
            ("mcp_meh_spaces_", None),
            ("mcp_linear_find", None),
            ("meh_user_ask", None),
        ] {
            assert_eq!(parse_prefixed_tool(raw), expected, "{raw}");
        }
    }

    #[test]
    fn server_capabilities_match_expected_defaults() {
        assert!(is_eager_mcp_server(MEH));
        assert!(is_eager_mcp_server(SPACES));
        assert!(is_eager_mcp_server(AUTOMATIONS));
        assert!(!is_eager_mcp_server(CONNECTORS));
        assert!(!is_eager_mcp_server(ARTIFACTS));
        assert!(!is_eager_mcp_server("docs"));

        assert!(is_telemetry_built_in_tool("mcp__meh__thread_start"));
        assert!(is_telemetry_built_in_tool("mcp__meh_spaces__space_update"));
        assert!(is_telemetry_built_in_tool(
            "mcp__meh_artifacts__artifact_create"
        ));
        assert!(is_telemetry_built_in_tool(
            "mcp__meh_automations__automation_report"
        ));
        assert!(!is_telemetry_built_in_tool(
            "mcp__meh_connectors__linear_find"
        ));
        assert!(!is_telemetry_built_in_tool("mcp__secret__read"));
        assert!(!is_telemetry_built_in_tool("mcp__meh__"));

        assert_eq!(in_process_server(SPACES), Some(InProcessServer::Spaces));
        assert_eq!(
            in_process_server(ARTIFACTS),
            Some(InProcessServer::Artifacts)
        );
        assert_eq!(
            in_process_server(AUTOMATIONS),
            Some(InProcessServer::Automations)
        );
        assert_eq!(in_process_server(MEH), None);
        assert_eq!(in_process_server(CONNECTORS), None);
        assert_eq!(in_process_server("docs"), None);

        let reserved: BTreeSet<_> = reserved_names().collect();
        assert_eq!(
            reserved,
            BTreeSet::from([
                MEH,
                CONNECTORS,
                CONNECTORS_BEFORE,
                SPACES,
                ARTIFACTS,
                AUTOMATIONS,
            ])
        );
    }
}
