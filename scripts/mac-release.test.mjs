import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readFile, rm, stat, truncate, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';

const root = resolve(import.meta.dirname, '..');
const script = (name) => resolve(import.meta.dirname, name);

const writeProgram = async (path, body) => {
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, `#!/bin/sh\n${body}\n`, { mode: 0o755 });
};

const run = (command, args, env, cwd = root) =>
  spawnSync(command, args, { cwd, env: { ...process.env, ...env }, encoding: 'utf8' });

const FAKE_P8 = '-----BEGIN PRIVATE KEY-----\nTESTKEYDATA\n-----END PRIVATE KEY-----';

test('apple-key.sh loads from git config, env vars, raw PEM, or base64, and fails clearly when incomplete', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-apple-key-'));
  try {
    const home = join(folder, 'home');
    const keysDir = join(home, '.appstoreconnect/private_keys');
    await mkdir(keysDir, { recursive: true });
    await writeFile(join(keysDir, 'AuthKey_FROMGIT.p8'), FAKE_P8, { mode: 0o600 });
    await writeFile(join(folder, 'explicit.p8'), FAKE_P8, { mode: 0o600 });

    const load = (extraEnv = {}, gitConfig = {}) => {
      const settings = Object.entries(gitConfig).flatMap(([k, v], i) => [
        [`GIT_CONFIG_KEY_${i}`, k],
        [`GIT_CONFIG_VALUE_${i}`, v],
      ]);
      const env = {
        HOME: home,
        GIT_CONFIG_NOSYSTEM: '1',
        GIT_CONFIG_GLOBAL: '/dev/null',
        GIT_CONFIG_COUNT: String(Object.keys(gitConfig).length),
        APPLE_KEY: '',
        APPLE_KEY_ID: '',
        APPLE_ISSUER: '',
        APPLE_KEY_PATH: '',
        ...Object.fromEntries(settings),
        ...extraEnv,
      };
      return run(
        'sh',
        [
          '-eu',
          '-c',
          `fail() { echo "$*" >&2; exit 1; }
. "${script('apple-key.sh')}"
if apple_key_load "${join(folder, 'tmp')}"; then
  printf '%s|%s|%s\n' "$apple_key_id" "$apple_issuer" "$apple_key_path"
else
  echo NONE
fi`,
        ],
        env,
        folder,
      );
    };

    const none = load();
    assert.equal(none.status, 0, none.stderr);
    assert.equal(none.stdout.trim(), 'NONE');

    const fromGit = load({}, { 'meh.appleKey': 'FROMGIT', 'meh.appleIssuer': 'ISSUER-1' });
    assert.equal(fromGit.status, 0, fromGit.stderr);
    assert.equal(fromGit.stdout.trim(), `FROMGIT|ISSUER-1|${join(keysDir, 'AuthKey_FROMGIT.p8')}`);

    const fromEnvPath = load(
      { APPLE_KEY_ID: 'FROMENV', APPLE_ISSUER: 'ISSUER-2', APPLE_KEY_PATH: join(folder, 'explicit.p8') },
      { 'meh.appleKey': 'FROMGIT', 'meh.appleIssuer': 'ISSUER-1' },
    );
    assert.equal(fromEnvPath.status, 0, fromEnvPath.stderr);
    assert.equal(fromEnvPath.stdout.trim(), `FROMENV|ISSUER-2|${join(folder, 'explicit.p8')}`);

    const fromRaw = load({ APPLE_KEY_ID: 'RAW1', APPLE_ISSUER: 'ISSUER-3', APPLE_KEY: FAKE_P8 });
    assert.equal(fromRaw.status, 0, fromRaw.stderr);
    const rawPath = fromRaw.stdout.trim().split('|')[2];
    assert.equal((await readFile(rawPath, 'utf8')).trim(), FAKE_P8);
    assert.equal((await stat(rawPath)).mode & 0o777, 0o600);

    const fromB64 = load({
      APPLE_KEY_ID: 'B641',
      APPLE_ISSUER: 'ISSUER-4',
      APPLE_KEY: Buffer.from(FAKE_P8).toString('base64'),
    });
    assert.equal(fromB64.status, 0, fromB64.stderr);
    const b64Path = fromB64.stdout.trim().split('|')[2];
    assert.equal((await readFile(b64Path, 'utf8')).trim(), FAKE_P8);

    const missingIssuer = load({ APPLE_KEY_ID: 'ONLYID' });
    assert.notEqual(missingIssuer.status, 0);
    assert.match(missingIssuer.stderr, /APPLE_ISSUER/);

    const missingFile = load({ APPLE_KEY_ID: 'NOFILE', APPLE_ISSUER: 'ISSUER-5' });
    assert.notEqual(missingFile.status, 0);
    assert.match(missingFile.stderr, /AuthKey_NOFILE\.p8/);
  } finally {
    await rm(folder, { recursive: true });
  }
});

