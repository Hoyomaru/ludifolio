// AS Patch Finder の「解析」：タイトルから版・日付・作品コードを読み、新しさを比べ、検索の結果を比べる。
// 画面もブラウザも触らない（tests/as-patch-finder.test.js が直接 import して試す）。
import type {
  ApfAuto,
  ApfChanges,
  ApfComparable,
  ApfListName,
  ApfLocalCmp,
  ApfMark,
  ApfRanked,
  ApfResult,
  ApfReturnTo,
  ApfRevision,
  ApfThread,
  ApfThreadInfo,
  ApfVersion,
} from './types';

// 検索結果の一覧と行（AS のフォーラムのページの形）
export const LIST_SEL = 'ol.block-body';
export const ROW_SEL = 'li.block-row';
// 語として見る（Patchouli・Dispatch・Engine はパッチではない）
export const PATCH_RE = /\bpatch(?:e[sd])?(?![a-z])|translat|\bmtl\b|翻訳|パッチ|日本語化|english|\beng\b/i;

const VER_PREFIX = String.raw`(?:\bver(?:sion)?\.?\s*|\bv\.?)`;
const VER_NUM = String.raw`\d+(?:[._]\d+)*[a-z]?`;
// Ver1.10 / v1.08 / v.1.02 / Version 1.2.3、範囲なら v1.0→v1.2 / v1.10-1.20 / v1.0~1.2 / v1.0 to 1.2 / Ver1.0→Ver1.2
// 後ろに _eng などが続いてもよい（英字・数字・. が続くものは読まない）
const VER_RE = new RegExp(
  `${VER_PREFIX}(${VER_NUM})(?:\\s*(->|→|-|~|～|to)\\s*(v\\.?|ver(?:sion)?\\.?\\s*)?(${VER_NUM}))?(?![a-z0-9.])`, 'i');
// 範囲の後ろ側として読んでよいか。日付（2023.11.13・2023・20231113）や、「to 12 people」のような数は範囲にしない
function isRangeEnd(v1: string, sep: string, prefix: string | undefined, v2: string): boolean {
  if (!/^(19|20)\d{2}/.test(v1) && /^(19|20)\d{2}(?:[._]\d|$)/.test(v2)) return false;
  if (/^\d{5,}$/.test(v2)) return false;
  if (/^to$/i.test(sep) && !prefix && !/[._]/.test(v2)) return false;
  return true;
}
// 日付形式のバージョン：Ver26.11.08 / v26-11-08 / Ver2026.11.08 / v261108 / v20261108
const DATE_VER_RE = new RegExp(
  `${VER_PREFIX}(?:(20\\d{2}|\\d{2})([._\\-/])(\\d{1,2})\\2(\\d{1,2})|(20\\d{2}|\\d{2})(\\d{2})(\\d{2}))(?![\\w.])`, 'i');
// 先頭に「0.」を付けた日付形式のバージョン：Ver0.23.9.26（月日は1桁のこともある）
const DATE_VER0_RE = new RegExp(`${VER_PREFIX}0\\.(\\d{2})\\.(\\d{1,2})\\.(\\d{1,2})(?![\\w.])`, 'i');

const THIS_YEAR = new Date().getFullYear();

// 年月日として妥当なら 'YYYY-MM-DD'、違えば null。
// 2桁の年は月日も2桁のときだけ日付とみなす（v10.2.3 のような普通のバージョンを日付と取り違えないため）。
// loose なら月日が1桁でもよい（「0.」付きで日付だとわかるとき）
function ymd(y: string, mo: string, d: string, loose = false): string | null {
  if (!loose && y.length === 2 && (mo.length !== 2 || d.length !== 2)) return null;
  const yy = y.length === 2 ? 2000 + Number(y) : Number(y);
  const m = Number(mo), dd = Number(d);
  if (yy < 2010 || yy > THIS_YEAR + 1 || m < 1 || m > 12 || dd < 1 || dd > 31) return null;
  return `${yy}-${String(m).padStart(2, '0')}-${String(dd).padStart(2, '0')}`;
}

