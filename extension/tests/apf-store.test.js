// 拡張機能「Ludifolio」の AS Patch Finder の保存（extension/lib/apf/store.ts）と、service worker に頼む通信（lib/apf/fetch.ts）のテスト。
// 実行: extension フォルダで npm test（Vitest）
// browser.* は WXT の作り物（fakeBrowser。保存はメモリーの中）。作品コード・port・合言葉はすべて架空のものです。
import assert from 'node:assert/strict';
import { beforeEach, test, vi } from 'vitest';
import { fakeBrowser } from 'wxt/testing/fake-browser';
import { bgFetch, bgGetJson } from '../lib/apf/fetch';
import { ApfData, openStore } from '../lib/apf/store';

beforeEach(() => {
  fakeBrowser.reset();
  vi.restoreAllMocks();
});
const tick = () => new Promise((r) => setImmediate(r));

// 保存に initial を入れてから、保存の写しを開く。
// keepSet：browser.storage.local.set を本当に書かせる（false なら、書いた中身を取っておくだけで onChanged も起きない）
async function loadStore(initial, { keepSet = true } = {}) {
  await fakeBrowser.storage.local.set(initial);
  const sets = [];
  const set = fakeBrowser.storage.local.set.bind(fakeBrowser.storage.local);
  vi.spyOn(fakeBrowser.storage.local, 'set').mockImplementation((o) => { sets.push(structuredClone(o)); return keepSet ? set(o) : Promise.resolve(); });
  const kv = openStore();
  await kv.ready;
  // ほかのタブが書いたときの知らせ（消したときは newValue がない）
  const fire = (key, newValue) => fakeBrowser.storage.onChanged.trigger({ [key]: newValue === undefined ? {} : { newValue } }, 'local');
  return { kv, sets, fire };
}

test('store: 読み込み後は保存の写しからすぐ返し、apf- 以外は持たない', async () => {
  const { kv } = await loadStore({ 'apf-auto': '{"list":"wish"}', other: 'x' });
  assert.equal(kv.get('apf-auto'), '{"list":"wish"}');
  assert.equal(kv.get('other'), undefined);
  assert.equal(kv.get('apf-marks'), undefined);
});

test('store: 書くと写しと保存の両方に入る', async () => {
  const { kv, sets } = await loadStore({});
  kv.set('apf-marks', '{"RJ00000001":{"s":"done"}}');
  assert.equal(kv.get('apf-marks'), '{"RJ00000001":{"s":"done"}}');
  assert.deepEqual(sets, [{ 'apf-marks': '{"RJ00000001":{"s":"done"}}' }]);
  await tick();
  assert.deepEqual(await fakeBrowser.storage.local.get('apf-marks'), { 'apf-marks': '{"RJ00000001":{"s":"done"}}' });
  // 自分の書き込みの知らせが戻ってきても、写しはそのまま
  assert.equal(kv.get('apf-marks'), '{"RJ00000001":{"s":"done"}}');
});

test('store: ほかのタブの書き込みを写しに取り込む（消されたら消す）', async () => {
  const { kv, fire } = await loadStore({ 'apf-local': 'old' });
  await fire('apf-local', 'new');
  assert.equal(kv.get('apf-local'), 'new');
  await fire('apf-local', undefined);
  assert.equal(kv.get('apf-local'), undefined);
  await fire('not-apf', 'x');
  assert.equal(kv.get('not-apf'), undefined);
});

test('store: 続けて書いたとき、前の書き込みの知らせで写しを古い値に戻さない', async () => {
  const { kv, fire } = await loadStore({}, { keepSet: false });
  kv.set('apf-auto', 'A');
  kv.set('apf-auto', 'B');
  await fire('apf-auto', 'A');   // A の知らせ（B はまだ届いていない）
  assert.equal(kv.get('apf-auto'), 'B');
  await fire('apf-auto', 'B');
  assert.equal(kv.get('apf-auto'), 'B');
  await fire('apf-auto', 'C');   // 自分の書き込みが全部届いたあとの、ほかのタブの書き込み
  assert.equal(kv.get('apf-auto'), 'C');
});

test('store: 保存を読めなければ ready が失敗する（空のまま始めない）', async () => {
  vi.spyOn(fakeBrowser.storage.local, 'get').mockRejectedValue(new Error('x'));
  await assert.rejects(openStore().ready);
});

