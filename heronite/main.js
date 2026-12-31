// Ludifolio のライブラリ（data\heronite.json）を読んで Heronite の作品を合わせ、Heronite の記録（状態・遊んだ日と時間）を Ludifolio に戻す。
// 形を決めているのは server/crates/core/src/heronite.rs。書くのは data\heronite-played\ の中だけ。
// Heronite の API は https://github.com/RafaelGoulartB/Heronite の docs/extension/extensions.md

/** 読める形の番号。これより大きければ、この拡張機能のほうが古い */
const KNOWN_FORMAT = 1;
const LIST = 'heronite.json';
/** Heronite の記録を書くフォルダ */
const PLAYED = 'heronite-played';
/** 4.x の Playnite のプラグインが書いた記録。Heronite に引き継ぐ */
const BEFORE = 'playnite-played.json';
/** 1 回に送る作品の数。知らせ（uri など）の処理は 3 秒が目安なので、途中で切られても続きから送れるように分ける */
const CHUNK = 50;
/** 1 回に読む作品の数（Heronite の上限） */
const PAGE = 500;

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

/** Heronite に並べる作品（store.sync の 1 件）。played は、引き継ぐ Playnite の記録（なければ undefined） */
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
    if (!(doc?.format >= 1) || !Array.isArray(doc.games)) throw new Problem('heronite.json の形がちがいます。Ludifolio を一度開くと、作り直します');
    if (doc.format > KNOWN_FORMAT) throw new Problem('Ludifolio のほうが新しいので読めません。新しい ZIP の heronite の中の Ludifolio.heronite-ext を入れ直してください');
    return { dir, games: doc.games.filter((g) => g?.id && g.path) };
  }
  throw new Problem('選んだフォルダに heronite.json がありません。Ludifolio のフォルダを選び、Ludifolio の「作品を集める」を押してください');
}