test('mac-sign.sh fails closed when MAC_SIGN is set without MAC_IDENTITY, and passes keychain when set', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-mac-sign-strict-'));
  try {
    const bin = join(folder, 'bin');
    const log = join(folder, 'codesign.log');
    await writeProgram(join(bin, 'uname'), 'echo Darwin');
    await writeProgram(join(bin, 'codesign'), `printf '%s\\n' "$*" >> "${log}"`);

    const env = { PATH: `${bin}:/usr/bin:/bin` };
    const missing = run('sh', [script('mac-sign.sh'), 'tools.meh.mehd', join(folder, 'bin/mehd')], {
      ...env,
      MAC_SIGN: '1',
      MAC_IDENTITY: '',
      MAC_KEYCHAIN: '',
    });
    assert.notEqual(missing.status, 0);
    assert.match(missing.stderr, /MAC_IDENTITY/);

    const signed = run('sh', [script('mac-sign.sh'), 'tools.meh.mehd', join(folder, 'bin/mehd')], {
      ...env,
      MAC_SIGN: '1',
      MAC_IDENTITY: 'DEADBEEF0123456789ABCDEF0123456789ABCDEF',
      MAC_KEYCHAIN: '/tmp/test.keychain-db',
    });
    assert.equal(signed.status, 0, signed.stderr);
    const recorded = await readFile(log, 'utf8');
    assert.match(recorded, /--options runtime --timestamp --keychain \/tmp\/test\.keychain-db --identifier tools\.meh\.mehd --sign DEADBEEF/);
  } finally {
    await rm(folder, { recursive: true });
  }
});

test('mac-certificate.sh picks only Developer ID Application and exports .p8 notary credentials', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-mac-cert-'));
  try {
    const bin = join(folder, 'bin');
    const ghEnv = join(folder, 'github_env');
    await writeFile(ghEnv, '');
    await writeProgram(
      join(bin, 'security'),
      `case "$1" in
        find-identity)
          printf '%s\\n' "$MOCK_IDENTITIES"
          ;;
        *)
          exit 0
          ;;
      esac`,
    );

    const baseEnv = {
      PATH: `${bin}:/usr/bin:/bin`,
      RUNNER_TEMP: join(folder, 'runner'),
      GITHUB_ENV: ghEnv,
      MAC_CERTIFICATE: Buffer.from('fake-p12').toString('base64'),
      MAC_CERTIFICATE_PASSWORD: 'secret',
      APPLE_KEY: Buffer.from(FAKE_P8).toString('base64'),
      APPLE_KEY_ID: 'KEY1234567',
      APPLE_ISSUER: '00000000-1111-2222-3333-444444444444',
    };

    const wrongCert = run('sh', [script('mac-certificate.sh')], {
      ...baseEnv,
      MOCK_IDENTITIES: '  1) AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA "Apple Development: Test (TEAM1)"',
    });
    assert.notEqual(wrongCert.status, 0);
    assert.match(wrongCert.stderr, /Developer ID Application/);

    const ok = run('sh', [script('mac-certificate.sh')], {
      ...baseEnv,
      MOCK_IDENTITIES:
        '  1) AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA "Apple Development: Test (TEAM1)"\n  2) BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB "Developer ID Application: meh (TEAM1)"',
    });
    assert.equal(ok.status, 0, ok.stderr);
    const exported = await readFile(ghEnv, 'utf8');
    assert.match(exported, /^MAC_IDENTITY=BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB$/m);
    assert.match(exported, /^MAC_KEYCHAIN=.*meh\.keychain-db$/m);
    assert.match(exported, /^APPLE_KEY_PATH=.*AuthKey_KEY1234567\.p8$/m);
    assert.match(exported, /^APPLE_KEY_ID=KEY1234567$/m);
    assert.match(exported, /^APPLE_ISSUER=00000000-1111-2222-3333-444444444444$/m);
  } finally {
    await rm(folder, { recursive: true });
  }
});

