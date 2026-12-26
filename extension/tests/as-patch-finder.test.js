// AS Patch Finder の「解析」部分（extension/lib/apf/parse.ts。画面を触らない処理）のテスト。
// 実行: extension フォルダで npm test（Vitest）
// タイトルはすべて架空のものです。
import assert from 'node:assert/strict';
import { test } from 'vitest';
import * as apf from '../lib/apf/parse';

const T = (title, extra = {}) => Object.assign({ title, url: 'https://example.invalid/' + encodeURIComponent(title), hasCode: true, posted: 0, kind: 'thread' }, extra);
const info = (title, posted = 0) => {
  const pv = apf.parseVersion(title);
  const dates = apf.parseDates(title);
  if (pv.dateVer && !dates.includes(pv.dateVer)) dates.push(pv.dateVer), dates.sort();
  return { title, version: pv.version, dateVer: pv.dateVer, lastDate: dates[dates.length - 1] || null, posted };
};

test('バージョンの読み取り', () => {
  const cases = [
    ['Game v1.08a English', '1.08a', null],
    ['Game Ver1.10 + DLC v2.0', '1.10', null],
    ['Game Version 1.2.3', '1.2.3', null],
    ['Game v10.2.3', '10.2.3', null],          // 日付と取り違えない
    ['Game Ver11.5.2', '11.5.2', null],
    ['Game v1.0→v1.2 patch', '1.2', null],      // 範囲は後ろ側
    ['Game v1.10-1.20', '1.20', null],
    ['Game v1.0 to 1.2', '1.2', null],
    ['Game v1.2-1', '1.2.1', null],            // 後ろが小さければ枝番
    ['Game v1_02', '1.02', null],
    ['Game [r102652]', '102652', null],
    ['Game v2', '2', null],
    ['Game Ver26.11.08', null, '2026-11-08'],
    ['Game (Ver0.23.9.26) + patch.1', null, '2023-09-26'],   // 「0.」付きの日付版
    ['Game v0.23.11.13', null, '2023-11-13'],
    ['Game v0.2.3.4', '0.2.3.4', null],                     // 年が2桁でなければ普通のバージョン
    ['Game v0.99.1.2', '0.99.1.2', null],                   // 年としてありえなければ普通のバージョン
    ['Game v26-11-08', null, '2026-11-08'],
    ['Game Ver2026.11.08', null, '2026-11-08'],
    ['Game v261108', null, '2026-11-08'],
    ['Game English', null, null],
  ];
  for (const [title, version, dateVer] of cases) {
    assert.deepEqual(apf.parseVersion(title), { version, dateVer }, title);
  }
});

test('バージョンの読み取り：範囲に見えて範囲でないもの・表記ゆれ', () => {
  const cases = [
    ['Game v1.02 - 2023.11.13', '1.02', null],     // 後ろは日付（範囲ではない）
    ['Game v1.02 - 2023-11-13', '1.02', null],
    ['Game v1.0-20231113', '1.0', null],
    ['Game v2.0 to 12 people', '2.0', null],       // to の後ろの数だけ（. も v もない）は範囲ではない
    ['Game Ver1.0→Ver1.2', '1.2', null],           // 後ろ側の Ver
    ['Game v1.0 -> ver1.2', '1.2', null],
    ['Game v.1.02 English', '1.02', null],
    ['Game Ｖｅｒ１．０２', '1.02', null],           // 全角
    ['Game ver1.02_eng', '1.02', null],
    ['Game v1.0 to v1.2', '1.2', null],
  ];
  for (const [title, version, dateVer] of cases) {
    assert.deepEqual(apf.parseVersion(title), { version, dateVer }, title);
  }
});

test('作品コード：後ろに _eng や版が続いても読む。長いコードの頭だけは読まない', () => {
  assert.equal(apf.parseCode('RJ01234567_eng v1.0'), 'RJ01234567');
  assert.equal(apf.parseCode('RJ01234567v1.0'), 'RJ01234567');
  assert.equal(apf.parseCode('[RJ012345] Game'), 'RJ012345');
  assert.equal(apf.parseCode('RJ0123456789 Game'), null);
});

test('検索結果の行に作品コードがあるか（6 桁のコードを 8 桁のコードの頭に当てない）', () => {
  assert.ok(apf.hasCodeIn('[RJ012345] Game v1.0', 'RJ012345'));
  assert.ok(apf.hasCodeIn('/threads/rj012345-game.123/', 'RJ012345'));
  assert.ok(apf.hasCodeIn('RJ01234567_eng', 'RJ01234567'));
  assert.ok(!apf.hasCodeIn('[RJ01234567] Game', 'RJ012345'));
  assert.ok(!apf.hasCodeIn('/threads/rj01234567-game.123/', 'RJ012345'));
  assert.ok(!apf.hasCodeIn('XRJ012345', 'RJ012345'));
  assert.ok(!apf.hasCodeIn('Game', ''));
});

