# Errors, traces, logs and metrics

mehd and the app say what they do in OpenTelemetry's words, and send it to Sentry's
format of receiver: Sentry itself, or [`sentry local`](https://cli.sentry.dev/commands/local/)
on your own computer.

**Nothing is sent until you turn it on.** No address is built in.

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

| | |
| --- | --- |
| `MEH_SENTRY_DSN` | Where to report. Empty turns off whatever was saved or built in |
| `"sentry_dsn"` in `~/.meh/meh.json` | The same for mehd, for when it's a service |
| `MEH_SENTRY_DSN` while building | Built in. Every copy of that build then reports by default |
| `SENTRY_TRACES_SAMPLE_RATE` | How many traces to keep, from 0 to 1. All of them unless set |
| `MEH_LOG` | How much goes in the log: `error`, `warn`, `info`, `debug` or `trace` |

`SENTRY_SPOTLIGHT` beats all of them. meh ignores `SENTRY_DSN`, which belongs to whatever
project your terminal is in. Agents don't inherit the settings of `sentry local`, so a
project that uses Sentry itself doesn't end up in meh's traces.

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

- **What people and agents write is left out**: messages, commands and results. Two things
  change that: a receiver on this computer, and
  `OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT=true`, which is OpenTelemetry's own
  setting for it.
- What agents and MCP servers print goes in mehd's log and is never sent.
- Your computer's name is left out, and your home folder is written as `~`.
- **An error can still name things**: a file, a branch, a project's folder, or the
  gateway's address on your network. Traces have the IDs of threads and the names of
  tools and models.
