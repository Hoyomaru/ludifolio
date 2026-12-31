// Heronite のリスト（tools/heronite-list.js）のテスト。
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { buildIndex } = require('../tools/heronite-list.js');

const toml = fs.readFileSync(path.join(__dirname, '..', 'heronite', 'extension.toml'), 'utf8');

test('リストは extension.toml と同じ版・説明で、パッケージの大きさと SHA-256 を持つ', () => {
  const e = buildIndex(toml, Buffer.from('abc')).extensions[0];
  const value = (key) => JSON.parse(toml.match(new RegExp(`^${key} = (.+)$`, 'm'))[1]);
  for (const key of ['id', 'name', 'version', 'api', 'author', 'description', 'license', 'homepage']) assert.equal(e[key], value(key), key);
  assert.equal(e.package.size, 3);
  assert.equal(e.package.sha256, 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
  // Windows の改行で取り出しても同じ
  assert.deepEqual(buildIndex(toml.replace(/\r?\n/g, '\r\n'), Buffer.from('abc')).extensions[0], e);
});

test('許可を変えたのに、リストの説明を作り直していなければ止まる', () => {
  const changed = toml.replace('every = "15m"', 'every = "30m"');
  assert.notEqual(changed, toml);
  assert.throws(() => buildIndex(changed, Buffer.from('abc')), /許可が変わっています/);
  // 読めない書き方の許可も、見のがさない
  assert.throws(() => buildIndex(toml.replace('every = "15m"', 'every = [\n  "15m",\n]'), Buffer.from('abc')), /読めない書き方/);
});
