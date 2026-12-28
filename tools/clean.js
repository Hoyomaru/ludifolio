// 手元の作業フォルダを片付ける。リポジトリの中身と個人のデータ（設定・目録・表紙・bookmark-backups など）には触らない。
// （前は PowerShell で書いていた。Node は拡張機能のテストで使うので、新しく入れる物はない）
//
//   1. 手元だけに残ったブランチ（GitHub でマージして消えたもの）を消す
//   2. server/target（Rust の組み立て結果）から、もう使わない物だけを消す。--full なら全部消す
//      （cargo は古い組み立て結果を自分では消さないので、たまっていく。消すのは次の 3 つ：
//        ・依存のクレートのうち、server/Cargo.lock にもうない版の物
//        ・自分のクレート（server/crates）の組み立て結果で、--keep-days の間、作り直していない物
//        ・増分（incremental）で、--keep-days の間、使っていない物
//        今の版の依存は残すので、次の組み立てで作り直すのは、多くても自分のクレートだけ。
//        古い物だけを消す cargo-sweep は、cargo 1.100 の target の並べ方（debug/build/<クレート>/<番号>）を読めず、
//        何も消せなかったので使わない。
//        Rust（cargo xtask）にしないのは、片付けの exe が server/target の中で動き、Windows では動いている exe を消せないから）
//   3. .gitignore で隠れている物のうち、個人のデータと組み立て結果を除いた物を一覧に出す（消さない。要らなければ手で消す）
//
// 使い方（どこからでも。リポジトリの根で動く）：
//   node tools/clean.js              # 片付ける
//   node tools/clean.js --dry-run    # 消さずに、消す物を出すだけ
//   --keep-days 5: 自分のクレートと増分を、最後に作ってから何日残すか（ふだんは 1）
//   --full       : server/target を全部消す（cargo clean。次の組み立てはゼロからで、数分〜十数分かかる）
//   --max-gb 20  : 古い物を消しても server/target がこれを超えていたら --full を勧める（ふだんは 15）
// cargo が動いている間は回さない（組み立ての途中の物を消すと、その組み立てが失敗する）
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
  const opts = { dryRun: false, full: false, maxGB: 15, keepDays: 1, help: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--dry-run') opts.dryRun = true;
    else if (a === '--full') opts.full = true;
    else if (a === '-h' || a === '--help') opts.help = true;
    else if (a === '--max-gb' || a === '--keep-days') {
      const n = Number(argv[++i]);
      if (!Number.isInteger(n) || n <= 0) throw new Error(`${a} には 1 以上の整数を付けてください`);
      opts[a === '--max-gb' ? 'maxGB' : 'keepDays'] = n;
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

/** フォルダの下のファイルで、いちばん新しい更新の時刻（ミリ秒）。ファイルがなければフォルダ自身の時刻 */
function newestTime(dir) {
  let newest = 0;
  for (const e of fs.readdirSync(dir, { withFileTypes: true, recursive: true })) {
    if (e.isFile()) newest = Math.max(newest, fs.statSync(path.join(e.parentPath, e.name)).mtimeMs);
  }
  return newest || fs.statSync(dir).mtimeMs;
}

/** Cargo.lock の文字から、入っているクレートの「名前-版」 */
function lockedCrates(lock) {
  return new Set([...lock.matchAll(/^name = "([^"]+)"\r?\nversion = "([^"]+)"/gm)].map((m) => `${m[1]}-${m[2]}`));
}

/** 依存のクレートの組み立て結果 1 つ（build/<クレート>/<番号>）の元の「名前-版」。.d ファイルのソースの場所から読む。分からなければ null */
function registryCrate(unit) {
  const out = path.join(unit, 'out');
  if (!fs.existsSync(out)) return null;
  for (const name of fs.readdirSync(out)) {
    if (!name.endsWith('.d')) continue;
    const m = /[\\/]registry[\\/]src[\\/][^\\/]+[\\/]([^\\/]+)[\\/]/.exec(fs.readFileSync(path.join(out, name), 'utf8'));
    if (m) return m[1];
  }
  return null;
}

const subDirs = (dir) =>
  fs.existsSync(dir)
    ? fs
        .readdirSync(dir, { withFileTypes: true })
        .filter((e) => e.isDirectory())
        .map((e) => path.join(dir, e.name))
    : [];

/**
 * server/target の中の、もう使わない組み立て結果のフォルダ。
 * own：自分のクレートの名前（Set）、locked：lockedCrates の答え、before：これより前に作った自分のクレートと増分は古い（ミリ秒）。
 * 元のクレートが分からない物は残す
 */
function staleBuilds(target, { own, locked, before }) {
  const stale = [];
  for (const profile of subDirs(target)) {
    for (const crate of subDirs(path.join(profile, 'build'))) {
      const mine = own.has(path.basename(crate));
      for (const unit of subDirs(crate)) {
        if (mine) {
          if (newestTime(unit) < before) stale.push(unit);
        } else {
          const from = registryCrate(unit);
          if (from && !locked.has(from)) stale.push(unit);
        }
      }
    }
    for (const inc of subDirs(path.join(profile, 'incremental'))) if (newestTime(inc) < before) stale.push(inc);
  }
  return stale;
}

/** 組み立て結果のフォルダを消す。途中で止まっても cargo が「できている」と思わないよう、印（fingerprint）から先に消す */
function removeBuild(dir) {
  fs.rmSync(path.join(dir, 'fingerprint'), { recursive: true, force: true });
  fs.rmSync(dir, { recursive: true, force: true });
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
    console.log('node tools/clean.js [--dry-run] [--keep-days <数>] [--full] [--max-gb <数>]（中身は tools/clean.js の頭に）');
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
    let size = sizeOf(target);
    console.log(`大きさ：${formatSize(size)}`);
    if (!opts.full) {
      const server = path.join(root, 'server');
      const own = new Set(
        subDirs(path.join(server, 'crates')).map(
          (d) => /^name = "([^"]+)"/m.exec(fs.readFileSync(path.join(d, 'Cargo.toml'), 'utf8'))[1],
        ),
      );
      const stale = staleBuilds(target, {
        own,
        locked: lockedCrates(fs.readFileSync(path.join(server, 'Cargo.lock'), 'utf8')),
        before: Date.now() - opts.keepDays * 24 * 60 * 60 * 1000,
      });
      let freed = 0;
      let failed = 0;
      for (const dir of stale) {
        const bytes = sizeOf(dir);
        try {
          if (!opts.dryRun) removeBuild(dir);
          freed += bytes;
        } catch {
          failed++;
        }
      }
      console.log(`${opts.dryRun ? '消す' : '消した'}：もう使わない組み立て結果 ${stale.length - failed} 個（${formatSize(freed)}）`);
      if (failed) warn(`${failed} 個は消せませんでした（cargo か exe が動いていないか確かめる）`);
      size -= freed;
    }
    if (opts.full) {
      const args = ['clean', '--manifest-path', path.join('server', 'Cargo.toml')];
      if (opts.dryRun) args.push('--dry-run');
      const r = spawnSync('cargo', args, { cwd: root, stdio: 'inherit' });
      if (r.error) warn('cargo がないので消せません');
      else if (r.status !== 0) warn('cargo clean に失敗しました（組み立ての途中や、exe が動いていないか確かめる）');
    } else if (size > opts.maxGB * GB) {
      console.log(
        styleText('yellow', `残り ${formatSize(size)}。${opts.maxGB} GB を超えています。--full を付けて回すと全部消せます（次の組み立てはゼロから）`),
      );
    } else {
      console.log(`残り ${formatSize(size)}。${opts.maxGB} GB 以下なので、そのままにします`);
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

module.exports = {
  parseArgs,
  goneBranches,
  listedIgnored,
  formatSize,
  lockedCrates,
  registryCrate,
  staleBuilds,
  removeBuild,
  PERSONAL,
};
