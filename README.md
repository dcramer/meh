# meh

Run coding agents, on your own devices, from one app. Claude Code, Codex and
Antigravity, each thread in its own git worktree, on this device or any other you've added.

[meh.tools/docs](https://meh.tools/docs/) says how it works, [why](https://meh.tools/docs/design/) and
[what's next](https://meh.tools/docs/roadmap/). [docs/design.md](docs/design.md) is the design from before
there was any code, kept as a record.

## What's here

| | |
| --- | --- |
| [`crates/mehd`](crates/mehd) | The daemon, and the `meh` command: gateway, worker, agents, worktrees |
| [`crates/meh-app`](crates/meh-app) | The desktop app |
| [`crates/meh-client`](crates/meh-client) | What both apps know and do, without the drawing: the connection, copies, and what they show |
| [`crates/meh-desktop`](crates/meh-desktop) | What only the desktop app knows and does, without the drawing: setup, updates |
| [`crates/meh-link`](crates/meh-link) | Pairing, TLS, the shared settings, and the API's types |
| [`crates/meh-telemetry`](crates/meh-telemetry) | Errors, traces and logs, for both programs |
| [`crates/meh-pages`](crates/meh-pages) | Builds `web/conversation` for the app |
| [`crates/meh-proto`](crates/meh-proto) | Threads: events, content, IDs |
| [`crates/meh-speech`](crates/meh-speech) | Turns what you say into text: a program beside the desktop app, a library in the iPhone app |
| [`web/conversation`](web/conversation) | The conversation, as a web page the app shows |
| [`web/site`](web/site) | [meh.tools](https://meh.tools) and its docs, as static pages for Vercel |
| [`agents`](agents) | The way to Claude Code, pinned by checksum, and the agents the tests run with |
| [`api.mdx`](web/site/src/content/docs/docs/api.mdx) | The gateway's API, for your own client. It's a page of the docs |
| [`docs/architecture.md`](docs/architecture.md) | What the gateway, workers and clients each decide, and where new code goes |
| [`docs/installers.md`](docs/installers.md) | How meh is installed and updates itself on each system, and why |
| [`docs/telemetry.md`](docs/telemetry.md) | Traces, logs and errors, and how to see them with `sentry local` |
| [`docs/motion.md`](docs/motion.md) | How meh moves, its small words, and a gallery of both |

## Working on it

With [rustup](https://rustup.rs) and [Node](https://nodejs.org) 24 installed, this gets the rest, on
Ubuntu, Debian or macOS. `--check` only says what's missing:

```
./dev setup
```

It also has Git check each commit for comments and format, with [a hook](.githooks/pre-commit).

[mbx](https://mr-boxington.jdx.dev) shares what's compiled between worktrees, and deletes builds nobody
uses. `./dev` runs `cargo` through it by itself. For the `cargo` you type, put its folder first in your
`PATH`, as setup says. It then does that for your other Rust projects too. `target` becomes a link to a
folder it looks after.

The exact versions are in [`rust-toolchain.toml`](rust-toolchain.toml), which rustup installs by
itself, and [`.node-version`](.node-version), which fnm reads. The release workflow uses the same ones.

Then:

```
./dev run       # build the app and open it
./dev test
```

`./dev` on its own lists the rest. It takes `windows`, `linux` or `mac`, and without one it
means this computer. In WSL that's Windows, so for the Linux app there, say
`./dev run linux`. What follows `--` goes to the app: `./dev run -- --gallery`.

These builds only know which line each function is on, which is all a backtrace needs and makes them
quicker. For a debugger, build with `cargo build --profile debug -p mehd -p meh-app`.

`./dev look` opens a throwaway meh that nobody sees, with pretend agents, uses it and takes
pictures. It's how a coding agent checks a screen, and it works while your own meh runs.

Building the app also builds the conversation page into it, with Node. To work on the page alone:

```
cd web/conversation && npm test && npm run dev
```

The site is built with Astro, and its docs with [Starlight](https://starlight.astro.build):

```
cd web/site && npm run dev
```

The docs are in `web/site/src/content/docs/docs`, and their drawings in `web/site/src/drawings`. If
a change makes a page wrong, change the page along with it. Building something from the roadmap takes it off
`roadmap.mdx`, and `<Status>` off its page. `npm test` there fails when a command
or an agent's tool isn't on its page, and `npm run build` when a link is broken.

### Using your own build

```
./dev install
```

This builds the app and mehd the way people get them, and installs both where theirs go, in place of the ones
that are there. On a computer without a screen, `./dev install mehd` leaves out the app.

- **The app** doesn't open by itself. If it was open, quit it and open it again. On Windows, quit it when the
  installer starts, or that gives up after a minute.
- **mehd** changes over once no thread is running, and goes back if the new one doesn't work. To do it now,
  run `meh update`. If none is running, it starts. On a new device it still has to be set up.

Neither updates itself, so run it again for a newer one. The app also
[gives its mehd to your gateway, which updates your other devices](#mehd-on-another-device), unless **Update automatically** is off.

A mehd from a release only takes signed ones. To replace that, run `meh stop` first, which stops what's running.

### The Windows app, from WSL

mehd runs on Linux and macOS only. On Windows there's just the app, and it uses a mehd in
WSL. `./dev run windows` builds the app here and opens it on your Windows desktop. Choose
your WSL system in the first step. The app brings the mehd from this checkout and puts it in
`~/.local/bin` there, as one that people download does. While an older mehd runs, it stays until you
click its arrow in **Settings > Devices**. The Windows and Linux apps can share one gateway and its threads.

To keep a test gateway apart from your own, give both programs a folder:

```
MEH_HOME=/tmp/meh-test cargo run -p mehd -- --gateway
MEH_APP_HOME=/tmp/meh-app cargo run -p meh-app
```

`MEH_AGENTS` and `MEH_NODE` point mehd at agents and a Node that are already there, such
as this repo's `agents` after `npm install`, so it downloads nothing.

`MEH_GITHUB` is where to find GitHub, such as `http://127.0.0.1:8000`. `./dev look start --github` has a pretend one.
Signing in there also takes a build with `MEH_GITHUB_APP`, such as `"pretend pretend"`.

Tests use pretend models. Only two ask a real one, once for each agent, so they cost a little and need you to be
signed in. Two others read public pull requests with `gh`:

```
cargo nextest run --locked -p mehd --test all --run-ignored only -E 'test(/real/)'
```

`docs/terms.md` has those that run the agents for free. Don't add more that ask a real model.

### When a build or a test gets in the way

- **`output file … is not writeable`** means this shell's `cargo` isn't mbx's. `./dev setup --check` says why.
- **A Rust test that takes over 3 minutes** is stopped and named. `.config/nextest.toml` has the limits.
- **What tests leave behind** stays in `/tmp/meh-tests-<user>/` for an hour or more.
- **A test of several devices that fails** prints each one's log, and the command for its trace.
- **Nothing in a trace for what you need to know?** Add a span or a log line, and leave it in.
- **A Rust type that the page or the iPhone app uses changed?** `./dev types` writes theirs.
- **More than about 600 lines of tests** go in `foo/tests.rs`.

### mehd on another device

```
./dev send atlas
```

This builds mehd from this checkout, puts it on `atlas` through SSH, and starts it. `atlas` is whatever
you'd type after `ssh`, and if that asks for a password, it asks once. It needs git there. From Linux or
WSL, `atlas` can be Linux or a Mac, with either kind of processor. From a Mac, it has to be a Mac.

A worker is updated and stays a worker. Anything else becomes a gateway, or stays one, and you get a new
link to paste into the app. To have it join the gateway on this computer instead:

```
./dev send atlas --join
```

If your gateway is somewhere else, run `meh setup code` there and use its link. What follows the device is
what you'd type after `meh` on it:

```
./dev send atlas setup join '<link>'
```

A mehd built here doesn't update itself. After a change, send it again, or let the app do it. The one
`./dev run` opens has a mehd of this build for every kind of device, and **Add device** puts it on
new ones, through SSH or with a command. Run on a Mac, it only has one for Macs with the same processor.
In **Settings > Devices**, an arrow shows up on each device that runs an older build. Updating that way
needs no SSH, waits for running turns, and goes back if the new build doesn't work.

## Releasing

[A workflow](.github/workflows/release.yml) builds everything on GitHub: mehd for Linux and
macOS, a Windows installer, a `.tar.gz` for Linux, and a `.dmg` for macOS. The
apps carry mehd for every kind of device, so setting one up, or WSL, downloads nothing more.
[docs/installers.md](docs/installers.md) says what each file is and what has to stay true about them.

It starts with [a few checks](scripts/release-check.sh). Run them here first, so a mistake doesn't use
up minutes on GitHub:

```
./dev test --clean
```

That takes the last commit in a fresh clone, with an empty home folder, none of your git settings
and only the usual programs. It downloads everything again, so it needs the network and a few minutes.

`./dev audit` looks for known security problems in the Rust and npm packages meh is built from. Nothing
runs it by itself, so do that before a release too.

`cargo update` leaves out versions that are less than 3 days old, since a malicious one is usually found by
then. [`.cargo/config.toml`](.cargo/config.toml) says so. For a fix that can't wait, set
`CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow`.

To release, change `version` in [`Cargo.toml`](Cargo.toml), commit it with `Cargo.lock`, and
push a tag:

```bash
git tag v0.2.0 && git push origin main v0.2.0
```

That drafts a release. Publish it on GitHub and it's out: [another workflow](.github/workflows/notice.yml)
puts its version on meh.tools, and gateways and apps update to it by themselves. To only try the
builds, run the first one by hand: `gh workflow run release.yml`.

### Builds between releases

Every build knows which one it is, also what plain `cargo build` makes, from
[`scripts/version.sh`](scripts/version.sh):

| | `--version` says | People see |
| --- | --- | --- |
| The commit tagged `v0.1.0` | `0.1.0` | 0.1.0 |
| A commit before that | `0.1.0-dev.114+e3a62bd` | build 114 |
| A commit after it | `0.1.1-dev.131+698edcc` | build 131 |

The number counts the commits, so it only goes up on `main`, and a build is older than the release it
leads to. After the `+` is the commit, with `.changed` when there was uncommitted work in it. It says
which code it is, not which is newer. `cargo` only looks again after a commit, so there `.changed` can be out
of date. Without git's history, `MEH_VERSION` has to say which build it is.

### Changing something without a release

Every gateway and app reads one small signed file, `meh.tools/releases/notice`, every 6 hours.
[`scripts/notice.txt`](scripts/notice.txt) is what it says:

| Line | |
| --- | --- |
| `version latest` | The version on offer: the latest release, or one such as `0.2.0` |
| `agent codex 0.200.3` | The newest version meh installs of an agent: `claude_code`, `codex` or `antigravity` |
| `reports none` | Where reports go instead of the address that was built in. Or a DSN |

Change it, push it, and run `gh workflow run notice.yml`.

- **To withdraw a release,** put the version before it in the `version` line. Who has the new one
  keeps it, so fix it in a newer one, and then write `latest` again.
- **An agent's line** doesn't touch the agents people installed themselves, and nobody goes back to
  an older one. Leave it out once the agent is fixed.
- **Nothing else belongs in there.** It chooses between things a release already allows, or holds one
  back. It never says what to run, where to download it or whose signature counts, and it can't turn
  reports on.

### Before the first one

Releasing needs this once:

1. Two keys. mehd and the app only update to what one of them signed, and only their public halves go
   in the programs. GitHub signs with the first. The spare is for when the first is lost or stolen.

   ```bash
   openssl ecparam -name prime256v1 -genkey -noout -out ~/key.pem
   openssl ecparam -name prime256v1 -genkey -noout -out ~/spare.pem
   gh secret set MEH_RELEASE_PRIVATE_KEY < ~/key.pem
   gh variable set MEH_RELEASE_KEYS --body "$(scripts/release.sh --public ~/key.pem) $(scripts/release.sh --public ~/spare.pem)"
   ```

   Then move both files off this computer, to two different places. Never give GitHub the spare
   before you need it. Without either, no installed mehd or app can ever update.

2. A public repository, or nobody else can download from its releases. OpenAI's terms for "Sign
   in with ChatGPT" are for open-source apps, too.
3. For macOS, an Apple developer certificate. Without one, people have to allow the app in
   System Settings before it opens. It signs the mehd that updates get as well, so macOS keeps what
   people allowed it. Set the secrets `MAC_CERTIFICATE` (a "Developer ID
   Application" `.p12`, in base64), `MAC_CERTIFICATE_PASSWORD`, `APPLE_ID`, `APPLE_TEAM` and
   `APPLE_PASSWORD` (an app-specific one).
4. For [reports](docs/telemetry.md#reporting-to-sentry), a Sentry project that stores no IP addresses.
   Its DSN goes in the variable `MEH_SENTRY_DSN`. With it, meh asks people once, and sends nothing
   before they say yes. Without it, meh never asks. The secret `SENTRY_AUTH_TOKEN` lets the workflow
   upload [debug files](docs/telemetry.md#lines-of-code-in-a-crash):

   ```bash
   sentry token create meh-21/github-releases --json | jq -r .token | gh secret set SENTRY_AUTH_TOKEN
   ```
5. An OAuth app on GitHub, with one callback URL, `http://127.0.0.1/auth/callback`, for everyone. GitHub lets
   the port differ. Turn device flow off, or anyone can use our name to send people a code and get their
   token. Its client ID and secret go in the variable `MEH_GITHUB_APP`, with a space between them. The secret isn't
   one: anybody can read it out of a download, as with GitHub's own `gh`. Changing it signs everyone out of older
   versions.

   ```bash
   gh variable set MEH_GITHUB_APP --body "<client ID> <client secret>"
   ```

The two keys, the DSN and the GitHub app are built in, and they're in no file here. So a fork, or a copy somebody
builds, never uses ours by accident: it doesn't take our releases, report to our Sentry or sign people in as our app.
A release stops if one is missing. The last two can be `none`, for a meh that goes without.

For what `./dev run`, `build`, `install`, `package` and `send` build, and `./dev ios run`, `device` and `testflight`,
this clone's git settings can keep the DSN and the GitHub app. Its worktrees share them. Without them, those builds
can't report to our Sentry or sign in to GitHub:

```bash
git config meh.sentryDsn "$(gh variable get MEH_SENTRY_DSN)"
git config meh.githubApp "$(gh variable get MEH_GITHUB_APP)"
```

`./dev ios testflight` stops without a DSN. `MEH_SENTRY_DSN=none` is for a build that goes without.

A variable in the terminal goes first, so `MEH_SENTRY_DSN= ./dev install` builds one without. Reports still wait for
a yes, and Sentry has them under `development` unless the build is a release.

If the first key is lost or stolen, the spare takes its place, and a new key becomes the spare:

```bash
openssl ecparam -name prime256v1 -genkey -noout -out ~/new.pem
gh secret set MEH_RELEASE_PRIVATE_KEY < ~/spare.pem
gh variable set MEH_RELEASE_KEYS --body "$(scripts/release.sh --public ~/spare.pem) $(scripts/release.sh --public ~/new.pem)"
```

Then release a new version. A device trusts the old key until it has that version, so if the key was
stolen, do it right away. A device that misses two such changes knows neither key, and has to be
installed again.

Windows also warns about programs it doesn't know. Signing the installer isn't set up.

And before anybody uses it:

- Try what nobody has seen working yet: the macOS app, mehd on macOS and on ARM, the Windows
  installer, mehd as a systemd or launchd service, a profile with a valid API key, and a thread
  that pauses at a real usage limit.
- Put the licenses of what meh is built from in the downloads. Most ask for their notice to go along.
- Settle what's [open in the makers' terms](docs/terms.md#open), such as showing their logos.

What can be built where:

| | On Linux | On a Mac |
| --- | --- | --- |
| mehd for Linux | Yes, on the same kind of processor | |
| mehd for macOS | | Yes |
| The Linux app | Yes, on the same kind of processor | |
| The Windows app | Yes | |
| The macOS app | No: it needs Apple's Metal compiler and system files | Yes |

So a release needs Linux and a Mac, but no Windows. The Windows app's shaders are the one
thing Linux can't compile. They're kept, compiled, in
[`crates/meh-app/windows/shaders`](crates/meh-app/windows/shaders). `scripts/windows.sh`
stops if a GPUI update has changed them, and says how to make them again.

`./dev package` makes the same packages on your own computer, and
[`scripts/release.sh`](scripts/release.sh) signs a release.

Icons, the logo and pictures for the site, phones and app stores are drawn by
[`scripts/icons.ts`](scripts/icons.ts). [DESIGN.md](DESIGN.md#logo-and-icons) says which is for what.

## License

[Apache 2.0](LICENSE). The fonts in [`crates/meh-app/fonts`](crates/meh-app/fonts) have their
own, the [SIL Open Font License](crates/meh-app/fonts/OFL.txt).
