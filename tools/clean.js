// 手元の作業フォルダを片付ける。リポジトリの中身と個人のデータ（設定・目録・表紙・bookmark-backups など）には触らない。
// （前は PowerShell で書いていた。Node は拡張機能のテストで使うので、新しく入れる物はない）
//
//   1. 手元だけに残ったブランチ（GitHub でマージして消えたもの）を消す
//   2. server/target（Rust の組み立て結果）の大きさを出す。--max-gb を超えていたら --full を勧める。--full なら全部消す
//      （cargo は古い版の組み立て結果を自分では消さないので、たまっていく。古い物だけを消す cargo-sweep は、
//        cargo 1.100 の target の並べ方（debug/build/<クレート>/<番号>）を読めず、何も消せなかったので使わない。
//        Rust（cargo xtask）にしないのは、片付けの exe が server/target の中で動き、Windows では動いている exe を消せないから）
//   3. .gitignore で隠れている物のうち、個人のデータと組み立て結果を除いた物を一覧に出す（消さない。要らなければ手で消す）
//
// 使い方（どこからでも。リポジトリの根で動く）：
//   node tools/clean.js              # 片付ける
//   node tools/clean.js --dry-run    # 消さずに、消す物を出すだけ
//   --full       : server/target を全部消す（cargo clean。次の組み立てはゼロからで、数分〜十数分かかる）
//   --max-gb 20  : server/target がこれを超えたら --full を勧める（ふだんは 15）
'use strict';
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const { styleText } = require('node:util');

// 個人のデータ・組み立て結果（.gitignore にあり、3 の一覧に出さない物）。根からの / 区切りで、フォルダは / で終わる
const PERSONAL = [
  'data/',
  // 前に根へ直接置いていたときの名前（Ludifolio を起動すると data/ へ移す）
  'owned-gui-settings.json',
  'owned-links.json',
  'owned-library.json',
  'owned-library-notes.json',
  'as-results.json',
  'dlsite-search-cache.json',
  'owned-first-run.done',
  'owned-web.lock',
  'restore-status.json',
  'restore-status.json.cancel',
  'bookmark-backups/',
  'rename-logs/',
  'save-backups/',
  'patch-backups/',
  'covers/',
  'server/target/',
];

const GB = 1024 ** 3;
const MB = 1024 ** 2;

/** 引数を読む。知らない引数はエラー */
function parseArgs(argv) {
  const opts = { dryRun: false, full: false, maxGB: 15, help: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--dry-run') opts.dryRun = true;
    else if (a === '--full') opts.full = true;
    else if (a === '-h' || a === '--help') opts.help = true;
    else if (a === '--max-gb') {
      const n = Number(argv[++i]);
      if (!Number.isInteger(n) || n <= 0) throw new Error('--max-gb には 1 以上の整数を付けてください');
      opts.maxGB = n;
    } else throw new Error(`知らない引数です：${a}（--help で使い方）`);
  }
  return opts;
}

/** git for-each-ref '--format=%(refname:short)%09%(upstream:track)' の出力から、追っていた先が消えたブランチ */
function goneBranches(text) {
  const out = [];
  for (const line of text.split(/\r?\n/)) {
    // ブランチ名にタブは使えないので、タブで区切る
    const parts = line.split('\t');
    if (parts.length === 2 && parts[1] === '[gone]') out.push(parts[0]);
  }
  return out;
}

/** git status --porcelain --ignored -z の出力から、一覧に出す隠れた物（個人のデータ・組み立て結果・起動の exe を除く） */
function listedIgnored(text) {
  return text
    .split('\0')
    .filter((e) => e.startsWith('!! '))
    .map((e) => e.slice(3))
    .filter((p) => !PERSONAL.includes(p))
    // 起動用の exe（Ludifolio.exe）と、起動できなかったときの記録
    .filter((p) => !/^[^/]+\.exe$/.test(p) && !/^owned-web-error(\.\d+)?\.log$/.test(p));
}

/** 大きさを人の読める形に */
function formatSize(bytes) {
  if (bytes >= GB) return `${(bytes / GB).toFixed(1)} GB`;
  if (bytes >= MB) return `${(bytes / MB).toFixed(1)} MB`;
  return `${Math.ceil(bytes / 1024).toLocaleString('en-US')} KB`;
}

