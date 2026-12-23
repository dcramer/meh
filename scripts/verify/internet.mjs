import { appendFileSync, existsSync, readFileSync } from 'node:fs';
import { createServer } from 'node:https';
import { basename, join } from 'node:path';

const [releases, state] = process.argv.slice(2);
const said = (name) => (existsSync(join(state, name)) ? readFileSync(join(state, name), 'utf8').trim() : '');

const fileOf = (path) => {
  if (path === '/install') return join(releases, said('offered'), 'install');
  if (path === '/releases/notice') return join(releases, said('offered'), 'notice');
  if (path === '/releases/nightly/notice') return said('nightly') && join(releases, said('nightly'), 'notice');
  const [, release, name] = path.match(/^\/releases\/(\d+\.\d+\.\d+(?:-dev\.\d+)?)\/([\w.-]+)$/) ?? [];
  return release && join(releases, release, name);
};

createServer({ key: readFileSync(join(state, 'site.key')), cert: readFileSync(join(state, 'site.pem')) }, (asked, answer) => {
  const file = asked.headers.host === 'meh.tools' && !said('down') ? fileOf(asked.url) : undefined;
  const code = file && existsSync(file) ? 200 : 404;
  appendFileSync(join(state, 'asked'), `${JSON.stringify({ path: asked.url, code })}\n`);
  const bytes = code === 200 ? readFileSync(file) : Buffer.alloc(0);
  if (bytes.length && said('damaged') === basename(file)) bytes[bytes.length >> 1] ^= 1;
  answer.writeHead(code, { 'content-length': bytes.length });
  answer.end(bytes);
}).listen(443, '127.0.0.1');