test('パッチ・翻訳の判定は語で見る（Patchouli・Dispatch はパッチではない）', () => {
  for (const t of ['Game English Patch', 'Game patched v1.0', 'Game Patch1.02', 'Game MTL', 'Game [Eng]', 'Game 翻訳', 'Game translated']) assert.ok(apf.PATCH_RE.test(t), t);
  for (const t of ['Patchouli no Daibouken', 'Touhou Dispatch', 'Engine Room', 'Smtl Game']) assert.ok(!apf.PATCH_RE.test(t), t);
});

test('タイトル内の日付', () => {
  assert.deepEqual(apf.parseDates('Game (2023.02.14)'), ['2023-02-14']);
  assert.deepEqual(apf.parseDates('Game (23.02.14)'), ['2023-02-14']);
  assert.deepEqual(apf.parseDates('Game (230214)'), ['2023-02-14']);
  assert.deepEqual(apf.parseDates('Game [220702] [2023-01-05]'), ['2022-07-02', '2023-01-05']);
  assert.deepEqual(apf.parseDates('Game (991399)'), []);   // ありえない日付は拾わない
});

test('バージョン番号の比べ方', () => {
  assert.ok(apf.cmpVersion('1.10', '1.9') > 0);
  assert.ok(apf.cmpVersion('1.0a', '1.0') > 0);
  assert.equal(apf.cmpVersion('1.2', '1.2.0'), 0);
  // 0 で始まるところは小数のように比べる（1.02 は 1.1・1.2 より古い）。向きを変えても、並べても同じ
  const order = ['1.0', '1.01', '1.02', '1.09', '1.1', '1.2', '1.9', '1.10', '1.12', '2.0'];
  for (let i = 0; i < order.length; i++) {
    for (let j = i + 1; j < order.length; j++) {
      assert.ok(apf.cmpVersion(order[i], order[j]) < 0, `${order[i]} < ${order[j]}`);
      assert.ok(apf.cmpVersion(order[j], order[i]) > 0, `${order[j]} > ${order[i]}`);
    }
  }
});

test('最新の判定は並び順で変わらない', () => {
  const items = [info('X v1.2', 100), info('X english', 200), info('X v1.0', 300), info('X (2024.01.01)', 400), info('X Ver24.05.01', 50)];
  const orders = new Set();
  for (let i = 0; i < 200; i++) {
    const s = [...items].sort(() => Math.random() - 0.5).sort((a, b) => apf.newer(b, a));
    orders.add(s.map(x => x.title).join(' > '));
  }
  assert.equal(orders.size, 1);
  assert.equal([...orders][0], 'X v1.2 > X v1.0 > X Ver24.05.01 > X (2024.01.01) > X english');
});

test('1位と2位を分けた基準', () => {
  assert.equal(apf.decidedBy(info('X v1.2'), info('X v1.0')), 'バージョン');
  assert.equal(apf.decidedBy(info('X v1.0'), info('X')), '版の表記の有無');
  assert.equal(apf.decidedBy(info('X', 2), info('X', 1)), '投稿日');
});

test('自動検索：パッチ/翻訳を優先して最新を決める', () => {
  const rk = apf.rankThreads([
    T('RJ01 Game v1.5', { posted: 500 }),
    T('RJ01 Game v1.2 English patch', { posted: 100 }),
    T('RJ01 Game v1.3 English patch', { posted: 50 }),
    T('Other mention v9', { hasCode: false, posted: 900 }),
  ]);
  assert.equal(rk.latest.title, 'RJ01 Game v1.3 English patch');
  assert.equal(rk.patchOnly, true);
  assert.equal(rk.basis, 'バージョン');
  assert.equal(rk.list[0], rk.latest);
  assert.equal(rk.list[rk.list.length - 1].title, 'Other mention v9');
});

test('自動検索：コードありが無ければ作品名で見つかったものから選ぶ', () => {
  const rk = apf.rankThreads([
    T('Unrelated v3', { hasCode: false }),
    T('ゲーム v1.1', { hasCode: false, byTitle: true }),
    T('ゲーム v1.0', { hasCode: false, byTitle: true }),
  ]);
  assert.equal(rk.latest.title, 'ゲーム v1.1');
  assert.equal(rk.byTitle, true);
  assert.equal(apf.rankThreads([T('Unrelated', { hasCode: false })]).latest, null);
});

