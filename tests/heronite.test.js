// Heronite の拡張機能（heronite/main.js）のテスト。Heronite の代わりに、頼まれたことを覚えるだけの作り物を渡す。
// 一覧と記録の見本は tests/heronite/（形がずれたら、Rust のテストも落ちる）。
// 作品名・番号・パスはすべて作り物です。
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { pathToFileURL } = require('node:url');

const root = path.join(__dirname, '..');
const load = () => import(pathToFileURL(path.join(root, 'heronite/main.js')).href);
const sample = () => JSON.parse(fs.readFileSync(path.join(root, 'tests/heronite/sample.json'), 'utf8'));
const playedSample = () => JSON.parse(fs.readFileSync(path.join(root, 'tests/heronite/played.json'), 'utf8'));

/** 作り物の Heronite。files は「選んだフォルダからの場所 → 中身」 */
function fake(files, store = { handle: 'h1' }, library = []) {
  const calls = [];
  const answers = {
    'storage.get': ({ key }) => structuredClone(store[key] ?? null),
    'storage.set': ({ key, value }) => {
      store[key] = structuredClone(value);
    },
    'files.readJson': ({ rel }) => {
      if (!(rel in files)) throw new Error(`there is no file ${rel}`);
      return structuredClone(files[rel]);
    },
    'files.pick': () => ({ handle: 'h2' }),
    'store.sync': ({ games }) => ({ added: games.length, updated: 0 }),
    'store.appName': ({ storeGameId }) => `ext-${storeGameId}`,
    // Heronite の作品。library に入れた分だけある
    'games.query': ({ limit, offset }) => structuredClone(library.slice(offset, offset + limit)),
    'games.statuses': () => [
      { id: 'beaten', name: 'クリア' },
      { id: 'on-hold', name: '中断' },
      { id: 'mine', name: 'クリア/全部' },
    ],
    'files.writeText': ({ rel, content }) => {
      files[rel] = JSON.parse(content);
    },
  };
  const ctx = {
    call: async (name, args) => {
      calls.push([name, args]);
      return answers[name]?.(args);
    },
  };
  const of = (name) => calls.filter(([n]) => n === name).map(([, a]) => a);
  return { ctx, store, files, library, answers, of, clear: () => calls.splice(0) };
}

test('並べる：exe・遊んだ時間・作品名を外へ探しに行かせない住所', async () => {
  const { sync } = await load();
  const h = fake({ 'heronite.json': sample(), 'playnite-played.json': playedSample() });
  assert.deepEqual(await sync(h.ctx), { games: 1, added: 1, changed: 1 });
  // フォルダのない作品（番号のない庭）は送らない
  assert.deepEqual(h.of('store.sync')[0].games, [
    {
      storeGameId: 'RJ01000060',
      title: '架空の館',
      installed: true,
      installPath: 'C:\\ゲーム\\RJ01000060 架空の館 v1.0',
      // 2 つあるときは、設定用（Config.exe）を避ける
      launch: { kind: 'exec', path: 'C:\\ゲーム\\RJ01000060 架空の館 v1.0\\Game.exe' },
      platform: 'windows',
      coverUrl: 'https://ludifolio.invalid/RJ01000060.jpg',
      playtimeMins: 90,
      lastPlayed: new Date('2026-12-01T21:05:00').toISOString(),
    },
  ]);
  const [change] = h.of('games.applyBatch')[0].changes;
  assert.equal(change.gameKey, 'sideload_ext-RJ01000060');
  assert.deepEqual(change.addCategories, ['新しい版あり', '翻訳あり']);
  assert.deepEqual(change.metadata, {
    description: '架空の館を歩く話。\n<鍵> は 3 つ & 扉は 1 つ',
    releaseDate: '2026-12-01',
    series: '架空の館シリーズ',
    developers: ['架空サークル'],
    genres: ['探索', 'パズル'],
    features: ['ロールプレイング'],
    criticScore: 90,
    websites: ['https://example.com/RJ01000060'],
  });
  const [art] = h.of('games.setArt')[0].games;
  assert.deepEqual(art.coverWide, { handle: 'h1', rel: 'covers/RJ01000060.jpg' });
  assert.deepEqual(art.hero, { handle: 'h1', rel: 'covers/RJ01000060_bg.jpg' });
});

