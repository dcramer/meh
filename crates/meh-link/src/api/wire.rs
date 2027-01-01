mod thread_targets;

use super::{
    ConnectorUse, GatewayEnvelope, GatewayRequest, Index, News, Report, ThreadRequest,
    WorkerCommand, WorkerRequest,
    connectors::{Act, ConnectorState, WayIn},
    tools::{Claim, ConnectorTools, Kind},
};
use crate::rpc::RpcError;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const T: &str = "00000000050000000000000000";
const OTHER: &str = "00000000060000000000000000";

fn same<R: Serialize + DeserializeOwned>(sent: &Value) {
    let read = serde_json::from_value::<R>(sent.clone());
    let read = read.unwrap_or_else(|error| panic!("{error} in {sent}"));
    assert_eq!(serde_json::to_value(read).unwrap(), *sent);
}

fn start() -> Value {
    json!({
        "id": T, "on": {"on": "computer", "id": T}, "project": T, "profile": T,
        "choice": {"model": "opus"}, "content": [], "parent": OTHER,
        "sender": {"thread": OTHER, "title": "a"}, "title": "b"
    })
}

fn commits() -> Value {
    json!({"branch": "a", "commit": "b", "bundle": "aGk="})
}

fn finished() -> Value {
    json!({"thread": T, "parent": OTHER, "title": "a", "summary": "b", "end": "stopped"})
}

fn turn_used() -> Value {
    json!({
        "number": 1, "thread": T, "parent": OTHER, "seq": 3, "project": T, "profile": T,
        "choice": {"model": "opus"}, "began_ms": 1, "ended_ms": 2, "end": "finished",
        "usage": {
            "input": 1, "output": 2, "cache_read": 3, "cache_write": 4,
            "by_model": {"big": {"input": 1, "output": 2, "cache_read": 3, "cache_write": 4}}
        },
        "by_itself": true, "rests": [{"from_ms": 1, "to_ms": 2, "for_you": true}]
    })
}

fn pr() -> Value {
    json!({
        "is": {
            "node": "n", "number": 1, "url": "https://github.com/a/b/pull/1", "title": "t",
            "branch": "b", "state": "open", "checks": [], "reviews": [], "comments": [],
            "mergeable": "yes", "changes_requested": false, "size": null, "yours": true,
            "head": "h", "merges_by": "merge", "from": "a/b",
            "merging": {
                "into": "main", "is_behind": false, "needs_review": true, "has_queue": true,
                "can_wait": true, "set_by": "a", "queued": {"position": 1, "by": "a"},
                "dropped": "checks_failed"
            }
        },
        "as_of_ms": 1
    })
}

fn moved() -> Value {
    let key = serde_json::to_value(crate::keys::DeviceKey::generate().public()).unwrap();
    json!({"gateway": T, "key": key, "name": "a", "addresses": ["b:1"], "certificate": "aGk="})
}