test('前回との違い（新着・最新の更新）', () => {
  const prev = { threads: [T('RJ01 Game v1.0 English patch')] };
  assert.equal(apf.diffResults(null, prev.threads), null);                   // 初めての検索
  assert.equal(apf.diffResults({ threads: [], error: 'x' }, prev.threads), null); // 前回エラー
  assert.equal(apf.diffResults(prev, prev.threads), null);                   // 変化なし

  const d = apf.diffResults(prev, [...prev.threads, T('RJ01 Game v1.1 English patch')]);
  assert.deepEqual(d, { newCount: 1, latestChanged: true, from: 'v1.0', to: 'v1.1' });

  const d2 = apf.diffResults(prev, [...prev.threads, T('RJ01 Game save data', { posted: 1 })]);
  assert.deepEqual(d2, { newCount: 1, latestChanged: false, from: 'v1.0', to: 'v1.0' });

  // 同じスレッドのタイトルが書き換わってバージョンが上がった
  const d3 = apf.diffResults(prev, [T('RJ01 Game v1.2 English patch', { url: prev.threads[0].url })]);
  assert.deepEqual(d3, { newCount: 0, latestChanged: true, from: 'v1.0', to: 'v1.2' });
});

test('まだ消していない印は、検索し直しても残る', () => {
  const old = { newCount: 1, latestChanged: true, from: 'v1.0', to: 'v1.1' };
  assert.deepEqual(apf.mergeChanges(old, null), old);                 // 今回は変化なし → 前の印のまま
  assert.equal(apf.mergeChanges(null, null), null);
  const now = { newCount: 2, latestChanged: true, from: 'v1.1', to: 'v1.2' };
  assert.deepEqual(apf.mergeChanges(old, now), { newCount: 3, latestChanged: true, from: 'v1.0', to: 'v1.2' });
  const onlyNew = { newCount: 1, latestChanged: false, from: 'v1.0', to: 'v1.0' };
  assert.deepEqual(apf.mergeChanges(onlyNew, now), { newCount: 3, latestChanged: true, from: 'v1.1', to: 'v1.2' });
});

test('途中で切れたタイトルのコード', () => {
  assert.ok(apf.cutCode('Some long title [RJ012345...', 'RJ01234567'));
  assert.ok(apf.cutCode('Some long title [RJ012345…', 'RJ01234567'));
  assert.ok(!apf.cutCode('Some long title [RJ01...', 'RJ01234567'));   // RJ01 だけでは決めない
  assert.ok(!apf.cutCode('Some long title [RJ012399...', 'RJ01234567'));
});

test('今のリストにない作品の結果', () => {
  const results = { RJ01000001: {}, RJ01000002: {}, RJ01000003: {} };
  const titles = { RJ01000002: 'b', RJ01000004: 'd' };
  assert.deepEqual(apf.orphanCodes(results, ['RJ01000002', 'RJ01000003'], titles).sort(), ['RJ01000001', 'RJ01000004']);
  assert.deepEqual(apf.orphanCodes(results, Object.keys(results)), []);
});

test('作品名検索のキーワード', () => {
  assert.equal(apf.titleKeyword('【10%OFF】ふしぎな森の冒険 ～はじまりの章～ [架空サークル] | DLsite'), 'ふしぎな森の冒険');
  assert.equal(apf.titleKeyword('Ｆｕｌｌ　Ｗｉｄｔｈ　Ｔｉｔｌｅ'), 'Full Width Title');
  assert.equal(apf.titleKeyword('とてもとても長い作品名のテストですよほんとうに長い 副題もある'), 'とてもとても長い作品名のテストですよほんとうに長い');
  assert.equal(apf.titleKeyword('【セール】'), '');
});

test('作品名検索の当たり判定', () => {
  assert.ok(apf.titleMatches('[RJ00000000] ふしぎな森の冒険 v1.0 English', 'ふしぎな森の冒険'));
  assert.ok(apf.titleMatches('Full-Width Title v2', 'Full Width Title'));
  assert.ok(!apf.titleMatches('まったく別の作品', 'ふしぎな森の冒険'));
});

test('作品コードはタイトル・URL・切れたタイトルから決める', () => {
  assert.equal(apf.codeOf('[RJ01234567] Game v1.0'), 'RJ01234567');
  assert.equal(apf.codeOf('Game v1.0 English', '/threads/rj01234567-game-v1-0-english.123/'), 'RJ01234567');
  assert.equal(apf.codeOf('Some long title [RJ012345...', '/threads/some-long-title.123/', ['RJ01234567']), 'RJ01234567');
  assert.equal(apf.codeOf('Some long title [RJ01...', '/threads/some-long-title.123/', ['RJ01234567']), null);
  assert.equal(apf.codeOf('Game v1.0 English', '/threads/game-v1-0-english.123/'), null);
});

