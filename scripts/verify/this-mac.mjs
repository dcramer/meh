import { execFileSync, spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { Macs } from './macs.mjs';

const here = import.meta.dirname;
const SECONDS_TO_SET_UP = 360;
const PATIENCE_ON = { arm64: 1, x64: 5 };
export const REPORTS_GO_TO = 'o4512612024057856.ingest.us.sentry.io';

export class ThisMac extends Macs {
  constructor() {
    super('here');
    Object.assign(this, { home: homedir(), patience: PATIENCE_ON[process.arch] });
  }

  async boot(guest) {
    if (process.env.GITHUB_ACTIONS !== 'true' || process.env.RUNNER_ENVIRONMENT !== 'github-hosted') throw new Error("this changes the whole Mac, so it's only for one of GitHub's that's thrown away afterwards");
    this.guest = guest;
    for (const name of ['screen.swift', 'internet.mjs']) cpSync(join(here, name), join(this.home, name));
    this.run(guest, `cat > ~/wallpaper.png`, { input: this.wallpaper() });
    this.run(guest, `sudo mkdir -p /opt/node/bin && sudo ln -sf ${process.execPath} /opt/node/bin/node && echo '127.0.0.1 ${REPORTS_GO_TO}' | sudo tee -a /etc/hosts > /dev/null`);
    console.log(this.run(guest, '/bin/bash -s here', { input: readFileSync(join(here, 'mac-setup.sh')), seconds: SECONDS_TO_SET_UP }));
    await this.isUp(guest);
    const { width, height } = this.screen(guest);
    this.looks = { width, height, density: 1 };
  }

  async setsItsClock() {}

  try(guest, script, { input, seconds = 60 } = {}) {
    const most = seconds * this.patience;
    const ended = spawnSync('/bin/bash', ['-lc', script], { cwd: this.home, input: input ?? '', encoding: 'utf8', maxBuffer: 1 << 28, timeout: most * 1000, killSignal: 'SIGKILL' });
    const said = `${ended.stdout ?? ''}${ended.stderr ?? ''}`.trim();
    return { ok: ended.status === 0, code: ended.status ?? `nothing after ${most} seconds`, said, out: (ended.stdout ?? '').trim() };
  }

  async send(guest, folder, names, to) {
    mkdirSync(to, { recursive: true });
    for (const name of names) cpSync(join(folder, name), join(to, name));
  }

  bytes(guest, script) {
    return execFileSync('/bin/bash', ['-c', script], { maxBuffer: 1 << 28, timeout: 30_000 * this.patience });
  }

  end() {}
}
