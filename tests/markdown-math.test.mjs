import test from 'node:test';
import assert from 'node:assert/strict';
import { findInlineMathStart, matchDisplayMath, matchInlineMath } from '../src/lib/math.ts';
import { mermaidTitle } from '../src/lib/mermaid.ts';

test('matchDisplayMath handles $$ and \\[ blocks', () => {
  assert.deepEqual(matchDisplayMath('$$E = mc^2$$\n'), {
    raw: '$$E = mc^2$$\n',
    tex: 'E = mc^2',
  });
  assert.deepEqual(matchDisplayMath('$$\n\\int_0^1 x^2 dx = \\frac{1}{3}\n$$'), {
    raw: '$$\n\\int_0^1 x^2 dx = \\frac{1}{3}\n$$',
    tex: '\\int_0^1 x^2 dx = \\frac{1}{3}',
  });
  assert.deepEqual(matchDisplayMath('\\[a^2 + b^2 = c^2\\]\n'), {
    raw: '\\[a^2 + b^2 = c^2\\]\n',
    tex: 'a^2 + b^2 = c^2',
  });
  assert.equal(matchDisplayMath('$$\n$$'), null);
});

test('matchInlineMath handles $ and \\( while protecting prose currency', () => {
  assert.deepEqual(matchInlineMath('$x^2 + 1$ rest'), {
    raw: '$x^2 + 1$',
    tex: 'x^2 + 1',
  });
  assert.deepEqual(matchInlineMath('\\(\\alpha + \\beta\\) end'), {
    raw: '\\(\\alpha + \\beta\\)',
    tex: '\\alpha + \\beta',
  });
  // Currency & spacing safeguards:
  assert.equal(matchInlineMath('$100 is great'), null);
  assert.equal(matchInlineMath('$5 to $10'), null);
  assert.equal(matchInlineMath('$ spaced $'), null);
  assert.equal(matchInlineMath('$$not inline$$'), null);
  assert.equal(matchInlineMath('$a\nb$'), null);
  assert.equal(findInlineMathStart('cost $x$'), 5);
  assert.equal(findInlineMathStart('inline \\(y\\)'), 7);
});

test('mermaidTitle derives readable titles from frontmatter or diagram type', () => {
  assert.equal(mermaidTitle('---\ntitle: Request Pipeline\n---\nflowchart LR\nA-->B'), 'Request Pipeline');
  assert.equal(mermaidTitle('flowchart TD\nA --> B'), 'Flowchart diagram');
  assert.equal(mermaidTitle('sequenceDiagram\nAlice->>Bob: Hi'), 'Sequence diagram');
  assert.equal(mermaidTitle('stateDiagram-v2\n[*] --> Idle'), 'State diagram');
  assert.equal(mermaidTitle('erDiagram\nUSER ||--o{ ORDER : places'), 'ER diagram');
  assert.equal(mermaidTitle(''), 'Mermaid diagram');
});