fn thread_commands() -> Vec<Value> {
    vec![
        json!({"do": "send", "id": T, "content": [], "from": {"thread": T, "title": "a"}}),
        json!({"do": "send", "content": []}),
        json!({"do": "edit", "message": T, "content": []}),
        json!({"do": "remove", "message": T}),
        json!({"do": "begin_edit", "message": T, "edit": T}),
        json!({"do": "leave_edit", "message": T, "edit": T}),
        json!({"do": "send_paused", "message": T}),
        json!({"do": "move", "message": T, "before": OTHER}),
        json!({"do": "cancel_wait", "wait": T}),
        json!({"do": "edit_goal", "goal": T, "text": "a"}),
        json!({"do": "resume_goal", "goal": T}),
        json!({"do": "clear_goal", "goal": T}),
        json!({"do": "stop_task", "task": "t"}),
        json!({"do": "interrupt"}),
        json!({"do": "interrupt_turn", "messages": [T], "keeps_what_runs": true}),
        json!({"do": "interrupt_turn", "keeps_what_runs": false}),
        json!({"do": "answer", "question": T, "answer": "yes"}),
        json!({"do": "suggestion", "suggestion": T, "act": "here"}),
        json!({"do": "choose", "choice": {"model": "opus", "effort": "high"}}),
        json!({"do": "rename", "title": "a"}),
        json!({"do": "dont_resume"}),
        json!({"do": "pin", "pinned": true}),
        json!({"do": "read", "upto": 3}),
        json!({"do": "unread"}),
        json!({"do": "archive"}),
        json!({"do": "expire", "archived_at_ms": 1}),
        json!({"do": "restore"}),
        json!({"do": "keep"}),
        json!({"do": "let_run", "mark": "0f"}),
        json!({"do": "stop_trying"}),
        json!({"do": "delete"}),
        json!({"do": "panels"}),
        json!({"do": "panel", "panel": "changes", "action": null}),
        json!({"do": "app", "seq": 1, "index": 2, "method": "tools/call", "params": {"a": 1.5}}),
        json!({"do": "fetch", "fetch": {"port": 1, "method": "GET", "path": "/", "headers": [["a", "b"]], "body": "aGk="}}),
        json!({"do": "look_in_folder", "look": {"look": "changes"}}),
        json!({"do": "look_in_folder", "look": {"look": "diff", "path": "a"}}),
        json!({"do": "look_in_folder", "look": {"look": "find", "link": "./a:4"}}),
        json!({"do": "watch_folder", "watched": [{"look": {"look": "read", "path": "a"}, "stamp": "0f"}]}),
        json!({"do": "see_screens", "after": 3}),
        json!({"do": "use_screen", "by": "own:browser", "id": "a", "inputs": [
            {"do": "mouse", "is": "down", "x": 1.5, "y": 2.0, "button": "left", "clicks": 1, "held": {}},
            {"do": "wheel", "x": 1.0, "y": 2.0, "dx": 0.0, "dy": -3.0, "held": {}},
            {"do": "key", "key": "a", "text": "A", "held": {"shift": true}},
            {"do": "text", "text": "a"},
            {"do": "copy", "cut": true},
        ]}),
        json!({"do": "permission_over", "permission": T, "call": "c", "outcome": {
            "end": "done", "note": "Added Toy", "for_the_agent": "It's on", "renews_agent": true}}),
        json!({"do": "say_tried", "tried": {"read": [{"look": {"look": "changes"}, "stamp": "0f"}], "problem": "a"}}),
        json!({"do": "suggest_title"}),
        json!({"do": "suggest_title", "current": "Old title"}),
    ]
}

fn worker_commands() -> Vec<Value> {
    vec![
        json!({"do": "known_repositories"}),
        json!({"do": "known_clone_folders"}),
        json!({"do": "checkout", "project": T, "path": "/a"}),
        json!({"do": "clone_to", "folder": null, "move_repos": false}),
        json!({"do": "use_folder", "project": T, "path": "~/src/a", "move_repo": true}),
        json!({"do": "find_accounts"}),
        json!({"do": "find_servers"}),
        json!({"do": "use_agent", "harness": "codex", "on": true}),
        json!({"do": "update_agent", "harness": "codex"}),
        json!({"do": "models", "profile": T}),
        json!({"do": "skills", "profile": T, "project": T, "thread": T}),
        json!({"do": "find_project_icon", "project": T}),
        json!({"do": "set_key", "harness": "codex", "key": "k"}),
        json!({"do": "begin_agent_sign_in", "id": 1, "harness": "codex", "profile": T, "habitat": "sandbox"}),
        json!({"do": "who_signed_in", "id": 1}),
        json!({"do": "use_agent_platform", "project": "p", "location": "l"}),
        json!({"do": "debug_report"}),
        json!({"do": "look_for_update"}),
        json!({"do": "update"}),
        json!({"do": "take_build", "build": {"file": "f", "version": "1.2.3", "number": 1500, "sum": "s", "size": 1, "proof": null, "channel": "dev", "goes": true}}),
        json!({"do": "take_part", "at": 1, "bytes": "aGk=", "packed": true}),
        json!({"do": "could_host"}),
        json!({"do": "can_reach", "addresses": ["a:1"]}),
        json!({"do": "terminal", "terminal": "t", "action": {"action": "read"}}),
        json!({"do": "terminal", "terminal": "t", "action": {"action": "type", "bytes": "aGk="}}),
        json!({"do": "terminal", "terminal": "t", "action": {"action": "close"}}),
    ]
}