// 戻り値: { version: '1.10' | null, dateVer: '2026-11-08' | null }
export function parseVersion(title: string): ApfVersion {
  title = String(title).normalize('NFKC');   // 全角の Ｖｅｒ１．０２ も読む
  let m = title.match(DATE_VER_RE);
  if (m) {
    const dv = m[1] ? ymd(m[1], m[3], m[4]) : ymd(m[5], m[6], m[7]);
    if (dv) return { version: null, dateVer: dv };
  }
  m = title.match(DATE_VER0_RE);
  if (m) {
    const dv = ymd(m[1], m[2], m[3], true);
    if (dv) return { version: null, dateVer: dv };
  }
  m = title.match(VER_RE);
  if (m) {
    const v1 = m[1].replace(/_/g, '.');
    const v2 = m[4] && isRangeEnd(m[1], m[2], m[3], m[4]) ? m[4].replace(/_/g, '.') : null;
    // 範囲表記（v1.0→1.2）なら後ろ側を採る。後ろの方が小さい v1.2-1 は枝番として 1.2.1 にする
    if (v2) return { version: cmpVersion(v2, v1) > 0 ? v2 : `${v1}.${v2}`, dateVer: null };
    return { version: v1, dateVer: null };
  }
  // [r102652] のようなリビジョン番号
  m = title.match(/\[r(\d{3,})\]/i);
  if (m) return { version: m[1], dateVer: null };
  return { version: null, dateVer: null };
}

export function parseDates(title: string): string[] {
  // 2023.02.14 / 2023-02-14 / [230214] (230214) / [23.02.14] (23.02.14)
  const out: string[] = [];
  const add = (s: string | null) => { if (s && !out.includes(s)) out.push(s); };
  for (const m of title.matchAll(/(?<![\d.])(20\d{2})[.\-/](\d{1,2})[.\-/](\d{1,2})(?![\d.])/g)) add(ymd(m[1], m[2], m[3]));
  for (const m of title.matchAll(/[[(](\d{2})(\d{2})(\d{2})[\])]/g)) add(ymd(m[1], m[2], m[3]));
  for (const m of title.matchAll(/[[(](\d{2})([.\-/])(\d{2})\2(\d{2})[\])]/g)) add(ymd(m[1], m[3], m[4]));
  return out.sort();
}

export function parseCode(title: string): string | null {
  // 「[RJ012345...」のように途中で切れたものは別のコードに見えるので読まない（切れたものは codeOf で扱う）
  // 後ろに _eng や v1.0 が続いてもよい（数字が続くものは、もっと長いコードなので読まない）
  const m = String(title).normalize('NFKC').match(/\b(RJ|VJ|BJ|RE)(\d{6,8})(?!\d)(?!\.\.\.|…)/i);
  return m ? (m[1] + m[2]).toUpperCase() : null;
}

// 作品コードを決める。タイトルになければスレッドのURL（/threads/rj01234567-… のような部分）、
// それでもなければ「… [RJ012345...」と途中で切れたタイトルを、ほかの結果や検索語のコード（known）と照らす。
// タイトルだけで決めると、同じ作品のスレッドが別の作品として分かれてしまうため
export function codeOf(title: string, href = '', known: string[] = []): string | null {
  return parseCode(title) || parseCode(href) || known.find(c => cutCode(title, c)) || null;
}

// リクエストスレッド：リクエスト用のフォーラム（Hentai Games Request など）にあるか、タイトルが [REQUEST] などで始まる
export function isRequest(title: string, forum = ''): boolean {
  return /request/i.test(forum) || /^\s*(?:[[(【]\s*)?request\b/i.test(title);
}

// 1作品グループの並びと最新を決める。
//   最新の候補は、リクエストでなく、タイトルかURLに作品コードがあるもの（なければ本文だけで当たったもの）。
//   候補を新しい順に並べ、残り（本文だけで当たったもの・リクエスト）はその後ろに新しい順で並べる
export function orderGroup<T extends ApfComparable & { isRequest: boolean; weak?: boolean }>(g: T[]) {
  const ok = g.filter(r => !r.isRequest);
  const strong = ok.filter(r => !r.weak);
  const cands = strong.length ? strong : ok;
  const sorted = [...cands].sort((a, b) => newer(b, a));
  const rest = g.filter(r => !cands.includes(r)).sort((a, b) => newer(b, a));
  return { list: [...sorted, ...rest], latest: sorted[0] || null, basis: sorted[0] ? decidedBy(sorted[0], sorted[1]) : '', mixed: isMixed(cands) };
}

export function baseTitle(title: string): string {
  return title
    .replace(/\[[^\]]*\]|\([^)]*\)|【[^】]*】/g, ' ')
    .replace(/(?:\bver(?:sion)?\.?\s*|\bv)\d+(?:[._\-/]\d+)*[a-z]?/gi, ' ')
    .replace(/\+.*$/, ' ')
    .replace(/\b(english|translation|translated|patch|mtl|released|ai|all|save|own bought)\b/gi, ' ')
    .replace(/[*~～\-:：!！?？、。.,]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .toLowerCase();
}

// 版の番号を比べる。a が新しければ正。0 で始まる 2 けた以上のところ（1.02 の 02）は小数のように頭から比べる
// （1.02 は 1.1 や 1.2 より古い。数として比べると 2 > 1 で逆になる）。ほかは数で比べる（1.10 は 1.9 より新しい）
export function cmpVersion(a: string | null | undefined, b: string | null | undefined): number {
  if (a === b) return 0;
  if (a == null) return -1;
  if (b == null) return 1;
  const pa = a.split('.'), pb = b.split('.');
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i] ?? '0', y = pb[i] ?? '0';
    const nx = parseInt(x, 10), ny = parseInt(y, 10);
    if (nx && ny && (/^0\d/.test(x) || /^0\d/.test(y)) && x !== y) return x < y ? -1 : 1;
    if (nx !== ny) return nx - ny;
    if (x !== y) return x < y ? -1 : 1;
  }
  return 0;
}

