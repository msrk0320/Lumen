import test from 'node:test';
import assert from 'node:assert/strict';
import { attachmentEstimate, estimateTokensFromChars, fmtChars } from '../src/lib/time.ts';

test('fmtChars formats compact character counts cleanly', () => {
  assert.equal(fmtChars(0), '0 chars');
  assert.equal(fmtChars(420), '420 chars');
  assert.equal(fmtChars(1460), '1.5K chars');
  assert.equal(fmtChars(12_400), '12K chars');
  assert.equal(fmtChars(-10), '0 chars');
});

test('attachmentEstimate shows chars and token estimate for text/documents and bytes for images', () => {
  assert.equal(estimateTokensFromChars(400), 100);
  assert.equal(attachmentEstimate('text', 400, 128_000), '400 chars · ~100 tok');
  assert.equal(attachmentEstimate('text', 12_000, 50_000), '12K chars · ~3.0K tok');
  assert.equal(attachmentEstimate('image', null, 2048), '2 KB');
  assert.equal(attachmentEstimate('text', null, 1536), '2 KB');
});
