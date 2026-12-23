# Installing and updating

People install meh once, and it keeps itself up to date. [Updates](../web/site/src/content/docs/docs/updates.mdx) says what
they see, and [releasing.md](releasing.md) how to make one.

| | File | Goes in |
| --- | --- | --- |
| **Windows app** | `meh-windows-x64.exe`, NSIS | `%LOCALAPPDATA%\Programs\meh` |
| **Mac app** | `meh-mac-<chip>.dmg` | Applications |
| **Linux app** | `meh-linux-<chip>.tar.gz` | `~/.local/lib/meh` |
| **mehd** | `mehd-<system>-<chip>` | `~/.local/bin` |

[`package.sh`](../scripts/package.sh) makes them all, and [`install.sh`](../scripts/install.sh) is the install command.

## Rules

- **meh owns its files.** The app and mehd replace themselves, so both go where their user can write, and never ask for an
  administrator. No `.deb` or `.rpm`: a package manager would think it still has the old version. In `/usr`, `/opt` or
  `/nix`, the app leaves updating to whoever put it there.
- **Nothing is used before its signature is checked.** `release.txt` has the checksum of every file, and one of two keys
  that are built in signs it. The notice is signed too, and one older than the last is ignored.
- **The app carries a mehd for every kind of device,** so setting one up needs no meh.tools. Its command pins the app's
  key.
- **Every macOS program is signed by the same Apple team,** also the mehd that updates get, since macOS remembers what
  people allowed by that. mehd is signed before the apps pack it, or its checksum would be wrong.
- **Every build says which one it is.** `version.sh` makes the version and the build number, and `meh-version` compares two. `wsl.sh`
  compares too, so change both.
- **File names have no version.** The site's links depend on it.
- **Nothing holds the Windows app's folder open.** What it starts in WSL outlives it, so it moves to the user's folder.
- **`undefined symbol` when linking for a Mac** means a function is missing in
  [`mac-frameworks`](../scripts/mac-frameworks). Add it to the framework it's from.

## How mehd updates

The gateway is the only one that downloads: first for itself, then for the others once that works. It keeps a whole set for
every kind of device, described by one `release.txt`: the one it runs, and the one that's coming.
[`handing.rs`](../crates/mehd/src/gateway/components/updates/handing.rs) has every rule for who gets one and when, and
[`build.rs`](../crates/meh-link/src/build.rs) says what a device can take. Only the build number says which is newer, and
nothing goes to a lower one.

**The gateway's channel says whose builds are taken:** releases, nightlies too, or only your own. An own build gets out only
with `mise install-meh`, `mise run -- --mehd` or `meh update --from`, and that puts the gateway on Dev. Once it's there, a plain
`mise run` brings a newer build too, but only of what's on `main`. An app never brings its build by opening. The mehd it
carries is for setting up a new gateway.

**A new one is on trial** until `Updates::prove` is sure of it. It copies the databases first. Going back puts them back
together and loses what was saved since. So until then it renews no sign-in and takes over from no other gateway, because
neither can be undone.

## Changing a file's name

These have to agree: `mehd.sh`, `package.sh`, `release.sh`, `install.sh`, `package()` in `updater.rs`, `KINDS` in
`build.rs`, `file_name()` in `update.rs`, and the redirects in [`vercel.json`](../web/site/vercel.json). Versions that are
out look for the old name, so they'd stop updating.
