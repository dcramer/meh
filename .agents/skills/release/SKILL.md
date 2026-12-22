---
name: release
description: Runs a whole meh release - builds and signs every app and mehd, inspects every file, installs, uses and updates the Linux, Windows and Mac ones in throwaway VMs that can't touch anybody's computer, drafts it on GitHub and offers it on meh.tools. Also makes nightlies, signs and notarizes macOS builds and uploads iOS builds to TestFlight. Use when asked to make, build, test, verify, try or upload a release or its installers, check, fix or take back a nightly, ask which channel a build goes to, check a draft before publishing, sign or notarize a Mac build, release to TestFlight, load meh_secrets.env, or set up a Mac or GitHub for signing.
---

# Release meh

[`docs/releasing.md`](../../../docs/releasing.md) has the commands and what's set up once. This says who does what, and what
counts as proof.

## Rules

- **Ask before each of these, every time:** pushing a tag, running the Release, Notice or TestFlight workflow,
  publishing the draft, uploading to TestFlight. A yes to one isn't a yes to the next.
- **Only the person approves signing.** The Release and Notice workflows wait for them on GitHub before they get the release key.
  You're signed in to GitHub as them, so you could approve it too: never do, not with `gh api` or a browser either, and also not
  if they say yes here. Give them the link to the run. Never open, copy or try the key,
  and never ask for its passphrase.
- **Release files are only installed in the VMs.** Never on a computer somebody uses, also not to check quickly. Never touch
  `~/.meh`, `~/.local/bin/mehd`, `/Applications/meh.app` or port 7433.
- **What was verified is what gets published.** Don't rebuild or replace a file after `verify`. If one has to change, it's
  the next version.
- **Never print, log or commit secrets,** such as what's in `~/meh_secrets.env`, a `.p8` or a `.p12`. Keep settings that are
  there already.
- **A check that didn't run isn't a pass.** Say which failed, which were blocked and why.

## Which channel

People choose Production or Nightly in the app, one for all their devices. The build number, `scripts/version.sh --build`, says
which of two builds is newer, not the name.

