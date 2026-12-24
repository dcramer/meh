# Releasing

Tags, releases and the Release workflow need the user's yes. What has to stay true about the files is in
[installers.md](installers.md).

## A release

GitHub builds, inspects and signs it, and stops before signing until the person has approved that there. Then it tries the Mac apps
on its own Macs, Linux on x64 tries the rest in throwaway VMs, and the person publishes it.

1. `mise test --clean` runs a release's checks on the last commit, in a fresh clone. `mise audit-packages` looks for known
   security problems.
2. If `version` in `Cargo.toml` isn't the one you want, change it and commit it with `Cargo.lock`.
3. Write `release-notes/<version>.md` and commit it. It's the release's page on GitHub, and what **Changelog** in the app opens:
   what people can do now, what changed for them and what doesn't work yet, at a high level. No list of commits.
4. `git tag v0.2.0 && git push origin main v0.2.0`. This starts nothing.
5. Put the next minor version in `Cargo.toml` and `Cargo.lock` on `main`, such as 0.3.0 after 0.2.0: nightlies are named after
   it. If the next release turns out to only fix things, step 2 still makes it 0.2.1. Its build number is higher, so nightlies
   update to it too.
6. `gh workflow run release.yml -f tag=v0.2.0`, always from `main`: it's the only branch that gets the keys. It takes about an
   hour, and then waits for **Review deployments** on the run's page, which says what gets signed. Approving signs it, makes the
   draft, and tries the Mac apps. Without a tag
   it only checks what's [set up once](#whats-set-up-once), and with `-f builds=true` it tries the builds of `main`.
7. On Linux on x64, check out the tag and get what was signed: `gh run download <run> -n signed -D ~/meh-0.2.0`. Then
   `mise release verify ~/meh-0.2.0` installs, uses and updates the draft's files in throwaway VMs. What the same run found on
   GitHub's Macs goes beside it: `gh run download <run> -n verified-macs -D ~/meh-0.2.0.verified`. `offer` needs both. What nothing
   tries yet, try by hand on a computer where it can replace nothing: Linux on ARM.
   `mise release ready ~/meh-0.2.0` then says if anything is missing.
8. Publish the draft on GitHub. New downloads get it at once. Never mark it as a pre-release: the links on meh.tools would skip
   it.
9. On `main`, `mise release offer ~/meh-0.2.0` pushes the notice that was verified, waits until meh.tools has it, and checks what the
   site serves. Gateways and apps then update.

| Verifies | Needs |
| --- | --- |
| **Linux on x64,** also in WSL | Docker that works without `sudo`, `/dev/kvm`, 24 GB of memory, 45 GB of free space |
| **A Mac** with Apple silicon | macOS 14 or newer, `brew install openai/tools/tart`, 80 GB of free space |

Both need the repository, `mise setup` and `gh auth login`. A Mac of your own is only for when GitHub's can't do it, or to try what
they can't: a restart, and a Mac without the internet. Get the signed files there too, run the same command, and copy `mac.json` and
the pictures from its `~/meh-0.2.0.verified`.

### When GitHub can't build it

The same scripts run on your own computers, and only replace step 6. The draft, the downloads and what deploys meh.tools are on
GitHub too, so if all of it is down, wait.

Check out the tag on every computer first: `mac`, `apps` and `draft` refuse files from another commit. If the run got as far as
**Review deployments,** its files are fine, so don't build them again: `gh run download <run> -n built -D ~/meh-0.2.0`, and go on
with `draft`. Cancel that run, so nobody approves it later.