fn asks() -> Vec<Value> {
    vec![
        json!({"ask": "computers", "project": T}),
        json!({"ask": "profiles", "project": T, "only": null}),
        json!({"ask": "threads", "project": T}),
        json!({"ask": "start", "start": start(), "from": commits()}),
        json!({"ask": "thread", "thread": T, "command": {"do": "interrupt"}}),
        json!({"ask": "describe", "thread": T, "limit": 3, "at": 7}),
        json!({"ask": "search", "search": {"words": "a", "project": T}}),
        json!({"ask": "commits", "thread": T}),
        json!({"ask": "finished", "finished": finished()}),
        json!({"ask": "pr", "pr": "a/b#1", "at_most_ms": 5}),
        json!({"ask": "open_pr", "new": {"repository": "a/b", "from": "a/b", "branch": "c", "title": "t", "body": "", "draft": true}}),
        json!({"ask": "pushed", "thread": T, "repository": "a/b", "branch": "meh/c"}),
        json!({"ask": "change_pr", "pr": "a/b#1", "change": {"do": "merge"}}),
        json!({"ask": "permission", "thread": T, "call": "c", "change": "install_extension",
            "with": {"repository": "acme/tools"}}),
        json!({"ask": "list_automations", "thread": T, "owner": {"space": T}}),
        json!({"ask": "propose_create_automation", "thread": T, "call": "c", "request": {
            "owner": {"space": T}, "name": "Daily", "prompt": "Check CI",
            "schedule": {"kind": "interval", "every_ms": 3_600_000},
            "on": {"on": "anywhere"}, "report_mode": "quiet_unless_findings", "enabled": true
        }}),
        json!({"ask": "propose_update_automation", "thread": T, "call": "c", "automation": T,
            "patch": {"enabled": false}}),
        json!({"ask": "report_automation_run", "thread": T, "automation": T, "run": OTHER,
            "report": {"outcome": "quiet"}}),
        json!({"ask": "github_token"}),
        json!({"ask": "turns_used", "ledger": "a", "turns": [turn_used()]}),
        json!({"ask": "mismatches", "found": [
            {"number": 7, "what": {"is": "files", "from": "acme/skills", "name": "ship",
                "files": {"go.sh": "missing", "how.md": "changed", "x.py": "added"}, "has_more": false,
                "text": {"how.md": ["- a", "+ b"]}, "thread": T, "was_put_back": true}},
            {"number": 8, "what": {"is": "copy", "from": "acme/skills", "name": null}},
            {"number": 9, "what": {"is": "copy", "from": T, "name": "debug"}},
        ]}),
        json!({
            "ask": "measured",
            "load": {
                "cores": 8, "cpu_percent": 5, "average": 1.5, "most_turns": 8,
                "memory": {"left_bytes": 1, "all_bytes": 2},
                "disk": {"left_bytes": 3, "all_bytes": 4}
            },
            "moments": [{"at_ms": 900_000, "cpu_percent": 5, "threads_cpu_percent": 4, "memory_bytes": 1, "threads_bytes": 1}],
            "memory": {T: 1},
            "cpu": {T: 4},
            "taken": {T: {
                "worktree_bytes": 2, "files_bytes": 3, "output_bytes": 6, "sessions_bytes": 7,
                "extensions": {"toy": {"goes_bytes": 4, "stays_bytes": 5}}
            }},
            "own": {
                "worktrees_bytes": 1, "repositories_bytes": 2, "conversations_bytes": 3,
                "agents_bytes": 4, "accounts_bytes": 5, "updates_bytes": 6, "other_bytes": 7,
                "output_bytes": 8, "sessions_bytes": 9
            },
            "cleaned": [{
                "thread": T, "at_ms": 900_000, "why": "low_disk", "bytes": 6,
                "extensions": ["toy"], "came_back": false
            }]
        }),
    ]
}

