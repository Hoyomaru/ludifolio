// Ludifolio のライブラリ（data\playnite.json）を読んで、Heronite の作品を合わせる。
// 形を決めているのは server/crates/core/src/playnite.rs。Playnite のプラグインと同じファイルを読み、何も書かない。
// Heronite の API は https://github.com/RafaelGoulartB/Heronite の docs/extension/extensions.md

/** 読める形の番号。これより大きければ、この拡張機能のほうが古い */
const KNOWN_FORMAT = 1;
const LIST = 'playnite.json';
const PLAYED = 'playnite-played.json';
/** 1 回に送る作品の数。知らせ（uri など）の処理は 3 秒が目安なので、途中で切られても続きから送れるように分ける */
const CHUNK = 50;

/** この拡張機能が付け外しする分類。ほかの分類には触らない */
const CATEGORIES = [
  ['新しい版あり', (g) => g.update],
  ['新しい版かも', (g) => g.maybeUpdate],
  ['翻訳あり', (g) => g.translated],
];

/** 年齢区分。Heronite は決まった審査の形しか受けないので、年齢の数だけの Steam の形にする */
const AGES = { 'R-15': '15', '18禁': '18' };

/** 起動する exe。Ludifolio で選んであれば 1 つだけ来る。選んでいなければ、設定用らしいものを避けた最初のもの（Heronite は 1 作品に 1 つ） */
export function chooseExe(exes) {
  return exes.find((x) => !/conf|setting|setup|設定/i.test(x)) ?? exes[0];
}

/** Heronite に並べる作品（store.sync の 1 件）。played は Playnite の記録（なければ undefined） */
export function entryOf(g, played) {
  const entry = {
    storeGameId: g.id,
    title: g.title,
    installed: true,
    installPath: g.path,
    launch: { kind: 'exec', path: `${g.path.replace(/\\+$/, '')}\\${chooseExe(g.exes)}` },
    platform: 'windows',
    // 表紙が空だと、Heronite は作品名を外のサイトに送って探す（設定では止められない）。
    // 本物の表紙は games.setArt で渡すので、どこにもつながらない住所（.invalid）を入れておく
    coverUrl: `https://ludifolio.invalid/${encodeURIComponent(g.id)}.jpg`,
  };
  const mins = Math.floor((played?.seconds ?? 0) / 60);
  if (mins > 0) entry.playtimeMins = mins;
  // Playnite の記録は、この PC の時刻（2026-12-01T21:05:00）
  const last = played?.last ? new Date(played.last) : null;
  if (last && !Number.isNaN(last.getTime())) entry.lastPlayed = last.toISOString();
  return entry;
}

/** 作品の情報（games.applyBatch の metadata）。空の欄は入れない（自分で書いたものを消さない） */
export function metadataOf(g) {
  const all = {
    description: g.intro,
    releaseDate: g.released,
    series: g.series,
    developers: g.maker ? [g.maker] : [],
    genres: g.genres,
    features: g.kind ? [g.kind] : [],
    criticScore: g.score,
    websites: (g.links ?? []).map((l) => l.url),
    ageRatings: AGES[g.age] ? [{ system: 'steam', rating: AGES[g.age] }] : [],
  };
  return Object.fromEntries(Object.entries(all).filter(([, v]) => (Array.isArray(v) ? v.length > 0 : v)));
}

/** 変わったかを見るための短い印（FNV-1a）。中身をそのまま控えると大きくなるため */
export function mark(value) {
  let h = 0x811c9dc5;
  for (const c of JSON.stringify(value)) h = Math.imul(h ^ c.codePointAt(0), 0x01000193) >>> 0;
  return h.toString(36);
}

/**
 * 前に送ったとき（seen）から変わったところだけ。変わっていなければ null。
 * Heronite で手で直した欄は、Ludifolio のほうが変わらないかぎり、そのまま残る
 */
export function diffOf(g, seen = {}) {
  const next = {};
  const metadata = {};
  for (const [k, v] of Object.entries(metadataOf(g))) {
    next[k] = mark(v);
    if (seen[k] !== next[k]) metadata[k] = v;
  }
  const now = CATEGORIES.filter(([, on]) => on(g)).map(([name]) => name);
  const before = seen.tags ?? [];
  const add = now.filter((x) => !before.includes(x));
  const remove = before.filter((x) => !now.includes(x));
  next.tags = now;
  const art = {};
  if (g.cover) {
    next.cover = mark([g.cover, g.coverAt]);
    if (seen.cover !== next.cover) art.cover = g.cover;
  }
  if (g.background) {
    next.background = mark(g.background);
    if (seen.background !== next.background) art.hero = g.background;
  }
  const change = {};
  if (Object.keys(metadata).length) change.metadata = metadata;
  if (add.length) change.addCategories = add;
  if (remove.length) change.removeCategories = remove;
  if (!Object.keys(change).length && !Object.keys(art).length) return null;
  // 空になった欄の印は残す（また同じ中身が来ても、送り直さない）
  return { change, art, seen: { ...seen, ...next } };
}

/** 利用者に見せる失敗 */
class Problem extends Error {}