// 版の情報の強さ：2 = バージョン番号あり、1 = 日付版、0 = どちらもなし
export const tier = (r: ApfVersion): number => (r.version ? 2 : r.dateVer ? 1 : 0);
export const cmpStr = (a: string, b: string): number => (a === b ? 0 : a < b ? -1 : 1);

// ---- DLsite の更新情報 ----
// 作品ページの「更新情報」と同じもの（/api/product/maniax/fetchRevision）の list を、
// { date: 'YYYY-MM-DD', version: '1.0.3' | null } の配列（新しい順）にする。
// 版の番号は、更新内容の文章に「Ver1.0.3に更新」「バージョンを1.0.0から1.0.1へ」のように書いてあるときだけ読める
const REV_VER_RE = /(?:\bver(?:sion)?\.?\s*|バージョン\s*(?:を|が|は)?\s*)(\d+(?:\.\d+)+)|(\d+(?:\.\d+)+)\s*(?:へ|に)\s*(?:更新|アップデート|変更)/gi;
// DLsite の API（fetchRevision）の答えの 1 件。content_update_type は更新の種類
// （不具合修正・内容追加・誤字脱字修正・内容一部削除・価格改定・その他。いくつか付くこともある）
export interface RevisionItem { release_date?: string; info?: string; content_update_type?: string[] }
// 値段だけの更新か（中身は変わらないので、版の日として数えない）
const priceOnly = (types: unknown): boolean => Array.isArray(types) && types.length > 0 && types.every(t => t === '価格改定');
// list は DLsite の API の list のまま
export function parseRevisions(list: RevisionItem[] | null | undefined): ApfRevision[] {
  const out: ApfRevision[] = [];
  for (const r of list || []) {
    if (priceOnly(r.content_update_type)) continue;
    const m = String(r.release_date || '').match(/(\d{4})\D+(\d{1,2})\D+(\d{1,2})/);
    const date = m && ymd(m[1], m[2], m[3]);
    if (!date) continue;
    let version: string | null = null;
    for (const v of String(r.info || '').normalize('NFKC').matchAll(REV_VER_RE)) {
      const x = v[1] || v[2];
      if (!version || cmpVersion(x, version) > 0) version = x;   // 「1.0.0から1.0.1へ」は大きい方
    }
    out.push({ date, version });
  }
  return out.sort((a, b) => cmpStr(b.date, a.date));
}

// ts は秒
export const dayOf = (ts: number): string => {
  const d = new Date(ts * 1000);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
};

// スレッドの版が DLsite で出た日（推定）。更新情報がなければ null。
//   日付版 → その日付
//   バージョン番号 → 更新情報に同じ番号があればその日。なければ、投稿日までに出た一番新しい更新の日。
//                    最初の更新より前に投稿されたものは発売時の版なので、どの更新よりも古い扱い（'0000-00-00'）
export function revDateOf(t: ApfVersion & { posted: number }, revs: ApfRevision[] | null | undefined): string | null {
  if (!revs?.length) return null;
  if (t.dateVer) return t.dateVer;
  if (!t.version) return null;
  const hit = revs.find(r => r.version && cmpVersion(r.version, t.version) === 0);
  if (hit) return hit.date;
  if (!t.posted) return null;
  const p = dayOf(t.posted);
  return revs.find(r => r.date <= p)?.date || '0000-00-00';
}

