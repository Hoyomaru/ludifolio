// 手元の片付け（tools/clean.js）の、git の出力を読む・大きさを出す部分のテスト。
// 実行: node --test "tests/*.test.js"（拡張機能のテストは extension/tests の Vitest）
// ブランチ名・パスはすべて作り物です。
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const clean = require('../tools/clean.js');

test('引数：ふだんの値と、それぞれの引数', () => {
  assert.deepEqual(clean.parseArgs([]), { dryRun: false, full: false, maxGB: 15, keepDays: 1, help: false });
  assert.deepEqual(clean.parseArgs(['--dry-run', '--full', '--max-gb', '20', '--keep-days', '5']), {
    dryRun: true,
    full: true,
    maxGB: 20,
    keepDays: 5,
    help: false,
  });
});

test('引数：知らない引数と、おかしな --max-gb はエラー', () => {
  assert.throws(() => clean.parseArgs(['-DryRun']), /知らない引数/);
  assert.throws(() => clean.parseArgs(['--max-gb']), /--max-gb/);
  assert.throws(() => clean.parseArgs(['--max-gb', '0']), /--max-gb/);
  assert.throws(() => clean.parseArgs(['--max-gb', '1.5']), /--max-gb/);
  assert.throws(() => clean.parseArgs(['--keep-days', '0']), /--keep-days/);
});

test('ブランチ：追っていた先が消えた物だけを拾う', () => {
  const text = [
    'main\t',
    'feat/merged\t[gone]',
    'feat/ahead\t[ahead 1]',
    'local-only\t',
    '架空/ブランチ\t[gone]',
    '',
  ].join('\n');
  assert.deepEqual(clean.goneBranches(text), ['feat/merged', '架空/ブランチ']);
  assert.deepEqual(clean.goneBranches('main\t\r\nold\t[gone]\r\n'), ['old']);
});

test('隠れている物：個人のデータ・組み立て結果・起動の exe と記録は出さない', () => {
  const entries = [
    '?? new.txt',
    '!! data/',
    '!! server/target/',
    '!! bookmark-backups/',
    '!! Ludifolio.exe',
    '!! owned-web-error.log',
    '!! owned-web-error.3.log',
    '!! scratch/',
    '!! メモ 架空.txt',
    '!! server/crates/gui/old.exe',
  ];
  assert.deepEqual(clean.listedIgnored(`${entries.join('\0')}\0`), [
    'scratch/',
    'メモ 架空.txt',
    'server/crates/gui/old.exe',
  ]);
  assert.deepEqual(clean.listedIgnored(''), []);
});

test('Cargo.lock：名前と版を読む（CRLF でも）', () => {
  const lock = '[[package]]\nname = "gpui"\nversion = "0.3.0"\n\n[[package]]\r\nname = "jiff"\r\nversion = "1.1.1"\r\n';
  assert.deepEqual([...clean.lockedCrates(lock)], ['gpui-0.3.0', 'jiff-1.1.1']);
});

test('組み立て結果：もう使わない物だけを選んで消す', () => {
  const target = fs.mkdtempSync(path.join(os.tmpdir(), 'ludifolio-clean-'));
  const now = Date.now();
  const day = 24 * 60 * 60 * 1000;
  // 作り物の組み立て結果を 1 つ置く（src：.d に書くソースの場所、age：何日前に作ったか）
  const put = (rel, { src, age = 0 }) => {
    const dir = path.join(target, rel);
    for (const [name, text] of [
      ['fingerprint/lib.json', '{}'],
      ['out/lib.d', `lib.rmeta: ${src}\n`],
    ]) {
      const f = path.join(dir, name);
      fs.mkdirSync(path.dirname(f), { recursive: true });
      fs.writeFileSync(f, text);
      const t = new Date(now - age * day);
      fs.utimesSync(f, t, t);
    }
  };
  const registry = (name) => `C:\\cargo\\registry\\src\\index.crates.io-0\\${name}\\src\\lib.rs`;
  try {
    // 依存：今の版は古くても残す。Cargo.lock にない版は新しくても消す。元が分からない物は残す
    put('debug/build/jiff/aaaa', { src: registry('jiff-1.1.1'), age: 90 });
    put('debug/build/jiff/bbbb', { src: registry('jiff-0.9.0') });
    put('debug/build/jiff/cccc', { src: 'build.rs', age: 90 });
    // 自分のクレートと増分：日数で決める
    put('debug/build/ludifolio-core/dddd', { src: 'crates/core/src/lib.rs', age: 1 });
    put('debug/build/ludifolio-core/eeee', { src: 'crates/core/src/lib.rs', age: 3 });
    put('debug/incremental/ludifolio_core-1', { src: '', age: 1 });
    put('debug/incremental/ludifolio_core-2', { src: '', age: 3 });
    put('release/build/jiff/ffff', { src: registry('jiff-0.9.0').replaceAll('\\', '/') });
    const opts = { own: new Set(['ludifolio-core']), locked: new Set(['jiff-1.1.1']), before: now - 2 * day };
    const stale = clean.staleBuilds(target, opts);
    assert.deepEqual(
      stale.map((p) => path.relative(target, p).replaceAll('\\', '/')),
      ['debug/build/jiff/bbbb', 'debug/build/ludifolio-core/eeee', 'debug/incremental/ludifolio_core-2', 'release/build/jiff/ffff'],
    );
    for (const dir of stale) clean.removeBuild(dir);
    assert.ok(!fs.existsSync(stale[0]));
    assert.ok(fs.existsSync(path.join(target, 'debug/build/jiff/aaaa/out/lib.d')));
    assert.deepEqual(clean.staleBuilds(target, opts), []);
  } finally {
    fs.rmSync(target, { recursive: true, force: true });
  }
});

test('大きさ：GB・MB・KB', () => {
  assert.equal(clean.formatSize(0), '0 KB');
  assert.equal(clean.formatSize(1), '1 KB');
  assert.equal(clean.formatSize(1536 * 1024), '1.5 MB');
  assert.equal(clean.formatSize(16 * 1024 ** 3), '16.0 GB');
  assert.equal(clean.formatSize(900 * 1024 * 1024 + 5), '900.0 MB');
});
