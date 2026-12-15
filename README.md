# meh

Run coding agents, on your own computers, from one app. Claude Code and Codex, each
thread in its own git worktree, on this computer or any other you've added.

The design is in [Meh design notes](https://claude.ai/artifact/CZegTt5Hr3facq1VAnPtXH).
[docs/v1.md](docs/v1.md) says what's built, what was seen working, and where the code
differs from the notes.

## What's here

| | |
| --- | --- |
| [`crates/mehd`](crates/mehd) | The daemon, and the `meh` command: gateway, worker, agents, worktrees |
| [`crates/meh-app`](crates/meh-app) | The desktop app |
| [`crates/meh-client`](crates/meh-client) | What an app knows and does, without the drawing |
| [`crates/meh-link`](crates/meh-link) | Pairing, TLS, the shared settings, and the API's types |
| [`crates/meh-telemetry`](crates/meh-telemetry) | Errors, traces and logs, for both programs |
| [`crates/meh-proto`](crates/meh-proto) | Threads: events, content, IDs |
| [`web/conversation`](web/conversation) | The conversation, as a web page the app shows |
| [`web/site`](web/site) | [meh.tools](https://meh.tools), a static page for Vercel |
| [`agents`](agents) | The agents mehd installs, pinned by checksum, and the way to Claude Code |
| [`docs/api.md`](docs/api.md) | The gateway's API, for your own client |
| [`docs/telemetry.md`](docs/telemetry.md) | Traces, logs and errors, and how to see them with `sentry local` |
| [`docs/motion.md`](docs/motion.md) | How meh moves, its small words, and a gallery of both |

## Working on it

mehd and the tests need Rust and git:

```
cargo test
cargo build
```

The app also needs the system's web view. On Ubuntu:

```
sudo apt-get install -y --no-install-recommends clang cmake libgtk-3-dev \
  libwayland-dev libwebkit2gtk-4.1-dev libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev
cargo run -p meh-app
```

The page needs Node. `npm run build` also puts it where the app takes it from, so build
the app again after it:

```
cd web/conversation && npm install && npm test && npm run build
```

The site is one HTML file with everything already in it, built with Vite:

```
cd web/site && npm install && npm run dev
```

To keep a test gateway apart from your own, give both programs a folder:

```
MEH_HOME=/tmp/meh-test cargo run -p mehd -- --gateway
MEH_APP_HOME=/tmp/meh-app cargo run -p meh-app
```

`MEH_AGENTS` and `MEH_NODE` point mehd at agents and a Node that are already there, such
as this repo's `agents` after `npm install`, so it downloads nothing.

Some tests use real agents, so they cost a little and need you to be signed in. Others read
public pull requests with `gh`:

```
cargo test -p mehd --test real --test codex -- --ignored
```

## Releasing

[`scripts/release.sh`](scripts/release.sh) says how. A build without the release key in it
works, but never updates itself.
