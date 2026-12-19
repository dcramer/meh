# Releasing

Tags, releases and the Release workflow need the user's yes. What has to stay true about the files is in
[installers.md](installers.md).

## A release

1. `./dev test --clean` runs a release's checks on the last commit, in a fresh clone. `./dev audit` looks for known
   security problems.
2. Change `version` in `Cargo.toml` and commit it with `Cargo.lock`.
3. `git tag v0.2.0 && git push origin main v0.2.0` has [the workflow](../.github/workflows/release.yml) draft it.
4. Publish the draft on GitHub. [Another workflow](../.github/workflows/notice.yml) then puts the version in the notice,
   and gateways and apps update.

To only try the builds: `gh workflow run release.yml`. A release needs Linux and a Mac. If a GPUI update changed the
Windows app's shaders, `scripts/windows.sh` stops and says how to compile them again.

`cargo update` leaves out versions under 3 days old. For a fix that can't wait, set
`CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow`.

## Builds between releases

`scripts/version.sh` gives every build a version, so of any two one is newer: `0.1.1-dev.131+698edcc` is the 131st
commit, on the way to 0.1.1. What follows `+` says which code it is, not which is newer.

## Changing something without a release

Every gateway and app reads the signed `meh.tools/releases/notice` every 6 hours. Change
[`notice.txt`](../scripts/notice.txt), push, and run `gh workflow run notice.yml`.

| Line | |
| --- | --- |
| `version latest` | The version on offer. To withdraw a release, name the one before. Who has the new one keeps it |
| `agent codex 0.200.3` | The newest version meh installs of an agent. Nobody goes back to an older one |
| `reports none` | Where reports go, instead of the address that was built in |

It only chooses between things a release already allows. It never says what to run, where to get it or whose signature
counts, and can't turn reports on.

## What's set up once

| What | Where |
| --- | --- |
| **Two release keys.** GitHub signs with the first. The spare is kept offline, and GitHub never gets it before it's needed | Secret `MEH_RELEASE_PRIVATE_KEY`, variable `MEH_RELEASE_KEYS` with both public halves |
| **Apple certificate,** a "Developer ID Application" `.p12` | Secrets `MAC_CERTIFICATE` (base64), `MAC_CERTIFICATE_PASSWORD`, `APPLE_ID`, `APPLE_TEAM`, `APPLE_PASSWORD` |
| **Sentry project** that stores no IP addresses | Variable `MEH_SENTRY_DSN`, secret `SENTRY_AUTH_TOKEN` for debug files |
| **GitHub OAuth app,** with the callback `http://127.0.0.1/auth/callback` and device flow off. Its secret is in every download, so it isn't one | Variable `MEH_GITHUB_APP`: client ID, space, client secret |

They're built in and in no file here, so a fork never uses ours. A release stops if one is missing. The last two can be
`none`. Never lose both release keys: no installed meh could update again.

To make a key:

```bash
openssl ecparam -name prime256v1 -genkey -noout -out ~/key.pem
gh secret set MEH_RELEASE_PRIVATE_KEY < ~/key.pem
gh variable set MEH_RELEASE_KEYS --body "$(scripts/release.sh --public ~/key.pem) $(scripts/release.sh --public ~/spare.pem)"
```

**If the first is lost or stolen,** the spare takes its place, a new one becomes the spare, and a new version goes out
right away. A device trusts the old key until it has that version, and one that misses two such changes has to be
installed again.

`./dev` builds take the DSN and the GitHub app from this clone's git settings. A variable in the terminal goes first:

```bash
git config meh.sentryDsn "$(gh variable get MEH_SENTRY_DSN)"
git config meh.githubApp "$(gh variable get MEH_GITHUB_APP)"
```

## TestFlight from a locked Mac

`./dev ios testflight` uses Xcode's sign-in, which macOS withholds while the screen is locked. A team key with the Admin
role, from **App Store Connect > Users and Access > Integrations**, works then too. It can do what an admin can.

```sh
mkdir -p -m 700 ~/.appstoreconnect/private_keys
mv ~/Downloads/AuthKey_*.p8 ~/.appstoreconnect/private_keys/ && chmod 600 ~/.appstoreconnect/private_keys/*.p8
git config meh.appleKey <key ID>
git config meh.appleIssuer <issuer ID>
```

## Before anybody uses it

- Try what nobody has seen working: the macOS app, mehd on macOS and on ARM, the Windows installer, mehd as a service, a
  profile with an API key, and a thread that pauses at a real limit.
- Put the licenses of what meh is built from in the downloads.
- Settle what's [open in the makers' terms](terms.md#open).
- Sign the Windows installer.
