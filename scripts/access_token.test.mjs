import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';

const read = (service, file) => readFileSync(join(import.meta.dirname, '..', service, 'src', file), 'utf8');

test('the services that take access tokens check them the same way', () => {
  for (const file of ['access_token.ts', 'identity_issuer.ts']) {
    assert.equal(read('meh-webhook-relay', file), read('meh-public-artifacts', file), `copy ${file} from one service to the other`);
  }
});
