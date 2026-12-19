# Errors, traces, logs and metrics

mehd and the app say what they do in OpenTelemetry's words, and send it to Sentry's
format of receiver: Sentry itself, or [`sentry local`](https://cli.sentry.dev/commands/local/)
on your own device.

**Nothing is sent until somebody says yes.** The answer is a shared setting, and every
device follows it as it changes. What people are told about it is in
[Logs and reports](https://meh.tools/docs/logs).

## The one way out

Sentry's client gets an address that leads nowhere, and hands everything to `Outbox` in
[`crates/meh-telemetry/src/outbox.rs`](../crates/meh-telemetry/src/outbox.rs). It knows
where reports go at that moment, and drops, cleans or sends each one. That's why changing
the setting needs no restart, and why nothing can get around the cleaning.

[`clean.rs`](../crates/meh-telemetry/src/clean.rs) lists what may leave. A field that isn't
in there stays out, so **a new attribute on a span has to be added to `FACTS`** before it
shows up anywhere but in full details.

## While working on meh

Every build that isn't for release traces itself, with full details and its log, whatever the setting says.
`./dev look`, `./dev run` and `./dev test` start [`sentry local`](https://cli.sentry.dev/commands/local/) when
it isn't running, and write its address to `target/traces-to`. A program reads that file each time it has
something to send, so nothing has to be restarted. Each folder has its own, and so do worktrees. The app on
Windows can't read it, and gets it as `MEH_TRACES_TO`.

It isn't `sentry local run -- ./dev …`, because that would miss a plain `cargo test`. The agents meh
starts would also get its `SENTRY_SPOTLIGHT`, and mix what they're working on into meh's own traces.

`./dev trace` reads it:

```
./dev trace                     the latest, one line each
./dev trace git fetch           those with both words, from start to finish, with their logs
./dev trace --slow              the slowest last
./dev trace --home meh-moving-2a0100c6   what one device in a test did
```

It only ever goes to this computer: [`developing.rs`](../crates/meh-telemetry/src/developing.rs) refuses any
other address, and isn't in what people download. Nothing is hidden except what's
certainly a key or a password, so those don't end up in what an agent reads. It's kept in memory, 5,000 reports for each folder, until `sentry local` stops.

What the setting says is still followed at the same time, cleaned as always.

## Trying what people get

To see what somebody's own Sentry gets, run it on a port of its own:

```
npx sentry local --port 8979
```

Then, in the app's settings, under General, choose **My own Sentry** and use
`http://meh@localhost:8979/1`, with **Full details**.
Every device reports to its own `localhost`, so run it on the one you're looking at.

## Reporting to Sentry

There's one address for everything (DG6): meh's Sentry, or the one in Settings. The gateway keeps
it, and every client and device uses it. No environment variable and no file on a device changes
that in what people download. meh's own is `MEH_SENTRY_DSN` while building, or `meh.sentryDsn` in
[this clone's git settings](../README.md#before-the-first-one) for `./dev`. A copy built without it never asks. The
environment is `production` only for a release, and `development` for every other build. The signed
[notice](../README.md#changing-something-without-a-release) on meh.tools can move meh's own address or
take it away, but can't give one to a copy that was built without.

`MEH_LOG` is how much goes in the log: `error`, `warn`, `info`, `debug` or `trace`. A shell's doesn't reach
mehd's service. [How to give it one](https://meh.tools/docs/mehd/#variables-for-its-service) is in the docs.

meh ignores `SENTRY_DSN` and `SENTRY_SPOTLIGHT`, which belong to whatever project your terminal is
in. Nothing is sampled: what a script says in `traceparent` about its own trace doesn't change whether
meh sends its part. What's left out is [what went well](#only-what-was-slow-or-failed).

## Lines of code in a crash

What people download has the names of functions, but not their files and lines. Those would make it
several times as big. [`symbols.sh`](../scripts/symbols.sh) takes them out of each program after it's
built, and keeps them in `target/symbols`. The release workflow gives them to Sentry with
[`upload-symbols.sh`](../scripts/upload-symbols.sh), which stops if one of them has no lines in it.

A program and its debug file have the same ID, and that's how Sentry finds the right one. Linux and
macOS programs always have an ID. The Windows app gets one from `--build-id` in
[`build.rs`](../crates/meh-app/build.rs).

`./dev ios testflight` uploads the iPhone app's from the Mac that builds it, which has to be signed in to Sentry:
`npx sentry@4.8.0 auth login`.

`./dev package` keeps them too, but uploads nothing. To see what would be uploaded:

```
scripts/upload-symbols.sh target/symbols --no-upload
```

## What there is

| To know | Look at |
| --- | --- |
| What somebody did, in order, and what led up to an error | **Logs**, by `session.id` |
| How a conversation went | **Its trace**, one for each thread |
| Why one thing was slow or failed, and on which device | **A trace** of just that |
| How fast something usually is | **Metrics** |

These tie them together:

- `session.id` is one run of the app or of mehd. It's random, made when the program starts, and on everything it sends.
- `user.id` is the install, the same on all its devices.
- `gen_ai.conversation.id` is the thread. Sentry leaves that name out of logs, so there it's `meh.thread`.

### What happened

An app stays open for days, and what people do in it isn't one piece of work, so it's no trace. Each thing is a log line,
with how long it took in `meh.took_ms` and how it ended in `error.type`:

`open app`, `open thread`, `open panel`, `open page`, `open block`, `open search`, `send message`, `start thread`,
`reach the gateway`, `lose the gateway`, `start mehd`, `update mehd` and `stop mehd`.

`meh_telemetry::happened("open thread").took(…).tell()` writes one. The name has to be in `EVENTS` in
[`happened.rs`](../crates/meh-telemetry/src/happened.rs), and nothing else that's logged is ever sent.

### The iPhone app

It sends its crashes, errors, runs, and `reach the gateway` and `lose the gateway`. It sends no traces:
the worker already tells a conversation, and the gateway its part of each request, so the phone's would say the same twice.
`meh_telemetry::start_without_traces` also keeps `traceparent` out of what it asks, or the gateway's traces would
hang under one that nobody sent.

It has the same one way out, and the same cleaning. It follows the gateway's setting, keeps it in its own `diagnostics.json`
and deletes that when it's unpaired. iOS ends an app without telling it, so `leaving` ends the run and sends what's left
when the app goes to the background. A crash in Swift isn't reported, only one in Rust.
It doesn't read the signed notice, so only a new version changes meh's own address there.

### A conversation

A thread is one trace, however long it goes on. Its ID is the thread's own, written as a trace ID. Each turn is a branch of it:

```
gen_ai.invoke_agent    invoke_agent Codex             model, tokens, how it ended
  gen_ai.chat          chat gpt-6                     the agent thinks, and may say something
  gen_ai.execute_tool  execute_tool Bash              what it did
  mcp.server           tools/call ask_user            what it asked of meh
  gen_ai.chat          chat gpt-6                     the last one has the turn's tokens
```

meh doesn't see the agent's calls to its model, so a `chat` is the time between two tools. A helper's tools are under the
turn too. Sentry shows a conversation from these, with what was said only in full details.

Each step is sent when it's done, and the turn when it's over. So a turn that's still going has steps without a turn
above them. When mehd stops during one, it ends as `restarted`. `cancelled` is only for what a person stopped.
The first turn after a message links to the message's trace with `sentry.previous_trace`.

### One thing somebody waited for

Sending a message is a wait for the agent's first sign of life, across devices:

```
ui.action            send message                     the app. Also `start thread`
  http.client        POST /v1/threads/{thread}
    http.server      POST /v1/threads/{thread}        the gateway
      rpc.server     thread/send                      the device the thread runs on
  ui.action.step     wait for the agent               until it says or does something
```

A message that has to wait its turn ends there, with `meh.queued`.

Opening something in the app lasts from the click until it's on screen:

```
ui.load              open thread                      the app, with how many events it has
  ui.load.step       start web view                   only the first time
  http.client        GET /v1/threads/{thread}/events  ends once the stream is open
    meh.catch_up     catch up                         the gateway, reading the thread from its device
      rpc.server     read                             200 events at a time
  meh.receive        receive events                   until the thread is up to date. `meh.bytes` is what came
  ui.load.step       hand over                        giving them to the conversation page, `meh.bytes` of them
  ui.load.step       draw                             until they're painted. `meh.script_ms` is its script alone
```

`open panel` says which in `meh.panel`, and `update panel` is one that was already there. `open page`, `open block`
and `open search` are a web page in the panel, something large from a thread, and a search. What's left before it
shows ends as `cancelled`. `open app` lasts from the start of the program until its window is drawn and it has heard
from the gateway, in the steps `open window` and `connect`. In an `open thread` that the app still had or had loaded early, `meh.was_here` is true: it's
drawn first and caught up after.

Anything that takes over 500 ms, or 2 seconds for `open app`, also logs `slow to show`, with `meh.took_ms`. To see those:
`./dev trace --log slow to show`. A new screen gets this from `Opening` in
[`opening.rs`](../crates/meh-client/src/opening.rs). Start what it needs inside `within`, because Sentry's layer
nests a span in the one that's active and ignores any other parent.

Programs that meh runs, such as git, are `process` spans. git also answers with its exit code, such as 1 for "no",
and that isn't a failure: `is_an_answer` in [`worktree.rs`](../crates/mehd/src/worktree.rs) knows which. The names are from OpenTelemetry's
conventions for [HTTP](https://opentelemetry.io/docs/specs/semconv/http/),
[RPC](https://opentelemetry.io/docs/specs/semconv/rpc/) and
[generative AI, agents and MCP](https://github.com/open-telemetry/semantic-conventions-genai).
What they have no word for starts with `meh.`. Devices pass a trace on with W3C's
`traceparent`.

Every span says where it's from, in `service.name`, `os.name` and `meh.way`: `loopback`, `tailnet` or `network`,
for how that program reaches its gateway. `rpc.method` is what a request asked for, since many share one path.

The metrics are `gen_ai.client.invoke_agent.duration`, `gen_ai.execute_tool.duration`,
`meh.ui.first_answer.duration`, from sending until the agent's first sign, and
`meh.ui.open.duration`, which leaves out updates and what was cancelled.
Errors have a type, a message and a stack, and those of the conversation page have the
page's own stack.

### Only what was slow or failed

A conversation is always sent. Any other trace only goes when something in it failed or took over 500 ms, because the
log line and the metrics already tell the rest. `LIMITS` in [`shape.rs`](../crates/meh-telemetry/src/shape.rs) has what may
take longer, such as a window opening or waiting for an agent. Each device decides about its own part, so a slow trace can
miss a quick part that ran elsewhere. `meh.gateway_ms` says how long the gateway took of a request, from its `server-timing`.

Trying again while the gateway is away isn't sent either: `lose the gateway` says it once. `./dev trace` still gets
everything, and lists routine requests when you ask for them by name.

## What's private

meh sees people's code and conversations, so:

- **What people and agents write is left out**: messages, commands and results. So are
  names, addresses and paths. Full details turn that off, and only ever go to
  a Sentry of somebody's own.
- Keys and tokens are taken out even then.
- **An error's text stays on the device**, because it's often another program's output. What goes is its
  kind: the names of its type and variants, such as `Git(Git(…))`. Log an error with
  `meh_telemetry::report!(error, "couldn't save")`, which adds that. Without it, or when the error is only
  text, a report has the title and the stack.
- **Every report has the install's ID**, a random UUID the gateway keeps in its database and sends along with
  the settings. In Sentry it's the user (`user.id`, and a session's `did`), so "users" there counts installs.
  Each device saves it in `diagnostics.json`, for reports from before it finds the gateway. A device that has
  never found one sends none.
- A thread's ID is sent. It's random, and says nothing about what the thread is or whose. An ID anywhere else, such as in
  an error, is taken out.
- A title is sent, so it's always the same words. A name, a path or an ID goes in a field.
- What meh says when it crashes is sent up to the first thing it quotes, because Rust quotes the text it was
  working on.
- What agents and MCP servers print goes in mehd's log and is never sent. Neither is the
  log itself, except to `sentry local` while working on meh. Only [what happened](#what-happened) is.
  The last lines of a connector's command that stopped also go to your own gateway, without its keys, for the app to show.