test('リクエストスレッドの見分け', () => {
  assert.ok(apf.isRequest('[REQUEST][RJ01234567]ふしぎな森の冒険'));
  assert.ok(apf.isRequest('Request: Some Game'));
  assert.ok(apf.isRequest('ふしぎな森の冒険', 'Hentai Games Request'));
  assert.ok(!apf.isRequest('[RJ01234567] ふしぎな森の冒険 v1.0', 'Hentai Games'));
});

test('作品グループの最新は、リクエストと本文だけで当たったものを候補にしない', () => {
  const R = (title, extra = {}) => Object.assign(info(title), extra);
  const code = R('[RJ01234567] Game v1.0');
  const weak = R('Game v2.0 English', { weak: true });
  const req = R('[REQUEST][RJ01234567] Game v3.0', { isRequest: true });
  const o = apf.orderGroup([weak, req, code]);
  assert.equal(o.latest, code);
  assert.deepEqual(o.list, [code, req, weak]);
  // コードありが無ければ、本文だけで当たったものから選ぶ
  assert.equal(apf.orderGroup([weak, req]).latest, weak);
  // リクエストしかなければ最新なし
  assert.equal(apf.orderGroup([req]).latest, null);
});

test('DLsite の更新情報の読み取り', () => {
  const revs = apf.parseRevisions([
    { release_date: '2026年09月23日', info: '・バージョンを1.0.0から1.0.1へ更新' },
    { release_date: '2026年10月03日', info: '・Ver1.0.3に更新\r\n・不具合修正' },
    { release_date: '2026年09月26日', info: '・Ｖｅｒ 1.0.2に更新' },   // 全角でも読む
    { release_date: '2026年08月01日', info: '・誤字修正' },
  ]);
  assert.deepEqual(revs, [
    { date: '2026-10-03', version: '1.0.3' },
    { date: '2026-09-26', version: '1.0.2' },
    { date: '2026-09-23', version: '1.0.1' },
    { date: '2026-08-01', version: null },
  ]);
});

test('DLsite の更新情報のうち、値段だけの更新は版の日として数えない', () => {
  const r = (day, types) => ({ release_date: `2026年10月${day}日`, info: '', ...(types ? { content_update_type: types } : {}) });
  const revs = apf.parseRevisions([r('09', ['価格改定']), r('08', ['価格改定', '不具合修正']), r('07', ['その他']), r('06', []), r('05')]);
  assert.deepEqual(revs.map(x => x.date), ['2026-10-08', '2026-10-07', '2026-10-06', '2026-10-05']);
});

test('バージョン番号と日付版を DLsite の更新情報で比べる', () => {
  const ts = s => Date.parse(s + 'T12:00:00') / 1000;
  const revs = [
    { date: '2026-10-03', version: '1.0.3' },
    { date: '2026-09-26', version: null },
    { date: '2026-09-01', version: null },
  ];
  // 番号が更新情報にあればその日、なければ投稿日までに出た一番新しい更新の日
  assert.equal(apf.revDateOf(info('Game v1.0.3'), revs), '2026-10-03');
  assert.equal(apf.revDateOf(info('Game v1.0.2', ts('2026-09-28')), revs), '2026-09-26');
  assert.equal(apf.revDateOf(info('Game Ver26.09.26'), revs), '2026-09-26');
  assert.equal(apf.revDateOf(info('Game v1.0.2', ts('2026-09-28')), []), null);
  assert.equal(apf.revDateOf(info('Game v1.0.0', ts('2026-08-20')), revs), '0000-00-00');   // 最初の更新より前は発売時の版   // 更新情報がなければ使わない

  const T2 = (title, posted) => T(title, { posted: ts(posted) });
  const threads = [T2('RJ01 Game v1.0.2', '2026-09-28'), T2('RJ01 Game Ver26.10.03', '2026-10-04')];
  // 更新情報がなければ今までどおりバージョン番号が勝つ
  assert.equal(apf.rankThreads(threads).latest.title, 'RJ01 Game v1.0.2');
  assert.ok(apf.rankThreads(threads).mixed);
  // 更新情報があれば、新しい日付版が勝つ
  const rk = apf.rankThreads(threads, revs);
  assert.equal(rk.latest.title, 'RJ01 Game Ver26.10.03');
  assert.equal(rk.basis, 'DLsite更新情報');
  // 番号が更新情報と一致する新しい版なら、古い日付版に勝つ
  const rk2 = apf.rankThreads([T2('RJ01 Game v1.0.3', '2026-10-05'), T2('RJ01 Game Ver26.09.26', '2026-09-27')], revs);
  assert.equal(rk2.latest.title, 'RJ01 Game v1.0.3');
});

