# Agent Instructions

## Who does what
Settle this before you design anything. `docs/architecture.md` says where code goes, and has the few exceptions.
- **The gateway has everything shared:** settings, history, statistics, notifications, what other services say, and what's
  known of each device, also while it's off. All communication goes through it.
- **A worker runs its threads and keeps their conversations.** What else it knows or measures, it reports to the gateway.
- **A client shows what the gateway says, and sends what someone wants.** It never talks to a device. If it would ask a
  device for something to show, go through several devices, or keep or work out what another client needs too, build that
  in the gateway first.
- **A full client manages everything:** the desktop app. **A thin client manages nothing:** the iPhone app reads, answers
  and starts threads. Never give it controls for devices, accounts, connectors or shared settings.

## Commands
| Task | Command |
| --- | --- |
| Test one module | `cargo nextest run --locked --workspace -E 'package(mehd) & test(worker::)'` |
| All checks, and the tests that need no accounts | `./dev test` |
| The same, for exactly what's staged | `./dev test --staged` |
| What a release checks first, as on GitHub | `./dev test --clean` |
| Write the page's types from Rust's, after changing one | `./dev types` |
| Known security problems in dependencies, and where they come from | `./dev audit` |
| Conversation page: test, types | `npm test` and `npm run check` in `web/conversation` |
| Site and docs: test, links | `npm test` and `npm run build` in `web/site` |
| See the app | `./dev look` |
| What it did, how long that took and what it logged | `./dev trace` |
| See the iPhone app, on a Mac | `./dev ios shot sidebar dark`, and `docs/ios.md` |
| Lint | `cargo clippy --locked -p <crate> --all-targets` |

## Leave the user's own meh alone
- It runs on this computer: `~/.meh`, `~/.local/bin/mehd`, port 7433. Never test against it,
  stop it or replace it without asking.
- Try things with `./dev look`, or with `MEH_HOME` set to a folder of your own.
- A new app doesn't update a running `mehd`. Say so when a change needs both.
- `./dev run` opens a window on the user's screen, and `./dev install` replaces their app and `mehd`.
  Ask first.
- Ignored tests with `real` in their name use the user's accounts, and some cost money. Ask first. The others are free.

## Find out why
- Every build that isn't for release traces itself, here and in tests. When something is slow, stuck, fails
  or fails only sometimes, read what it did before you guess, add prints or run it again: `./dev trace`,
  then `./dev trace <words>`. A test of several devices that fails prints each one's log and trace command.
- Then read the code it points at. Repeat a test to confirm a fix, not to look for the cause: other
  sessions share this computer, and a loop makes their tests fail too.
- Nothing there for what you need to know? Add a span or a log line, and leave it in.