fn orders() -> Vec<Value> {
    let state = serde_json::to_value(crate::shared::State::default()).unwrap();
    let mut all = vec![
        json!({"what": "state", "state": state}),
        json!({"what": "notice", "notice": "n"}),
        json!({"what": "newest_agents", "newest": {"Codex": "0.200.0"}}),
        json!({"what": "lend", "lent": {"a": "b"}}),
        json!({"what": "try_chat_gpt", "account": {"type": "chat_gpt", "id": "a", "email": null}, "lent": {}}),
        json!({"what": "look_at_connector", "connector": T, "lent": {}}),
        json!({"what": "describe_connector", "connector": T}),
        json!({"what": "look_at_folder", "path": "/a"}),
        json!({"what": "secrets_of_found", "found": "f"}),
        json!({"what": "take_over", "to": moved(), "size": 5}),
        json!({"what": "moved", "to": moved()}),
        json!({"what": "pr", "pr": pr()}),
        json!({"what": "found_pr", "thread": T, "pr": pr()}),
        json!({"what": "skills", "skills": [{"from": "acme/skills", "id": "ship",
            "name": "ship", "about": "Ships it", "sum": "0f"}]}),
        json!({"what": "copy_of_skill", "connector": T, "uri": "skill://ship/SKILL.md",
            "sum": "0f", "lent": {}}),
        json!({"what": "start", "start": start(), "from": commits()}),
        json!({"what": "start", "start": start()}),
        json!({"what": "read", "thread": T, "after": 1, "limit": 2}),
        json!({"what": "read", "thread": T, "after": 1, "limit": 2, "brief": true}),
        json!({"what": "turns", "thread": T, "before": 9, "limit": 2}),
        json!({"what": "turns", "thread": T, "limit": 2}),
        json!({"what": "turn", "thread": T, "at": 3}),
        json!({"what": "send_file", "file": {"is": "attached", "thread": T, "blob": T},
            "had": {"bytes": 0, "mark": ""}, "to": "a"}),
        json!({"what": "send_file", "file": {"is": "linked", "thread": T, "link": "a.pdf"},
            "had": {"bytes": 5, "mark": "m"}, "to": "b"}),
        json!({"what": "send_file",
            "file": {"is": "enclosed", "thread": T, "parcel": OTHER, "file": 1},
            "had": {"bytes": 0, "mark": ""}, "to": "c"}),
        json!({"what": "watch", "thread": T, "watch": true}),
        json!({"what": "answered", "ask": 4, "result": {"Ok": {"a": [1, null]}}}),
        json!({"what": "answered", "ask": 4, "result": {"Err": "atlas is offline"}}),
        json!({"what": "describe", "thread": T, "limit": 3}),
        json!({"what": "search", "search": {"words": "a"}}),
        json!({"what": "commits", "thread": T}),
        json!({"what": "finished", "finished": finished()}),
        json!({"what": "archive_with_parent", "thread": T}),
    ];
    let commands = thread_commands().into_iter();
    all.extend(commands.map(|it| json!({"what": "thread", "thread": T, "command": it})));
    let commands = worker_commands().into_iter();
    all.extend(commands.map(|it| json!({"what": "worker", "command": it})));
    all
}

#[test]
fn an_older_gateway_can_still_archive() {
    let folder = json!({"thread": T, "uncommitted": true, "unpushed": 2});
    let sent = json!({"do": "archive", "drop_folders": [folder]});
    let read: ThreadRequest = serde_json::from_value(sent).unwrap();
    assert_eq!(
        serde_json::to_value(read).unwrap(),
        json!({"do": "archive"})
    );
}

#[test]
fn every_request_is_sent_as_other_releases_read_it() {
    thread_commands().iter().for_each(same::<ThreadRequest>);
    worker_commands().iter().for_each(same::<WorkerCommand>);
    asks().iter().for_each(same::<WorkerRequest>);
    for what in orders() {
        same::<GatewayRequest>(&what);
        let mut order = what;
        order["id"] = json!(1);
        order["device"] = json!(T);
        same::<GatewayEnvelope>(&order);
    }
    for ask in asks() {
        same::<Report>(&json!({"report": "ask", "ask": 2, "what": ask}));
    }
}