// バージョン番号のものと日付版のものが混ざっていて、そのままでは比べられないか
export const isMixed = (list: ApfVersion[]): boolean => list.some(r => tier(r) === 2) && list.some(r => tier(r) === 1);

// バージョン番号と日付版を、DLsite の更新情報から推定した日で比べられるとき
const byRevDate = (a: ApfComparable, b: ApfComparable): boolean =>
  !!(tier(a) && tier(b) && tier(a) !== tier(b) && a.revDate && b.revDate && a.revDate !== b.revDate);

// 新しさの比較。どの組み合わせでも同じ基準で比べるので、並び順で結果が変わらない。a が新しければ正
//   0. バージョン番号と日付版は、DLsite の更新情報から推定した日があればそれで比べる
//   1. 版の情報の強さ（バージョン番号あり ＞ 日付版 ＞ なし）
//   2. 同じ強さの中で：バージョン番号 または 日付版
//   3. タイトル内の一番新しい日付（ないものは古い扱い）
//   4. 投稿日
export function newer(a: ApfComparable, b: ApfComparable): number {
  if (byRevDate(a, b)) return cmpStr(a.revDate as string, b.revDate as string);
  const t = tier(a) - tier(b);
  if (t) return t;
  if (a.version) {
    const v = cmpVersion(a.version, b.version);
    if (v) return v;
  } else if (a.dateVer) {
    const v = cmpStr(a.dateVer, b.dateVer as string);
    if (v) return v;
  }
  const d = cmpStr(a.lastDate || '', b.lastDate || '');
  if (d) return d;
  return a.posted - b.posted;
}

// 1位と2位を分けた基準（バッジに出す）
export function decidedBy(a: ApfComparable, b: ApfComparable | undefined): string {
  if (!b) return '';
  if (byRevDate(a, b)) return 'DLsite更新情報';
  if (tier(a) !== tier(b)) return tier(b) === 0 ? '版の表記の有無' : '版の表記の種類';
  if (a.version && cmpVersion(a.version, b.version)) return 'バージョン';
  if (a.dateVer && a.dateVer !== b.dateVer) return '日付版';
  if ((a.lastDate || '') !== (b.lastDate || '')) return 'タイトル日付';
  return '投稿日';
}

// 保存済みのスレッドに、タイトルから版の情報を付け直す（古いバージョンで保存した結果にも効くよう、表示のたびに計算する）
function threadInfo(t: ApfThread, revs: ApfRevision[] | null): ApfThreadInfo {
  const pv = parseVersion(t.title);
  const dates = parseDates(t.title);
  if (pv.dateVer && !dates.includes(pv.dateVer)) dates.push(pv.dateVer), dates.sort();
  const info: ApfThreadInfo = Object.assign({}, t, {
    version: pv.version, dateVer: pv.dateVer, lastDate: dates[dates.length - 1] || null,
    isPatch: PATCH_RE.test(t.title), isRequest: isRequest(t.title, t.forum), isLatest: false, revDate: null,
  });
  info.revDate = revDateOf(info, revs);
  return info;
}

// 1作品分のスレッドを並べ、最新を決める。
//   最新の候補はタイトルにコードがあるもの（1件もなければ、作品名で見つかったもの）。リクエストスレッドは候補にしない。
//   その中にパッチ/翻訳があれば、パッチ/翻訳だけで比べる。
//   並び：最新 → コードあり → 作品名で見つかった → そのほか（それぞれ新しい順）
//   revs（DLsite の更新情報）があれば、バージョン番号と日付版をそれで比べる。mixed は「比べるのに更新情報がほしい」印
export function rankThreads(threads: ApfThread[], revs: ApfRevision[] | null = null): ApfRanked {
  const list = threads.map(t => threadInfo(t, revs));
  const withCode = list.filter(t => t.hasCode && !t.isRequest);
  const byTitle = withCode.length ? [] : list.filter(t => t.byTitle && !t.isRequest);
  const pool = withCode.length ? withCode : byTitle;
  const patches = pool.filter(t => t.isPatch);
  const cands = patches.length ? patches : pool;
  const sorted = [...cands].sort((a, b) => newer(b, a));
  const latest = sorted[0] || null;
  const info = { latest, basis: '', patchOnly: patches.length > 0, byTitle: byTitle.length > 0, count: cands.length, mixed: isMixed(cands) };
  if (latest) latest.isLatest = true;
  if (latest && cands.length > 1) info.basis = decidedBy(latest, sorted[1]);
  const n = (v: boolean | undefined) => (v ? 1 : 0);
  list.sort((a, b) => (n(b.isLatest) - n(a.isLatest)) || (n(b.hasCode) - n(a.hasCode)) || (n(b.byTitle) - n(a.byTitle)) || newer(b, a));
  return { list, ...info };
}

