import assert from 'node:assert/strict';
import { test } from 'node:test';
import { draw } from './release-image.mjs';

const release = (...highlights) => ({ version: '1.2.3', when: 'January 1, 2027', highlights, numbers: [['1,137', 'changes'], ['1', 'fix']] });
const spaces = { scene: 'dovecote', name: 'Spaces', about: 'One place for ongoing work' };
const artifacts = { scene: 'wheel', name: 'Live artifacts', about: 'Interactive pages from agents' };

test('each highlight has its picture, and all of it is drawn in real colors', () => {
  const two = draw(release(spaces, artifacts));
  assert.equal(two.match(/<svg /g).length, 3);
  assert.doesNotMatch(two, /var\(|NaN|undefined/);
  assert.equal(draw(release(spaces, artifacts, spaces)).match(/<svg /g).length, 4);
});

test('words that do not fit and scenes that are not there are refused', () => {
  assert.throws(() => draw(release(spaces, artifacts, { ...spaces, name: 'A name that is much too long' })), /px too wide/);
  assert.throws(() => draw(release(spaces, { ...artifacts, scene: 'spaceship' })), /no scene "spaceship"/);
});