test('2 回目：変わったところだけ送る（Heronite で直した欄を戻さない）', async () => {
  const { sync } = await load();
  const h = fake({ 'heronite.json': sample() });
  await sync(h.ctx);
  h.clear();
  await sync(h.ctx);
  assert.equal(h.of('games.applyBatch').length + h.of('games.setArt').length, 0);

  // 版を入れ替えて、フォルダ名と印が変わり、表紙を取り直し、説明は取れなくなった
  const g = h.files['heronite.json'].games[0];
  Object.assign(g, { path: 'C:\\ゲーム\\RJ01000060 架空の館 v1.1', update: false, coverAt: '2026-12-02', intro: '', genres: ['探索'] });
  h.clear();
  await sync(h.ctx);
  assert.equal(h.of('store.sync')[0].games[0].installPath, 'C:\\ゲーム\\RJ01000060 架空の館 v1.1');
  assert.deepEqual(h.of('games.applyBatch')[0].changes, [
    { gameKey: 'sideload_ext-RJ01000060', metadata: { genres: ['探索'] }, removeCategories: ['新しい版あり'] },
  ]);
  const [art] = h.of('games.setArt')[0].games;
  assert.deepEqual(Object.keys(art), ['key', 'cover', 'coverWide', 'coverSquare']);
});

test('なくなった作品は、外すよう頼まない（遊んだ時間が残る）', async () => {
  const { sync } = await load();
  const h = fake({ 'heronite.json': sample() });
  await sync(h.ctx);
  h.files['heronite.json'].games = [];
  await sync(h.ctx);
  assert.equal(h.of('store.removeOwned').length, 0);
});

test('足したばかりの作品は、読み直されるまで待つ。途中で落ちても、送れた分は送り直さない', async () => {
  const { sync } = await load();
  const doc = sample();
  doc.games = Array.from({ length: 60 }, (_, i) => ({ ...doc.games[0], id: `RJ0200${i}` }));
  const h = fake({ 'heronite.json': doc });
  let asked = 0;
  h.answers['games.applyBatch'] = () => {
    asked++;
    if (asked === 1) throw new Error('no game sideload_ext-x in the library');
    if (asked === 3) throw new Error('stopped');
  };
  await assert.rejects(sync(h.ctx), /stopped/);
  h.clear();
  await sync(h.ctx);
  assert.deepEqual(h.of('games.applyBatch').map((a) => a.changes.length), [10]);
});

test('選ぶ：Ludifolio のフォルダでも data でもよい。だめなときは、わけを出す', async () => {
  const { onCommand, onEvent } = await load();
  const said = async (files, store, command = 'choose') => {
    const h = fake(files, store);
    await onCommand({ command }, h.ctx);
    return h.of('ui.notify')[0].message;
  };
  assert.match(await said({ 'data/heronite.json': sample() }), /1 作品に合わせました/);
  assert.match(await said({}), /heronite\.json がありません/);
  assert.match(await said({ 'heronite.json': { format: 2, games: [] } }), /Ludifolio のほうが新しい/);
  assert.match(await said({ 'heronite.json': sample() }, {}, 'sync'), /フォルダを選んでください/);

  // 頼まれずに動いたときは、知らせを出さない。表紙の場所は data からに直す
  const h = fake({});
  await onEvent({ name: 'startup' }, h.ctx);
  assert.deepEqual([h.of('ui.notify').length, h.of('log.warn').length], [0, 1]);
  const d = fake({ 'data/heronite.json': sample() });
  await onEvent({ name: 'uri' }, d.ctx);
  assert.equal(d.of('games.setArt')[0].games[0].cover.rel, 'data/covers/RJ01000060.jpg');
});

test('年齢区分は、Heronite が受ける形にする。空の欄は送らない', async () => {
  const { metadataOf } = await load();
  const g = { ...sample().games[1], age: '18禁' };
  assert.deepEqual(metadataOf(g), { ageRatings: [{ system: 'steam', rating: '18' }] });
});