// 版を短く書く（v1.02・日付版・版不明）
export const verLabel = (t: ApfVersion | null): string => (t ? (t.version ? 'v' + t.version : t.dateVer || '版不明') : '');

// 前回と今回の検索結果を比べる。前回がない（初めて・エラーだった）ときは null。
//   newCount: 前回なかったスレッドの数（URLで比べる）
//   latestChanged: 最新のスレッドか、そのバージョンが変わったか
export function diffResults(prev: ApfResult | undefined, next: ApfThread[], revs: ApfRevision[] | null = null): ApfChanges | null {
  // エラーの結果は、前回成功したときのスレッドを持っている（okAt）。前の形（スレッドを捨てていた）とは比べられない
  if (!prev || (prev.error && !prev.okAt)) return null;
  const old = new Set(prev.threads.map(t => t.url));
  const newCount = next.filter(t => !old.has(t.url)).length;
  const a = rankThreads(prev.threads, revs).latest, b = rankThreads(next, revs).latest;
  const latestChanged = !!b && (!a || a.url !== b.url || verLabel(a) !== verLabel(b));
  if (!newCount && !latestChanged) return null;
  return { newCount, latestChanged, from: a ? verLabel(a) : '', to: verLabel(b) };
}

// 検索がエラーになったときの結果。前回成功したときのスレッド・作品名の検索語・まだ消していない新着の印は残し、
// 前回成功した時刻（okAt）を覚える（次に成功したとき、そこと比べて新着を出すため。エラーが続いても持ち続ける）
export function errorResult(prev: ApfResult | undefined, message: unknown, now: number): ApfResult {
  const okAt = prev && !prev.error ? prev.at : prev?.okAt;
  return Object.assign(
    { at: now, threads: okAt ? (prev?.threads || []) : [], error: String(message) },
    okAt ? { okAt } : {},
    prev?.keyword ? { keyword: prev.keyword } : {},
    prev?.changes ? { changes: prev.changes } : {});
}

// まだ消していない前回の印（older）に、今回の違い（newer）を足す。
// 印を見る前に検索し直しても、印が消えたり「新着」の数が減ったりしないように。
export function mergeChanges(older: ApfChanges | null | undefined, newer: ApfChanges | null | undefined): ApfChanges | null {
  if (!older) return newer || null;
  if (!newer) return older;
  const at = newer.at || older.at;
  return {
    newCount: older.newCount + newer.newCount,
    latestChanged: older.latestChanged || newer.latestChanged,
    from: older.latestChanged ? older.from : newer.from,
    to: newer.to,
    ...(at ? { at } : {}),
  };
}

// 作品に付けた「確認済み」「見送り」の印がまだ効いているか。
// 「確認済み」は、付けたあとに新着・更新の印（changes.at）が付いたら外れる（見落とさないように）。「見送り」は外れない
export function markActive(mark: ApfMark | undefined, result: ApfResult | undefined): ApfMark['s'] | null {
  if (!mark) return null;
  if (mark.s === 'done' && result?.changes && (result.changes.at || 0) > mark.at) return null;
  return mark.s;
}

// 手元の版の文字（「1.02」「v1.02」「23.11.13」「2023-11-13」など）を、スレッドと同じ形 { version, dateVer } にする
export function parseLocalVersion(s: string): ApfVersion | null {
  s = String(s || '').trim();
  if (!s) return null;
  const pv = parseVersion(/^v|^ver/i.test(s) ? s : 'v' + s);
  return pv.version || pv.dateVer ? pv : null;
}

