# Agent Instructions

## Who does what
- **The gateway is the system.** It has everything shared, also what's known of a device that's off, and all
  communication goes through it.
- **A worker runs its threads and keeps their conversations.** Whatever else it knows, it reports to the gateway.
- **A client is an interface to it.** It shows what the gateway says, and sends what someone wants. It never asks a
  device, goes through several, or works out what another client needs too. Design the gateway's API for that first.
- **The desktop app is a full client:** it manages everything. **The mobile apps are thin clients:** they read, answer and
  start threads, and manage profiles.
- **iOS and Android are one mobile product. Change one, change both.** Keep design, layout, behavior and features in
  sync in the same commit.

## Commands
`./dev` lists the rest.

| Task | Command |
| --- | --- |
| Test one module | `cargo nextest run --locked --workspace -E 'package(mehd) & test(worker::)'` |
| Lint | `cargo clippy --locked --workspace --all-targets` |
| Test what's staged, and all that uses it | `./dev test --staged` |
| Conversation page | `npm test` and `npm run check` in `web/conversation` |
| Site and docs | `npm test` and `npm run build` in `web/site` |
| Try the app, away from the user's | `./dev look` |
| Build the Android app | `./dev android build` |
| See the Android app on a throwaway emulator | `./dev android shot sidebar dark --mock typical` |
| See what it did, and why it's slow, stuck or flaky | `./dev trace` |

Never test or lint with `-p`. It compiles `mehd` a second time, about 5 minutes, and the checks can't use the result.
Use `--workspace`, and choose tests with `-E`.

## Ask first
- New UI, or feedback on UI: show mocks first, then build what they pick. A fix that keeps the design needs none.
- The user's own meh runs on this computer: `~/.meh`, `~/.local/bin/mehd`, port 7433. Don't test against it, stop it or
  replace it. `./dev install` does, and `./dev run` opens a window on their screen.
- Ignored tests with `real` in their name use their accounts and cost money.
- Tags, releases and the Release workflow.

**Never stop or repeat a nightly, and never start one unless the person asks for it now.** Don't offer to. GitHub makes one every
night. If it failed or lacks a fix, the next one brings it.

## Git
- **Only for those who can push to `dcramer/meh`,** not just to a fork. If you don't know,
  `gh repo view dcramer/meh --json viewerPermission` says. Unless it's `WRITE`, `MAINTAIN` or `ADMIN`, follow `CONTRIBUTING.md`
  instead, and of this section only how a commit is written. Don't open a pull request that adds a feature, nor any before the
  person has read it.
- More than a small change is reviewed before it lands, by an agent that hasn't seen your reasoning: the skill `review-change`.
  Load it before you build anything about updates, releases, stored data, sign-ins, keys or the sandbox, however small.
- Commit finished slices to `main`, only your own files: `./dev test --staged && git commit …`. `type(scope): Subject`,
  then why. If it fails, read the file in `target/failed` that it names before you run it again.
- Test once. If `main` moved, rebase and push: a clean rebase needs only the lint, once, and only if Rust changed. Test
  again only what you changed to solve a conflict.
- Then push `main` without asking. We don't leave PRs open for review — if GitHub's ruleset blocks a direct push, push
  a short-lived branch, open a PR and merge it immediately (`gh pr merge --rebase --delete-branch`). Pushing `main`
  publishes `web/site`, so check that it deployed. If commits you didn't make go along, say which.
- Fix a bug you find in the code you're changing, if you know its cause: in the same piece of work, in a commit of its
  own, with a line in your report. Don't look for more, tidy what works, or ask about it.
- File a bug only if it's separate work: it's in other code, its cause isn't clear, or the fix needs the person's
  decision, another device or account, a change of design, or is a much larger job. Leave out private details: issues will
  be public. Label it: one of `bug`, `enhancement`, `spec` or `dev`, its platform if it's only there, and its part.
  `gh label list` says what each is for. `Fixes #12` closes an issue.
- End AI commits with `Co-Authored-By: ` and the agent's name and attribution byline.

## Conventions
- No comments in code, doc comments included. Names, types and tests say it, and the commit says why.
- A new way of doing something replaces the old one everywhere, in the same change: agents copy whatever they find. Leave
  no old uses for later and no exceptions in a rule, also when others have those files open. They'll rebase.
- **Every test runs at every commit,** in one process if it can. Start a real `mehd` once for each flow that needs one.
  Only what needs an account, the network, a real agent or Windows, or gives a number, is `#[ignore = "why"]`. A slow
  test gets faster, not a suite of its own.
- **Zero tolerance for flaky tests.** One stops releases and everyone's commits. If a test fails and then passes with the
  same code, fix it before you land anything else, also if it isn't yours: never call it unrelated, or only file it. Find
  the cause in its trace, and first suspect the product. Then wait for a signal, never for time. No retries, longer limits
  or `#[ignore]`.
- When something fails, read its trace before you guess or repeat it. Others share this computer, and a loop breaks
  their tests.
- To search another repository's code, clone it to a temporary directory and use `rg`:
  `git clone --depth 1 <url> "$(mktemp -d)/<name>"`. Don't use GitHub's code search (`gh search code`,
  `gh api search/code`): all threads together get 10 a minute.
- The app and `mehd` can be different versions: a new field between them needs `#[serde(default)]`. Say so when a change
  needs both updated.
- Never change a database step that's on `main`. Add one to the end of `STEPS`, and test it with old data.
- A file that's part of one other goes in its folder. What several share stays beside them.
- meh makes the right choice for people. A setting has to earn its place.

## Docs
- **By default, touch none.** A test says what a change does, and the commit says why. Make a mistake hard to repeat in the
  code, not in a doc.
- **If your change makes a sentence false,** correct it or delete it. Leave out the rest of what you built.
- **Add something only if you were asked to, or if a reader has to act** to not lose work, expose a key or break something,
  and the program can't tell them in time. Say what to do. The commit then needs a line `Doc-reason:`.
- **`web/site` explains meh to people:** how the parts fit together, and what happens to their work. It's no list of
  features, edge cases, limits or timings, and doesn't repeat the screen.
  **Draw it instead of writing it:** a `Route` for what happens next, a `Sky` for what's where and who talks to whom, a `Seq`
  for who says what when. Never boxes and arrows. Then delete the text it replaces.
- **`docs/` tells agents** where things go, what's decided, and what the code can't enforce. Plans and research go in an
  issue.

## Read before you change
| What | File |
| --- | --- |
| Where code goes, the gateway's parts, a thread's rules, adding an agent | `docs/architecture.md` |
| Who gets in, and what each may do | `docs/gateway-access.md` |
| How anything looks or reads. The apps are one product | `DESIGN.md` |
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