test('id とお店の名前は変えない（もう並んでいる作品が、この拡張機能のものでなくなる）', () => {
  const toml = fs.readFileSync(path.join(root, 'heronite/extension.toml'), 'utf8');
  assert.match(toml, /^id = "ludifolio"$/m);
  assert.match(toml, /^store = "ludifolio"$/m);
  // Ludifolio が知らせる住所も、同じ id を呼ぶ
  assert.match(fs.readFileSync(path.join(root, 'server/crates/app/src/heronite/tell.rs'), 'utf8'), /"heronite:\/\/ext\/ludifolio\//);
});

test('Heronite の記録を Ludifolio に渡す：見本と同じ形・変わったときだけ・上書きしない', async () => {
  const { sync, onEvent } = await load();
  const house = { key: 'sideload_ext-RJ01000060', status: 'mine', playtimeMins: 90, lastPlayed: new Date('2026-12-01T21:05:00').toISOString() };
  const garden = { key: `sideload_ext-${sample().games[1].id}`, status: 'played' };
  const h = fake({ 'data/heronite.json': sample() }, undefined, [{ key: 'steam_1', status: 'beaten', playtimeMins: 5 }, garden, house]);
  await sync(h.ctx);
  const [first] = h.of('files.writeText');
  assert.match(first.rel, /^data\/heronite-played\/\d{13}\.json$/);
  assert.equal(first.overwrite, undefined);
  assert.deepEqual(JSON.parse(first.content), playedSample());

  // 変わっていなければ書かない。遊び終わった知らせが来たら書く。関係のない知らせでは何もしない
  await sync(h.ctx);
  assert.equal(h.of('files.writeText').length, 1);
  house.playtimeMins = 120;
  h.clear();
  await onEvent({ name: 'games.changed', payload: { changed: ['rating'] } }, h.ctx);
  assert.equal(h.of('games.query').length, 0);
  await onEvent({ name: 'games.changed', payload: { changed: ['playtime'] } }, h.ctx);
  assert.equal(JSON.parse(h.of('files.writeText')[0].content).games[0].seconds, 7200);
});

test('Playnite のプレイ状況を引き継ぐ：1 回だけ・Heronite で付けてあればそのまま・同じ名前がなければ名前だけ渡す', async () => {
  const { sync } = await load();
  const doc = sample();
  const [g] = doc.games;
  doc.games = ['RJ01', 'RJ02', 'RJ03'].map((id) => ({ ...g, id }));
  const before = { format: 1, games: [{ id: 'RJ01', status: 'On Hold' }, { id: 'RJ02', status: 'Beaten' }, { id: 'RJ03', status: '積み' }] };
  const library = ['RJ01', 'RJ02', 'RJ03'].map((id) => ({ key: `sideload_ext-${id}`, status: id === 'RJ02' ? 'mine' : undefined }));
  const h = fake({ 'heronite.json': doc, 'playnite-played.json': before }, undefined, library);
  // 付けた状態は、2 回あとに読んだときから出る（Heronite が一覧を読み直すまで）
  let reads = 0;
  h.answers['games.applyBatch'] = ({ changes }) => {
    if (changes.some((x) => x.status)) reads = -2;
  };
  const query = h.answers['games.query'];
  h.answers['games.query'] = (a) => {
    if (reads < 0 && ++reads === 0) library[0].status = 'on-hold';
    return query(a);
  };
  const statusChanges = () => h.of('games.applyBatch').flatMap((a) => a.changes).filter((c) => c.status);
  const written = () => JSON.parse(h.of('files.writeText').at(-1).content).games.map((x) => x.status);
  await sync(h.ctx);
  assert.deepEqual(statusChanges(), [{ gameKey: 'sideload_ext-RJ01', status: 'on-hold' }]);
  assert.equal(h.of('files.writeText').length, 1);
  assert.equal(written()[0], '中断');
  assert.equal(written()[1], 'クリア/全部');
  assert.equal(written()[2], '積み');

  // Heronite で「まだ」に戻したら、もう付け直さない
  library[0].status = 'not-played';
  h.clear();
  await sync(h.ctx);
  assert.deepEqual(statusChanges(), []);
  assert.equal(written()[0], '');
});

test('読むだけの許可のままなら、選び直すように知らせる', async () => {
  const { onCommand } = await load();
  const h = fake({ 'heronite.json': sample() }, undefined, [{ key: 'sideload_ext-RJ01000060' }]);
  h.answers['files.mkdir'] = () => {
    throw new Error('mkdir requires read-write access on this handle');
  };
  await onCommand({ command: 'sync' }, h.ctx);
  assert.match(h.of('ui.notify')[0].message, /もう一度選んで/);
});
