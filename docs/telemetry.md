# Errors, traces, logs and metrics

In OpenTelemetry's words, sent to Sentry's kind of receiver. [Logs and reports](../web/site/src/content/docs/docs/logs.mdx)
is what people are promised. **Nothing is sent until they say yes.**

## While working on meh

Every build that isn't for release traces itself in full to `sentry local`, on this computer only. `./dev look`, `run` and
`test` start that, and write its address to `target/traces-to`. Each folder has its own.

```
./dev trace                              the latest, one line each
./dev trace git fetch                    those with both words, from start to finish, with their logs
./dev trace --slow                       the slowest last
./dev trace --log slow to show           what took too long to show
./dev trace --home meh-moving-2a0100c6   what one device in a test did
```

To see what somebody's own Sentry would get, run `npx sentry local --port 8979`, then choose **My own Sentry** in the app
with `http://meh@localhost:8979/1` and **Full details**.

## Adding to it

- **A new attribute has to be in `FACTS`** in [`clean.rs`](../crates/meh-telemetry/src/clean.rs), or it never leaves.
  Everything goes out through `Outbox`, which cleans it, so nothing can get around that.
- **A thing somebody did is a log line,** not a trace: `meh_telemetry::happened("open thread").took(…).tell()`. Its name has
  to be in `EVENTS`. Nothing else that's logged is sent.
- **A new screen gets its timing from `Opening`** in `meh-client/src/opening.rs`. Start what it needs inside `within`: a span
  nests only in the active one.
- **Log an error with `meh_telemetry::report!(error, "couldn't save")`.** Only its kind is sent, such as `Git(Git(…))`,
  never its text.
- **A title is always the same words.** A name, a path or an ID goes in a field.
- **An exit code can be an answer,** such as git's 1 for "no". `is_an_answer` in `worktree.rs` knows which.
- **What OpenTelemetry has no word for** starts with `meh.`.

## What there is

| To know | Look at |
| --- | --- |
| What somebody did, and what led to an error | Logs, by `session.id`: one run of a program |
| How a conversation went | Its trace, whose ID is the thread's. Each turn is a branch. In logs the thread is `meh.thread` |
| Why one thing was slow or failed, and where | A trace of just that, across devices |
| How fast something usually is | Metrics |

`user.id` is the install, the same on all its devices. So "users" counts installs.

- **A conversation is always sent.** Another trace only if something in it failed or took over 500 ms. `LIMITS` in `shape.rs`
  has what may take longer. Each device decides about its own part, so a quick part elsewhere can be missing.
- **`restarted`** means mehd stopped during the turn. `cancelled` is only for what a person stopped.
- **A turn that's going on** has steps without a turn above them.
- **The iPhone app sends no traces,** since the gateway and the worker tell the same. iOS ends an app without telling it, so
  `leaving` sends what's left when it goes to the background. A crash in Swift isn't reported.

## Where it goes

One address for everything, which the gateway keeps: meh's Sentry, or the one in Settings. meh's own is built in, from
`MEH_SENTRY_DSN` or [this clone's git settings](releasing.md#whats-set-up-once), and a build without it never asks.
`SENTRY_DSN` and the like are ignored: those belong to whatever project the terminal is in. The environment is
`production` only for a release.

`MEH_LOG` sets how much is logged. A shell's doesn't reach mehd's service.

**Lines of code in a crash:** [`symbols.sh`](../scripts/symbols.sh) takes them out of each program, and the release uploads
them with [`upload-symbols.sh`](../scripts/upload-symbols.sh). `./dev ios testflight` uploads its own, from a Mac that ran
`npx sentry@4.8.0 auth login`.

## What's private

What people and agents write, names, addresses, paths, and what agents and MCP servers print never leave, unless somebody
turned on full details for a Sentry of their own. Keys are taken out even then. What a crash says is sent only up to the
first thing it quotes, because Rust quotes what it was working on.
