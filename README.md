# meh

Run coding agents, on your own devices, from one app. Claude Code, Codex and Antigravity, each thread in its own git
worktree, on this device or any other you've added.

[meh.tools/docs](https://meh.tools/docs/) says how it works, [why](https://meh.tools/docs/design/) and
[what's next](https://meh.tools/docs/roadmap/).

## What's here

| | |
| --- | --- |
| [`crates/mehd`](crates/mehd) | The daemon and the `meh` command: gateway, worker, agents, worktrees |
| [`crates/meh-app`](crates/meh-app), [`meh-desktop`](crates/meh-desktop) | The desktop app: what it draws, and what only it can do |
| [`ios`](ios), [`crates/meh-phone`](crates/meh-phone) | The iPhone app, and its Rust |
| [`crates/meh-client`](crates/meh-client) | What both apps know and do, without the drawing |
| [`crates/meh-link`](crates/meh-link), [`meh-proto`](crates/meh-proto) | The API's types, pairing and settings. Threads and their events |
| [`crates/meh-extensions`](crates/meh-extensions) | The engine that runs extensions, and ours |
| [`web/conversation`](web/conversation) | The conversation, a web page that both apps show |
| [`web/site`](web/site) | [meh.tools](https://meh.tools) and its docs |
| [`docs`](docs) | For whoever changes the code. [`AGENTS.md`](AGENTS.md) says which to read when |

## Working on it

With [rustup](https://rustup.rs) and [Node](https://nodejs.org) 24 installed, on Ubuntu, Debian or macOS:

```
./dev setup     # gets the rest. --check only says what's missing
./dev run       # build the app and open it
./dev test
```

`./dev` alone lists everything else. Setup shares compiled packages between worktrees with
[mbx](https://mr-boxington.jdx.dev), which also deletes builds nobody uses. For the `cargo` you type yourself, put its
folder first in your `PATH`, as setup says.

- **`./dev look`** opens a throwaway meh with pretend agents and takes pictures. Your own meh can run meanwhile.
- **The conversation page alone:** `npm run dev` in `web/conversation`. **The site:** `npm run dev` in `web/site`.
- **For a debugger,** build with `cargo build --profile debug -p mehd -p meh-app`.

### Using your own build

`./dev install` builds the app and mehd the way people get them, and puts both in place of yours. mehd changes over once
no thread is running, and goes back if the new one doesn't work. Quit the app and open it again. Neither updates itself,
but the app gives its mehd to your gateway, which updates your other devices.

A mehd from a release only takes signed ones. Run `meh stop` before you replace it.

**On Windows,** there's only the app, and mehd runs in WSL. From WSL, `./dev run windows` builds the app and opens it on
your desktop. Choose your WSL system in its first step, and it installs this checkout's mehd there.

**On another device,** `./dev send atlas` builds mehd, copies it over SSH and starts it. A worker stays one, and anything
else becomes a gateway. Add `--join` to have it join this computer's. What follows the device is a `meh` command to run
there: `./dev send atlas setup join '<link>'`. A Mac can only build for a Mac with the same processor.

### A gateway of its own

```
MEH_HOME=/tmp/meh-test cargo run -p mehd -- --gateway
MEH_APP_HOME=/tmp/meh-app cargo run -p meh-app
```

`MEH_AGENTS` and `MEH_NODE` point mehd at agents and a Node that are already there, so it downloads nothing.
`MEH_GITHUB` is where to find GitHub. `./dev look start --github` has a pretend one.

### When a build or a test gets in the way

- **`output file … is not writeable`** means this shell's `cargo` isn't mbx's. `./dev setup --check` says why.
- **A Rust test over 3 minutes** is stopped and named. `.config/nextest.toml` has the limits.
- **What tests leave behind** is in `/tmp/meh-tests-<user>/` for an hour or more.
- **Nothing in a trace for what you need?** Add a span or a log line, and leave it in.
- **A Rust type that the page or the iPhone app uses changed?** `./dev types` writes theirs.
- **More than about 600 lines of tests** go in `worker/tests.rs`.

## License

[Apache 2.0](LICENSE). The fonts in [`crates/meh-app/fonts`](crates/meh-app/fonts) have their own, the
[SIL Open Font License](crates/meh-app/fonts/OFL.txt).