test('確認済み・見送りの印', () => {
  assert.equal(apf.markActive(null, {}), null);
  assert.equal(apf.markActive({ s: 'done', at: 100 }, { threads: [] }), 'done');
  // 確認済みのあとに新着・更新が付いたら外れる。前から付いていた印（at なし・古い at）では外れない
  assert.equal(apf.markActive({ s: 'done', at: 100 }, { changes: { newCount: 1, at: 200 } }), null);
  assert.equal(apf.markActive({ s: 'done', at: 100 }, { changes: { newCount: 1, at: 50 } }), 'done');
  assert.equal(apf.markActive({ s: 'done', at: 100 }, { changes: { newCount: 1 } }), 'done');
  // 見送りは外れない
  assert.equal(apf.markActive({ s: 'skip', at: 100 }, { changes: { newCount: 1, at: 200 } }), 'skip');
  // 新着の印の時刻は、新しい方を残す
  assert.equal(apf.mergeChanges({ newCount: 1, latestChanged: false, from: '', to: 'v1', at: 5 },
    { newCount: 1, latestChanged: false, from: '', to: 'v1', at: 9 }).at, 9);
});

test('手元の版と最新の比べ方', () => {
  assert.deepEqual(apf.parseLocalVersion('1.02'), { version: '1.02', dateVer: null });
  assert.deepEqual(apf.parseLocalVersion('v1.02'), { version: '1.02', dateVer: null });
  assert.deepEqual(apf.parseLocalVersion('23.11.13'), { version: null, dateVer: '2023-11-13' });
  assert.deepEqual(apf.parseLocalVersion('2023-11-13'), { version: null, dateVer: '2023-11-13' });
  assert.equal(apf.parseLocalVersion(''), null);
  assert.equal(apf.parseLocalVersion('最新'), null);

  const L = t => apf.rankThreads([T(t)]).latest;
  assert.equal(apf.compareLocal('1.0', L('RJ01 Game v1.2')), 'newer');
  assert.equal(apf.compareLocal('v1.2', L('RJ01 Game v1.2')), 'same');
  assert.equal(apf.compareLocal('1.3', L('RJ01 Game v1.2')), 'older');
  assert.equal(apf.compareLocal('2023-11-13', L('RJ01 Game Ver23.12.01')), 'newer');
  assert.equal(apf.compareLocal('1.0', L('RJ01 Game English')), 'unknown');      // 最新に版の表記がない
  assert.equal(apf.compareLocal('', L('RJ01 Game v1.2')), 'unknown');
  // バージョン番号と日付版は、DLsite の更新情報で日がわかれば比べる
  const revs = [{ date: '2026-10-03', version: '1.0.3' }, { date: '2026-09-26', version: '1.0.2' }];
  const lt = apf.rankThreads([T('RJ01 Game Ver26.10.03')], revs).latest;
  assert.equal(apf.compareLocal('1.0.2', lt, revs), 'newer');
  assert.equal(apf.compareLocal('1.0.3', lt, revs), 'same');
  assert.equal(apf.compareLocal('1.0.2', apf.rankThreads([T('RJ01 Game Ver26.10.03')]).latest), 'unknown');
});

test('比べるために DLsite の更新情報がほしい作品', () => {
  const need = (titles, local, revs = null, code = 'RJ01234567', owned = false) => apf.needsRevisions(code, apf.rankThreads(titles.map(t => T(t)), revs), local, revs, owned);
  // 手元の版と最新の版の種類が違う（どちら向きでも）
  assert.ok(need(['Game Ver26.10.03'], '1.0.2'));
  assert.ok(need(['Game v1.0.3'], '2026-10-03'));
  // 今ある更新情報で比べられるなら、要らない
  const revs = [{ date: '2026-10-03', version: '1.0.3' }, { date: '2026-09-26', version: '1.0.2' }];
  assert.ok(!need(['Game Ver26.10.03'], '1.0.2', revs));
  // 種類が同じ・手元の版がわからない・最新に版の表記がない・見つからない
  assert.ok(!need(['Game v1.2'], '1.0'));
  assert.ok(!need(['Game Ver26.10.03'], ''));
  assert.ok(!need(['Game English'], '1.0'));
  assert.ok(!need([], '1.0'));
  // スレッドに両方が混ざっていれば、手元の版がなくても
  assert.ok(need(['Game v1.0', 'Game Ver26.10.03'], ''));
  // DLsite の作品だけ
  assert.ok(!need(['Game Ver26.10.03'], '1.0.2', null, 'Steam 1234560'));

  // 持っている作品は、最新に版が書いていないか、手元の版がわからないものも（最新が日付版なら、その日付で比べられる）
  const owned = (titles, local, code) => need(titles, local, null, code, true);
  assert.ok(owned(['Game English'], ''));
  assert.ok(owned(['Game English'], '1.0'));
  assert.ok(owned(['Game v1.2'], ''));
  assert.ok(!owned(['Game v1.2'], '1.0'));
  assert.ok(!owned(['Game Ver26.10.03'], ''));
  assert.ok(owned(['Game Ver26.10.03'], '1.0'));
  assert.ok(!owned([], ''));
  assert.ok(!owned(['Game English'], '', 'Steam 1234560'));
});