// 手元の版と、ASの最新スレッドの版を比べる。
//   'newer' … ASの方が新しい ／ 'same' … 同じ ／ 'older' … 手元の方が新しい ／ 'unknown' … 比べられない
//   バージョン番号と日付版は、DLsite の更新情報（revs）で同じ版の日がわかるときだけ比べる
export function compareLocal(local: string, latest: ApfThreadInfo | null, revs: ApfRevision[] | null = null): ApfLocalCmp {
  const l = parseLocalVersion(local);
  if (!l || !latest || !tier(latest)) return 'unknown';
  const sign = (n: number): ApfLocalCmp => (n > 0 ? 'newer' : n < 0 ? 'older' : 'same');
  if (l.version && latest.version) return sign(cmpVersion(latest.version, l.version));
  if (l.dateVer && latest.dateVer) return sign(cmpStr(latest.dateVer, l.dateVer));
  const ld = revDateOf(Object.assign({ posted: 0 }, l), revs);
  const rd = latest.revDate ?? revDateOf(latest, revs);
  return ld && rd && ld !== '0000-00-00' ? sign(cmpStr(rd, ld)) : 'unknown';
}

// 比べるために DLsite の更新情報がほしい作品か（revs は今ある更新情報）：
//   ・バージョン番号と日付版のスレッドが混ざっている
//   ・手元の版と最新の版の種類が違って（バージョン番号と日付版）、今あるものでは比べられない
//   ・持っている作品（owned）で、最新に版が書いていないか、手元の版がわからない。Ludifolio が、手元のファイルの日付と
//     DLsite の更新日を比べる。最新が日付版なら、その日付と比べるので要らない
export function needsRevisions(code: string, rk: ApfRanked, local: string, revs: ApfRevision[] | null, owned: boolean): boolean {
  if (isStoreCode(code)) return false;   // 更新情報があるのは、DLsite の作品だけ
  if (rk.mixed) return true;
  const latest = rk.latest;
  if (!latest || compareLocal(local, latest, revs) !== 'unknown') return false;
  if (tier(latest) && parseLocalVersion(local)) return true;
  return owned && !latest.dateVer;
}

// DLsite 以外のお店の番号の形か（「Steam 1234560」など。頭は Ludifolio の stores.rs の STORE_PREFIXES と同じ）。
// AS のスレッドにはお店の番号が書かれないので、作品名だけで検索する
export const isStoreCode = (s: string): boolean =>
  /^(?:Steam|FANZA|BOOTH|Getchu|DiGiket|Melonbooks|Toranoana|Gyutto|Fantia) [A-Za-z0-9_]+$/.test(s);

const decodePart = (s: string): string => { try { return decodeURIComponent(s); } catch { return s; } };

// Ludifolio から渡される「持っている作品」のリスト：「RJ01234567~1.02,RJ07654321,Steam%201234560~1.0~作品名,…」
// お店の番号の作品は「番号~版~作品名」（版はなければ空）。作品名の中には ~ があってもよい
// 戻り値: { codes: [...], versions: { 作品コード: 手元の版 }, titles: { お店の番号: 作品名 } }
export function parseOwnedList(text: string): { codes: string[]; versions: Record<string, string>; titles: Record<string, string> } {
  const codes: string[] = [];
  const versions: Record<string, string> = {};
  const titles: Record<string, string> = {};
  for (const part of String(text || '').split(',')) {
    const m = part.trim().match(/^((?:RJ|VJ|BJ|RE)\d{6,8})(?:~(.+))?$/i);
    if (!m) {
      const [head, ver = '', ...title] = part.trim().split('~');
      const store = decodePart(head);
      if (!isStoreCode(store) || codes.includes(store)) continue;
      codes.push(store);
      if (ver) versions[store] = decodePart(ver).trim();
      const name = decodePart(title.join('~')).trim();
      if (name) titles[store] = name;
      continue;
    }
    const c = m[1].toUpperCase();
    if (!codes.includes(c)) codes.push(c);
    // 版は 1 つずつ %xx を戻す（先に全体を戻すと、版の中の , で分かれてしまう）。壊れた %xx はそのまま
    if (m[2]) { let v = m[2]; try { v = decodeURIComponent(v); } catch { /* そのまま */ } versions[c] = v.trim(); }
  }
  return { codes, versions, titles };
}

// Ludifolio（Web の画面）から開いたときの「結果の送り先」：「…&apf-return=<port>.<合言葉>」
// 戻り値: { list: 作品のリストの部分, ret: { port, token } | null }（port・合言葉の形が違えば null）
export function splitReturn(hashBody: string): { list: string; ret: { port: number; token: string } | null } {
  const s = String(hashBody || '');
  const i = s.indexOf('&apf-return=');
  if (i < 0) return { list: s, ret: null };
  const m = s.slice(i + '&apf-return='.length).match(/^(\d{4,5})\.([0-9a-f]{32,})$/);
  const port = m ? Number(m[1]) : 0;
  return { list: s.slice(0, i), ret: m && port >= 1024 && port <= 65535 ? { port, token: m[2] } : null };
}