test('mac-check.sh signs a program and asks Apple about the key, before a release builds anything', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-mac-check-'));
  try {
    const bin = join(folder, 'bin');
    const log = join(folder, 'calls.log');
    await writeProgram(join(bin, 'uname'), 'echo Darwin');
    await writeProgram(join(bin, 'cc'), 'while [ "$1" != -o ]; do shift; done\ncat > "$2"');
    await writeProgram(
      join(bin, 'codesign'),
      `printf 'codesign %s\\n' "$*" >> "${log}"
if [ "$1" = --display ]; then
  printf 'Identifier=tools.meh.mehd\\nCodeDirectory v=20500 flags=0x10000(runtime)\\nAuthority=%s\\nTeamIdentifier=TEAM1\\nTimestamp=now\\n' "\${MOCK_AUTH:-Developer ID Application: meh (TEAM1)}"
fi`,
    );
    await writeProgram(join(bin, 'otool'), 'printf "%s:\\n\\t/usr/lib/libSystem.B.dylib\\n" "$2"');
    await writeProgram(join(bin, 'xcrun'), `printf 'xcrun %s\\n' "$*" >> "${log}"\nexit "\${MOCK_NOTARY_FAIL:-0}"`);

    const check = (env = {}) =>
      run('sh', [script('mac-check.sh')], {
        PATH: `${bin}:/usr/bin:/bin`,
        MAC_IDENTITY: 'DEADBEEF0123456789ABCDEF0123456789ABCDEF',
        MAC_KEYCHAIN: '/tmp/test.keychain-db',
        APPLE_KEY: FAKE_P8,
        APPLE_KEY_ID: 'KEY9999999',
        APPLE_ISSUER: 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee',
        APPLE_KEY_PATH: '',
        ...env,
      });

    const ok = check();
    assert.equal(ok.status, 0, ok.stderr);
    const calls = await readFile(log, 'utf8');
    assert.match(calls, /codesign .*--timestamp --keychain \/tmp\/test\.keychain-db .*--sign DEADBEEF/);
    assert.match(calls, /xcrun notarytool history --key .*AuthKey_KEY9999999\.p8 --key-id KEY9999999 --issuer aaaaaaaa-/);

    for (const [env, why] of [
      [{ MAC_IDENTITY: '' }, /MAC_IDENTITY isn't set/],
      [{ MOCK_AUTH: 'Apple Development: Test (TEAM1)' }, /Developer ID Application/],
      [{ MOCK_NOTARY_FAIL: '1' }, /doesn't let this App Store Connect key notarize/],
    ]) {
      const wrong = check(env);
      assert.notEqual(wrong.status, 0);
      assert.match(wrong.stderr, why);
    }
  } finally {
    await rm(folder, { recursive: true });
  }
});

test('mac-verify.sh checks Developer ID, team consistency, runtime, timestamp, entitlements, libraries, and DMG stapling', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-mac-verify-'));
  try {
    const bin = join(folder, 'bin');
    const app = join(folder, 'meh.app');
    const originalMehd = join(folder, 'mehd-darwin-arm64');
    const disk = join(folder, 'meh-mac-arm64.dmg');

    await mkdir(join(app, 'Contents/MacOS/speech'), { recursive: true });
    await mkdir(join(app, 'Contents/Resources'), { recursive: true });
    await writeFile(join(app, 'Contents/MacOS/meh-app'), 'app');
    await writeFile(join(app, 'Contents/MacOS/speech/meh-speech'), 'speech');
    await writeFile(join(app, 'Contents/MacOS/mehd-darwin-arm64'), 'mehd-bytes');
    await writeFile(join(app, 'Contents/MacOS/mehd-darwin-x64'), 'mehd-x64-bytes');
    await writeFile(originalMehd, 'mehd-bytes');
    await writeFile(disk, 'dmg-bytes');

    await writeProgram(
      join(bin, 'codesign'),
      `case "$1" in
        --verify) exit 0 ;;
        --display)
          if [ "$2" = --entitlements ]; then
            target=$5
            if [ "\${MOCK_DROP_ENTITLEMENT:-}" != "$target" ]; then
              printf '<plist><dict><key>com.apple.security.device.audio-input</key><true/></dict></plist>\\n'
            fi
            exit 0
          fi
          target=$3
          case "$target" in
            *.app) id=tools.meh.app; team="\${MOCK_APP_TEAM:-TEAM123456}" ;;
            *meh-speech) id=tools.meh.speech; team="\${MOCK_SPEECH_TEAM:-TEAM123456}" ;;
            *mehd-darwin-*) id=tools.meh.mehd; team="\${MOCK_MEHD_TEAM:-TEAM123456}" ;;
            *.dmg) id=meh-mac-arm64; team="\${MOCK_DMG_TEAM:-TEAM123456}" ;;
          esac
          printf 'Identifier=%s\\n' "$id"
          printf 'CodeDirectory v=20500 size=100 flags=%s hashes=1+1\\n' "\${MOCK_FLAGS:-0x10000(runtime)}"
          printf 'Authority=%s\\n' "\${MOCK_AUTH:-Developer ID Application: meh (TEAM123456)}"
          printf 'TeamIdentifier=%s\\n' "$team"
          if [ -z "\${MOCK_NO_TIMESTAMP:-}" ]; then
            printf 'Timestamp=Dec 19, 2026 at 8:00:00 PM\\n'
          fi
          ;;
      esac`,
    );
    await writeProgram(
      join(bin, 'otool'),
      `printf '%s:\\n\\t/usr/lib/libSystem.B.dylib\\n' "$2"
if [ -n "\${MOCK_BAD_LIB:-}" ]; then
  printf '\\t%s\\n' "$MOCK_BAD_LIB"
fi
if [ "$1" = -l ] && [ -n "\${MOCK_RPATH:-}" ]; then
  printf '          cmd LC_RPATH\\n'
fi`,
    );
    await writeProgram(join(bin, 'xcrun'), 'exit "${MOCK_STAPLER_FAIL:-0}"');
    await writeProgram(
      join(bin, 'hdiutil'),
      `if [ "$1" = attach ]; then
        mount=$5
        mkdir -p "$mount/meh.app"
      fi`,
    );
    await writeProgram(join(bin, 'spctl'), 'exit "${MOCK_GATEKEEPER_FAIL:-0}"');

    const env = { PATH: `${bin}:/usr/bin:/bin` };

    const okApp = run('sh', [script('mac-verify.sh'), '--app', app, originalMehd], env);
    assert.equal(okApp.status, 0, okApp.stderr);

    const okDmg = run('sh', [script('mac-verify.sh'), '--dmg', disk], env);
    assert.equal(okDmg.status, 0, okDmg.stderr);

    const badTeam = run('sh', [script('mac-verify.sh'), '--app', app, originalMehd], { ...env, MOCK_MEHD_TEAM: 'OTHER99999' });
    assert.notEqual(badTeam.status, 0);
    assert.match(badTeam.stderr, /team OTHER99999/);

    const noRuntime = run('sh', [script('mac-verify.sh'), '--app', app], { ...env, MOCK_FLAGS: '0x0(none)' });
    assert.notEqual(noRuntime.status, 0);
    assert.match(noRuntime.stderr, /hardened runtime/);

    const noTimestamp = run('sh', [script('mac-verify.sh'), '--app', app], { ...env, MOCK_NO_TIMESTAMP: '1' });
    assert.notEqual(noTimestamp.status, 0);
    assert.match(noTimestamp.stderr, /timestamp/);

    const badLib = run('sh', [script('mac-verify.sh'), '--app', app], { ...env, MOCK_BAD_LIB: '/opt/homebrew/lib/libfoo.dylib' });
    assert.notEqual(badLib.status, 0);
    assert.match(badLib.stderr, /non-system libraries/);

    const nowhere = { ...env, MOCK_BAD_LIB: '@rpath/libswiftCoreMedia.dylib' };
    const lostLib = run('sh', [script('mac-verify.sh'), '--app', app], nowhere);
    assert.notEqual(lostLib.status, 0);
    assert.match(lostLib.stderr, /nothing in it says where @rpath is, for @rpath\/libswiftCoreMedia\.dylib/);
    const foundLib = run('sh', [script('mac-verify.sh'), '--app', app], { ...nowhere, MOCK_RPATH: '1' });
    assert.equal(foundLib.status, 0, foundLib.stderr);

    const noEnt = run('sh', [script('mac-verify.sh'), '--app', app], {
      ...env,
      MOCK_DROP_ENTITLEMENT: join(app, 'Contents/MacOS/speech/meh-speech'),
    });
    assert.notEqual(noEnt.status, 0);
    assert.match(noEnt.stderr, /audio-input/);

    await writeFile(join(app, 'Contents/Resources/mehd-darwin-x64'), 'stray');
    const stray = run('sh', [script('mac-verify.sh'), '--app', app], env);
    assert.notEqual(stray.status, 0);
    assert.match(stray.stderr, /Contents\/Resources/);
    await rm(join(app, 'Contents/Resources/mehd-darwin-x64'));

    await writeFile(originalMehd, 'different-bytes');
    const mutated = run('sh', [script('mac-verify.sh'), '--app', app, originalMehd], env);
    assert.notEqual(mutated.status, 0);
    assert.match(mutated.stderr, /changed when signing/);

    const badStaple = run('sh', [script('mac-verify.sh'), '--dmg', disk], { ...env, MOCK_STAPLER_FAIL: '1' });
    assert.notEqual(badStaple.status, 0);
    assert.match(badStaple.stderr, /staple/);

    const badGatekeeper = run('sh', [script('mac-verify.sh'), '--dmg', disk], { ...env, MOCK_GATEKEEPER_FAIL: '1' });
    assert.notEqual(badGatekeeper.status, 0);
    assert.match(badGatekeeper.stderr, /Gatekeeper wouldn't open meh\.app/);
  } finally {
    await rm(folder, { recursive: true });
  }
});

test('signing a build validates cert and .p8 key before building, and refuses non-mac targets', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-dev-sign-'));
  try {
    const bin = join(folder, 'bin');
    await writeProgram(join(bin, 'uname'), 'case "$1" in -s) echo "${MOCK_SYSTEM:-Darwin}" ;; -m) echo arm64 ;; esac');
    await writeProgram(
      join(bin, 'security'),
      'if [ "$1" = find-identity ]; then printf "%s\\n" "${MOCK_IDENTITIES:-}"; fi',
    );

    const env = {
      PATH: `${bin}:/usr/bin:/bin`,
      usage_app: 'mac',
      usage_sign: 'true',
      HOME: join(folder, 'home'),
      GIT_CONFIG_NOSYSTEM: '1',
      GIT_CONFIG_GLOBAL: '/dev/null',
      GIT_CONFIG_COUNT: '2',
      GIT_CONFIG_KEY_0: 'meh.appleKey',
      GIT_CONFIG_VALUE_0: '',
      GIT_CONFIG_KEY_1: 'meh.appleIssuer',
      GIT_CONFIG_VALUE_1: '',
      MAC_IDENTITY: '',
      MAC_CERTIFICATE: '',
      APPLE_KEY: '',
      APPLE_KEY_ID: '',
      APPLE_ISSUER: '',
      APPLE_KEY_PATH: '',
    };

    const otherApp = run('sh', [script('app.sh'), 'package'], { ...env, usage_app: 'mac', MOCK_SYSTEM: 'Linux' });
    assert.notEqual(otherApp.status, 0);
    assert.match(otherApp.stderr, /the Mac app can only be built on a Mac/);

    const noCert = run('sh', [script('app.sh'), 'package'], env);
    assert.notEqual(noCert.status, 0);
    assert.match(noCert.stderr, /Developer ID Application/);

    const noP8 = run('sh', [script('app.sh'), 'package'], {
      ...env,
      MOCK_IDENTITIES: '  1) CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC "Developer ID Application: meh (TEAM1)"',
    });
    assert.notEqual(noP8.status, 0);
    assert.match(noP8.stderr, /\.p8 key/);
  } finally {
    await rm(folder, { recursive: true });
  }
});