test('Ludifolio から渡される持っている作品のリスト', () => {
  assert.deepEqual(apf.parseOwnedList('RJ01234567~1.02, rj07654321 ,RJ01234567,BAD,VJ012345~23.11.13'), {
    codes: ['RJ01234567', 'RJ07654321', 'VJ012345'],
    versions: { RJ01234567: '1.02', VJ012345: '23.11.13' },
    titles: {},
  });
  assert.deepEqual(apf.parseOwnedList(''), { codes: [], versions: {}, titles: {} });
});

test('お店の番号の作品は、番号・版・作品名を読む', () => {
  const name = encodeURIComponent('架空の空, 上') + '~' + encodeURIComponent('はじまり');
  assert.deepEqual(apf.parseOwnedList(`Steam%201234560~1.02~${name},FANZA%20d_123456~~%E6%9E%B6%E7%A9%BA,BOOTH%2042,Steam%201234560~9`), {
    codes: ['Steam 1234560', 'FANZA d_123456', 'BOOTH 42'],
    versions: { 'Steam 1234560': '1.02' },
    titles: { 'Steam 1234560': '架空の空, 上~はじまり', 'FANZA d_123456': '架空' },
  });
  // お店でないもの・壊れたものは読まない
  assert.deepEqual(apf.parseOwnedList('Other%201~1~x,Steam%20,Steam,%E0%A4%A').codes, []);
  assert.ok(apf.isStoreCode('DiGiket ITM0123456') && !apf.isStoreCode('RJ01234567') && !apf.isStoreCode('steam 1'));
});

test('お店の番号の作品は、作品名で見つけたスレッドから最新を決める', () => {
  const t = (title, posted) => ({ url: 'https://x/' + posted, title, kind: 'thread', forum: '', posted, hasCode: false, byTitle: true });
  const rk = apf.rankThreads([t('架空の空 v1.02', 1), t('架空の空 v1.10', 2)]);
  assert.equal(rk.latest.version, '1.10');
  assert.ok(rk.byTitle);
  assert.equal(apf.compareLocal('1.02', rk.latest), 'newer');
  assert.equal(apf.hasCodeIn('Steam 1234560 架空の空', 'Steam 1234560'), false);
});

test('apf-return を分ける', () => {
  const t = 'a'.repeat(64);
  assert.deepEqual(apf.splitReturn(`RJ01234567~1.02,RJ07654321&apf-return=8731.${t}`), { list: 'RJ01234567~1.02,RJ07654321', ret: { port: 8731, token: t } });
  assert.deepEqual(apf.splitReturn('RJ01234567'), { list: 'RJ01234567', ret: null });
  assert.equal(apf.splitReturn(`RJ01&apf-return=80.${t}`).ret, null);
  assert.equal(apf.splitReturn(`RJ01&apf-return=70000.${t}`).ret, null);
  assert.equal(apf.splitReturn('RJ01&apf-return=8731.xyz').ret, null);
  assert.equal(apf.splitReturn(`RJ01&apf-return=8731.${'a'.repeat(31)}`).ret, null);
});

test('URL に入りきらないリストは、残りの数を読み、数の合う答えだけ使う', () => {
  assert.deepEqual(apf.splitRest('RJ01234567~1.02,RJ07654321,rest-2'), { list: 'RJ01234567~1.02,RJ07654321', rest: 2 });
  assert.deepEqual(apf.splitRest('RJ01234567~1.02'), { list: 'RJ01234567~1.02', rest: 0 });
  assert.deepEqual(apf.splitRest(''), { list: '', rest: 0 });
  // 残りを知らない前の版でも、作品とは読まない
  assert.deepEqual(apf.parseOwnedList('RJ01234567~1.02,rest-2'), { codes: ['RJ01234567'], versions: { RJ01234567: '1.02' }, titles: {} });
  const ok = JSON.stringify({ ok: true, rest: ['RJ01000001~1%2C2', 'RJ01000002'] });
  assert.deepEqual(apf.parseRest(ok, 2), ['RJ01000001~1%2C2', 'RJ01000002']);
  assert.equal(apf.parseRest(ok, 3), null);
  for (const bad of ['', '{', 'null', '{"ok":true}', '{"rest":[1,2]}']) assert.equal(apf.parseRest(bad, 2), null);
});