/** ファイルかフォルダ（下も全部）の大きさ。読めない物は数えない。リンクはたどらない */
function sizeOf(p) {
  let st;
  try {
    st = fs.lstatSync(p);
  } catch {
    return 0;
  }
  if (!st.isDirectory()) return st.isFile() ? st.size : 0;
  let sum = 0;
  let names = [];
  try {
    names = fs.readdirSync(p);
  } catch {
    return 0;
  }
  for (const n of names) sum += sizeOf(path.join(p, n));
  return sum;
}

/** 日付を yyyy-MM-dd（この PC の時刻）に */
function ymd(d) {
  const z = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${z(d.getMonth() + 1)}-${z(d.getDate())}`;
}

function main(argv) {
  let opts;
  try {
    opts = parseArgs(argv);
  } catch (e) {
    console.error(e.message);
    return 2;
  }
  if (opts.help) {
    console.log('node tools/clean.js [--dry-run] [--full] [--max-gb <数>]（中身は tools/clean.js の頭に）');
    return 0;
  }

  const root = path.resolve(__dirname, '..');
  const git = (args) => spawnSync('git', args, { cwd: root, encoding: 'utf8' });
  const step = (text) => console.log(`\n${styleText('cyan', `== ${text}`)}`);
  const warn = (text) => console.warn(styleText('yellow', `警告：${text}`));
  if (opts.dryRun) console.log(styleText('yellow', '（--dry-run：何も消さず、消す物を出すだけ）'));

  // ---------- 1. ブランチ ----------
  step('手元だけに残ったブランチ');
  if (git(['fetch', '--prune', '--quiet']).status !== 0) warn('git fetch に失敗しました。前に取り込んだ状態で判断します');
  const current = git(['rev-parse', '--abbrev-ref', 'HEAD']).stdout.trim();
  const gone = goneBranches(git(['for-each-ref', '--format=%(refname:short)%09%(upstream:track)', 'refs/heads']).stdout);
  if (gone.length === 0) console.log('ありません');
  for (const name of gone) {
    if (name === current) {
      warn(`${name} は今いるブランチなので消しません（main に移ってから、もう一度回す）`);
    } else if (opts.dryRun) {
      console.log(`消す：${name}`);
    } else {
      const r = git(['branch', '-D', name]);
      if (r.status === 0) console.log(r.stdout.trim());
      else warn(`${name} を消せませんでした`);
    }
  }

  // ---------- 2. 組み立て結果 ----------
  step('server/target（Rust の組み立て結果）');
  const target = path.join(root, 'server', 'target');
  if (!fs.existsSync(target)) {
    console.log('ありません');
  } else {
    const size = sizeOf(target);
    console.log(`大きさ：${formatSize(size)}`);
    if (opts.full) {
      const args = ['clean', '--manifest-path', path.join('server', 'Cargo.toml')];
      if (opts.dryRun) args.push('--dry-run');
      const r = spawnSync('cargo', args, { cwd: root, stdio: 'inherit' });
      if (r.error) warn('cargo がないので消せません');
      else if (r.status !== 0) warn('cargo clean に失敗しました（組み立ての途中や、exe が動いていないか確かめる）');
    } else if (size > opts.maxGB * GB) {
      console.log(
        styleText('yellow', `${opts.maxGB} GB を超えています。--full を付けて回すと全部消せます（次の組み立てはゼロから）`),
      );
    } else {
      console.log(`${opts.maxGB} GB 以下なので、そのままにします`);
    }
  }

  // ---------- 3. 隠れている物の一覧 ----------
  step('.gitignore で隠れている物（個人のデータと組み立て結果を除く。消さない）');
  const listed = listedIgnored(git(['status', '--porcelain', '--ignored', '-z']).stdout);
  for (const p of listed) {
    const full = path.join(root, p);
    let when = '';
    try {
      when = ymd(fs.statSync(full).mtime);
    } catch {
      when = '----------';
    }
    console.log(`${when}  ${formatSize(sizeOf(full)).padStart(10)}  ${p}`);
  }
  console.log(listed.length === 0 ? 'ありません' : '（使っていなければ手で消す。ごみ箱に送ると戻せる）');
  return 0;
}

if (require.main === module) process.exitCode = main(process.argv.slice(2));

module.exports = { parseArgs, goneBranches, listedIgnored, formatSize, PERSONAL };