## Builds
- `./dev test` runs Rust tests with [nextest](https://nexte.st), each in a process of its own. It stops
  one after 3 minutes and names it. `.config/nextest.toml` has the limits.
- `tests/all/harness` checks that meh and the real Claude Code and Codex fit together. `./dev test` runs it when that code
  or their version changes. They get a pretend model, whose plan a test writes with `harness/mind.rs`, from what a real one was
  seen to do. Only one smoke test for each, in `harness/real.rs`, asks a real one. Don't add more.
- What a run's tests leave in the temporary folder stays in `/tmp/meh-tests-<user>/` for an hour or more.
- `./dev` runs `cargo` through [mbx](https://mr-boxington.jdx.dev), which shares compiled packages between
  worktrees and deletes old builds by itself. `target` is a link into its cache. The `cargo` you type has to
  be mbx's too.
- Compiling `meh-app` also builds the conversation page from `web/conversation`, with Node, and installs its
  npm packages if they're missing.
- `output file … is not writeable` means this shell's `cargo` isn't mbx's. `./dev setup --check` says why.

## Git
- Commit to `main`, one finished slice at a time. `type(scope): Subject`, then why.
- Test everything that uses what you changed, not only its own crate, and join the commit to it:
  `./dev test --staged && git commit …`. If it fails, the last line says which file in
  `target/failed` has all of its output. Look there before running it again.
- Commit only your own files, by path. An agent that writes code while you do too gets its own worktree.
- A hook checks comments and format in what's being committed. `./dev setup` turns it on. Fix what it
  finds. Don't use `--no-verify`.
- Push `main` once your commit passes, without asking. That publishes `web/site` to meh.tools, so check
  that it deployed. If commits you didn't make would go with it, say which.
- Never push a tag, run the Release workflow or publish a release unless asked to.

## Bugs
- Tracked in GitHub Issues. File one you find but won't fix now, after a look at `gh issue list`:
  what happens, what should, and how to see it.
- The commit that fixes one says `Fixes #12`. That closes it once `main` is pushed.
- Issues go public with the repo. Leave out private details, such as device names and addresses.

## Conventions
- No code comments, doc comments included. Say it with names, types and tests, and put why in
  the commit message. Only what a tool reads may stay, such as `@ts-expect-error` and shebangs.
  Help text for `clap` goes in `help = "…"`, not in `///`. ast-grep checks it, with
  `rules/no-comments.yml`.
- A file that's part of one other goes in its folder, like `desk/waits.rs`. What several share stays
  beside them, never inside one of them: `rows.rs`, not `settings/rows.rs`.
- More than about 600 lines of tests go in `foo/tests.rs`.
- App and `mehd` can be different versions. A new field in `crates/meh-link/src/api.rs`, `api/` or
  `crates/meh-proto` needs `#[serde(default)]`.
- A change to a database is a new step at the end of its `STEPS`, with a test that takes old data
  through it. Never change or remove a step that's on `main`. `crates/mehd/src/migrate.rs` runs them.
- Run agents as their makers ship them: it keeps us within their terms, and their cache working. Never change a
  system prompt or tool list. meh's own tools and instructions come only from its MCP server. Read `docs/terms.md`
  before adding an option or an agent.
- Little to set up: meh makes the right choice for people, and a setting has to earn its place.
- To ask another service something, write a `Source` in the gateway and hold it in a `Kept`, as `gateway/github.rs` and
  `gateway/prs.rs` do. Workers ask with an `Ask`, clients hear `News`.
- The desktop and iPhone apps look the same, and only their layout differs. A change to a mark, icon, size, colour or
  word in one goes in the other too. `DESIGN.md` says what's shared.
- What the app should still have after a restart or without its gateway goes on a `Shelf` of `meh-client/src/cache.rs`,
  with a name and a limit in bytes. Anything on it may be gone, so always be able to ask again. Never put a key or a
  secret there.
- Anything clickable in the app gets a name: `.named("Remove")`.
- What someone changes shows right away. A toast is only for what the screen can't show. `docs/motion.md` says
  where the rest goes.
- Changing what `meh` does also changes its page in `web/site/src/content/docs/docs`.
  Building something from the roadmap takes it off `roadmap.mdx` and removes `<Status>` from its page.
- Working notes and checklists don't go in `docs/`.
- Before calling a screen done, look at it in the states people meet it in.
- Before docs or the app say what happens, or what can't be done, find it in the code or the real
  program. If that takes someone's permission, ask at the start, not the end.

## References
| Need | File |
| --- | --- |
| Setup, Windows from WSL, releases | `README.md` |
| Design: why, what's next, how each part works | `web/site/src/content/docs/docs`, from `design.mdx` and `roadmap.mdx` |
| Where code goes: gateway, worker or client. Adding an agent | `docs/architecture.md` |
| Who the gateway lets in and cuts off, and the way back, before changing either | `docs/gateway-access.md` |
| Colours, type, voice, drawings and logo | `DESIGN.md` |
| The first design, a record | `docs/design.md` |
| Installers and updates, before changing either | `docs/installers.md` |
| What the agents' makers allow, before changing an adapter | `docs/terms.md` |
| The iPhone app: its design, and how agents build and check it | `docs/ios.md` |
| Extensions: what they can do, how they run, what's built and what's next | `docs/extensions.md` |
| Animation, toasts and tone | `docs/motion.md` |
| Traces and logs | `docs/telemetry.md` |
| API | `web/site/src/content/docs/docs/api.mdx` |

## Commit Attribution
AI commits MUST include:
```
Co-Authored-By: (the agent's name and attribution byline)
```