Otherwise build them. That takes a Mac with [what signs for Apple](#signing-and-releasing-from-a-mac), Docker on Linux on x64, and
Docker on ARM, which can be the same Mac. Run `mise setup` and `mise x -- sentry auth login` on each.

```bash
mise release mac ~/meh-0.2.0                                  # on the Mac: every mehd, and both Mac apps
mise release apps ~/meh-0.2.0                                 # with Docker on ARM: the Linux app for ARM
mise release apps ~/meh-0.2.0                                 # on Linux on x64: its Linux app, and the Windows app
mise release verify ~/meh-0.2.0                               # there too: inspect the files before they're signed
scripts/release-here.sh draft ~/meh-0.2.0 ~/primary-key.pem   # the person, where their key is: it asks for the passphrase
```

**Copy the whole folder** to the next computer after each step, such as with `scp -r`, and compare every sha256. What `draft` signed
goes to Linux on x64 and to a Mac, which both verify it: it now has `notice` in it. Then go on with `mise release verify` in step 7.

`scripts/release-here.sh notice ~/primary-key.pem` signs a notice without GitHub. Run that on `main`, not on the tag.

If a GPUI update changed the Windows app's shaders, `scripts/windows.sh` stops and says how to compile them again.

`cargo update` leaves out versions under 3 days old. For a fix that can't wait, set
`CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow`.

### The iPhone app

`mise release offer` starts `gh workflow run testflight.yml -f ref=v0.2.0 -f to=beta`. On a Mac with the tag checked out,
`mise ios testflight beta` does the same. It builds it, uploads it, waits until Apple has processed it, and gives it to the
testers in `Beta`, with the release notes. Apple reviews the first build of a version before outside testers get it. A release's
number at Apple ends in `.1`, so it's never taken for a nightly of the same commit. The App Store then takes that build.

## A nightly

GitHub makes one every night, on its own schedule in [`nightly.yml`](../.github/workflows/nightly.yml), and
`gh workflow run nightly.yml` is only for when the person wants one sooner. It does nothing if `main` hasn't moved since the last one. Otherwise it runs a release's checks, builds
the same files, signs them with the nightly key, inspects them, and publishes a pre-release. Only then does it offer it, by
replacing `notice` on the branch `nightly-notice`, since a published release can't change. If anything fails before that, people
keep the last one. Then the iPhone app goes to TestFlight. If only that fails, computers have the nightly and phones don't. Only
`mise release verify nightly` tries one in the VMs. Run it before a release's tag, so a verifier that fell behind the app shows there.

However a run ends early, also by hand, what's missing runs again by itself, 3 times in all, or until the same tests failed twice in
a row. If that isn't enough, GitHub opens the issue "Nightlies don't get through", and closes it once one works.

**To stop a bad nightly,** add `nightly none` to [`notice.txt`](../scripts/notice.txt), then
[have it signed, and push it](#changing-something-without-a-release). Gateways read it within 20 minutes, and then install none. Who has it
keeps it until the next release or nightly. So fix `main`, let the next nightly get out, and only then take the line away again:
before that, it would offer the bad one again.

## Builds between releases

`scripts/version.sh` gives every build a number, so of any two one is newer: `0.1.1-dev.131+698edcc` is made from the 131st
commit of `main`, on the way to 0.1.1. A branch has the number of the commit it left `main` at. What follows `+` says which
code it is, not which is newer. A release has a number too, and phones show it behind the version.

## Changing something without a release

Every gateway and app reads the signed `meh.tools/releases/notice` every 15 minutes. 0.1.0 and the first nightly do every 6 hours.
Change [`notice.txt`](../scripts/notice.txt), push that to `main`, then run `gh workflow run notice.yml`. Its page shows what gets
signed. Once the person has approved that there, put it on the site, commit it and push again:

```bash
made=$(mktemp -d)
gh run download <run> -n notice -D "$made" && cp "$made/notice" web/site/public/releases/
```

| Line | |
| --- | --- |
| `version latest` | The version on offer. To withdraw a release, name the one before. Who has the new one keeps it |
| `agent codex 0.200.3` | The newest version meh installs of an agent. Nobody goes back to an older one |
| `command gh 2.108.0` | The newest version of a command that agents get. A newer one is taken back |
| `nightly none` | Offers no nightly to anybody, [whatever its number](#a-nightly) |
| `reports none` | Where reports go, instead of the address that was built in |

It only chooses between things a release already allows. It never says what to run, where to get it or whose signature
counts, and can't turn reports on.

## What's set up once

| What | Where |
| --- | --- |
| **Two release keys.** The first signs on GitHub, for `main` only, each time after the person approved it. Their own copy has a passphrase. The spare is kept offline | Both public halves in [`release-keys.txt`](../scripts/release-keys.txt), secret `MEH_RELEASE_KEY` in the environment `release` |
| **Two nightly keys.** The first signs on GitHub, for `main` only. The spare is kept offline | Both public halves in [`nightly-keys.txt`](../scripts/nightly-keys.txt), secret `MEH_NIGHTLY_KEY` in the environment `nightly` |
| **Apple certificate,** a "Developer ID Application" `.p12` | Secrets `MAC_CERTIFICATE` (base64), `MAC_CERTIFICATE_PASSWORD` in the environment `apple`, for `main` only |
| **App Store Connect API key,** a team key (Admin role) `.p8` | Secrets `APPLE_KEY` (the `.p8` file, or base64), `APPLE_KEY_ID`, `APPLE_ISSUER` in the environment `apple` |
| **OpenAI API key** that has a model write what's new in a nightly. Without it, that's a list of commit titles | Secret `OPENAI_API_KEY` in the environment `nightly-notes`, for `main` only |
| **A branch that says which nightly is on offer.** It shares nothing with `main`, and only the nightly job writes to it | Branch `nightly-notice` |
| **Sentry project** that stores no IP addresses | Variable `MEH_SENTRY_DSN`, secret `SENTRY_AUTH_TOKEN` for debug files |
| **GitHub OAuth app,** with the callback `http://127.0.0.1/auth/callback` and device flow off. Its secret is in every download, so it isn't one | Variable `MEH_GITHUB_APP`: client ID, space, client secret |
| **Sentry app,** a public one with the callback `http://127.0.0.1/auth/callback`. It has no secret | Variable `MEH_SENTRY_APP`: client ID |

All but the public halves are in no file here, so a fork never uses ours. A release stops if one is missing, except the
OpenAI key. The last three
can be `none`. Never lose both release keys: no installed meh could update again.

To make both keys:

```bash
for name in primary-key spare-key; do
  openssl ecparam -name prime256v1 -genkey -noout | openssl ec -aes256 -out ~/$name.pem
done
for name in primary-key spare-key; do scripts/release.sh --public ~/$name.pem; done > scripts/release-keys.txt
scripts/release.sh --check "$(cat scripts/release-keys.txt)"
key=$(openssl ec -in ~/primary-key.pem) && printf '%s\n' "$key" | gh secret set MEH_RELEASE_KEY -R dcramer/meh --env release; unset key
```

The last line gives GitHub a copy without the passphrase. **Set up the environment `release` before that:** the person as its
required reviewer, only the branch `main`, and no way for admins to go around either. Whoever has this key can send an update to
every installed meh.

**If the first is lost or stolen,** the spare takes its place, a new one becomes the spare, and a new version goes out
right away. A device trusts the old key until it has that version, and one that misses two such changes has to be
installed again.

Your own builds take the DSN and both apps from this clone's git settings: `meh.sentryDsn`, `meh.githubApp` and
`meh.sentryApp`. What's missing there comes from GitHub the first time, if `gh` is signed in. A variable in the terminal
goes first.

## Signing and releasing from a Mac

One App Store Connect team key (`.p8`, Admin role, from **App Store Connect > Users and Access > Integrations**) covers
both iOS TestFlight uploads (even while the screen is locked) and macOS notarization. It can do what an admin can.

### From a secrets env file

If you were given a `meh_secrets.env` file, keep it outside the repo at `~/meh_secrets.env` with `chmod 600` (never
print or commit it). It holds:

- `MAC_CERTIFICATE` (base64 `.p12` Developer ID Application certificate) and `MAC_CERTIFICATE_PASSWORD`
- `APPLE_KEY` (base64 or raw `.p8`), `APPLE_KEY_ID`, and `APPLE_ISSUER`
- `MEH_SENTRY_DSN`, `MEH_GITHUB_APP` and `MEH_SENTRY_APP` (optional `SENTRY_AUTH_TOKEN` if not already logged into Sentry)

Install it once on this Mac — skipping anything already configured so existing settings and tokens are never
overridden:

```sh
sh -eu -c '
  chmod 600 ~/meh_secrets.env
  set -a && . ~/meh_secrets.env && set +a
  set_if_missing() {
    git config "$1" > /dev/null 2>&1 || [ -z "${2:-}" ] || git config "$1" "$2"
  }
  set_if_missing meh.sentryDsn "${MEH_SENTRY_DSN:-}"
  set_if_missing meh.githubApp "${MEH_GITHUB_APP:-}"
  set_if_missing meh.sentryApp "${MEH_SENTRY_APP:-}"
  set_if_missing meh.appleKey "${APPLE_KEY_ID:-}"
  set_if_missing meh.appleIssuer "${APPLE_ISSUER:-}"
  if [ -n "${APPLE_KEY:-}" ] && [ -n "${APPLE_KEY_ID:-}" ]; then
    mkdir -p -m 700 ~/.appstoreconnect/private_keys
    p8="$HOME/.appstoreconnect/private_keys/AuthKey_$APPLE_KEY_ID.p8"
    if [ ! -f "$p8" ]; then
      (
        umask 077
        case "$APPLE_KEY" in
          *"BEGIN PRIVATE KEY"*) printf "%s\n" "$APPLE_KEY" > "$p8" ;;
          *) printf "%s" "$APPLE_KEY" | base64 --decode > "$p8" ;;
        esac
      )
    fi
  fi
  if [ -n "${MAC_CERTIFICATE:-}" ] && [ -n "${MAC_CERTIFICATE_PASSWORD:-}" ] &&
     ! security find-identity -v -p codesigning | grep -q "\"Developer ID Application: "; then
    p12=$(mktemp)
    trap "rm -f \"$p12\"" EXIT
    (umask 077 && printf "%s" "$MAC_CERTIFICATE" | base64 --decode > "$p12")
    security import "$p12" -k ~/Library/Keychains/login.keychain-db -P "$MAC_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
  fi
'
```

After that, `mise package mac --sign` and `mise ios testflight team` work directly without loading `~/meh_secrets.env`
each time. (On a locked Mac where the login keychain can't be unlocked, pass `MAC_CERTIFICATE` and
`MAC_CERTIFICATE_PASSWORD` in the environment instead.)

To push any missing Apple signing secrets to GitHub Actions (skips secrets already set):

```sh
sh -eu -c '
  set -a && . ~/meh_secrets.env && set +a
  existing=$(gh secret list -R dcramer/meh --env apple --json name -q ".[].name")
  for name in MAC_CERTIFICATE MAC_CERTIFICATE_PASSWORD APPLE_KEY APPLE_KEY_ID APPLE_ISSUER; do
    printf "%s\n" "$existing" | grep -qx "$name" && continue
    eval "val=\${$name:-}"
    [ -n "$val" ] || continue
    printf "%s" "$val" | gh secret set "$name" -R dcramer/meh --env apple
  done
'
```

### Setting up from scratch with a `.p8` key

Assuming you have `AuthKey_<key ID>.p8`, its key ID and issuer ID:

1. **Install the `.p8` key** (or pass `APPLE_KEY_ID`, `APPLE_ISSUER`, and `APPLE_KEY_PATH` or `APPLE_KEY` in the
   environment / a profile):

   ```sh
   mkdir -p -m 700 ~/.appstoreconnect/private_keys
   mv ~/Downloads/AuthKey_<key ID>.p8 ~/.appstoreconnect/private_keys/
   chmod 600 ~/.appstoreconnect/private_keys/AuthKey_<key ID>.p8
   git config meh.appleKey <key ID>
   git config meh.appleIssuer <issuer ID>
   ```

2. **Set the built-in settings and Sentry upload auth** (run `git config` above for `meh.sentryDsn`,
   `meh.githubApp` and `meh.sentryApp`):

   ```sh
   mise x -- sentry auth login
   ```

   Or set `SENTRY_AUTH_TOKEN` in the environment.

3. **For iOS TestFlight (`mise ios testflight team` or `beta`):**
   - Install Xcode, and run `mise setup`.
   - It needs the `.p8` key. Apple keeps the certificate that signs the app, so there's none on this Mac.
   - Run it on a commit that's on `main`. Apple takes each build number once.
   - **Inviting external TestFlight testers** (uses the same `.p8` key from `~/meh_secrets.env` / `git config`):

     ```sh
     mise ios invite person@example.com [another@example.com ...]
     mise ios invite --list
     ```

     Testers are added to the **`Beta`** external group (`--group <name>` picks another). You can also add testers in
     **App Store Connect > meh.tools > TestFlight > Beta > +**. For Apple Beta App Review, demo mode works without a
     gateway by tapping **Paste a link instead** on the pairing screen and entering `meh://demo`.

4. **For signed and notarized macOS builds (`mise package mac --sign`):**
   - The `.p8` key handles notarization, but `codesign` still needs a **Developer ID Application** certificate and its
     private key.
   - **If the team already has the `.p12`:** import it into your login keychain (or pass `MAC_CERTIFICATE` as base64
     `.p12` and `MAC_CERTIFICATE_PASSWORD` in the environment, which also works while the screen is locked):

     ```sh
     security import cert.p12 -k ~/Library/Keychains/login.keychain-db -T /usr/bin/codesign
     ```

   - **If nobody has created one yet** (requires the Apple Developer **Account Holder**):
     1. Generate a private key and CSR:

        ```sh
        openssl req -new -newkey rsa:2048 -nodes -keyout key.pem -out cert.csr -subj "/CN=meh"
        ```

     2. In Apple Developer > Certificates > **+** > **Developer ID Application**, upload `cert.csr` and download
        `developerID_application.cer`.
     3. Bundle it into a password-protected `.p12` (keep the `.p12` and password in the team vault — Apple limits how
        many Developer ID certificates a team can create):

        ```sh
        openssl x509 -inform DER -in ~/Downloads/developerID_application.cer -out cert.pem
        openssl pkcs12 -export -legacy -inkey key.pem -in cert.pem -out cert.p12
        ```

     4. Import `cert.p12` as above and delete `key.pem`, `cert.csr`, `cert.pem` and `developerID_application.cer`.
   - Run `mise package mac --sign`. It signs `mehd`, `meh-speech`, `meh.app` and the `.dmg`, notarizes with the `.p8`
     key, staples the `.dmg`, and verifies the signatures, entitlements, libraries, staple and Gatekeeper policy.

## Before anybody uses it

- Try what nobody has seen working: mehd on Linux on ARM, mehd as a service, a
  profile with an API key, and a thread that pauses at a real limit.
- Put the licenses of what meh is built from in the downloads.
- Settle what's [open in the makers' terms](terms.md#open).
- Sign the Windows installer.