test('リンクのリストに置き換えると外れる作品（あるときだけ確認を出す）', () => {
  assert.deepEqual(apf.droppedCodes(['RJ01000001', 'RJ01000002', 'RJ01000003'], ['RJ01000002', 'RJ09000009']), ['RJ01000001', 'RJ01000003']);
  assert.deepEqual(apf.droppedCodes(['RJ01000001'], ['RJ01000001', 'RJ01000002']), []);   // 足すだけなら聞かない
  assert.deepEqual(apf.droppedCodes([], ['RJ01000001']), []);                             // 空のリストなら聞かない
  assert.deepEqual(apf.droppedCodes(undefined, ['RJ01000001']), []);
});

test('parseOwnedList は apf-return を作品と読まない', () => {
  assert.deepEqual(apf.parseOwnedList(apf.splitReturn(`RJ01234567&apf-return=8731.${'a'.repeat(64)}`).list).codes, ['RJ01234567']);
});

test('Ludifolio へ送る中身', () => {
  assert.deepEqual(apf.returnPayload(['作品コード'], [['RJ01234567']], true, 'wish'), { list: 'wish', head: ['作品コード'], rows: [['RJ01234567']], done: true });
  assert.equal(apf.returnPayload([], [], 0, 'owned').done, false);
});

test('結果の送り先は、リストごとに覚えて 24 時間だけ使う', () => {
  const to = (token, at = 1000) => ({ port: 8731, token, at });
  const a = { list: 'wish' };
  // 前の版の保存（returnTo だけ）は「持っている」の送り先。「気になる」の結果は送らない
  a.returnTo = to('owned');
  assert.equal(apf.returnTarget(a, 1000), null);
  // 「気になる」を開いても、「持っている」の送り先は残る
  apf.setReturnTarget(a, 'wish', to('wish'));
  assert.equal(apf.returnTarget(a, 1000).token, 'wish');
  a.list = 'owned';
  assert.equal(apf.returnTarget(a, 1000).token, 'owned');
  assert.equal(apf.returnTarget(a, 1000 + apf.RETURN_TTL_MS).token, 'owned');
  assert.equal(apf.returnTarget(a, 1001 + apf.RETURN_TTL_MS), null);
  // 全部が検索済みなら、「開始」を待たずに送ってよい（送り先があって、リストが空でないとき）
  assert.equal(apf.canFinishNow({ ...a, queue: ['RJ00000001'] }, 0, 1000), true);
  assert.equal(apf.canFinishNow({ ...a, queue: ['RJ00000001'] }, 1, 1000), false);
  assert.equal(apf.canFinishNow({ ...a, queue: [] }, 0, 1000), false);
  assert.equal(apf.canFinishNow({ ...a, queue: ['RJ00000001'] }, 0, 1001 + apf.RETURN_TTL_MS), false);
  apf.setReturnTarget(a, 'owned', null);
  assert.equal(apf.returnTarget(a, 1000), null);
  assert.equal(a.returnWish.token, 'wish');
});

test('Ludifolio に届かなかったことは、ほかの知らせのあとにも残す', () => {
  assert.equal(apf.returnNote(false), '');
  assert.match(apf.returnNote(true), /Ludifolio に届きませんでした/);
  assert.match(apf.returnNote(false, true), /Ludifolio に断られました/);
  assert.match(apf.returnNote(true, true), /断られました/);
  assert.match(apf.returnNote(true), /AS で更新を調べる/);
  assert.match(apf.returnNote(true, false, 'wish'), /持っていない作品を AS で検索/);
  assert.match(apf.returnNote(false, true, 'wish'), /持っていない作品を AS で検索/);
});