#[test]
fn every_answer_is_sent_as_other_releases_read_it() {
    let answered = |result: Value| {
        same::<Report>(&json!({"report": "answer", "order": 1, "result": result}));
        same::<GatewayRequest>(&json!({"what": "answered", "ask": 1, "result": result}));
    };
    answered(json!({"Ok": null}));
    answered(json!({"Ok": {"a": [1.5, "b"]}}));
    answered(json!({"Err": "it's gone"}));
}

#[test]
fn a_failures_kind_is_beside_words_that_older_releases_still_read() {
    let sent =
        json!({"report": "answer", "order": 1, "result": {"Err": "gone"}, "kind": "no_thread"});
    same::<Report>(&sent);
}

#[test]
fn a_kind_of_failure_from_a_newer_release_is_just_a_failure() {
    let sent =
        json!({"report": "answer", "order": 1, "result": {"Err": "no room"}, "kind": "full"});
    let Report::Answer { result, .. } = serde_json::from_value(sent).unwrap() else {
        panic!("not an answer");
    };
    assert_eq!(result, Err(RpcError::from("no room")));
}

#[test]
fn blocked_threads_travel_beside_a_failures_words() {
    let thread = meh_proto::id::ThreadId::made_at(1);
    let device = meh_proto::id::DeviceId::made_at(2);
    let sent = json!({
        "report": "answer",
        "order": 1,
        "result": {"Err": "atlas is running a thread"},
        "blocked_by": [{
            "thread": thread,
            "title": "Fix it",
            "device": device,
            "device_name": "atlas"
        }]
    });
    same::<Report>(&sent);
    let Report::Answer { result, .. } = serde_json::from_value(sent).unwrap() else {
        panic!("not an answer");
    };
    let error = result.unwrap_err();
    assert_eq!(error.words, "atlas is running a thread");
    assert_eq!(error.blocked_by.len(), 1);
    assert_eq!(error.blocked_by[0].device_name, "atlas");
    let old = json!({"report": "answer", "order": 1, "result": {"Err": "no room"}});
    let Report::Answer { result, .. } = serde_json::from_value(old).unwrap() else {
        panic!("not an answer");
    };
    assert!(result.unwrap_err().blocked_by.is_empty());
}

#[test]
fn requests_ignore_a_newer_releases_extra_fields() {
    for mut order in orders() {
        order["later"] = json!(true);
        if order["command"].is_object() {
            order["command"]["later"] = json!(true);
        }
        let read = serde_json::from_value::<GatewayRequest>(order.clone());
        assert!(read.is_ok(), "{order}");
    }
    for mut ask in asks() {
        ask["later"] = json!(true);
        assert!(
            serde_json::from_value::<WorkerRequest>(ask.clone()).is_ok(),
            "{ask}"
        );
    }
}

#[test]
fn sign_ins_and_an_import_are_read_from_and_by_an_older_meh() {
    let old = json!({"news": "sign_ins", "sign_ins": {T: {"who": "dana", "is_over": false}}});
    let News::SignIns { sign_ins } = serde_json::from_value(old).unwrap() else {
        panic!("it's about sign-ins")
    };
    let its = sign_ins.values().next().unwrap();
    assert!(!its.can_sign_out);
    assert_eq!((its.since_ms, its.scopes.len()), (None, 0));
}

#[test]
fn an_older_device_may_still_say_what_the_gateway_works_out_itself() {
    let alert = json!({"report": "alert", "thread": T, "why": "finished", "text": "It is done"});
    let read = serde_json::from_value::<Report>(alert);
    assert_eq!(read.unwrap(), Report::Alert {});
}

fn models_said() -> Value {
    let model = json!({"id": "big-1", "name": "Big", "description": "For hard work", "efforts": ["low"],
        "default_effort": null, "is_default": true, "is_older": false});
    json!({"report": "models", "models": {T: {"agent": "2.1.0", "models": [model]}}})
}

#[test]
fn which_models_a_device_has_is_sent_as_other_releases_read_it() {
    let said = models_said();
    same::<Report>(&said);
    let mut offered = said["models"][T]["models"][0].clone();
    let everywhere = offered.clone();
    offered["only_on"] = json!([T]);
    let models = json!({"said_by": [T, OTHER], "all": [offered, everywhere]});
    same::<News>(&json!({"news": "models", "profile": T, "models": models}));
    same::<News>(&json!({"news": "models", "profile": T, "models": null}));
}