// URL に入りきらないリストは、最後に「,rest-<残りの作品の数>」が付く。残りは Ludifolio に聞いて受け取る（parseRest）
export function splitRest(list: string): { list: string; rest: number } {
  const m = list.match(/^(.*),rest-(\d{1,7})$/);
  return m ? { list: m[1], rest: Number(m[2]) } : { list, rest: 0 };
}
// 残りを聞いた答え { rest: ["RJ01234567~1.02", …] } を読む。数が合わない（ほかのリストを渡したあとなど）・読めないなら null
export function parseRest(text: string, count: number): string[] | null {
  try {
    const rest = (JSON.parse(text) as { rest?: unknown } | null)?.rest;
    return Array.isArray(rest) && rest.length === count && rest.every(x => typeof x === 'string') ? rest : null;
  } catch { return null; }
}

// リンク（URL の #）で渡されたリストに置き換えると外れる作品：今のリストにあって、新しいリストにないもの
export function droppedCodes(current: string[], next: string[]): string[] {
  const keep = new Set(next);
  return (current || []).filter(c => !keep.has(c));
}

// 送り先を使う時間（Ludifolio から開いてから 24 時間）
export const RETURN_TTL_MS = 24 * 60 * 60 * 1000;
// 今のリストの結果の送り先。そのリストを Ludifolio から開いていない・時間がたった なら null
export function returnTarget(auto: Pick<ApfAuto, 'list' | 'returnTo' | 'returnWish'>, now: number): ApfReturnTo | null {
  const r = auto.list === 'wish' ? auto.returnWish : auto.returnTo;
  return r && now - r.at <= RETURN_TTL_MS ? r : null;
}
// 検索するものが残っていないので、今ある結果をそのまま Ludifolio に送ってよいか（left：まだ検索が必要な数）
export function canFinishNow(auto: Pick<ApfAuto, 'list' | 'queue' | 'returnTo' | 'returnWish'>, left: number, now: number): boolean {
  return auto.queue.length > 0 && left === 0 && !!returnTarget(auto, now);
}
// リストの送り先を覚える（もう片方のリストの送り先は変えない）
export function setReturnTarget(auto: Pick<ApfAuto, 'returnTo' | 'returnWish'>, list: ApfListName, ret: ApfReturnTo | null): void {
  if (list === 'wish') auto.returnWish = ret; else auto.returnTo = ret;
}

// Ludifolio へ送る中身（TSV と同じ見出しと行）。list は、どちらのリストの結果か（Ludifolio は別々に残す）
export function returnPayload(head: string[], rows: string[][], done: boolean, list: ApfListName) {
  return { list, head, rows, done: !!done };
}

// Ludifolio に届かなかったときに、ほかの知らせのあとへ付け続ける一言
export function returnNote(failed: boolean, blocked = false, list: ApfListName = 'owned'): string {
  const from = list === 'wish' ? '「持っていない作品を AS で検索」' : '「AS で更新を調べる」';
  if (blocked) return `（Ludifolio に断られました。起動し直して合言葉が変わっています。Ludifolio の${from}から開き直すか、結果を TSV で保存して読み込んでください）`;
  return failed ? `（Ludifolio に届きませんでした。Ludifolio を起動し直したときは、Ludifolio の${from}から開き直してください。結果はこのパネルと TSV に残っています）` : '';
}

// 保存できなかったときの一言（知らせの後ろに付ける）
export function saveNote(why: string): string {
  return `（保存できませんでした。このページを閉じると、ここまでの結果や印が消えます。保存容量がいっぱいかもしれません。先に結果を TSV で保存してください：${why}）`;
}

// 今の検索対象（queue）に入っていない作品のコード。検索結果か作品名が保存されているもの。
// リストを入れ替えても前の結果は残るので、ブラウザの保存領域に溜まりすぎたときに消せるようにする
export function orphanCodes(results: Record<string, ApfResult>, queue: string[], titles: Record<string, string> = {}): string[] {
  const inQueue = new Set(queue);
  return [...new Set([...Object.keys(results), ...Object.keys(titles)])].filter(c => !inQueue.has(c));
}

