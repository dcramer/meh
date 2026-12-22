# Agent Instructions

## Who does what
- **The gateway is the system.** It has everything shared, and all communication goes through it.
- **A worker runs its threads and keeps their conversations.** Whatever else it knows, it reports to the gateway.
- **A client only shows what the gateway says, and sends what someone wants.** It never asks a device or works out what another
  client needs too. Design the gateway's API for that first.
- **The desktop app manages everything. The mobile apps** read, answer and start threads, manage profiles, and sign in to
  connectors and extensions that are there.
- **iOS and Android are one product.** Change both in the same commit: design, behavior and features.

## Commands
`./dev` lists the rest.

| Task | Command |
| --- | --- |
| Test one module | `cargo nextest run --locked --workspace -E 'package(mehd) & test(worker::)'` |
| Lint | `cargo clippy --locked --workspace --all-targets` |
| Site and docs | `npm test` and `npm run build` in `web/site` |
| Build the Android app, or see it on a throwaway emulator | `./dev android` |
| See what it did, and why it's slow, stuck or flaky | `./dev trace` |

Never test or lint with `-p`: it compiles `mehd` again, for 5 minutes. Use `--workspace`, and choose tests with `-E`.

## Ask first
- New UI, or feedback on UI: show mocks, then build what they pick. A fix that keeps the design needs none.
- Anything that touches the user's own meh: `~/.meh`, `~/.local/bin/mehd`, port 7433. `./dev install` and `./dev run`
  can also update their devices.
- Tests in `real::` and `real_github::`. They use the user's accounts, and can cost money.
- Tags, releases, and the Release, Notice and TestFlight workflows.

**Never stop or repeat a nightly, and start one only if the person asks for it now.** Don't offer to. The next one brings a fix.

## Git
- **Only if you can push to `dcramer/meh`:** `gh repo view dcramer/meh --json viewerPermission` says `WRITE`, `MAINTAIN` or
  `ADMIN`. Otherwise follow `CONTRIBUTING.md`, and of this section only how a commit is written. Open no pull request that adds
  a feature, nor any before the person has read it.
- For more than a small change, and for anything about updates, releases, stored data, sign-ins, keys or the sandbox, follow the
  skill `review-change`. Load it before you build. It also says when to test.
- Commit other finished slices, only your own files: `./dev test --staged && git commit …`. `type(scope): Subject`, then why. End
  with `Co-Authored-By: ` and the agent's name and attribution byline.
- Then push `main` without asking. If it moved, rebase, and lint once if Rust changed. Test again only what you changed to solve
  a conflict. Only if GitHub's ruleset blocks the push, open a pull request and merge it right away:
  `gh pr merge --rebase --delete-branch`.
- Pushing publishes `web/site`. If you changed it, check that it deployed. If commits you didn't make go along, say which.
- **Fix a bug you find in the code you're changing,** if you know its cause, in a commit of its own, and say so in your report.
  Don't look for more, tidy what works, or ask about it.
- **File a bug only if it's separate work:** in other code, without a clear cause, much larger, or in need of a decision, a design
  or another device or account. Leave out private details. Label its kind (`bug`, `enhancement`, `spec` or `dev`), its
  part, and a platform only if it's just there. `Fixes #12` is for our own issues: a user's stays open until a release has the fix.

## Conventions
- No comments in code, doc comments included.
- A new way of doing something replaces the old one everywhere, in the same change, also in files others have open.
  A check exempts no old uses.
- **No separate suite for slow tests:** make them faster. Test in one process if you can, and start a real `mehd` once for each flow
  that needs one. `#[ignore = "why"]` is only for what needs an account, the network, a real agent or Windows, or gives a number.
- **Zero tolerance for flaky tests.** Fix the cause before you land anything else, whoever's test it is, and suspect the product
  first. Never only file it. No retries, longer limits or `#[ignore]`.
- When something fails, read its trace before you guess or repeat it. Never run tests in a loop: others share this computer.
- To search another repository, clone it with `--depth 1` to a temporary directory. Never use GitHub's code search.
- The app and `mehd` can be different versions: a new field between them needs `#[serde(default)]`. Say so when a change
  needs both updated.
- Never change a database step that's on `main`. Add one to the end of `STEPS`, and test it with old data.
- A file that's part of one other goes in its folder. What several share stays beside them.
- meh makes the right choice for people. A setting has to earn its place.

## Docs
- **By default, touch none.** If your change makes a sentence false, correct or delete only that. Add something only if you were
  asked to, or if a reader has to act to not lose work, expose a key or break something, and the program can't tell them.
- **`web/site` explains to people** how the parts fit together and what happens to their work, not features, edge cases, limits
  or timings. Draw it instead of writing it: a `Route` for what happens next, a `Sky` for what's where and who talks to whom, a
  `Seq` for who says what when. Never boxes and arrows. Then delete the text it replaces.
- **`docs/` tells agents** where things go, what's decided, and what the code can't enforce. Plans and research go in an issue.

## Read before you change
| What | File |
| --- | --- |
| Where code goes, the gateway's parts, a thread's rules, adding an agent | `docs/architecture.md` |
| Who gets in, and what each may do | `docs/gateway-access.md` |
| How anything looks or reads | `DESIGN.md` |
| Animation, toasts and what shows at once | `docs/motion.md` |
| How an agent is run. We never touch its prompt or tools | `docs/terms.md` |
| Installers and updates | `docs/installers.md` |
| The conversation page | `web/conversation/README.md` |
| The mobile apps | `docs/ios.md` |
| Extensions | `docs/extensions.md` |
| Traces and logs | `docs/telemetry.md` |
| Builds, tests, other devices, and what we take from others | `CONTRIBUTING.md` |
| Releases, and what a build has built in | `docs/releasing.md` |
| Why meh is as it is, and what's next | `design.mdx` and `roadmap.mdx` in `web/site/src/content/docs/docs` |
