// 拡張機能「Ludifolio」の版の受け渡し（extension/lib/ext-version.ts・entrypoints/ext-version.content.ts）のテスト。
// 実行: extension フォルダで npm test（Vitest）
// ページ（location・history・document）は作り物。作品コード・port はすべて架空のものです。
import assert from 'node:assert/strict';
import { test, vi } from 'vitest';
import { fakeBrowser } from 'wxt/testing/fake-browser';
import extVersion from '../entrypoints/ext-version.content';
import { compareVersions, splitExt } from '../lib/ext-version';
import { publicHash, takeHash } from '../lib/page-hash';

// # が hash のページで、版が have の拡張機能の content script を動かす
function run(hash, have) {
  const replaced = [];
  const shown = [];
  const el = () => ({ attachShadow: () => ({ appendChild: (x) => shown.push(x) }), setAttribute() {}, append() {}, addEventListener() {}, remove() {} });
  vi.stubGlobal('location', { hash, pathname: '/search/', search: '' });
  vi.stubGlobal('history', { state: null, replaceState: (_s, _t, u) => replaced.push(u) });
  vi.stubGlobal('document', { body: {}, createElement: el, documentElement: { appendChild() {} }, addEventListener() {} });
  // fakeBrowser は getManifest を持たないので足す
  fakeBrowser.runtime.getManifest = () => ({ version: have });
  extVersion.main();
  return { replaced, shown };
}

test('ext-version: 版の比べ方と、# の後ろの版の取り出し', () => {
  assert.equal(compareVersions('2.10.0', '2.9.1'), 1);
  assert.equal(compareVersions('2.1', '2.1.0'), 0);
  assert.equal(compareVersions('2.0.9', '2.1.0'), -1);
  assert.deepEqual(splitExt('#apf-owned=RJ00000001~1.0&apf-return=18999.abc&gpt-ext=2.1.0'), { hash: '#apf-owned=RJ00000001~1.0&apf-return=18999.abc', want: '2.1.0' });
  assert.deepEqual(splitExt('#apf-auto=RJ00000001'), { hash: '#apf-auto=RJ00000001', want: null });
  assert.equal(splitExt('#a&gpt-ext=2.1.0x').want, null);
});

test('ext-version: 付いた版はページが読む前に外し、自分より新しいときだけ知らせる', () => {
  const older = run('#apf-auto=RJ00000001&gpt-ext=2.2.0', '2.1.0');
  assert.deepEqual(older.replaced, ['/search/#apf-auto']);
  assert.equal(older.shown.length, 1);
  const same = run('#apf-auto=RJ00000001&gpt-ext=2.1.0', '2.1.0');
  assert.deepEqual(same.replaced, ['/search/#apf-auto']);
  assert.equal(same.shown.length, 0);
  const none = run('#apf-auto', '2.1.0');
  assert.deepEqual(none.replaced, []);
});

test('page-hash: リストと合言葉はページが読む前に外し、使う側が 1 回だけ取り出す', () => {
  takeHash();
  const owned = '#apf-owned=RJ00000001~1.0&apf-return=18999.' + 'a'.repeat(32);
  assert.deepEqual(run(owned + '&gpt-ext=2.1.0', '2.1.0').replaced, ['/search/#apf-auto']);
  assert.equal(takeHash(), owned);
  assert.equal(takeHash(), null);
  // 版が付いていなくても外す
  assert.deepEqual(run('#gpt-bookmarks=%7B%7D', '2.1.0').replaced, ['/search/']);
  assert.equal(takeHash(), '#gpt-bookmarks=%7B%7D');
  // ほかの # には触らない（版だけ外す）
  assert.equal(publicHash('#apf-auto'), null);
  assert.deepEqual(run('#post-1&gpt-ext=2.1.0', '2.1.0').replaced, ['/search/#post-1']);
  assert.equal(takeHash(), null);
});