| | What it is | How it gets out | iPhone |
| --- | --- | --- | --- |
| **Production** | A release, `0.2.0` | The steps below. GitHub signs it once the person approved that, and the VMs verify it | TestFlight, and later the App Store, with the build of the tag |
| **Nightly** | `main` as it is, `0.2.0-dev.1500` | [The Nightly workflow](#a-nightly). GitHub signs it, and nothing tries it in a VM | TestFlight, in the same run |
| **Dev** | Somebody's own build | `./dev install`, only to their own devices. Never part of a release | `./dev ios device` |

A fix lands on `main` first, also for a release: both are only built from there.

## Steps for a release

You coordinate. Start a thread on each computer that verifies, and give it only that: the exact commit, the folder, and what it
may not touch. Every computer checks out the tag. Only if the verifier itself needed a fix since, both that
verify use the same newer commit of `main`, and you say so in the report.

1. **Days before:** `./dev audit`. A fix for what it finds needs time, and a full round of checks.
2. **Look before you build.** On each computer: `./dev setup --check`, `docker info` on Linux (in WSL it's a setting of Docker Desktop),
   `gh auth status`, free disk, that nothing else is building, and that it won't fall asleep
   (`caffeinate` on a Mac). Two verify. Linux on x64 needs `/dev/kvm`, `rustup target add x86_64-unknown-linux-musl`, 24 GB of
   memory, and 45 GB of free space the first time. A Mac with Apple silicon needs macOS 14, `brew install openai/tools/tart`, and 80 GB of
   free space the first time. For signing on GitHub, `gh secret list --env release`
   has to name `MEH_RELEASE_KEY`.
3. **Set the version** in `Cargo.toml` and `Cargo.lock`, if it isn't the one they want.
4. **Write the release notes:** `release-notes/<version>.md`, like [the first](../../../release-notes/0.1.0.md). The app's
   **Changelog** opens them, so they're for people who use meh, not for who works on it. Read every commit since the last release,
   `git log v$(scripts/verify/previous.sh <version>)..`, and say at a high level what people can do now, what changed for them, and what doesn't work yet. Leave out
   what they can't notice, and take every claim from the code, not from a commit's title. Show them to the person before the tag:
   it has to contain them.
5. **Check the code:** `./dev test --clean` on the commit that gets the tag, with the notes in it. What lands later goes in
   the next version.
6. **Tag,** once they say yes. Then put the next version in `Cargo.toml` and `Cargo.lock` on `main`.
7. **Build:** `gh workflow run release.yml -f tag=v<version>`, about an hour. It tests, builds and inspects every file, and then
   waits. If a job before that fails, read its log: `gh run rerun <run> --failed` is only for what failed by chance. Anything in the
   code needs another version, since the tag is out.
8. **Have it signed:** say what the inspection found, and give the person the link to the run. Its page shows the commit, the
   notice, every sha256 and the notes. They have 14 days, then the built files are gone. They choose **Review deployments**,
   `release` and **Approve and deploy**. That signs everything and makes the draft. If this job stops halfway, look at what's on
   GitHub before anybody runs it again: it refuses while there's a draft, and only the person deletes one. A draft without the artifact `signed` can't be
   verified: they delete it, and approve `gh run rerun <run> --failed`.
   **If GitHub can't run it,** [build and sign it here](../../../docs/releasing.md#when-github-cant-build-it). Only when it's down
   or stuck for hours, and the person agrees: a job that failed has a cause to fix. `draft` then needs their key and passphrase, so
   they run it in their own terminal. Give them every line to paste, from `cd` on. Then go on with step 10, with the folder that
   was signed on both computers.
9. **Get what was signed,** on both computers that verify, with the tag checked out: `gh run download <run> -n signed -D <folder>`.
   GitHub keeps it for 14 days, so also keep the folder until the release is offered.
10. **Verify:** `./dev release verify <folder>` on both, at the same time. Each downloads the draft, and installs, uses and
    updates it in VMs, in about 10 minutes on the Mac and 20 on Linux. The first time it makes the VM images: 25 more on Linux,
    with 7 GB to download for Windows, and on a Mac as long as 27 GB take to download. `<folder>.verified` keeps what it found.
    Copy `mac.json` and the pictures from the Mac's into the one on Linux: `offer` needs both, for the same files.
11. **Look at every picture** in `<folder>.verified`. The scripts know that a button is there and painted, not that it looks
    right. Compare with [`DESIGN.md`](../../../DESIGN.md) if something seems off.
12. **Ask if it's ready:** `./dev release ready <folder>` says if both records are complete, and are of exactly the files in the
    draft. What the VMs [can't try](#what-this-cant-try), such as the Linux app for ARM, somebody tries by hand on a computer where it
    can replace nothing, or you say that nobody did.
13. **Report:** what passed, failed and was blocked, with the pictures that matter, and [what this can't
    try](#what-this-cant-try). If something failed or was blocked, say not to publish it. If the notes promise too much, correct
    the file on `main` and the draft's text on GitHub: `verify` compares them.
14. **They publish it** on GitHub, never as a pre-release. From then on the downloads for Mac and Windows give people the new
    version, and its files can't change any more.
15. **Offer it right after:** `/install` and updates read the version from the notice. On `main`: `./dev release offer <folder>`,
    commit, push. It uses the notice that was verified, so nobody has to sign again. If it names a download that
    the site has no button for, put that back in the same commit. Installed apps and devices then update.
16. **Check the site:** once it deployed, `./dev release verify <folder> site`.
17. **iPhone app:** ask, then `gh workflow run testflight.yml -f ref=v<version>`. It takes about an hour, most of it waiting for
    Apple. Its log says if the testers have it, or if Apple reviews it first.

## A nightly

1. **Never stop or repeat one.** GitHub makes it every night. Only if the person asks for one now, and none is running:
   `gh workflow run nightly.yml`. It ends right away if `main` hasn't moved since the last one.
2. **If one failed,** it goes on by itself, 3 times in all. Only then there's the issue "Nightlies don't get through": read the log
   it links to, and fix `main`. The next one brings it, and closes the issue. If a job before `publish` failed, people keep the
   last nightly. If only TestFlight failed, computers have the nightly and phones don't.
3. **Check what people get:** `curl -fsSL https://meh.tools/releases/nightly/notice` names the build. `gh run view <run>` says what
   the inspection found, and whether the testers have the iPhone app.
4. **Taking back a nightly that's out** takes the release key, so the person approves it:
   [how](../../../docs/releasing.md#a-nightly). Never delete the pre-release instead: whoever is about to install it would only
   see an error.

## What this can't try

Say so in the report, and never call these tested:

- **Linux on ARM:** its files are inspected, but not installed or opened.
- **On Windows:** setting up `mehd` in WSL, what SmartScreen says to a download, a computer without WebView2, and an activated
  Windows. The VM has Microsoft's trial without internet.
- **A real Intel Mac,** and any macOS but the one in the VM, which has System Integrity Protection off. The Intel app runs with
  Rosetta. A second device only joins on Linux.
- Real agent accounts, microphones, a graphics card, and updating from anything older than the last release.

## When a check fails

Read the report and `*-failed-*.png` before you run it again, and never repeat a check until it passes. Run only that part with
`./dev release verify <folder> app`, `windows` for the Windows app, or `mac` on a Mac, find out if it's meh or the VM, and say
which. A fault in meh is an issue, and usually stops the release: let the person decide.

To work on the verifier, `scripts/verify/practice.sh` makes two small releases for the computer it runs on, signed with keys of
its own, `scripts/verify/client.sh` what it talks to meh with, and `scripts/verify/linux-image.sh` and `windows-image.sh` the
VMs. On a Mac it also has Apple notarize both, so ask first, and use `mac-command,mac-update`:

```sh
made=~/.cache/meh-dev/practice
node scripts/verify/verify.mjs $made/releases/0.0.9 --version 0.0.9 --previous $made/releases/0.0.8 \
  --keys "$(cat $made/keys)" --report /tmp/verified --only command,update,windows,windows-update
```

## Only a Mac build, or TestFlight

| | |
| --- | --- |
| Signed and notarized Mac app | `./dev package mac --sign` |
| Check one that's built | `scripts/mac-verify.sh --dmg <file>`, or `--binary tools.meh.mehd <file>` |
| iPhone app to TestFlight | `gh workflow run testflight.yml -f ref=<tag or commit of main>`, or `./dev ios testflight` on a Mac. It uploads and gives it to the testers, so ask first |

For the first time on a Mac, follow [Signing and releasing from a Mac](../../../docs/releasing.md#signing-and-releasing-from-a-mac).

| Symptom | Fix |
| --- | --- |
| Keychain prompt or error on a locked Mac | Put `MAC_CERTIFICATE` and `MAC_CERTIFICATE_PASSWORD` from `~/meh_secrets.env` in the environment, and it uses a keychain of its own |
| `MAC_CERTIFICATE has no valid Developer ID Application certificate` | Wrong password, expired, another kind of certificate, or a `.p12` exported by OpenSSL 3 without `-legacy` |
| `Apple didn't accept ...` | Read the `notarytool log` it printed, and fix the program, entitlement or library it names |
| `Sentry didn't get the debug files` | `npx sentry@4.9.0 auth login`, or set `SENTRY_AUTH_TOKEN` |
