import * as fs from 'node:fs';
import { join, resolve } from 'node:path';
import { png } from './png.mjs';

const LIST = resolve(import.meta.dirname, '../../crates/mehd/src/gateway/components/connectors/known.rs');
const OWN = ['mcp.acme.example', 'acme.example', 'leadstolinear.example', 'copylinear.example'];
const NOTHING = [0, 0, 0, 0];
const WHITE = [255, 255, 255, 255];
const INK = [24, 23, 23, 255];

export const sites = () => [...[...fs.readFileSync(LIST, 'utf8').matchAll(/\bsite: "([^"]+)"/g)].map(([, site]) => site), ...OWN];

const isIn = {
  disc: (x, y) => Math.hypot(x - 0.5, y - 0.5) < 0.48,
  square: (x, y) => Math.max(Math.abs(x - 0.5), Math.abs(y - 0.5)) < 0.46,
  diamond: (x, y) => Math.abs(x - 0.5) + Math.abs(y - 0.5) < 0.48,
  ring: (x, y) => Math.abs(Math.hypot(x - 0.5, y - 0.5) - 0.36) < 0.11,
  bars: (x, y) => Math.abs(y - 0.5) < 0.42 && Math.floor(x * 6) % 2 === 1,
};

function drawn(side, shape, colour, behind = NOTHING) {
  const row = (y) => Buffer.from([0, ...Array.from({ length: side }, (_, x) => (isIn[shape]((x + 0.5) / side, (y + 0.5) / side) ? colour : behind)).flat()]);
  return png(side, side, Buffer.concat(Array.from({ length: side }, (_, y) => row(y))), { isClear: true });
}

const icon = (body) => ({ body });
const page = (href) => ({ body: `<!doctype html><title>Pretend</title><link rel="icon" sizes="64x64" href="${href}">` });

const LINEARS = icon(drawn(64, 'disc', [94, 106, 210, 255]));

const PAGES = {
  'sentry.io/favicon.ico': icon(drawn(64, 'diamond', [106, 74, 180, 255])),
  'linear.app/favicon.ico': LINEARS,
  'copylinear.example/favicon.ico': LINEARS,
  'leadstolinear.example/favicon.ico': { status: 302, headers: { location: 'https://linear.app/favicon.ico' } },
  'github.com/favicon.ico': icon(drawn(64, 'ring', INK)),
  'context7.com/favicon.ico': icon(drawn(64, 'bars', WHITE)),
  'notion.com/': page('/named.png'),
  'notion.com/named.png': icon(drawn(64, 'square', INK, WHITE)),
  'playwright.dev/favicon.ico': icon(drawn(64, 'bars', INK)),
  'datadoghq.com/favicon.ico': icon(drawn(256, 'disc', [99, 44, 166, 255], WHITE)),
  'supabase.com/favicon.ico': { ...icon(drawn(64, 'diamond', [62, 207, 142, 255])), after: 3000 },
  'cloudflare.com/favicon.ico': icon(drawn(64, 'square', [243, 128, 32, 255])),
  'neon.com/favicon.ico': icon(drawn(64, 'square', NOTHING)),
  'planetscale.com/favicon.ico': icon(drawn(16, 'disc', [240, 130, 40, 255])),
  'planetscale.com/': page('/named.png'),
  'planetscale.com/named.png': icon(drawn(64, 'disc', [240, 130, 40, 255])),
  'deepwiki.com/favicon.ico': { status: 429 },
  'acme.example/favicon.ico': icon(drawn(64, 'ring', [220, 40, 90, 255])),
};

function own(host, pathname) {
  if (!process.env.LOOK_ICONS) return undefined;
  const file = join(process.env.LOOK_ICONS, `${host}.png`);
  return pathname === '/favicon.ico' && fs.existsSync(file) ? icon(fs.readFileSync(file)) : { status: 404 };
}

export async function answer(host, pathname, response) {
  const { status = 200, headers = {}, body = '', after = 0 } = own(host, pathname) ?? PAGES[host + pathname] ?? { status: 404 };
  await new Promise((done) => setTimeout(done, after));
  response.writeHead(status, headers).end(body);
}
