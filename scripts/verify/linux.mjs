import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { pretendAgent, tar } from './agent.mjs';
import { Guests } from './guests.mjs';
import { Home, INSTALL, REFUSED, WALLPAPER, darkZone, isSo } from './home.mjs';

const here = import.meta.dirname;
const APP = '~/.local/lib/meh';
const ON_SCREEN = 'export $(systemctl --user show-environment | grep -E "^(DISPLAY|WAYLAND_DISPLAY|XAUTHORITY|DBUS_SESSION_BUS_ADDRESS)=") GDK_BACKEND=x11';

export class Linux extends Home {
  constructor({ releases, offered, client, memory, ...given }) {
    super({ ...given, project: '/home/someone/calc', itself: 'computer', oldItself: 'device', guests: new Guests(`meh-verify-${process.pid}-${given.name}`, releases, offered, { memory }) });
    Object.assign(this, { client, opensWith: 'gtk-launch meh' });
  }

  async add(guest) {
    this.guests.boot(guest);
    await this.guests.finds(guest, 90);
    await this.guests.until(guest, 'pgrep -x gnome-shell', 'its desktop', 90);
    this.isDark(guest, Number(this.guests.run(guest, `sudo timedatectl set-timezone ${darkZone().unix} && date +%H`)));
    const certificate = this.guests.inside('cat', '/tmp/state/ca.pem');
    this.guests.run(guest, `sudo hostnamectl set-hostname ${guest} && sudo tee /usr/local/share/ca-certificates/verify.crt > /dev/null &&
      sudo update-ca-certificates > /dev/null 2>&1 && echo "10.1.1.2 meh.tools
127.0.1.1 ${guest}" | sudo tee -a /etc/hosts > /dev/null
      for key in picture-uri picture-uri-dark; do gsettings set org.gnome.desktop.background $key ''; done
      gsettings set org.gnome.desktop.background primary-color '#${WALLPAPER}'; gsettings set org.gnome.desktop.background color-shading-type solid`, { input: certificate });
    const { sets, brings } = pretendAgent();
    this.guests.run(guest, 'cat > ~/pretend-agent.sh', { input: sets });
    this.guests.run(guest, 'cat > ~/screen.py', { input: readFileSync(join(here, 'screen.py')) });
    this.guests.run(guest, 'sh ~/pretend-agent.sh', { input: brings });
    this.guests.run(guest, 'mkdir -p ~/.local/bin && tar -xf - -C ~/.local/bin', { input: tar('-C', this.client, 'meh-verify') });
  }

  screen(guest, ...steps) {
    const seconds = 90 + steps.reduce((sum, step) => sum + Number(step.match(/^within:(\d+)$/)?.[1] ?? 0), 0);
    const words = steps.map((step) => `'${step.replaceAll("'", `'\\''`)}'`).join(' ');
    return this.guests.run(guest, `${ON_SCREEN}; python3 ~/screen.py ${words}`, { seconds });
  }

  open(guest) {
    this.screen(guest, 'see');
    this.guests.run(guest, `systemd-run --user --collect --quiet -p KillMode=process ${this.opensWith}`);
  }

  getsMehd(guest, { name, isNightly }) {
    this.run(guest, isNightly
      ? `mkdir -p ~/.local/bin && cd ~/.local/bin && curl -fsS -o mehd https://meh.tools/releases/${name}/mehd-linux-x64 && chmod 755 mehd && ln -sf mehd meh`
      : INSTALL);
  }

  getsApp(guest, { name, isNightly }) {
    if (isNightly) {
      this.opensWith = `${APP}/meh-app`;
      this.run(guest, `set -o pipefail; mkdir -p ${APP} && curl -fsS https://meh.tools/releases/${name}/meh-linux-x64.tar.gz | tar -xz --strip-components=1 -C ${APP}`);
      return;
    }
    const said = this.run(guest, `${INSTALL} -s -- --app`);
    isSo(said.includes('Open meh from your applications'), `it said: ${said}`);
  }

  async reboot(guest) {
    const before = this.guests.run(guest, 'cat /proc/sys/kernel/random/boot_id');
    this.guests.try(guest, 'sudo systemctl reboot --no-block');
    await this.guests.until(guest, `[ "$(cat /proc/sys/kernel/random/boot_id)" != ${before} ] && pgrep -x gnome-shell`, 'the reboot', 90);
  }
}

export const isolated = (home, guest) => home.check(`${guest} reaches the release server, and nothing else`, () => {
  home.run(guest, 'curl -fsS -m 5 -o /dev/null https://meh.tools/install');
  const tries = [['curl -sS -m 3 https://1.1.1.1', REFUSED], ['curl -sS -m 3 http://10.1.1.2:7433', REFUSED], ['getent hosts github.com', [2]]];
  for (const [script, expected] of tries) {
    const { code, said } = home.guests.try(guest, script);
    isSo(expected.includes(code), `${script} ended with ${code}: ${said}`);
  }
  isSo(home.guests.inside('ls', '/sys/class/net').trim() === 'lo', 'its container has a network');
});
