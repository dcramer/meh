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

## Debugging meh with `sentry local`

It needs Node 20 or later, and no account:

```
npx sentry local
```

Then, in the app's settings, under General, choose **My own Sentry** and use
`http://meh@localhost:8969/1`, with **Full details**. If `sentry local` says another port, use that.
Every device reports to its own `localhost`, so run it on the one you're looking at.

## Reporting to Sentry

There's one address for everything (DG6): meh's Sentry, or the one in Settings. The gateway keeps
it, and every client and device uses it. No environment variable and no file on a device changes
that. meh's own is `MEH_SENTRY_DSN` while building. A copy built without it never asks. The signed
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

Programs that meh runs, such as git, are `process` spans. The names are from OpenTelemetry's
conventions for [HTTP](https://opentelemetry.io/docs/specs/semconv/http/),
[RPC](https://opentelemetry.io/docs/specs/semconv/rpc/) and
[generative AI, agents and MCP](https://github.com/open-telemetry/semantic-conventions-genai).
What they have no word for starts with `meh.`. Devices pass a trace on with W3C's
`traceparent`.

The metrics are `gen_ai.client.invoke_agent.duration` and `gen_ai.execute_tool.duration`.
Errors have a type, a message and a stack, and those of the conversation page have the
page's own stack.

## What's private

meh sees people's code and conversations, so:

- **What people and agents write is left out**: messages, commands and results. So are
  names, addresses, paths and threads' IDs. Full details turn that off, and only ever go to
  a Sentry of somebody's own.
- Keys and tokens are taken out even then.
- Only the first line of an error is kept, without what's in quotes. The rest is usually
  another program's output.
- What agents and MCP servers print goes in mehd's log and is never sent. Neither is the
  log itself.