#[test]
fn a_connectors_tools_are_sent_as_other_releases_read_them() {
    same::<News>(&json!({"news": "connector_tools", "connector": T, "sum": "a"}));
    same::<News>(&json!({"news": "connector_tools", "connector": T, "sum": null}));
    let takes = json!({"name": "at", "kind": "yes_or_no", "about": "When", "is_optional": true, "choices": ["now"]});
    let tool = json!({"name": "find", "about": "Finds", "takes": [takes], "claims": "only_adds", "is_shortened": true});
    let mut its = json!({"sum": "a", "tools": [tool]});
    same::<ConnectorTools>(&its);
    its["tools"][0]["claims"] = json!("destructive");
    its["left_out"] = json!(7);
    same::<ConnectorTools>(&its);
}

#[test]
fn what_the_gateway_works_on_is_sent_as_other_releases_read_it() {
    let doing =
        json!({"since_ms": 1, "is_asked": true, "last_ms": 2, "trouble": "no", "again_ms": 3});
    same::<News>(&json!({"news": "work", "key": "skills/acme/skills", "doing": doing}));
    same::<News>(&json!({"news": "work", "key": "skills/acme/skills", "doing": null}));
    let mut index = serde_json::to_value(Index::default()).unwrap();
    index["work"] = json!({"from/the/future": doing, "skills/acme/skills": doing});
    same::<Index>(&index);
}

#[test]
fn an_older_device_that_counts_calls_still_says_how_its_connectors_are() {
    let used = json!({"tools": ["find"], "calls_this_week": 3, "called_ms": 9});
    let its: ConnectorUse = serde_json::from_value(used).unwrap();
    assert_eq!(its.tools, ["find"]);
}

#[test]
fn a_connectors_tools_are_read_from_a_newer_meh() {
    let sent = json!({"sum": "a", "later": 1, "tools": [{
        "name": "find",
        "claims": "asks_first",
        "takes": [{"name": "at", "kind": "date"}],
    }]});
    let its: ConnectorTools = serde_json::from_value(sent).unwrap();
    assert_eq!(its.tools[0].claims, Claim::Nothing);
    assert_eq!(its.tools[0].takes[0].kind, Kind::Unsaid);
}

#[test]
fn how_a_connector_is_reads_the_same_and_what_a_newer_gateway_adds_is_skipped() {
    let key = json!({"name": "KEY", "shown_as": "KEY", "since_ms": 7, "from": null, "on": T});
    let trouble = json!({"what": "it stopped", "on": [T], "names_a_program": false});
    let mut state = json!({
        "way_in": {"type": "keys", "each": [key]},
        "can": [{"type": "set_key", "name": "KEY"}, {"type": "add_key", "as_a": "variable"}],
        "leads_to": {"type": "host", "is": "linear.app"},
        "site": "linear.app", "known_as": "Linear", "trouble": [trouble],
        "may_still_be_live": false, "has_answered": true, "is_being_tried": false, "page": "a",
        "also": [T]});
    same::<ConnectorState>(&state);
    same::<News>(&json!({"news": "connector", "connector": T, "state": state}));
    same::<News>(&json!({"news": "connector", "connector": T, "state": null}));
    let to = json!({"to": "connector", "connector": "sentry", "since_ms": 1,
        "is_put_off": true, "runs_nothing": false});
    same::<News>(&json!({"news": "wanted_sign_ins", "wanted": [to]}));
    let on = json!({"news": "sign_in_alert", "to": "profile", "profile": T, "on": OTHER});
    same::<News>(&on);
    state["way_in"] = json!({"type": "face", "shape": "oval"});
    state["can"] = json!([{"type": "smile"}, {"type": "sign_out"}]);
    let its: ConnectorState = serde_json::from_value(state).unwrap();
    assert_eq!(its.way_in, WayIn::Unknown);
    assert_eq!(its.can, [Act::Unknown, Act::SignOut]);
}
