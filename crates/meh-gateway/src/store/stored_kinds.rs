use super::super::{base::stored_values::ValueKind, test_harness::Bench};
use Kind::*;
use rusqlite::Connection;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Shared,
    Placement,
    Report,
    Pending,
    History,
    Fetched,
}

const TABLES: [(&str, &[Kind]); 51] = [
    ("apps", &[Report]),
    ("artifact_deletions", &[Pending]),
    ("artifact_diagnostics", &[Report]),
    ("artifact_extension_notes", &[Shared]),
    ("artifacts", &[Placement, Report]),
    ("audit", &[History]),
    ("automation_events", &[Pending]),
    ("automation_runs", &[History]),
    ("automations", &[Shared]),
    ("awaited_sign_ins", &[Pending]),
    ("client_messages", &[History]),
    ("connector_tools", &[Fetched]),
    ("deletions", &[Pending]),
    ("ending", &[Pending]),
    ("event_automations", &[Pending]),
    ("event_listeners", &[Pending]),
    ("event_subscriptions", &[Pending]),
    ("exporting", &[Pending]),
    ("extension_tool_hosts", &[Fetched]),
    ("extension_tool_receipts", &[History]),
    ("gone", &[Shared]),
    ("held_files", &[Pending]),
    ("held_messages", &[Pending]),
    ("install", &[Shared]),
    ("learned", &[Fetched]),
    ("measured", &[Report]),
    ("models", &[Report]),
    ("moments", &[History]),
    ("notifications", &[History]),
    ("packages", &[Shared]),
    ("page_seen", &[Shared]),
    ("permission_files", &[Pending]),
    ("permissions", &[Pending, History]),
    ("quotas", &[Report]),
    ("readings", &[History]),
    ("repeated_calls", &[History]),
    ("repository_looks", &[History]),
    ("secrets", &[Shared]),
    ("services", &[Fetched]),
    ("settings", &[Shared]),
    ("space_briefs", &[Shared]),
    ("space_deletions", &[Pending]),
    ("space_memory_snapshots", &[Report]),
    ("spaces", &[Shared, Placement]),
    ("subthreads", &[Report]),
    ("threads", &[Placement, Report]),
    ("trails", &[Report]),
    ("used", &[History]),
    ("used_from", &[History]),
    ("workers", &[Report]),
    ("kept", &[]),
];

const fn kind_of(value: ValueKind) -> Kind {
    use ValueKind::*;
    match value {
        ConnectorKey | ConnectorNetwork | PanelsOpened | ProjectIcon | ReadUpto | ReceiptKey
        | Rings | SidebarOrder | SpaceIcon | WebhookAddress => Shared,
        BroughtBy | MadeOn | Placed | Replaced => Placement,
        LeftoverAgents | PushRegistration | SkillsBrought => Report,
        Changed | Handed | HeldAnswer | PendingProjectIcon | Receipt | SignedOut
        | SignedOutAccount | Starting | StillOpen | StillOpenAccount | Todos | WaitingCommand
        | Wanted => Pending,
        Click | FlaggedThrough | LastHere | Notifications | Raised | Ran | WebhooksConnected => {
            History
        }
        Build | ExtensionCatalog | FoundAgent | Icon | ProviderModels | PullRequest
        | Repository | SkillSource => Fetched,
    }
}

#[test]
fn everything_stored_is_of_a_kind_the_architecture_names() {
    let bench = Bench::new();
    let db = Connection::open(bench.database()).unwrap();
    let all = "SELECT name FROM sqlite_schema
               WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != 'writes_left'";
    let mut all = db.prepare(all).unwrap();
    let there: BTreeSet<String> = all
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let named: BTreeSet<String> = TABLES
        .iter()
        .map(|(table, _)| (*table).to_owned())
        .collect();
    assert_eq!(
        there, named,
        "see \"What the gateway keeps\" in docs/architecture.md"
    );
    for value in ValueKind::ALL {
        let _ = kind_of(*value);
    }
}
