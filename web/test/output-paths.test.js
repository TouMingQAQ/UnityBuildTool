'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const { makeOutputs, scanOutputs } = require('../server');

test('platform caches separate identical node names and preserve custom paths', t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'ubt-cache-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const base = path.join(root, 'Builds');
  const node = { name: 'Node', target: 13 };
  const android = makeOutputs(node, base);
  assert.equal(android.dir, path.join(base, 'Android', 'Node'));
  assert.equal(makeOutputs({ ...node, target: 9 }, base, ' ').logFile, path.join(base, 'IOS', 'Node', 'build.log'));
  for (const custom of ['Shared', 'Builds/Shared', path.join(base, 'Shared')]) {
    assert.equal(makeOutputs(node, base, custom).dir, path.join(base, 'Shared'));
  }
  fs.mkdirSync(android.dir, { recursive: true });
  fs.writeFileSync(android.output, 'apk');
  fs.mkdirSync(path.join(base, 'Legacy'));
  fs.writeFileSync(path.join(base, 'Legacy', 'Game.exe'), 'exe');
  assert.deepEqual(scanOutputs(base).map(item => item.name).sort(), ['Legacy', 'Node']);
});
