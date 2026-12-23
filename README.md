# meh

Run Claude Code, Codex and Antigravity on your own computers, from one app. Give an agent some work, close your laptop, and
answer from your phone when it asks. Each thread gets its own git worktree, on any device you've added.

[How it works](https://meh.tools/docs/) · [Why it's like this](https://meh.tools/docs/design/) ·
[Roadmap](https://meh.tools/docs/roadmap/)

## Install

Get the app for macOS, Windows or Linux from [meh.tools](https://meh.tools). It
[takes you through the rest](https://meh.tools/docs/setup/), and keeps itself up to date. It's a beta.

**Treat meh like SSH.** Agents run as your user and don't ask before they do something.
[Read what that opens up](https://meh.tools/docs/security/) before you add a device.

### Build it yourself

This works on macOS, Ubuntu and Debian. On Windows, do it in WSL. First install
[mise](https://mise.jdx.dev/installing-mise.html), and on a Mac also Xcode. Then:

```sh
git clone https://github.com/dcramer/meh.git
cd meh
mise trust          # lets it read this repository's mise.toml
mise setup          # gets Rust, Node and everything else it needs
mise install-meh    # builds meh and installs it
```

To update, quit the app, then run `git pull` and `mise install-meh`.

## Contributing

Bug reports, ideas and fixes are welcome, but no pull requests that add features. [CONTRIBUTING.md](CONTRIBUTING.md) says what
we take, what a fix needs, and how to run and change meh yourself.

## License

[Apache 2.0](LICENSE). The fonts have their own: [Geist](crates/meh-app/fonts/OFL.txt) and
[Besley](crates/meh-app/fonts/OFL-Besley.txt), both under the SIL Open Font License.