async function readList(ctx, handle) {
  // 選んだのが Ludifolio のフォルダでも、その中の data でもよい
  for (const dir of ['', 'data/']) {
    let doc;
    try {
      doc = await ctx.call('files.readJson', { handle, rel: dir + LIST });
    } catch {
      continue;
    }
    if (!(doc?.format >= 1) || !Array.isArray(doc.games)) throw new Problem('playnite.json の形がちがいます。Ludifolio を一度開くと、作り直します');
    if (doc.format > KNOWN_FORMAT) throw new Problem('Ludifolio のほうが新しいので読めません。新しい ZIP の heronite の中の Ludifolio.heronite-ext を入れ直してください');
    return { dir, games: doc.games.filter((g) => g?.id && g.path) };
  }
  throw new Problem('選んだフォルダに playnite.json がありません。Ludifolio のフォルダを選び、Ludifolio の「作品を集める」を押してください');
}

/** Playnite の記録（作品の鍵 → 記録）。Playnite を使っていなければ空 */
async function readPlayed(ctx, handle, dir) {
  try {
    const doc = await ctx.call('files.readJson', { handle, rel: dir + PLAYED });
    return new Map(doc.format === 1 ? doc.games.map((g) => [g.id.toLowerCase(), g]) : []);
  } catch {
    return new Map();
  }
}

/** 足したばかりの作品は、Heronite が一覧を読み直すまで「in the library」で断られるので、少し待ってやり直す */
async function whenLoaded(run) {
  for (let i = 0; ; i++) {
    try {
      return await run();
    } catch (e) {
      if (i >= 20 || !String(e).includes('in the library')) throw e;
      await new Promise((r) => setTimeout(r, 250));
    }
  }
}

/** 合わせる。戻り値は { games, added, changed }。フォルダをまだ選んでいなければ null */
export async function sync(ctx) {
  const handle = await ctx.call('storage.get', { key: 'handle' });
  if (!handle) return null;
  const { dir, games: all } = await readList(ctx, handle);
  const played = await readPlayed(ctx, handle, dir);

  // 送らなかった作品は、Heronite にそのまま残る（exe がなくなっていれば「未インストール」になり、遊んだ時間も消えない）
  const games = all.filter((g) => g.installed && g.exes?.length);
  const report = await ctx.call('store.sync', { games: games.map((g) => entryOf(g, played.get(g.id.toLowerCase()))) });

  const seen = (await ctx.call('storage.get', { key: 'seen' })) ?? {};
  const changes = games.map((g) => ({ g, d: diffOf(g, seen[g.id]) })).filter((x) => x.d);
  for (let i = 0; i < changes.length; i += CHUNK) {
    const part = [];
    for (const { g, d } of changes.slice(i, i + CHUNK)) {
      part.push({ id: g.id, d, key: `sideload_${await ctx.call('store.appName', { storeGameId: g.id })}` });
    }
    await send(ctx, part, handle, dir);
    for (const p of part) seen[p.id] = p.d.seen;
    await ctx.call('storage.set', { key: 'seen', value: seen });
  }
  return { games: games.length, added: report.added, changed: changes.length };
}

async function send(ctx, part, handle, dir) {
  const changes = part.filter((p) => Object.keys(p.d.change).length).map((p) => ({ gameKey: p.key, ...p.d.change }));
  if (changes.length) await whenLoaded(() => ctx.call('games.applyBatch', { label: 'Ludifolio', changes }));
  const file = (rel) => ({ handle, rel: dir + rel });
  const art = part
    .filter((p) => Object.keys(p.d.art).length)
    .map(({ key, d }) => ({
      key,
      // Heronite は表紙の形ごとに画像を持つ。どの形で見ても出るように、同じ画像を渡す
      ...(d.art.cover ? { cover: file(d.art.cover), coverWide: file(d.art.cover), coverSquare: file(d.art.cover) } : {}),
      ...(d.art.hero ? { hero: file(d.art.hero) } : {}),
    }));
  if (art.length) await whenLoaded(() => ctx.call('games.setArt', { label: 'Ludifolio', games: art }));
}

export async function onCommand({ command }, ctx) {
  try {
    if (command === 'choose') {
      const picked = await ctx.call('files.pick', { pick: 'data' });
      if (!picked) return;
      await ctx.call('storage.set', { key: 'handle', value: picked.handle });
    }
    const r = await sync(ctx);
    await ctx.call('ui.notify', { message: r ? `Ludifolio の ${r.games} 作品に合わせました` : 'Ctrl+K の「Ludifolio：フォルダを選ぶ」で、Ludifolio のフォルダを選んでください' });
  } catch (e) {
    if (!(e instanceof Problem)) throw e;
    await ctx.call('ui.notify', { message: e.message });
  }
}

/** 頼まれずに動くとき。じゃまをしないよう、困ったことは記録に書くだけにする */
async function quietly(ctx) {
  try {
    const r = await sync(ctx);
    if (r?.added || r?.changed) await ctx.call('log.info', { message: `${r.games} 作品（足した ${r.added}・変わった ${r.changed}）` });
  } catch (e) {
    if (!(e instanceof Problem)) throw e;
    await ctx.call('log.warn', { message: e.message });
  }
}

/** startup（Heronite を開いた）と uri（Ludifolio が一覧を書き直した。server/crates/app/src/heronite.rs） */
export async function onEvent(_event, ctx) {
  await quietly(ctx);
}

/** 知らせが届かなかったときのため、15 分ごとにも見る */
export async function backgroundTick(_payload, ctx) {
  await quietly(ctx);
}
