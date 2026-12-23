# Working on meh

## What to send

| You have | Do this |
| --- | --- |
| **A bug** | [Open an issue](https://github.com/dcramer/meh/issues). A report we can follow helps as much as a fix |
| **A fix for a bug** | Open a pull request, as below. If it changes how something is designed, or what people see beyond the bug, agree on it in the issue first |
| **An idea** | [Open an issue](https://github.com/dcramer/meh/issues), and say what you were trying to do. **We don't take pull requests that add features,** however good they are. That includes a new setting, a new agent, a redesign and a refactor |
| **Something only you need** | [Build an extension](https://meh.tools/docs/extensions/building/). It needs nothing from us |
| **A security hole** | [Report it privately](https://github.com/dcramer/meh/security/advisories/new), never in an issue |

Why no features: each one has to fit the gateway, the desktop app and both phones, and be kept working for years. We'd
rather hear what you need and work out where it belongs.

## Before you open a pull request

A fix that works on your computer is a good start, but not yet one we can merge. Agents write most of meh, and yours may write
your fix too. We hold it to what we hold ours to:

1. **It fixes the cause, where the decision is made.** Hiding a symptom, trying again or waiting longer isn't a fix. The same
   mistake may be in the other apps too. [docs/architecture.md](docs/architecture.md#who-decides) says who decides what.
2. **It does one thing.** Leave out what you'd also like to tidy up.
3. **A test fails without it,** and `mise test` passes. No checks run on GitHub, so say which system you ran it on.
4. **Someone else reviewed it,** if it's more than a few lines: a person, or an agent that hasn't seen your reasoning, on another
   model if you have one. The skill [review-change](.agents/skills/review-change/SKILL.md) says how. Fix what they find before you
   open the pull request.
5. **You can explain it.** Read all of it, and answer questions yourself.

The description answers what [the template](.github/pull_request_template.md) asks. GitHub's website puts it there. With
`gh pr create`, write the answers to a file outside the repository and pass it with `--body-file`.

**Then we review it ourselves,** with the same skill. We merge it, say what's missing, or fix it in another place and name you
as co-author. We close one that's a feature and carry on in an issue. If a fix has a feature in it, we ask you to take that out.
What you send is under the [license](LICENSE) of the rest.

## How we work

We keep to the same steps, but push to `main` without a pull request. [AGENTS.md](AGENTS.md) has the conventions, for people
and agents. These skills have the rest, and an agent that works in this repository finds them by itself:

| | |
| --- | --- |
| [look](.agents/skills/look/SKILL.md), [ios](.agents/skills/ios/SKILL.md) | See a change in the running app, before you call it done |
| [review-change](.agents/skills/review-change/SKILL.md) | Have a change reviewed before it lands, or review a pull request |
| [consolidate](.agents/skills/consolidate/SKILL.md) | Bring together what several changes decided separately |
| [catchup](.agents/skills/catchup/SKILL.md) | Hear what happened since you last asked |
| [upkeep](.agents/skills/upkeep/SKILL.md), [garden-github](.agents/skills/garden-github/SKILL.md), [release](.agents/skills/release/SKILL.md) | For maintainers: the codebase as a whole, open issues and pull requests, and releases |

## Set up

To run and change meh yourself, install what the [README](README.md#build-it-yourself) lists, clone it, and run `mise trust` and
`mise setup` there.

## Run and test

| | |
| --- | --- |
| `mise run` | Build the app and open it. `mise run -- --help` lists its options. If you use meh already, it connects to that. On Dev, your devices follow what you run from `main`. `mise run -- --mehd` puts any mehd on your gateway |
| `mise install-meh` | Build and install the app here, and put this mehd on all your devices |
| `mise look start` | Open a throwaway meh with pretend agents, on a hidden display. `mise look` says how to use it. Linux and WSL only |
| `mise test` | Run all checks and tests. They need no accounts |
| `mise test worker::` | Run only the Rust tests with that in their name |
| `mise trace` | See what your build did, and what was slow or failed |
| `mise page` or `site` | Work on only the conversation page, or only meh.tools |

`mise tasks` lists everything else, and `--help` after one says what it takes. For the mobile
apps, `mise ios` needs a Mac with Xcode, and `mise android` the Android SDK and NDK.

If your shell has no `cargo`, `node` or `npm`, or `cargo` says `output file … is not writeable`, put `mise x --` before it.

### Beside your own meh

To try a build without touching the meh you use, give it folders of its own. In one terminal:

```sh
export MEH_HOME=/tmp/meh-test
mise x -- cargo run -p mehd -- --gateway
```

And in another:

```sh
export MEH_HOME=/tmp/meh-test MEH_APP_HOME=/tmp/meh-test-app
mise x -- cargo run -p meh-app
```

### On another device

`mise send atlas` builds mehd, the part without a window, copies it to `atlas` over SSH and starts it. A new
device becomes a gateway. With `--join`, it joins the one on this computer.

## Where things are

| | |
| --- | --- |
| [`crates/mehd`](crates/mehd) | The gateway, the worker and the `meh` command |
| [`crates/meh-app`](crates/meh-app), [`crates/meh-desktop`](crates/meh-desktop) | The desktop app |
| [`ios`](ios), [`android`](android), [`crates/meh-phone`](crates/meh-phone) | The mobile apps, and the Rust they share |
| [`crates/meh-client`](crates/meh-client) | What all the apps share |
| [`crates/meh-proto`](crates/meh-proto), [`crates/meh-link`](crates/meh-link) | What the apps and mehd say to each other |
| [`extensions`](extensions) | The extensions that meh brings, each in a folder of its own |
| [`crates/meh-extensions`](crates/meh-extensions) | What runs extensions |
| [`web/conversation`](web/conversation) | The conversation, a web page inside every app |
| [`web/site`](web/site) | [meh.tools](https://meh.tools) and its docs |

[How it works](https://meh.tools/docs/) explains the parts, and [docs/architecture.md](docs/architecture.md) where new code goes.