test('store: 中身は前の版と同じ JSON の文字列で書き、mutateAuto は読み直してから変える', async () => {
  const { kv, sets } = await loadStore({ 'apf-auto': JSON.stringify({ queue: ['RJ00000001'], list: 'wish' }) });
  const data = new ApfData(kv, null);
  assert.deepEqual(data.auto.lists, { wish: ['RJ00000001'], owned: [] });   // 前の形（lists がない）は「気になる」にする
  // ほかのタブが結果を書いた
  kv.set('apf-auto', JSON.stringify({ queue: ['RJ00000001'], list: 'wish', lists: { wish: ['RJ00000001'], owned: [] }, results: { RJ00000001: { at: 1, threads: [] } } }));
  data.mutateAuto((a) => { a.interval = 12; });
  assert.equal(data.auto.interval, 12);
  assert.deepEqual(data.auto.results, { RJ00000001: { at: 1, threads: [] } });   // ほかのタブの結果を消さない
  const last = sets[sets.length - 1]['apf-auto'];
  assert.equal(typeof last, 'string');
  assert.equal(JSON.parse(last).interval, 12);
  // 印は 1 件だけ変える
  data.updateMap('apf-marks', 'RJ00000002', { s: 'skip', at: 5 });
  assert.equal(sets[sets.length - 1]['apf-marks'], '{"RJ00000002":{"s":"skip","at":5}}');
});

test('store: 1.6.0 までの AS のページの localStorage にある保存を移す', async () => {
  const { kv } = await loadStore({});
  const legacy = { getItem: (k) => (k === 'apf-marks' ? '{"RJ00000003":{"s":"done","at":1}}' : null) };
  const data = new ApfData(kv, legacy);
  assert.deepEqual(data.readMarks(), { RJ00000003: { s: 'done', at: 1 } });
  assert.equal(kv.get('apf-marks'), '{"RJ00000003":{"s":"done","at":1}}');
});

test('fetch: service worker に頼み、届いた・時間切れ・届かなかったを返す', async () => {
  const sent = [];
  let reply = null;
  // service worker の代わりに受ける
  fakeBrowser.runtime.onMessage.addListener((m, _sender, sendResponse) => { sent.push(m); sendResponse(reply); return true; });
  const opts = { method: 'POST', url: 'http://127.0.0.1:18999/api/as-results', headers: { 'X-Owned-Token': 't' }, data: '{}', timeout: 15000 };
  reply = { status: 200, responseText: 'ok' };
  assert.deepEqual(await bgFetch(opts), { kind: 'load', status: 200, responseText: 'ok' });
  assert.deepEqual(sent[0], { type: 'apf-fetch', method: 'POST', url: 'http://127.0.0.1:18999/api/as-results', headers: { 'X-Owned-Token': 't' }, data: '{}', timeout: 15000 });
  reply = { timeout: true };
  assert.deepEqual(await bgFetch(opts), { kind: 'timeout' });
  reply = { error: '断られた' };
  assert.deepEqual(await bgFetch(opts), { kind: 'error', error: '断られた' });
  // JSON を読む（200 でなければ失敗）
  reply = { status: 200, responseText: '{"success":true}' };
  assert.deepEqual(await bgGetJson('https://www.dlsite.com/api/product/maniax/fetchRevision?product_id=RJ00000001'), { success: true });
  reply = { status: 500, responseText: '' };
  await assert.rejects(bgGetJson('https://www.dlsite.com/api/product/maniax/fetchRevision?product_id=RJ00000001'), /HTTP 500/);
});

test('store: あとから分かる保存の失敗を onSave で知らせ、保存できたら取り消す', async () => {
  const { kv } = await loadStore({});
  const data = new ApfData(kv, null);
  const got = [];
  data.onSave = (e) => got.push(e ? e.message : null);
  vi.spyOn(console, 'error').mockImplementation(() => {});
  const real = fakeBrowser.storage.local.set;
  fakeBrowser.storage.local.set = () => Promise.reject(new Error('容量'));
  data.mutateAuto((a) => { a.interval = 12; });
  data.updateMap('apf-marks', 'RJ00000001', { s: 'done', at: 1 });
  await tick();
  assert.deepEqual(got, ['容量', '容量']);
  assert.equal(data.auto.interval, 12);   // 開いている間は使える
  fakeBrowser.storage.local.set = real;
  data.mutateAuto((a) => { a.interval = 13; });
  await tick();
  assert.equal(got.length, 2);            // 印がまだ保存できていない
  data.updateMap('apf-marks', 'RJ00000002', { s: 'done', at: 1 });
  data.updateMap('apf-marks', 'RJ00000003', { s: 'done', at: 1 });
  await tick();
  assert.deepEqual(got, ['容量', '容量', null]);
});