/** Playnite の記録（作品の鍵 → 記録）。Playnite を使っていなかったら空 */
async function readBefore(ctx, handle, dir) {
  try {
    const doc = await ctx.call('files.readJson', { handle, rel: dir + BEFORE });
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
  const before = await readBefore(ctx, handle, dir);

  // 送らなかった作品は、Heronite にそのまま残る（exe がなくなっていれば「未インストール」になり、遊んだ時間も消えない）
  const games = all.filter((g) => g.installed && g.exes?.length);
  const report = await ctx.call('store.sync', { games: games.map((g) => entryOf(g, before.get(g.id.toLowerCase()))) });

  const keys = await keysOf(ctx, all);
  const seen = (await ctx.call('storage.get', { key: 'seen' })) ?? {};
  const changes = games.map((g) => ({ g, d: diffOf(g, seen[g.id]) })).filter((x) => x.d);
  for (let i = 0; i < changes.length; i += CHUNK) {
    const part = changes.slice(i, i + CHUNK).map(({ g, d }) => ({ id: g.id, d, key: keys[g.id] }));
    await send(ctx, part, handle, dir);
    for (const p of part) seen[p.id] = p.d.seen;
    await ctx.call('storage.set', { key: 'seen', value: seen });
  }
  await carryStatuses(ctx, before, keys);
  await writeBack(ctx, handle, dir, keys, before);
  return { games: games.length, added: report.added, changed: changes.length };
}

/** 作品の番号 → Heronite の鍵。聞くのは初めての作品だけ */
async function keysOf(ctx, games) {
  const keys = (await ctx.call('storage.get', { key: 'keys' })) ?? {};
  const fresh = games.filter((g) => !keys[g.id]);
  for (const g of fresh) keys[g.id] = `sideload_${await ctx.call('store.appName', { storeGameId: g.id })}`;
  if (fresh.length) await ctx.call('storage.set', { key: 'keys', value: keys });
  return keys;
}

/** Heronite の作品（鍵 → 作品） */
async function gamesOf(ctx) {
  const all = new Map();
  for (let offset = 0; ; offset += PAGE) {
    const page = await ctx.call('games.query', { limit: PAGE, offset });
    for (const g of page) all.set(g.key, g);
    if (page.length < PAGE) return all;
  }
}

/** はじめのまま・遊ぶと自動で付く状態。自分で付けたものではない */
const isAuto = (status) => !status || status === 'not-played' || status === 'played';
const plain = (name) => name.toLowerCase().replace(/[\s-]+/g, '-');

/** Playnite で付けたプレイ状況を、Heronite の同じ名前の状態にする（1 作品に 1 回だけ。Heronite で付けてあれば、そのまま） */
async function carryStatuses(ctx, before, keys) {
  const done = (await ctx.call('storage.get', { key: 'carried' })) ?? {};
  const wanted = Object.entries(keys).filter(([id]) => !done[id] && before.get(id.toLowerCase())?.status);
  if (!wanted.length) return;
  const statuses = await ctx.call('games.statuses');
  const now = await gamesOf(ctx);
  const changes = [];
  for (const [id, key] of wanted) {
    const game = now.get(key);
    if (!game) continue; // まだ並んでいない。次のときに
    const name = plain(before.get(id.toLowerCase()).status);
    const status = statuses.find((s) => s.id === name || plain(s.name) === name);
    // Heronite に同じ名前がなければ付けられない。writeBack が、Playnite の名前のまま Ludifolio に渡す
    if (!status) continue;
    if (isAuto(game.status)) changes.push({ gameKey: key, status: status.id });
    done[id] = true;
  }
  for (let i = 0; i < changes.length; i += CHUNK) {
    await whenLoaded(() => ctx.call('games.applyBatch', { label: 'Ludifolio', changes: changes.slice(i, i + CHUNK) }));
  }
  await ctx.call('storage.set', { key: 'carried', value: done });
  // Heronite が一覧を読み直すまで待つ（このあとの writeBack が、付ける前の状態を書かないように）
  for (let i = 0; i < 20 && changes.length; i++) {
    const shown = await gamesOf(ctx);
    if (changes.every((c) => shown.get(c.gameKey)?.status === c.status)) break;
    await new Promise((r) => setTimeout(r, 100));
  }
}

/** 日時を、この PC の時刻（2026-12-01T21:05:00）にする */
export function localText(iso) {
  const d = iso ? new Date(iso) : null;
  if (!d || Number.isNaN(d.getTime())) return '';
  const two = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}T${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`;
}

/**
 * Heronite の記録を Ludifolio に渡す（片付ける作品を探すため）。変わっていなければ書かない。
 * 頼まれずに動いているときは上書きできないので、書いた時刻の名前で足す。古いものは Ludifolio が消す
 */
async function writeBack(ctx, handle, dir, keys, before) {
  const names = new Map((await ctx.call('games.statuses')).map((s) => [s.id, s.name]));
  const now = await gamesOf(ctx);
  const carried = (await ctx.call('storage.get', { key: 'carried' })) ?? {};
  const games = [];
  for (const id of Object.keys(keys).sort()) {
    const g = now.get(keys[id]);
    if (!g) continue;
    const old = carried[id] ? '' : (before.get(id.toLowerCase())?.status ?? '');
    games.push({
      id,
      last: localText(g.lastPlayed),
      seconds: Math.round((g.playtimeMins ?? 0) * 60),
      status: isAuto(g.status) ? old : (names.get(g.status) ?? ''),
    });
  }
  const content = JSON.stringify({ format: 1, games });
  const written = mark(content);
  if ((await ctx.call('storage.get', { key: 'written' })) === written) return;
  try {
    await ctx.call('files.mkdir', { handle, rel: dir + PLAYED });
    await ctx.call('files.writeText', { handle, rel: `${dir}${PLAYED}/${Date.now()}.json`, content });
  } catch (e) {
    if (!String(e).includes('read-write')) throw e;
    // 1.0.0 で選んだフォルダは、読むだけの許可になっている
    throw new Problem('遊んだ時間を Ludifolio に渡せません。Ctrl+K の「Ludifolio：フォルダを選ぶ」で、もう一度選んでください');
  }
  await ctx.call('storage.set', { key: 'written', value: written });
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
      // 選び直したら、記録も書き直す
      await ctx.call('storage.set', { key: 'written', value: '' });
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

/**
 * startup（Heronite を開いた）・uri（Ludifolio が一覧を書き直した。server/crates/app/src/heronite/tell.rs）・
 * games.changed（遊び終わった・状態を変えたときだけ見る。この拡張機能が変えた分は来ない）
 */
export async function onEvent({ name, payload }, ctx) {
  if (name === 'games.changed' && !payload?.changed?.some((x) => x === 'playtime' || x === 'status')) return;
  await quietly(ctx);
}

/** 知らせが届かなかったときのため、15 分ごとにも見る */
export async function backgroundTick(_payload, ctx) {
  await quietly(ctx);
}
