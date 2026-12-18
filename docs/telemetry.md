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

`MEH_LOG` is how much goes in the log: `error`, `warn`, `info`, `debug` or `trace`.

meh ignores `SENTRY_DSN` and `SENTRY_SPOTLIGHT`, which belong to whatever project your terminal is
in. There's no sampling:
what a script says in `traceparent` about its own trace doesn't change whether meh sends
its part.

## Lines of code in a crash

What people download has the names of functions, but not their files and lines. Those would make it
several times as big. [`symbols.sh`](../scripts/symbols.sh) takes them out of each program after it's
built, and keeps them in `target/symbols`. The release workflow gives them to Sentry with
[`upload-symbols.sh`](../scripts/upload-symbols.sh), which stops if one of them has no lines in it.

A program and its debug file have the same ID, and that's how Sentry finds the right one. Linux and
macOS programs always have an ID. The Windows app gets one from `--build-id` in
[`build.rs`](../crates/meh-app/build.rs).

`./dev package` keeps them too, but uploads nothing. To see what would be uploaded:

```
scripts/upload-symbols.sh target/symbols --no-upload
```

## What there is

One trace covers a turn from start to finish, across devices:

```
http.client          POST /v1/threads/{thread}        the app
  http.server        POST /v1/threads/{thread}        the gateway
    rpc.server       thread/send                      the device the thread runs on
      gen_ai.invoke_agent    invoke_agent Codex       the turn: model, tokens, how it ended
        gen_ai.execute_tool  execute_tool Bash        what the agent did
        mcp.server           tools/call ask_user      what it asked of meh
```

Another covers opening something in the app, from the click until it's on screen:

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
shows ends as `cancelled`. In an `open thread` that the app still had or had loaded early, `meh.was_here` is true: it's
drawn first and caught up after.

Anything that takes over 500 ms also logs `slow to show`, with `meh.took_ms`. To see those:
`./dev trace --log slow to show`. A new screen gets this from `Opening` in
[`opening.rs`](../crates/meh-app/src/opening.rs). Start what it needs inside `within`, because Sentry's layer
nests a span in the one that's active and ignores any other parent.

Programs that meh runs, such as git, are `process` spans. The names are from OpenTelemetry's
conventions for [HTTP](https://opentelemetry.io/docs/specs/semconv/http/),
[RPC](https://opentelemetry.io/docs/specs/semconv/rpc/) and
[generative AI, agents and MCP](https://github.com/open-telemetry/semantic-conventions-genai).
What they have no word for starts with `meh.`. Devices pass a trace on with W3C's
`traceparent`.

The metrics are `gen_ai.client.invoke_agent.duration`, `gen_ai.execute_tool.duration` and
`meh.ui.open.duration`, which leaves out updates and what was cancelled.
Errors have a type, a message and a stack, and those of the conversation page have the
page's own stack.

## What's private

meh sees people's code and conversations, so:

- **What people and agents write is left out**: messages, commands and results. So are
  names, addresses, paths and threads' IDs. Full details turn that off, and only ever go to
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
- A title is sent, so it's always the same words. A name, a path or an ID goes in a field.
- What meh says when it crashes is sent up to the first thing it quotes, because Rust quotes the text it was
  working on.
- What agents and MCP servers print goes in mehd's log and is never sent. Neither is the
  log itself, except to `sentry local` while working on meh.