test('package.sh notarizes with .p8 key and dumps Apple log on rejection', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-pkg-notary-'));
  try {
    const bin = join(folder, 'bin');
    const mehds = join(folder, 'mehds');
    const out = join(folder, 'out');
    const logFile = join(folder, 'calls.log');
    await mkdir(mehds, { recursive: true });
    await writeProgram(join(mehds, 'mehd-darwin-arm64'), 'echo "mehd 0.1.0"');
    await writeProgram(join(mehds, 'mehd-darwin-x64'), 'echo "mehd 0.1.0"');
    await writeProgram(join(mehds, 'mehd-linux-x64'), 'echo "mehd 0.1.0"');
    await writeProgram(join(mehds, 'mehd-linux-arm64'), 'echo "mehd 0.1.0"');

    await mkdir(join(folder, 'target/aarch64-apple-darwin/release'), { recursive: true });
    await writeFile(join(folder, 'target/aarch64-apple-darwin/release/meh-app'), '#!/bin/sh\necho "meh 0.1.0"\n', { mode: 0o755 });

    await writeProgram(join(bin, 'uname'), 'echo Darwin');
    await writeProgram(
      join(bin, 'cargo'),
      `if [ "$1" = metadata ]; then
        printf '{"target_directory":"%s"}\\n' "${join(folder, 'target')}"
      elif [ "$1" = build ]; then
        for arg in "$@"; do
          if [ "$arg" = meh-speech ]; then
            mkdir -p "${join(folder, 'target/aarch64-apple-darwin/release')}"
            printf 'fake-speech' > "${join(folder, 'target/aarch64-apple-darwin/release/meh-speech')}"
            printf '{"reason":"build-script-executed","package_id":"transcribe-cpp-sys","out_dir":"%s"}\\n' "${folder}"
            exit 0
          fi
        done
      fi`,
    );
    await writeProgram(join(bin, 'dsymutil'), 'exit 0');
    await writeProgram(join(bin, 'strip'), 'exit 0');
    await writeProgram(join(bin, 'codesign'), `printf 'codesign %s\\n' "$*" >> "${logFile}"`);
    await writeProgram(join(bin, 'otool'), 'printf "%s:\\n\\t/usr/lib/libSystem.B.dylib\\n" "$2"');
    await writeProgram(
      join(bin, 'hdiutil'),
      `printf 'hdiutil %s\\n' "$*" >> "${logFile}"
if [ "$1" = create ]; then
  if [ -n "\${MOCK_FULL:-}" ]; then
    echo 'hdiutil: create failed - No space left on device' >&2
    exit 1
  fi
  while [ $# -gt 1 ]; do shift; done
  printf 'fake-dmg' > "$1"
elif [ "$1" = attach ]; then
  mkdir -p "$5/meh.app"
fi`,
    );
    await writeProgram(
      join(bin, 'xcrun'),
      `printf 'xcrun %s\\n' "$*" >> "${logFile}"
if [ "$1" = notarytool ] && [ "$2" = submit ]; then
  if [ -n "\${MOCK_STUCK:-}" ] && [ ! -e "${folder}/was-stuck" ]; then
    [ "$MOCK_STUCK" = always ] || : > "${folder}/was-stuck"
    kill -ALRM $$
  fi
  printf '{"id":"sub-123","message":"Successfully uploaded file"}\\n'
elif [ "$1" = notarytool ] && [ "$2" = wait ]; then
  printf '{"id":"%s","status":"%s"}\\n' "$3" "\${MOCK_NOTARY_STATUS:-Accepted}"
elif [ "$1" = notarytool ] && [ "$2" = log ]; then
  echo 'APPLE_REJECTION_DETAIL: invalid signature'
fi`,
    );
    await writeProgram(join(bin, 'spctl'), `printf 'spctl %s\\n' "$*" >> "${logFile}"`);

    const env = {
      PATH: `${bin}:/usr/bin:/bin`,
      MEH_VERSION: '0.1.0',
      MAC_SIGN: '1',
      MAC_IDENTITY: 'DEADBEEF0123456789ABCDEF0123456789ABCDEF',
      APPLE_KEY: FAKE_P8,
      APPLE_KEY_ID: 'KEY9999999',
      APPLE_ISSUER: 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee',
      GIT_CONFIG_GLOBAL: '/dev/null',
    };

    const missingKey = run('sh', [script('package.sh'), join(mehds, 'mehd-darwin-arm64'), out], {
      ...env,
      APPLE_KEY: '',
      APPLE_KEY_ID: '',
      APPLE_ISSUER: '',
      GIT_CONFIG_NOSYSTEM: '1',
      GIT_CONFIG_COUNT: '2',
      GIT_CONFIG_KEY_0: 'meh.appleKey',
      GIT_CONFIG_VALUE_0: '',
      GIT_CONFIG_KEY_1: 'meh.appleIssuer',
      GIT_CONFIG_VALUE_1: '',
      HOME: join(folder, 'empty-home'),
    });
    assert.notEqual(missingKey.status, 0);
    assert.match(missingKey.stderr, /\.p8 key/);

    await writeProgram(
      join(bin, 'codesign'),
      `printf 'codesign %s\\n' "$*" >> "${logFile}"
case "$1" in
  --verify) exit 0 ;;
  --display)
    if [ "$2" = --entitlements ]; then
      printf '<plist><dict><key>com.apple.security.device.audio-input</key><true/></dict></plist>\\n'
      exit 0
    fi
    case "$3" in
      *.app) id=tools.meh.app ;;
      *meh-speech) id=tools.meh.speech ;;
      *mehd-darwin-*) id=tools.meh.mehd ;;
      *.dmg) id=meh-mac-arm64 ;;
    esac
    printf 'Identifier=%s\\nCodeDirectory v=20500 flags=0x10000(runtime)\\nAuthority=Developer ID Application: meh (TEAM1)\\nTeamIdentifier=TEAM1\\nTimestamp=now\\n' "$id"
    ;;
esac`,
    );

    const ok = run('sh', [script('package.sh'), join(mehds, 'mehd-darwin-arm64'), out], env);
    assert.equal(ok.status, 0, ok.stderr + ok.stdout);
    const calls = await readFile(logFile, 'utf8');
    assert.match(calls, /xcrun notarytool submit .*\/meh-mac-arm64\.dmg --output-format json --key .*AuthKey_KEY9999999\.p8 --key-id KEY9999999 --issuer aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee/);
    assert.match(calls, /xcrun notarytool wait sub-123 --timeout 30m /);
    assert.match(calls, /xcrun stapler staple /);
    assert.match(calls, /xcrun stapler validate /);
    assert.match(calls, /spctl --assess --type execute .*\/meh\.app/);

    const rejected = run('sh', [script('package.sh'), join(mehds, 'mehd-darwin-arm64'), out], {
      ...env,
      MOCK_NOTARY_STATUS: 'Invalid',
    });
    assert.notEqual(rejected.status, 0);
    assert.match(rejected.stderr, /APPLE_REJECTION_DETAIL/);
    assert.match(rejected.stderr, /Invalid/);

    const packed = (more) => run('sh', [script('package.sh'), join(mehds, 'mehd-darwin-arm64'), out], { ...env, ...more });
    const undecided = packed({ MOCK_NOTARY_STATUS: 'In Progress' });
    assert.notEqual(undecided.status, 0);
    assert.match(undecided.stderr, /Apple hasn't decided about .*meh-mac-arm64\.dmg yet.* sub-123/);
    const sentAgain = packed({ MOCK_STUCK: 'once' });
    assert.equal(sentAgain.status, 0, sentAgain.stderr);
    assert.match(sentAgain.stdout, /for the second time/);
    await rm(join(folder, 'was-stuck'));
    const neverSent = packed({ MOCK_STUCK: 'always' });
    assert.notEqual(neverSent.status, 0);
    assert.match(neverSent.stderr, /couldn't send .*meh-mac-arm64\.dmg to Apple/);

    const withAHole = 8 * 1024;
    await truncate(join(mehds, 'mehd-linux-x64'), withAHole * 1024);
    await writeFile(logFile, '');
    const roomy = packed({});
    assert.equal(roomy.status, 0, roomy.stderr);
    const [, room] = (await readFile(logFile, 'utf8')).match(/^hdiutil create .* -size (\d+)k /m);
    assert.ok(Number(room) >= withAHole + 200 * 1024, `${room} KB can't hold a file that takes less on disk than it's long`);
    const full = packed({ MOCK_FULL: 'yes' });
    assert.notEqual(full.status, 0);
    assert.match(full.stderr, /can't make .*meh-mac-arm64\.dmg: hdiutil: create failed - No space left[^]*take \d+ KB/);

    const built = join(folder, 'target/aarch64-apple-darwin/release/meh-app');
    await writeFile(built, '#!/bin/sh\necho "dyld: Library not loaded" >&2\nexit 134\n');
    const cantStart = run('sh', [script('package.sh'), join(mehds, 'mehd-darwin-arm64'), out], env);
    assert.notEqual(cantStart.status, 0);
    assert.match(cantStart.stderr, /meh\.app\/Contents\/MacOS\/meh-app doesn't run/);
  } finally {
    await rm(folder, { recursive: true });
  }
});

test('ios.sh testflight signs for the team that has the app, with the .p8 from the environment', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-ios-p8-'));
  try {
    const bin = join(folder, 'bin');
    const logFile = join(folder, 'xcodebuild.log');
    await writeProgram(join(bin, 'uname'), 'echo Darwin');
    await writeProgram(
      join(bin, 'git'),
      `case "$*" in *--is-shallow-repository) echo false; exit ;; esac
      case "$1" in
        rev-parse) case "$*" in *refs/tags*) [ -n "\${TAGGED:-}" ] || exit 1; echo "${folder}/.git" ;; *) echo "${folder}/.git" ;; esac ;;
        merge-base) [ "$2" != --is-ancestor ] || [ -z "\${ELSEWHERE:-}" ] || exit 1; echo "${folder}/.git" ;;
        tag) [ -z "\${TAGGED:-}" ] || echo v0.4.1 ;;
        rev-list) echo 42 ;;
        worktree) exit 0 ;;
        config) exit 1 ;;
        *) exit 0 ;;
      esac`,
    );
    await writeProgram(join(bin, 'xcodegen'), `echo "xcodegen for $MEH_NAME ($MEH_BUILD)" >> "${logFile}"`);
    await writeProgram(join(bin, 'rustup'), 'echo aarch64-apple-ios');
    await writeProgram(join(bin, 'cargo'), `echo "cargo for iOS $IPHONEOS_DEPLOYMENT_TARGET with $CARGO_TARGET_AARCH64_APPLE_IOS_RUSTFLAGS" >> "${logFile}"`);
    await writeProgram(join(bin, 'lockf'), 'shift 4; exec "$@"');
    await writeProgram(join(bin, 'node'), `echo "node $* for $MEH_BUILT_FOR with $APPLE_KEY_ID" >> "${logFile}"; [ "$2" != has ] || echo "\${HAS:-no}"`);
    await writeProgram(join(bin, 'npm'), 'exit 0');
    await writeProgram(join(bin, 'gh'), 'echo "${NIGHTLIES:-0}"');
    await writeProgram(
      join(bin, 'xcodebuild'),
      `printf 'xcodebuild %s\\n' "$*" >> "${logFile}"
[ "$1" = archive ] || exit 0
while [ "$1" != -archivePath ]; do shift; done
mkdir -p "$2/Products/Applications/Meh.app/PlugIns/MehPush.appex"`,
    );
    await writeProgram(
      join(bin, 'codesign'),
      `for last; do :; done
while [ "$1" != --entitlements ]; do [ "$1 $2" != '--sign -' ] || how='ad hoc'; shift; done
echo "signed $(basename "$last") $how with $(tr -d '\\n\\t' < "$2")" >> "${logFile}"`,
    );

    const env = {
      PATH: `${bin}:/usr/bin:/bin`,
      MEH_SENTRY_DSN: 'none',
      APPLE_KEY: FAKE_P8,
      APPLE_KEY_ID: 'IOSKEY1234',
      APPLE_ISSUER: '11111111-2222-3333-4444-555555555555',
      GIT_CONFIG_GLOBAL: '/dev/null',
    };

    const res = run('sh', [script('ios.sh'), 'testflight', 'beta'], env);
    assert.equal(res.status, 0, res.stderr + res.stdout);
    const calls = await readFile(logFile, 'utf8');
    const [, oldest] = (await readFile(join(root, 'ios/project.yml'), 'utf8')).match(/^    iOS: "(.*)"$/m);
    assert.ok(calls.split('\n').includes(`cargo for iOS ${oldest} with --cfg=oldest_ios="${oldest}"`), "without the flag, Cargo and mbx reuse what was built for another iOS");
    assert.match(calls, /^node scripts\/phone-icons\.mjs ios .*^xcodegen for \d+\.\d+\.\d+ \(42\)$/ms);
    const [, name] = calls.match(/^xcodegen for (\S+) /m);
    const offered = new RegExp(`^node scripts/ios-testflight\\.mjs offer ${name.replaceAll('.', '\\.')} 42 beta for nightly with IOSKEY1234$`, 'm');
    assert.match(calls, offered);
    assert.match(calls, /xcodebuild archive .* -packageAuthorizationProvider netrc /);
    assert.match(calls, /xcodebuild archive .* CODE_SIGNING_ALLOWED=NO DEVELOPMENT_TEAM=GYRQ5A56S5 AppIdentifierPrefix=GYRQ5A56S5\. /, 'signing it would make a new certificate on every Mac that has none');
    assert.doesNotMatch(calls, /xcodebuild archive .*-allowProvisioningUpdates/);
    const steps = calls.split('\n').map((line) => line.match(/^(xcodebuild archive|signed \S+ ad hoc|xcodebuild -exportArchive)/)?.[1]).filter(Boolean);
    assert.deepEqual(steps, ['xcodebuild archive', 'signed MehPush.appex ad hoc', 'signed Meh.app ad hoc', 'xcodebuild -exportArchive'], 'the export signs with the entitlements it finds, and what is inside goes first');
    assert.match(calls, /^signed Meh\.app .*<key>aps-environment<\/key>/m);
    for (const its of ['MehPush.appex', 'Meh.app']) assert.match(calls, new RegExp(`^signed ${its} .*<string>GYRQ5A56S5\\.tools\\.meh\\.phone</string>`, 'm'));
    assert.doesNotMatch(calls, /AppIdentifierPrefix\)/);
    assert.match(calls, /xcodebuild -exportArchive .* -authenticationKeyPath .*AuthKey_IOSKEY1234\.p8 -authenticationKeyID IOSKEY1234 -authenticationKeyIssuerID 11111111-2222-3333-4444-555555555555/);

    await rm(logFile);
    const again = run('sh', [script('ios.sh'), 'testflight', 'beta'], { ...env, HAS: 'yes' });
    assert.equal(again.status, 0, again.stderr);
    const later = await readFile(logFile, 'utf8');
    assert.doesNotMatch(later, /xcodebuild/, 'Apple takes each build number once');
    assert.match(later, offered);

    const release = run('sh', [script('ios.sh'), 'testflight', 'beta'], { ...env, TAGGED: 'yes' });
    assert.equal(release.status, 0, release.stderr);
    const released = await readFile(logFile, 'utf8');
    assert.match(released, / CURRENT_PROJECT_VERSION=42\.1 /, 'or Apple would take a nightly of the same commit for the release');
    assert.match(released, /^node scripts\/ios-testflight\.mjs offer \S+ 42\.1 beta for stable with IOSKEY1234$/m);

    const branch = run('sh', [script('ios.sh'), 'testflight', 'beta'], { ...env, ELSEWHERE: 'yes' });
    assert.equal(branch.status, 1);
    assert.match(branch.stderr, /isn't on GitHub's main/);

    await rm(logFile);
    const unsaid = run('sh', [script('ios.sh'), 'testflight'], env);
    assert.equal(unsaid.status, 1);
    assert.match(unsaid.stderr, /say who it's for/);
    const during = run('sh', [script('ios.sh'), 'testflight', 'team'], { ...env, NIGHTLIES: '1' });
    assert.equal(during.status, 1, 'or Apple could refuse the lower number of the nightly');
    assert.match(during.stderr, /a nightly is being made/);
    assert.equal(existsSync(logFile), false, 'neither gets as far as Apple');
    const team = run('sh', [script('ios.sh'), 'testflight', 'team'], { ...env, HAS: 'yes' });
    assert.equal(team.status, 0, team.stderr);
    const asked = await readFile(logFile, 'utf8');
    assert.match(asked, /^node scripts\/ios-testflight\.mjs has \S+ 42 team /m);
    assert.match(asked, /^node scripts\/ios-testflight\.mjs offer \S+ 42 team /m);

    await rm(logFile);
    const overtaken = { ...env, HAS: 'newer' };
    const beta = run('sh', [script('ios.sh'), 'testflight', 'beta'], overtaken);
    assert.equal(beta.status, 0, beta.stderr);
    assert.match(beta.stdout, /Beta keeps it/);
    assert.doesNotMatch(await readFile(logFile, 'utf8'), /xcodebuild|mjs offer/);
    const older = run('sh', [script('ios.sh'), 'testflight', 'team'], overtaken);
    assert.equal(older.status, 0, older.stderr);
    assert.match(await readFile(logFile, 'utf8'), /xcodebuild -exportArchive/);
  } finally {
    await rm(folder, { recursive: true });
    await rm(join(root, 'target/ios-release.noindex'), { recursive: true, force: true });
  }
});