test('検索がエラーになっても、前に見つけたスレッドと新着の印を残し、前回成功した時刻を覚える', () => {
  const ok = { at: 1000, threads: [T('RJ01 Game v1.0')], changes: { newCount: 1, latestChanged: false, from: '', to: 'v1.0' } };
  const e1 = apf.errorResult(ok, 'HTTP 500', 2000);
  assert.equal(e1.error, 'HTTP 500');
  assert.equal(e1.at, 2000);
  assert.equal(e1.okAt, 1000);
  assert.deepEqual(e1.threads, ok.threads);
  assert.deepEqual(e1.changes, ok.changes);
  // 2 回続けてエラーでも、前回成功した分を持ち続ける
  const e2 = apf.errorResult(e1, 'timeout', 3000);
  assert.equal(e2.okAt, 1000);
  assert.deepEqual(e2.threads, ok.threads);
  // 前に成功したことがなければ、空のまま
  const e3 = apf.errorResult(null, 'HTTP 500', 2000);
  assert.deepEqual(e3.threads, []);
  assert.equal(e3.okAt, undefined);
  // 作品名での検索語も残す
  assert.equal(apf.errorResult({ at: 1, threads: [], keyword: 'げーむ' }, 'x', 2).keyword, 'げーむ');
});

test('エラーのあとに検索できたら、前回成功したときと比べて新着を出す', () => {
  const ok = { at: 1000, threads: [T('RJ01 Game v1.0')] };
  const err = apf.errorResult(ok, 'HTTP 500', 2000);
  const d = apf.diffResults(err, [...ok.threads, T('RJ01 Game v1.1')]);
  assert.equal(d.newCount, 1);
  assert.equal(d.latestChanged, true);
  // 前の形（エラーでスレッドを捨てていた）は、比べられないので null
  assert.equal(apf.diffResults({ at: 1, threads: [], error: 'x' }, ok.threads), null);
});

test('Ludifolio からのリストは、分けてから版を 1 つずつ戻す（版の中の , で分かれない。壊れた %xx でも止まらない）', () => {
  const t = 'a'.repeat(64);
  const sp = apf.splitReturn(`RJ01234567~1%2C2,RJ07654321~v%201.0,RJ01111111~%E0%A4%A&apf-return=8731.${t}`);
  assert.deepEqual(sp.ret, { port: 8731, token: t });
  assert.deepEqual(apf.parseOwnedList(sp.list), {
    codes: ['RJ01234567', 'RJ07654321', 'RJ01111111'],
    versions: { RJ01234567: '1,2', RJ07654321: 'v 1.0', RJ01111111: '%E0%A4%A' },
    titles: {},
  });
});

// 検索のページの見分け（DOM の代わりに、querySelector だけを持つ作り物で試す）
const fakeDoc = ({ forum = true, list = false, rows = false, message = false } = {}) => ({
  documentElement: { id: forum ? 'XF' : '', hasAttribute: () => false },
  querySelector: sel => {
    if (sel === 'ol.block-body > li.block-row') return rows ? {} : null;
    if (sel === 'ol.block-body') return list || rows ? {} : null;
    if (sel === '.blockMessage') return message ? {} : null;
    return null;
  },
});

test('検索のページの見分け：結果の枠があれば results', () => {
  assert.equal(apf.searchPageKind(fakeDoc({ rows: true })), 'results');
  assert.equal(apf.searchPageKind(fakeDoc({ list: true })), 'results');
});

test('検索のページの見分け：AS のページで知らせだけなら empty（見つからなかった）', () => {
  assert.equal(apf.searchPageKind(fakeDoc({ message: true })), 'empty');
});

test('検索のページの見分け：AS の形でないページ・枠も知らせもないページは unknown（結果なしとして保存しない）', () => {
  assert.equal(apf.searchPageKind(fakeDoc({ forum: false, message: true })), 'unknown');  // 確認画面など
  assert.equal(apf.searchPageKind(fakeDoc({ forum: true })), 'unknown');                  // 形が変わった
});

test('Retry-After の秒数の読み取り', () => {
  assert.equal(apf.retryAfterSec('120'), 120);
  assert.equal(apf.retryAfterSec(' 7 '), 7);
  assert.equal(apf.retryAfterSec('0'), 0);
  assert.equal(apf.retryAfterSec(null), null);
  assert.equal(apf.retryAfterSec(''), null);
  assert.equal(apf.retryAfterSec('Wed, 21 Oct 2026 07:28:00 GMT'), null);
  assert.equal(apf.retryAfterSec('-5'), null);
});

test('「多すぎる」のあとに待つ時間は、回数で長くなり、30 分で止まる', () => {
  assert.equal(apf.floodWaitMs(10, 1), 15000);
  assert.equal(apf.floodWaitMs(10, 2), 30000);
  assert.equal(apf.floodWaitMs(300, 4), 1220000);
  assert.equal(apf.floodWaitMs(3600, 1), apf.FLOOD_MAX_WAIT_MS);
  assert.equal(apf.floodWaitMs(undefined, 0), 5000);
});
