# Working on meh

We don't take pull requests yet. Found a bug, or missing something? [Open an issue](https://github.com/dcramer/meh/issues).

To run and change meh yourself, install what the [README](README.md#build-it-yourself) lists, clone it and run `./dev setup`.
`./dev setup --check` only says what's missing.

## Run and test

| | |
| --- | --- |
| `./dev run` | Build the app and open it. If you use meh already, it connects to that. On Dev, your devices follow what you run from `main`. With `--mehd` it puts any mehd on your gateway |
| `./dev install` | Build and install the app here, and put this mehd on all your devices |
| `./dev look start` | Open a throwaway meh with pretend agents, on a hidden display. `./dev look` says how to use it. Linux and WSL only |
| `./dev test` | Run all checks and tests. They need no accounts |
| `./dev trace` | See what your build did, and what was slow or failed |
| `npm run dev` | In `web/conversation` or `web/site`, work on only that page |

`./dev` lists everything else. For the mobile apps, `./dev ios` needs a Mac with Xcode and XcodeGen, and `./dev android` the
Android SDK and NDK.

If `cargo` says `output file … is not writeable`, your shell isn't using the one that `./dev setup` made.
`./dev setup --check` says how to fix it.

### Beside your own meh

To try a build without touching the meh you use, give it folders of its own. In one terminal:

```sh
export MEH_HOME=/tmp/meh-test
cargo run -p mehd -- --gateway
```

And in another:

```sh
export MEH_HOME=/tmp/meh-test MEH_APP_HOME=/tmp/meh-test-app
cargo run -p meh-app
```

### On another device

`./dev send atlas` builds mehd, the part without a window, copies it to `atlas` over SSH and starts it. A new
device becomes a gateway. With `--join`, it joins the one on this computer.

## Where things are

| | |
| --- | --- |
| [`crates/mehd`](crates/mehd) | The gateway, the worker and the `meh` command |
| [`crates/meh-app`](crates/meh-app), [`crates/meh-desktop`](crates/meh-desktop) | The desktop app |
| [`ios`](ios), [`android`](android), [`crates/meh-phone`](crates/meh-phone) | The mobile apps, and the Rust they share |
| [`crates/meh-client`](crates/meh-client) | What all the apps share |
| [`crates/meh-proto`](crates/meh-proto), [`crates/meh-link`](crates/meh-link) | What the apps and mehd say to each other |
| [`crates/meh-extensions`](crates/meh-extensions) | Extensions, and what runs them |
| [`web/conversation`](web/conversation) | The conversation, a web page inside every app |
| [`web/site`](web/site) | [meh.tools](https://meh.tools) and its docs |

[How it works](https://meh.tools/docs/) explains the parts, and [docs/architecture.md](docs/architecture.md) where new code goes.
[AGENTS.md](AGENTS.md) has the conventions, for people and agents.
