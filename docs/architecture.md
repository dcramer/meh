# Where things go

[The site](../web/site/src/content/docs/docs/index.mdx) says how meh works. The design of each part of the gateway is an
issue, listed in [#264](https://github.com/dcramer/meh/issues/264).

## Who decides

| | Decides |
| --- | --- |
| **Gateway** | What's shared, or takes more than one device to know: who's let in, settings, which worker gets a thread, sign-ins, what other services say, notifications |
| **Worker** | Everything about its own threads: what a message does, when a turn starts and ends, folders, archiving. So threads carry on when the gateway is off |
| **Client** | What this person sees on this screen: layout, order, words, drafts |

Ask in this order:

1. **Would it still have to happen with every client closed,** or be wrong if two clients answered differently? The gateway
   or a worker decides, and says so in a field. Clients show it.
2. **Does a client need the answer before it can ask?** The rule goes in `meh-proto` or `meh-link` and both sides call it,
   as with `placement::pick`. The gateway still decides.
3. **Is it only how something looks or reads?** `meh-client` if both apps could show it, `meh-desktop` for what only a
   desktop can do, else the app.

- **A client sends what someone wants,** in one request, not the steps to get there.
- **It never reads meaning out of a sentence,** only a field, an `ErrorCode` or an `ErrorReason`.
- **A change shows before it's confirmed,** through `ClientState`: [motion.md](motion.md#what-you-change-shows-right-away).

## What the gateway keeps

The gateway coordinates, so it keeps what's needed to list, find, place and allow things while a device is off. What's in them
stays on the device. Everything in its database is one of these, for threads, Spaces, artifacts and whatever comes next alike:

| | For example | Who changes it |
| --- | --- | --- |
| **What's shared** | Settings, members, keys, a Space and its brief, automations | Only the gateway |
| **Where something is** | Which device has a thread, a Space or an artifact | Only the gateway |
| **What a device last said** | A thread's or an artifact's summary: its title or name, whether it's archived, what it belongs to. `WorkerInfo` | Only that device. The gateway replaces its copy with each report, and never edits it |
| **What isn't done yet** | A start, a message, a change or a deletion that a device hasn't confirmed | The gateway, which drops it once it's done |
| **What happened** | The audit log, notifications, usage, answered permissions | Nobody. It's added to, and old entries go |
| **What another service said** | Pull requests, models, a connector's tools | That service. The gateway asks once for everyone |

- **Never contents:** conversations, command output, a thread's files, an artifact's files and state. The gateway passes them on.
  Only what waits for a device is held, such as a message with its pictures, and `MEMORY.md` of a Space, as last seen.
- **Each fact has one that decides it.** To rename or archive a thread, the gateway asks its device, and the list changes when the
  device reports it. If the device is off, the change is something that isn't done yet, shown over the copy. So is an artifact's
  new owner once its thread is deleted: the gateway decides it, and asks the device to follow.
- **The gateway writes down what it wants before it asks for it,** so a restart can finish it or clean up.
- **Something new works as threads do.** If it can't, say why here.

A new table or stored value names its kind in `store/stored_kinds.rs`, or its test fails.

## Clients and devices

The gateway passes on what someone does to a thread, what they look at live, such as a terminal, and setting up a device.
Everything else a device knows, it reports, and the gateway keeps it.

- **A client never asks a device itself.** `rules/clients-ask-the-gateway.yml` checks it.
- **What's for several devices is one request,** and what should hold for one that's off is a shared setting.
- **Lists that meh ships with,** such as known connectors, come from the gateway.
- **What a client keeps is a copy that may be gone,** on a `Shelf`. Never a key.
- **Clients do on purpose:** setting up a device, introducing two gateways, opening the browser to sign in, updating
  themselves, speech to text, and keeping what couldn't be sent.

Both apps use `ClientState` for the list of threads and what waits to be sent, and `Conversation` for the open one.

## On a bad connection

**A client works on a connection that's slow, drops or is gone.** Build each view for a round trip of 1 second, 50 KB a second, and
drops of 30 seconds. Only what has to be live may stop: a terminal, a screen, a web page.

| | Expect | With |
| --- | --- | --- |
| **What was here before** | Drawn from this device within 100 ms, also after a restart. The new answer replaces it in place | `ClientState::shows`, held by the view as a `LiveQuery`, or `ThreadCache` for a conversation. Never fetched or kept by the view itself |
| **What never was** | It says it's loading once 400 ms have passed. It never looks empty | `Shows::NotYet` |
| **What couldn't come** | It says why. What was there stays | `Shows::Not`, or `Fresh::Failed` beside what's there |
| **What may be old** | On the desktop, the sidebar says for how long the gateway has been away, and a conversation says so only when a message is on this device alone. On phones, the view says how old it is | `ClientState::cut_off_since_ms`, `Fresh::AsOf` |
| **What someone is writing** | On disk as it's typed, with what's attached, until it's sent. Never cleared to make room | `Drafts`, through `ClientState::types` and `attaches`. Never only in the text box |
| **What someone does** | Shown at once, and on disk until the gateway has it. If it can't wait, it says so and keeps the words | `ClientState::tell` and `change` |
| **Coming back** | Each view asks again by itself, also after a drop too short to mention | `ClientState::shows` does it for what's drawn. `Queries::is_back` counts as a new connection, not the status people see |
| **What goes first** | What someone did, what's on the screen, the list of threads, then what's fetched ahead. None waits for one after it | |

- **"Nothing" is an answer.** Show it only when the gateway said so.
- **Opening something is one round trip.** If it takes a second answer to ask for the third, the gateway needs a request that does it.
- **A wait has a way out,** and an answer that comes after someone left changes nothing they see.
- **A new view is tried with the gateway frozen, slow, and gone after a restart.** `tests/bad_internet.rs` in `meh-client` has such
  a connection.

What doesn't do this yet is in [#476](https://github.com/dcramer/meh/issues/476).

## Where code goes in the desktop app

The desktop app in `crates/meh-app` is built on GPUI, where each window has a root `Shell` in `meh-app/src/shell.rs`. `Shell` owns window-level coordination: navigation, tabs and splits, global key routing, overlays, toasts, and wiring events between views. Feature state does not belong on `Shell`.

### Standalone views over `impl Shell`

A new top-level screen is its own GPUI `Entity` implementing `Render`, like `ActivityView` in `meh-app/src/activity.rs`. It holds `hub: Entity<AppState>`, observes `hub` directly, keeps its own `LiveQuery`, input entities, and transient UI state private, and talks back to `Shell` through a narrow `EventEmitter` enum. Side cards in `meh-app/src/cards/panel.rs` and `meh-app/src/cards/screen.rs` follow a related boundary as entities implementing `OpenCard`, rendered through `render_body` and emitting `CardEvent`.

This costs a small amount of wiring in `Shell::new` and a lifecycle hook when the view enters, leaves, or switches gateways. In return, the view can be understood, tested, and changed without reading or mutating the rest of the window. Older screens in `meh-app/src/settings.rs` and `meh-app/src/setup.rs` still attach methods directly to `Shell` and share `settings::Fields`; don't copy that pattern for new screens, and extract an older screen into an `Entity` view when you rework it.

A part of the window that stays visible while others change, such as the sidebar, also implements `ComputedView` from `meh-app/src/shell/view.rs`. It computes everything it shows into one comparable value when `AppState` or its inputs from `Shell` change, and notifies only if that value differs. `Shell` then draws it with `reused`, so GPUI keeps its last frame while you type or scroll elsewhere. The cost is that its `render` may read only that value and its own state: anything else it reads won't redraw it when it changes.

### Draft-backed text inputs

Text inputs that save a draft to `ClientState` go through `meh-app/src/draft_field.rs` instead of duplicating `TextareaState` or `InputState` sync logic in each view. Multiline draft fields use `DraftTextarea`, which bundles the `TextareaState` with its last reconciled text and composition state, pauses draft writes during IME composition, and reconciles edits on change and before sending. Single-line draft inputs use `sync_input_from_draft`, `sync_input_to_draft`, and `input_text_for_submit`.

Keeping draft reconciliation and IME guards in one helper reduces the chance of a stale editor dropping draft text or saving mid-composition text. Direct widget access through `DraftTextarea::field()` is for rendering and editor operations like inserting a skill or dictation edit, where the caller still triggers draft sync afterward. Space documents in `meh-app/src/cards/space/document.rs` are the exception: they edit a server-backed document checked by a content hash rather than a `ClientState` draft.

### Splitting large modules

When a UI module outgrows a single file, keep its core struct and shared helpers in the root file and split responsibilities into focused submodules in a folder of the same name. `meh-app/src/composer.rs` shows this file layout, with sending and attachments in `meh-app/src/composer/send.rs`, rendering in `meh-app/src/composer/render.rs`, and tests beside them. The composer itself is still an older `impl Shell` component rather than a standalone `Entity`, though its `TextareaState` stays behind `DraftTextarea` and `Composer` methods so modules outside `composer/` don't reach into the widget directly.

## Where code goes in the gateway

Into one of these folders in `meh-gateway/src`. Each uses only itself and what's below it:

| | Has |
| --- | --- |
| **`workflows/`** | What several components do in a fixed order: starting, taking reports, removing or replacing a device |
| **`components/`** | One for each thing the gateway keeps, with its state, rules and tables. It never uses another |
| **`shared/`** | What several components need |
| **`base/`** | The database, `Subscriptions` with the `Index` and its news, secrets, and background work |

Beside them is only what has to do with the gateway as a whole: its connections, its database, a save and moving it to
another device. Nothing in the folders uses that.

**To add a component,** put its private `State` in `Components` in `save.rs`. The compiler then asks what starting, removing
and replacing a device mean to it. What clients see gets a field in `Index`, a kind of `News` and a line in `Index::apply`.

### A save

`Core::save` is the only way a component changes anything. The work gets a `Step`: `tx()` writes, `edit` and `secrets()`
change settings and keys, `change` and `show` say what follows in memory and in the news. If anything fails, nothing
changed and nobody heard. Clients and workers hear only once it's on disk.

- **`Core::act`** is a save somebody asked for. It also writes the audit log, and `Core::note` does that for what was
  done elsewhere, such as at GitHub.
- **`While::ItsTheGateway`** for what people ask, and `ItMoves` for what devices report, which would be lost otherwise.
- **`Keep::Soon`** only for what a device will say again.
- **A removed ID never comes back,** and a row that can't be read stays and can't be changed.

### A job

What the gateway does without being asked is a job. `base/work.rs` runs them, and tries again when one fails. A component
never spawns or sleeps.

1. Add its `JobKind` in `meh-link/src/api/background_jobs.rs`, and how many may run at once to `most`.
2. Ask the service without holding anything, then save. The save checks that it's still wanted. `components/skills` does.
3. Want it where `workflows/start.rs` and `workflows/sync.rs` lead, and end what's gone with `keep_only`.

When the gateway moves, jobs are held before changes are, or a sign-in that was just renewed is lost.

Only the gateway asks another service, once for everyone. GitHub is asked through `view.github()`, and an MCP server at an
address through `components/connectors/serving.rs`.

### Connectors

An agent has each as an MCP server of its own, `mehd mcp <name>`. The device answers for all of them in `mehd/src/mcp_proxy`:
services from the gateway's `/mcp`, and what `McpServer::is_on_the_device` says it runs or calls itself, a command or `localhost`.

- **A service's key never goes to a device,** and a device never calls a service.
- **What a thread recorded finds its server by `ServerConfig::is_known_as`,** never by a name. Somebody else's connector can get that name.
- **A server's name in an agent is saved for the thread,** in `server_names`, and never goes to another server.
- **An answer that was lost isn't asked for again,** since the call may have done something.

### A request

One type for both sides, with its method, path and scope, in `meh-link/src/api`:

```rust
pub struct PinThread { pub thread: ThreadId, pub pinned: bool }
endpoint!(PinThread: PUT "/v2/threads/{thread}/pinned" (thread), Operate => ());
```

A client calls `client.ask(PinThread { … })`. The component's `requests.rs` answers: `on` for what the gateway does, `relay`
for what it passes on to a device, `file` and `live` for files and streams. Its `routes()` goes in `workflows/requests.rs`.
Call `gateway.ask_device` outside of `gateway.with`. The same request twice has to change nothing more, because a client
asks again when it got no answer.

[`requests.txt`](../crates/meh-gateway/src/workflows/requests.txt) lists them all.
`MEH_WRITE_TYPES=1 mise x -- scripts/nextest.sh rest -E 'package(mehd) & test(the_list_has)'` writes it.

## What's true of one agent

Nothing outside these names an agent. One of meh's own implements the traits of `meh-harness` in a crate in its extension, and
`NATIVE_AGENTS` in `meh-daemon-common/src/native_agents.rs` lists it.

| | Where | Says |
| --- | --- | --- |
| **`Harness`** | `meh-proto/src/profile.rs` | Names, maker, limits, accounts it takes |
| **`OnDevice`, `Probes`, `LiveHarness`** | `extensions/*/native/src/lib.rs` | What's true without running it, and how a runner starts it |
| **`LiveAgent`** | `session.rs` beside it | What a running one does, and its `Capabilities` |
| **`AgentSummary`** | `meh-link/src/shared/extension_summary.rs` | What the gateway tells the apps about it |

It also needs a drawing as the `icon.svg` of its extension, which every app gets from the gateway, a list of the options it may get, and its maker's terms in [terms.md](terms.md).

### What a thread reads

**Only what meh gives it and what's in the repository,** so it's the same on every device. What someone set up for an agent on one
computer stays out: skills, plugins, hooks, rules, MCP servers, a favourite model. If people should have it, it's in meh, kept by
the gateway, and works with every agent. Never read it from the agent's own settings, and don't add a setting that only one agent
can follow.

- **An agent runs in a folder of meh's own,** which `OnDevice::folder_of_mehs_own` says, in `~/.meh/accounts`. Someone signs in
  there once, also if they're signed in outside meh. Never copy that sign-in: two programs that renew one sign each other out.
- **`tests/all/harness/personal.rs` checks it.** A new agent says there where its personal files are.
- **What stays of Claude Code's own settings is on a list,** `KEPT_` in `agents/claude.mjs`: how to connect, how long its files are
  kept, what it's denied, and that it reports nothing.
- **An agent's commands start without the person's shell setup,** which `mehd/src/commands/shell.rs` keeps out. They get `PATH` from meh.
- **Never change the person's own files** to leave something out. They use the agent without meh too.
- **An account set up outside meh is the exception,** such as Claude Code with Bedrock, or Codex with a company's own
  provider. That's in `~/.claude` or `~/.codex`, so it runs there. Codex reads the rest of `config.toml` and `AGENTS.md` too.

## Handing something to an agent

When meh starts a thread to get something done for the person, it's an `Errand` in `meh-gateway/src/workflows/setup_threads.rs`. Say what to do on which
devices. It writes the prompt, picks the profile and device, and says what the agent may do without asking. From there it's a thread
like any other.

## A rule about a thread

| | Goes in |
| --- | --- |
| **What's decided** | Plain functions in `meh-thread`. `next_step::decide` says what to do with what's waiting, `Hold` has a stop, what it lets go next and who ends a hold, `reconcile` says which waits are over and what's news of a pull request, and others go beside them. `ready` in the actor's `event_commit.rs` applies `Hold` to every change, so no caller does |
| **What needs the inbox** | The thread's loop in `mehd/src/worker/actor`. Only there is it known what's waiting. `local_device` brings each `ExternalUpdate`, such as a pull request, and decides nothing about a thread |
| **What's saved** | `mehd/src/store`. What belongs together is one `Change`, so a crash can't leave half of it |
| **An item's words** | `worker/actor/item_text.rs`. What's true of one agent is [in its folder](#whats-true-of-one-agent), also the name of a tool |

**For an edge case, first find every place that answers the same question,** also after a restart. If there's more than one, bring
them together as part of the fix. Give that place the facts it lacks, save those it needs after a restart, and take out the other
answers and what worked around them.

**Decide from what's known now, not because an event came.** One can be missed, or come while nothing can be saved.

## Where a thread lives

Its `Habitat`, in `mehd/src/habitat.rs`. Get it with `worker.habitat(thread)`. `Host` is a worktree, `Folder` runs directly in a
project folder, `Space` in a Space's own folder, and `Sandbox` in a container (`mehd/src/habitat/sandbox/`).
[The site](../web/site/src/content/docs/docs/habitats.mdx) says what it means to people. The gateway decides which one a new thread gets, and says so when it starts it.

| You want to | Use |
| --- | --- |
| **Start a program there, or show its path** | `runs_in` |
| **Open its files in `mehd`** | `opened`, which a sandbox refuses |
| **Know something that only takes the checkout,** such as what changed | A `Question`. A sandbox answers it inside, with the same code |
| **Do something that takes the repository or a sign-in too,** such as a push | A method of its own |

- **Never open what `runs_in` gives.** That compiles, and is a way around the sandbox.
- **An error is an error.** Don't look on the device instead when a habitat can't answer.
- **How a worktree is made, saved and removed** is in `habitat/worktree`, and nothing else may know.

## The janitor

What meh deletes on a device without being asked, so nobody has to look after their agents' leftovers.
[The site](../web/site/src/content/docs/docs/janitor.mdx) says what people can count on. `mehd/src/local_device/janitor.rs` has the list,
`Chore`, and each worker goes round it every minute.

| | Where |
| --- | --- |
| **When a worktree may go** | `meh-thread/src/worktree.rs`. The janitor and the gateway both ask it, so a device's page says what will happen |
| **Archiving what's finished** | `janitor/archiving.rs` |
| **Worktrees** | `janitor/worktrees.rs`, whatever the reason. Their snapshots in `janitor/snapshots.rs` |
| **What an extension made** | `mehd/src/local_device/extensions/cleanup.rs` |
| **When an archived thread expires, and an expired one is deleted** | Not a `Chore`: the gateway decides, `meh-gateway/src/workflows/threads/expiring/auto_expire.rs` with `meh-thread/src/retention.rs`. The worker refuses to expire one that was restored meanwhile. Deleting is the same as by hand |
| **An expired thread's output and attachments** | Not a `Chore`: `mehd/src/worker/output.rs`, which moves output between databases anyway |
| **Which threads a chore is about** | `mehd/src/store/retention_queries.rs`, so no chore reads all of them every minute |
| **How big it is, and what went** | `janitor/measuring.rs` and `janitor/cleanup_log.rs` |
| **What something else owns,** such as skills | With its owner, which the chore calls |

**To clean up something new,** add a `Chore`, and the compiler asks for the rest. It goes in `QUICK`, or in `SLOW` if it runs
someone's script or deletes a lot. If it's a thread's and takes space, give it a `Part` too, so it's measured, shown and counts
towards the limit. An extension [lists what it made](../web/site/src/content/docs/docs/extensions/building.mdx) and needs no code here.

- **An archived thread's worktree always goes,** an hour later, or at once if it expired, however it was archived and whatever is
  in it. Never add a reason to keep it, or a question, a setting or a button about it. A snapshot is what protects work, and it has
  what git can hold.
- **Look at what's there now.** A chore keeps no list of what to do, so a restart costs a round and nothing else. If one thing
  can fail every minute, `RetryBackoff` makes it wait an hour.
- **Whoever can't tell, keeps it.** An error, or not having heard from the gateway yet, is never a reason to delete. Only an
  archived worktree goes anyway, once that has gone on for a day.
- **Only what can be made again goes early.** The rest goes in a snapshot first, or, if its thread is open, stays.
- **Whole things, least recently used first.** Half a thread's output is no use to anyone.
- **No setting for one kind of thing.** One time and one limit cover all temporary work.

Who makes something for a moment, such as an unfinished download, deletes it itself.

## The runner

`mehd` runs as separate processes from the same binary so an update replaces only `mehd` without stopping or holding a turn:

| | Owns |
| --- | --- |
| **`mehd`** | Databases, thread state, inbox, waits, installs, profiles, gateway link, HTTP connectors, and one-shot agent ops |
| **`mehd runner`** | Live agent sessions, setup/cleanup scripts, local stdio connector/extension servers, screens, and terminals |
| **`mehd runner --collect`** | On Linux, a runner's parent. It adopts and collects what the runner's programs leave behind, and once the runner has ended stops what's left, except what threads left when an update replaced it |

- **Wire compatibility is one-way:** a newer `mehd` speaks to an older runner (`mehd/src/runner/wire.rs`). Every extensible struct uses `#[serde(default)]`, unknown requests reply `Unsupported`, and wire tests check literal JSON in both directions.
- **Numbered outputs and tool-call cache:** durable outputs are numbered per `run_id` and kept in the runner until `mehd` saves and acknowledges them. Tool calls carry `after_seq`, wait for that output to be saved, and save their answer in `threads.db` (`tool_calls`) in the same `Change` as what they changed.
- **Updates and going back:** `mehd` detaches without ending runners; the next `mehd` attaches, shuts down runners newer than itself, and ends all sessions only when going back restored `threads.db` (`updates/threads-restored`). A runner with no `mehd` attached for `DETACHED_TIMEOUT` ends what it has and exits.

## Who owns what else

| | Where |
| --- | --- |
| **If you should hear of something** | The gateway sets `Listed::status` once, and the apps, the bell and the agents read it. `components/notifications` picks where it rings, and what |
| **If you have to do something** | `components/todos` decides it, and it's a row in the bell of every app: a sign-in, a device, an update, an extension or changed skills |
| **If something isn't what was approved** | The component that proves it raises a flag in the gateway's `shared/flags`, with the evidence. It's then a notification, also under Security. Never a guess, a warning or a log |
| **What a device says of itself** | `WorkerInfo`, with a part for each owner in `meh-link/src/api`. A new field goes in its owner's part |
