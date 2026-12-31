// Heronite の「リスト」（index.json）を作る。Release の ZIP で Ludifolio.heronite-ext の隣に入れておくと、
// Heronite がこのリストを読み、拡張機能の新しい版を知らせる（使い方は docs/heronite.md）。
//   node tools/heronite-list.js <Ludifolio.heronite-ext> <書き出す index.json>
// 形は Heronite の `heronite.exe ext list <書き出すフォルダ> heronite --name Ludifolio` が作る物と同じ。
'use strict';
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const TOML = path.join(__dirname, '..', 'heronite', 'extension.toml');

// 入れる前に Heronite が見せる、許可の説明。Heronite が許可から決める文なので、自分では作らずに写しておく。
// 許可（extension.toml の [permissions.*]）を変えたら、上のコマンドで作り直した permissionsDigest と riskSummary に差し替える
const PERMISSIONS_DIGEST = '483ebcd9c1f6ab71515ecbc16aa4042765ee95eecdd24c57a8769904d0cf59bd';
const RISK_SUMMARY = {
  level: 'high',
  items: [
    { level: 'high', title: 'Reads, changes and moves things in a folder you choose' },
    { level: 'high', title: 'Adds the games of Ludifolio to your library' },
    { level: 'medium', title: 'Reads when you played (your activity history)' },
    { level: 'medium', title: "Changes games' statuses" },
    { level: 'medium', title: "Changes games' categories" },
    { level: 'medium', title: "Changes games' details (titles, descriptions, genres)" },
    { level: 'medium', title: 'Gives games covers, backgrounds and logos' },
    { level: 'low', title: "Reads your library's games (titles, platforms, statuses)" },
    { level: 'low', title: 'Reads how long you played each game' },
    { level: 'low', title: 'Runs in the background every 15 minutes' },
  ],
};

const sha256 = (data) => crypto.createHash('sha256').update(data).digest('hex');

/** extension.toml で使っている書き方だけを読む（1 行に 1 つの「名前 = 値」と、[見出し]）。読めない許可の行があれば止める */
function readToml(text) {
  const doc = {};
  let table = doc;
  for (const line of text.split(/\r?\n/)) {
    const head = line.match(/^\[([\w.-]+)\]\s*$/);
    if (head) {
      table = doc;
      for (const name of head[1].split('.')) {
        table[name] ??= {};
        table = table[name];
      }
      continue;
    }
    const pair = line.match(/^([\w-]+) = (.+)$/);
    if (!pair) continue;
    // 値は、文字列の外の「名前 =」を「"名前":」にすれば JSON と同じ
    const json = pair[2].replace(/"(?:[^"\\]|\\.)*"|([\w-]+)\s*=/g, (all, name) => (name ? `"${name}":` : all));
    try {
      table[pair[1]] = JSON.parse(json);
    } catch {
      // 何行にもわたる値（[contributes] の commands）は、リストには要らない
      table[pair[1]] = undefined;
    }
  }
  return doc;
}

/** 名前の順にそろえた JSON（Heronite が許可の照合に使う形） */
function canonical(value) {
  if (Array.isArray(value)) return `[${value.map(canonical).join(',')}]`;
  if (value && typeof value === 'object') {
    const keys = Object.keys(value).sort();
    return `{${keys.map((k) => `${JSON.stringify(k)}:${canonical(value[k])}`).join(',')}}`;
  }
  if (value === undefined) throw new Error('extension.toml の許可に、読めない書き方があります（1 つの値は 1 行に書く）');
  return JSON.stringify(value);
}

/** リストの中身。pkg は Ludifolio.heronite-ext のバイト列 */
function buildIndex(toml, pkg) {
  const m = readToml(toml);
  const digest = sha256(canonical(m.permissions));
  if (digest !== PERMISSIONS_DIGEST) {
    throw new Error(`拡張機能の許可が変わっています（${digest}）。tools/heronite-list.js の PERMISSIONS_DIGEST と RISK_SUMMARY を作り直してください`);
  }
  return {
    type: 'extensions',
    version: 1,
    name: 'Ludifolio',
    extensions: [
      {
        id: m.id,
        name: m.name,
        version: m.version,
        api: m.api,
        author: m.author,
        description: m.description,
        os: [],
        hosts: [],
        permissionsDigest: digest,
        riskSummary: RISK_SUMMARY,
        // PC の中のリストでは、Heronite は隣の Ludifolio.heronite-ext を読み、url は使わない（https の形でないと断られる）
        package: { url: 'https://local.invalid/ludifolio.heronite-ext', sha256: sha256(pkg), size: pkg.length },
        license: m.license,
        homepage: m.homepage,
      },
    ],
  };
}

if (require.main === module) {
  const [pkg, out] = process.argv.slice(2);
  if (!pkg || !out) {
    console.error('使い方: node tools/heronite-list.js <Ludifolio.heronite-ext> <書き出す index.json>');
    process.exit(2);
  }
  const index = buildIndex(fs.readFileSync(TOML, 'utf8'), fs.readFileSync(pkg));
  fs.writeFileSync(out, `${JSON.stringify(index, null, 2)}\n`);
}

module.exports = { buildIndex };
