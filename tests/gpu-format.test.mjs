import test from 'node:test';
import assert from 'node:assert/strict';
import { BYTES_PER_GIB, bytesToGib, vramFraction, vramToneFor } from '../src/lib/gpu.ts';

test('bytesToGib and vramFraction convert and clamp safely', () => {
  assert.equal(bytesToGib(0), 0);
  assert.equal(bytesToGib(12 * BYTES_PER_GIB), 12);
  assert.equal(vramFraction(null, 12 * BYTES_PER_GIB), 0);
  assert.equal(vramFraction(100, 0), 0);
  assert.equal(vramFraction(6 * BYTES_PER_GIB, 12 * BYTES_PER_GIB), 0.5);
  assert.equal(vramFraction(20, 10), 1);
  assert.equal(vramFraction(-5, 10), 0);
});

test('vramToneFor maps pressure thresholds to ok, warn, and hot', () => {
  assert.equal(vramToneFor(0.45), 'ok');
  assert.equal(vramToneFor(0.74), 'ok');
  assert.equal(vramToneFor(0.75), 'warn');
  assert.equal(vramToneFor(0.89), 'warn');
  assert.equal(vramToneFor(0.9), 'hot');
  assert.equal(vramToneFor(1), 'hot');
});
