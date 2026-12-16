# Errors, traces, logs and metrics

mehd and the app say what they do in OpenTelemetry's words, and send it to Sentry's
format of receiver: Sentry itself, or [`sentry local`](https://cli.sentry.dev/commands/local/)
on your own computer.

**Nothing is sent until somebody says yes.** The answer is a shared setting, and every
computer follows it as it changes. What people are told about it is in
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

It needs Node 20 or later, and no account. In one terminal:

```
npx sentry local
```

Then start mehd and the app in others, with `SENTRY_SPOTLIGHT` set:

```
SENTRY_SPOTLIGHT=1 cargo run -p mehd -- --gateway
SENTRY_SPOTLIGHT=1 cargo run -p meh-app
```

Everything shows up in the first terminal, and at the address it prints. If it says another
port than 8969, use the address it gives instead of `1`. `sentry local run -- <command>`
works too: it sets the variable itself.

A mehd that's already running keeps the settings it started with, so stop it first with
`meh stop`. `meh start` passes the settings on, unless systemd or launchd runs mehd: a
service sees nobody's environment. For a service, put `"sentry_dsn"` in `~/.meh/meh.json`,
or run `mehd` in a terminal while you debug.

## Reporting to Sentry

The first of these that's there wins (DG6):

| | |
| --- | --- |
| `SENTRY_SPOTLIGHT` | `sentry local`. It gets full details |
| `MEH_SENTRY_DSN` | Where to report. Empty turns it off |
| `"sentry_dsn"` in `~/.meh/meh.json` | The same for mehd, for when it's a service |
| The shared setting | Off, meh's own Sentry, or yours |
| `MEH_SENTRY_DSN` while building | meh's own Sentry. Without it, that copy never asks |

`MEH_LOG` is how much goes in the log: `error`, `warn`, `info`, `debug` or `trace`.

meh ignores `SENTRY_DSN`, which belongs to whatever project your terminal is in, and takes
its own settings out of the environment before it starts an agent. There's no sampling:
what a script says in `traceparent` about its own trace doesn't change whether meh sends
its part.

## What there is

One trace covers a turn from start to finish, across computers:

```
http.client          POST /v1/threads/{thread}        the app
  http.server        POST /v1/threads/{thread}        the gateway
    rpc.server       thread/send                      the computer the thread runs on
      gen_ai.invoke_agent    invoke_agent Codex       the turn: model, tokens, how it ended
        gen_ai.execute_tool  execute_tool Bash        what the agent did
        mcp.server           tools/call ask_user      what it asked of meh
```

Programs that meh runs, such as git, are `process` spans. The names are from OpenTelemetry's
conventions for [HTTP](https://opentelemetry.io/docs/specs/semconv/http/),
[RPC](https://opentelemetry.io/docs/specs/semconv/rpc/) and
[generative AI, agents and MCP](https://github.com/open-telemetry/semantic-conventions-genai).
What they have no word for starts with `meh.`. Computers pass a trace on with W3C's
`traceparent`.

The metrics are `gen_ai.client.invoke_agent.duration` and `gen_ai.execute_tool.duration`.
Errors have a type, a message and a stack, and those of the conversation page have the
page's own stack.

## What's private

meh sees people's code and conversations, so:

- **What people and agents write is left out**: messages, commands and results. So are
  names, addresses, paths and threads' IDs. Full details turn that off, and only ever go to
  `sentry local` or to a Sentry of somebody's own.
- Keys and tokens are taken out even then.
- Only the first line of an error is kept, without what's in quotes. The rest is usually
  another program's output.
- What agents and MCP servers print goes in mehd's log and is never sent. Neither is the
  log itself, except to `sentry local`.
- `OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT` turns full details on or off for a
  computer that has an address of its own.
