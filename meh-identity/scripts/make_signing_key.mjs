import { existsSync, writeFileSync } from 'node:fs';
import { calculateJwkThumbprint, exportJWK, generateKeyPair } from 'jose';

const ALG = 'ML-DSA-65';
const file = process.argv[2] ?? 'signing-key.json';
if (existsSync(file)) throw new Error(`${file} is there already`);

const { privateKey, publicKey } = await generateKeyPair(ALG, { extractable: true });
const shared = await exportJWK(publicKey);
const named = { alg: ALG, kid: await calculateJwkThumbprint(shared) };
writeFileSync(file, JSON.stringify({ ...(await exportJWK(privateKey)), ...named }), { mode: 0o600 });
console.log(JSON.stringify({ ...shared, ...named, use: 'sig' }, null, 2));
