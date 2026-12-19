# Installing and updating

People install meh once. After that it keeps itself up to date, in the same way on every system.
How to make a release is in the [README](../README.md#releasing).

## Two programs

| | Runs on | Comes from |
| --- | --- | --- |
| **The app** | Windows, macOS, Linux | An installer |
| **mehd** | macOS, Linux, WSL | The app, which carries one for every kind of device, or the install command |

A computer that only runs agents gets mehd and no app.

## What people install

| | File | Goes in | Made with |
| --- | --- | --- | --- |
| **Windows** | `meh-windows-x64.exe` | `%LOCALAPPDATA%\Programs\meh` | NSIS, from [`setup.nsi`](../crates/meh-app/windows/setup.nsi) |
| **macOS** | `meh-mac-<chip>.dmg` | Applications | `codesign`, `hdiutil`, Apple's notary |
| **Linux** | `meh-linux-<chip>.tar.gz` | `~/.local/lib/meh` | `tar` |
| **mehd** | `mehd-<system>-<chip>` | `~/.local/bin` | Nothing: it's one file |

[`package.sh`](../scripts/package.sh) makes all of them, on GitHub and for `./dev package`.
[`install-built.sh`](../scripts/install-built.sh) installs one on this computer, for `./dev install`,
and hands mehd to the one that runs.
[`install.sh`](../scripts/install.sh) is the install command. It puts mehd in place, or with `--app`
the Linux app and its menu entry.

## Rules

- **meh owns its files.** The app and mehd replace themselves, so both go where their user can
  write, and never ask for an administrator.
- **No `.deb`, `.rpm` or anything else a package manager keeps track of.** It would still think it has
  the old version after an update. If somebody else packages meh, the app sees that it's in `/usr`,
  `/opt` or `/nix`, and leaves updating to them.
- **Nothing is used before its signature is checked.** `release.txt` has the checksum of every file in
  a release, and a key of meh's signs it. The app and mehd have two keys built in, and accept either,
  so one can replace the other. The install command has the one that signed its release. All three
  check it. The same keys sign the [notice](../README.md#changing-something-without-a-release), which
  says what version is on offer. An older notice than the last one is ignored. Nothing of ours checks a first download in the browser. On macOS Apple's signature covers
  that, and on Windows nothing does until the installer is signed.
- **Every macOS program is signed by the same Apple team,** also the mehd that updates download.
  macOS remembers what people allowed by that signature.
- **The app carries every kind of mehd,** so nothing it sets up needs meh.tools. It sends mehd through SSH or
  into WSL, or serves it to the command it shows, from [`installer.rs`](../crates/meh-desktop/src/installer.rs).
  That command pins the app's key, so nobody else can answer it.
- **An app you build yourself on Linux carries them all too.** [`mehd.sh`](../scripts/mehd.sh) builds them, with
  [Zig](https://ziglang.org) as the C compiler and linker. Linking for macOS only takes the names of the
  functions mehd uses from Apple's frameworks, and [`mac-frameworks`](../scripts/mac-frameworks) lists those.
  If the linker says `undefined symbol`, add it to the framework it's from. `./dev test` links one on Linux, and
  `--staged` does when a dependency changes. An app built on a Mac only has a mehd for that Mac's kind.
- **mehd for macOS is signed where it's built,** before the apps pack it. Signing changes the file, and an
  app's copy needs the checksum that's in `release.txt`.
- **Speech to text is a program of its own,** `meh-speech`, in a `speech` folder beside the app, with the engine's
  libraries. [`speech.sh`](../scripts/speech.sh) builds that folder for every package. Windows and Linux on x86-64
  get a library for each kind of CPU, and the engine picks one when it starts. An update replaces the whole folder.
- **The installer gets what the app can't open without,** or says what's missing: WebView2 on Windows,
  libraries on Linux.
- **Nothing holds the Windows app's folder open.** The app moves to the user's folder when it starts,
  because what it starts in WSL outlives it, and Windows can't remove a folder a program was started in.
- **Every build says which one it is,** so of any two, one is newer. The app puts its mehd
  over an older one, and leaves the same or a newer one. [`version.sh`](../scripts/version.sh) makes the
  version, and [`meh-version`](../crates/meh-version/src/lib.rs) compares two. `wsl.sh` does it too, so
  change both.
- **File names have no version.** The site's links to the latest release depend on it.

## How each one updates

| | |
| --- | --- |
| **Windows** | The app runs the new installer with `/S`, and `/OPEN` to start again |
| **macOS** | The app copies `meh.app` out of the new `.dmg`, checks Apple's signature and swaps it |
| **Linux** | The app unpacks next to itself, then swaps the files |
| **mehd** | It replaces its own file, and goes back if the new one doesn't work |

The app also offers the mehd it comes with to the gateway, one of each kind, and sends the ones it wants. That's all the
app does: [`giving.rs`](../crates/meh-desktop/src/giving.rs). The gateway keeps the newest of each kind in `~/.meh/builds`,
and [`handing.rs`](../crates/mehd/src/gateway/handing.rs) has every rule for who gets one, when, after whom, and who wins
when meh.tools has one too. [`builds.rs`](../crates/mehd/src/gateway/builds.rs) takes them in and sends them on. The
gateway gets its own over the same link as any worker, so the same trial decides if it works.

[`build.rs`](../crates/meh-link/src/build.rs) says what a device can take, and all sides use it: a release takes only what
`release.txt` and the notice prove, and those come along. A build without release keys takes any. The gateway checks it
when it's offered, when it's there and while it goes out, and each device checks it again. One for the gateway's own
kind of computer also has to start and say the version it was offered as, or the gateway doesn't keep it.

A gateway from before this has no `handouts` in its index. The app sends that one its own kind directly, and nothing to
workers.

A new mehd is on trial until `Updates::prove` is sure of it. Before it changes a database, it copies it to
`~/.meh/updates/before-` with its version, whole or not at all, and `secrets.json` too when it moves that into the
gateway's. If it goes back, all of them are put back together, and what was changed since is lost. So until then it
renews no sign-in, because the old one would be left with a token that's used up, and it takes over from no other gateway.

While it's on trial, all of those stay, and another build of the same number put there by hand doesn't replace them.
Once it works, only the newest copy of each database does, which can be in the folder of an earlier version, and it
goes after a week. A `secrets.json` goes with the `gateway.db` beside it. An empty `gateway.db` is no copy, so it never
replaces one.

Those of the gateway's data go sooner when it goes back, when the gateway moves away, and when one that moved here has
settled. A `secrets.json` without its database is put there too, so it's also gone after a week. Another build of the
same number starts with a folder of its own: what the last one kept is put aside, without its keys.

The app's part is in [`updater.rs`](../crates/meh-desktop/src/updater.rs), and mehd's in
[`update.rs`](../crates/mehd/src/update.rs) and [`trial.rs`](../crates/mehd/src/update/trial.rs).
[Updates](https://meh.tools/docs/updates/) in the docs says what people see.

## Changing a file's name, or adding one

These have to agree: `mehd.sh`, `package.sh`, the names [`release.sh`](../scripts/release.sh) accepts, `package()`
in `updater.rs`, `KINDS` in `build.rs`, `file_name()` in `update.rs`, `install.sh`, and the redirects in
[`vercel.json`](../web/site/vercel.json). Versions that are already out look for the old name, so
renaming a file stops them from updating.

`node --test scripts/install.test.mjs` tests the install command with a release of its own.
