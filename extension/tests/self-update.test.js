// 拡張機能が古いとき、自分を読み込み直してページを開き直す処理（extension/lib/self-update.ts と entrypoints/background.ts）のテスト。
// 実行: extension フォルダで npm test（Vitest）
// chrome.* は WXT の作り物（fakeBrowser）、fetch は作り物。作品コード・port・合言葉はすべて架空のものです。
import assert from 'node:assert/strict';
import { afterEach, beforeEach, test, vi } from 'vitest';
import { fakeBrowser } from 'wxt/testing/fake-browser';
import background from '../entrypoints/background';
import { SEARCHING_QUESTION } from '../lib/self-update';

const URL_OPENED = 'https://www.anime-sharing.com/search/#apf-owned=RJ00000001~1.0&apf-return=18999.abc&gpt-ext=2.2.0';
const TAB = { id: 5, windowId: 1, index: 3, active: true };
const AS = { id: fakeBrowser.runtime.id, url: 'https://www.anime-sharing.com/search/', tab: TAB };

let onDisk, reloads, created, removed, answers;
beforeEach(() => {
  fakeBrowser.reset();
  onDisk = '2.2.0'; reloads = 0; created = []; removed = [];
  answers = {};   // タブの番号 → 検索の途中か（書いていないタブでは、この拡張機能が動いていない）
  vi.useFakeTimers({ toFake: ['setTimeout'] });
  vi.stubGlobal('fetch', async () => ({ json: async () => ({ version: onDisk }) }));
  fakeBrowser.runtime.getManifest = () => ({ version: '2.1.0' });
  fakeBrowser.runtime.getURL = (p) => `chrome-extension://x${p}`;
  fakeBrowser.runtime.reload = () => { reloads++; };
  fakeBrowser.tabs.query = async () => [TAB, { id: 6 }, { id: 7 }];
  fakeBrowser.tabs.sendMessage = async (id, m) => {
    assert.equal(m.type, SEARCHING_QUESTION);
    if (!(id in answers)) throw new Error('Receiving end does not exist.');
    return answers[id];
  };
  fakeBrowser.tabs.create = async (o) => { if (o.windowId === 404) throw new Error('No window'); created.push(o); };
  fakeBrowser.tabs.remove = async (id) => { removed.push(id); };
  background.main();
});
afterEach(() => { vi.useRealTimers(); });

const ask = async (extra = {}, sender = AS) => {
  const r = await new Promise((res) => { fakeBrowser.runtime.onMessage.trigger({ type: 'self-update', want: '2.2.0', url: URL_OPENED, ...extra }, sender, res); });
  vi.advanceTimersByTime(1000);
  return r;
};
const record = async () => (await fakeBrowser.storage.local.get('self-update'))['self-update'];

test('self-update: 読み込み直し、更新のあとで同じ場所に 1 回だけ開き直して、前のタブを閉じる', async () => {
  assert.deepEqual(await ask(), { reloading: true });
  assert.equal(reloads, 1);
  await fakeBrowser.runtime.onInstalled.trigger({ reason: 'update' });
  await vi.waitFor(() => assert.deepEqual(removed, [5]));
  assert.deepEqual(created, [{ url: URL_OPENED, windowId: 1, index: 3, active: true }]);
  assert.deepEqual(await record(), { to: '2.2.0' });   // リストと合言葉は残さない
  await fakeBrowser.runtime.onInstalled.trigger({ reason: 'update' });
  await new Promise((r) => setImmediate(r));
  assert.equal(created.length, 1);
});

test('self-update: 同じ版へは 1 回だけ試す（読み込み直しても変わらなかったら、手で押してもらう）', async () => {
  await ask();
  assert.deepEqual(await ask(), { reloading: false });
  assert.equal(reloads, 1);
});

test('self-update: 読み込んでいるフォルダが別の版なら、読み込み直さない', async () => {
  onDisk = '2.1.0';
  assert.deepEqual(await ask(), { reloading: false });
  onDisk = undefined;
  assert.deepEqual(await ask(), { reloading: false });
  assert.deepEqual(await ask({ want: '2.1.0' }), { reloading: false });
  assert.equal(reloads, 0);
});

test('self-update: ほかのタブで自動検索の途中なら断り、終わっていれば読み込み直す', async () => {
  answers = { 6: false, 7: true };
  assert.deepEqual(await ask(), { reloading: false, searching: true });
  assert.equal(await record(), undefined);
  answers = { 6: false, 7: false };
  assert.deepEqual(await ask(), { reloading: true });
});

test('self-update: 頼めるのは AS と DLsite のページだけ。ほかのサイトのページは開き直さない', async () => {
  assert.deepEqual(await ask({}, { ...AS, url: 'https://example.com/' }), { reloading: false });
  assert.deepEqual(await ask({}, { ...AS, id: 'other' }), { reloading: false });
  assert.deepEqual(await ask({ url: 'https://example.com/#x' }), { reloading: false });
  assert.deepEqual(await ask({}, { id: AS.id, url: AS.url }), { reloading: false });
  assert.equal(reloads, 0);
});

test('self-update: 前のウィンドウが無ければ、今のウィンドウに開き直す', async () => {
  await ask({}, { ...AS, tab: { ...TAB, windowId: 404 } });
  await fakeBrowser.runtime.onInstalled.trigger({ reason: 'update' });
  await vi.waitFor(() => assert.deepEqual(created, [{ url: URL_OPENED }]));
});