// 文字の中にその作品コードがあるか（RJ012345 で探したとき、RJ01234567 の頭には当てない）
export function hasCodeIn(text: string, code: string): boolean {
  if (!code || !/^[A-Z]{2}\d+$/i.test(code)) return false;
  return new RegExp(`(?<![a-z0-9])${code}(?!\\d)`, 'i').test(String(text || ''));
}

// 長いタイトルは「… [RJ01...」のように途中で切れて表示されるので、切れた先頭部分が一致すれば同じ作品とみなす。
// ただし「RJ01」だけでは最近の作品ほぼすべてに当てはまるので、RJ と数字6桁以上が残っているときだけにする
export function cutCode(title: string, code: string): boolean {
  const m = title.match(/((?:RJ|VJ|BJ|RE)\d*)(?:\.\.\.|…)$/i);
  return !!m && m[1].length >= 8 && code.startsWith(m[1].toUpperCase());
}

// 作品名検索用のキーワード：【】[]() などの添え書きと記号を外し、長すぎれば前の方だけ使う
function normTitle(s: string): string {
  return String(s || '').normalize('NFKC').toLowerCase()
    .replace(/[\s!-/:-@[-`{-~、。・「」『』〜～！？―ー…♪☆★◆◇■□●○※]/g, '');
}
export function titleKeyword(title: string | undefined): string {
  let s = String(title || '').normalize('NFKC')
    .replace(/\s*[|｜]\s*DLsite.*$/i, '')
    .replace(/【[^】]*】|\[[^\]]*\]|\([^)]*\)|〔[^〕]*〕|《[^》]*》/g, ' ');
  // 「～副題～」「: 副題」「 - 副題」は外して、本題だけにする
  s = s.split(/[~〜～:：]|\s[-―]\s/).map(x => x.trim()).find(x => x.length >= 2) || '';
  s = s.replace(/[\s!！?？♪☆★◆◇■□●○※、。・「」『』]+/g, ' ').trim();
  // 長い題名は検索で当たりにくいので、空白で区切った最初の部分を、合わせて20文字くらいまで使う
  const words = s.split(' ').filter(Boolean);
  let out = '';
  for (const w of words) { if (out && (out + w).length > 20) break; out = out ? out + ' ' + w : w; }
  return out.length >= 2 ? out : '';
}
// 作品名検索で見つかったタイトルが、本当にその作品らしいか（キーワードの文字がそのまま入っているか）
export function titleMatches(threadTitle: string, keyword: string): boolean {
  const k = normTitle(keyword);
  return k.length >= 2 && normTitle(threadTitle).includes(k);
}

// 検索のページの見分け。'results'（結果の枠がある）／'empty'（AS のページで、結果の代わりに知らせだけ＝見つからなかった）／
// 'unknown'（AS のページの形でない：確認画面・ページの形が変わった など）。
// unknown を「結果なし」として保存すると、30 日のあいだ検索し直さないので、エラーにする
export function searchPageKind(doc: Document): 'results' | 'empty' | 'unknown' {
  if (doc.querySelector(`${LIST_SEL} > ${ROW_SEL}`) || doc.querySelector(LIST_SEL)) return 'results';
  const root = doc.documentElement;
  const isForum = !!root && (root.id === 'XF' || root.hasAttribute?.('data-xf'));
  if (isForum && doc.querySelector('.blockMessage')) return 'empty';
  return 'unknown';
}
// 「多すぎる」の Retry-After（秒）。数でなければ（日時の形など）null
export function retryAfterSec(header: string | null | undefined): number | null {
  const n = Number(String(header ?? '').trim());
  return header != null && String(header).trim() !== '' && Number.isFinite(n) && n >= 0 ? Math.ceil(n) : null;
}
export const FLOOD_MAX_WAIT_MS = 30 * 60 * 1000;   // 1 回に待つのは 30 分まで
export const FLOOD_MAX_TIMES = 5;                  // 続けてこの回数断られたら止める
// 「多すぎる」と言われたあとに待つ時間。言われた秒数より少し長めに、続けて言われたら長くする
export function floodWaitMs(sec: number, times: number): number {
  return Math.min(FLOOD_MAX_WAIT_MS, (Math.max(0, Number(sec) || 0) + 5) * 1000 * Math.max(1, times));
}

// 作品コードの形か
export const isCode = (s: string): boolean => /^(?:RJ|VJ|BJ|RE)\d{6,8}$/.test(s);
