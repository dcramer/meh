# Errors, traces, logs and metrics

In OpenTelemetry's words, sent to Sentry's kind of receiver. [Telemetry](../web/site/src/content/docs/docs/security.mdx)
is what people are promised. **No report is sent until they say yes,** except
`meh.install`, which is on until they turn it off.

## While working on meh

Every build that isn't for release traces itself in full to `sentry local`, on this computer only. `mise run` and
`look` start that, and write its address to `target/traces-to`. Each folder has its own. Tests send nothing, unless you set
`MEH_TRACES_TO` to that address, and a failed one prints the log of each `mehd` it started.

```
mise trace                              the latest, one line each
mise trace git fetch                    those with both words, from start to finish, with their logs
mise trace --slow                       the slowest last
mise trace --log slow to show           what took too long to show
mise trace --home meh-moving-2a0100c6   what one mehd did
```

## Adding to it

- **A new attribute has to be in `FACTS`** in [`scrub.rs`](../crates/meh-telemetry/src/scrub.rs), or it never leaves.
  Everything but `meh.install` goes out through `Outbox`, which cleans it.
- **A thing somebody did is a log line,** not a trace: `meh_telemetry::event("open thread").took(…).tell()`. Its name has
  to be in `EVENTS`. Nothing else that's logged is sent.
- **A new screen gets its timing from `LoadTrace`** in `meh-client/src/load_trace.rs`. Start what it needs inside `within`: a span
  nests only in the active one.
- **Log an error with `meh_telemetry::report!(error, "couldn't save")`.** Only its kind is sent, such as `Git(Git(…))`,
  never its text.
- **A title is always the same words.** A name, a path or an ID goes in a field.
- **An exit code can be an answer,** such as git's 1 for "no". `is_an_answer` in `git.rs` knows which.
- **What OpenTelemetry has no word for** starts with `meh.`.

## What there is

| To know | Look at |
| --- | --- |
| What somebody did, and what led to an error | Logs, by `session.id`: one run of a program |
| How a conversation went | Its trace, whose ID is the thread's. Each turn is a branch. In logs the thread is `meh.thread` |
| What one thing took, and where | A trace of just that, across devices |
| How fast something usually is | Metrics |

`user.id` is the install, the same on all its devices. So "users" counts installs.

**`meh.install` is basic telemetry,** on until someone chooses Off. The gateway sends this metric when it starts and every hour, from
`install_metric.rs`, past the `Outbox`. It has the install, the environment and the release, which is also there as `meh.version`, such as
`0.2.1-dev`, and `meh.build`, such as 2012. People are promised nothing else is in it. Count installs with `count_unique(user.id)`,
never by adding it up.

- **Every trace is sent whole.** Whoever starts it decides, and `traceparent` tells the gateway and each device. What's in
  `UNTRACED` in `envelope_enrich.rs` starts none, also when it fails: long waits for news, the parts of a build, and reports with the
  orders they cause. Without that, idle apps would send all day.
- **`unseen`** means a window opened that was never drawn. Leave it out when you look at how long opening takes.
- **`restarted`** means mehd stopped during the turn. `cancelled` is only for what a person stopped.
- **A turn that's going on** has steps without a turn above them.
- **The iPhone app sends no traces,** since the gateway and the worker tell the same. iOS ends an app without telling it, so
  `leaving` sends what's left when it goes to the background. A crash in Swift isn't reported.

## Where it goes

To meh's Sentry and nowhere else. The gateway keeps if it may. The address is built in, from
`MEH_SENTRY_DSN` or [this clone's git settings](releasing.md#whats-set-up-once), and a build without it never asks.
`SENTRY_DSN` and the like are ignored: those belong to whatever project the terminal is in. The environment is
`stable` only for a release, and `nightly` for a nightly.

`MEH_LOG` sets how much is logged. A shell's doesn't reach mehd's service.

**Lines of code in a crash:** [`symbols.sh`](../scripts/symbols.sh) takes them out of each program, and the release uploads
them with [`upload-symbols.sh`](../scripts/upload-symbols.sh). `mise ios testflight` uploads its own.

## What's private

What people and agents write, names, addresses, paths, and what agents and MCP servers print never leave. What a crash says is sent only up to the
first thing it quotes, because Rust quotes what it was working on.
