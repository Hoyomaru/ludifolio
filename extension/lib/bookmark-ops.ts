// Ludifolio のブックマーク係：何を消す・足す・移すかを決める部分（画面もブラウザも触らない）。
// service worker（entrypoints/background.ts）とブックマーク係のパネル（entrypoints/bookmark-panel.content.ts）とテストが import で読む。
import type { Browser } from 'wxt/browser';

type Node = Browser.bookmarks.BookmarkTreeNode;

// Ludifolio が URL の #gpt-bookmarks= に入れて渡す中身（parsePayload が読んだあと）
export interface BookmarkPayload {
  v: 1;
  op: 'delete' | 'add' | 'move';
  folder: string;
  root: number;
  codes: string[];
  // 足す作品。中身はまだ確かめていない（planOps が確かめる）
  items: { code?: unknown; url?: unknown; title?: unknown }[];
  sub: string;
}
// 何をするか（planOps が決める。書き換えはしない）
export interface BookmarkPlan {
  folderLabel: string;
  remove: string[];
  add: { title: string; url: string }[];
  move: string[];
  createSub: boolean;
  names: string[];
  error?: string;
  parentId?: string;
  sub?: string;
  subId?: string;
}
// 書き換えた数
export interface BookmarkDone {
  removed: number;
  added: number;
  moved: number;
  failed: number;
}
// bookmark-panel.content.ts が background.ts に頼むこと
export interface BookmarkRequest {
  type: 'plan' | 'apply';
  hash: string;
}
// その答え（plan なら plan、apply なら plan と done。だめなら error）
export interface BookmarkResponse {
  plan?: BookmarkPlan;
  done?: BookmarkDone;
  error?: string;
}

const PREFIX = '#gpt-bookmarks=';
const OPS = ['delete', 'add', 'move'];
const CODE_RE = /(?<![A-Za-z0-9])((?:RJ|VJ|BJ|RE)\d{6,8})(?![0-9])/i;
const DLSITE_RE = /^https?:\/\/([a-z0-9-]+\.)*dlsite\.com\//i;

// URL の # の後ろから、Ludifolio が渡した中身を読む。違う・壊れているなら null
export function parsePayload(hash: unknown): BookmarkPayload | null {
  if (typeof hash !== 'string' || !hash.startsWith(PREFIX)) return null;
  // JSON から読んだまま。下で形を確かめる
  let p: Record<string, unknown> | null;
  try { p = JSON.parse(decodeURIComponent(hash.slice(PREFIX.length))); } catch (_e) { return null; }
  if (!p || typeof p !== 'object' || p.v !== 1 || !OPS.includes(p.op as string)) return null;
  if (p.codes !== undefined && !Array.isArray(p.codes)) return null;
  if (p.items !== undefined && !Array.isArray(p.items)) return null;
  return {
    v: 1,
    op: p.op as BookmarkPayload['op'],
    folder: typeof p.folder === 'string' ? p.folder : '',
    root: Number.isInteger(p.root) ? (p.root as number) : -1,
    codes: ((p.codes as unknown[] | undefined) || []).filter((c): c is string => typeof c === 'string'),
    items: ((p.items as unknown[] | undefined) || []).filter((x) => !!x && typeof x === 'object') as BookmarkPayload['items'],
    sub: typeof p.sub === 'string' ? p.sub : '',
  };
}

export function codeOf(url: unknown): string {
  const m = typeof url === 'string' ? url.match(CODE_RE) : null;
  return m ? m[1].toUpperCase() : '';
}

// DLsite の作品のブックマークなら、その RJ番号
function dlsiteCode(node: Node): string {
  return node?.url && DLSITE_RE.test(node.url) ? codeOf(node.url) : '';
}

const isFolder = (n: Node): boolean => !!n && !n.url && Array.isArray(n.children);

// 「ルートの名前 / a / b」のフォルダを探す（Ludifolio の Get-BookmarkFolderNodes と同じく、
// 同じ道順のフォルダは全部返し、当てはまったフォルダの中はそれ以上探さない）。
// ルートは名前で、合わなければ rootIndex の位置で。path が空ならルート全部
export function findFolders(tree: Node[], path: string, rootIndex?: number): Node[] {
  const roots = (tree?.[0]?.children || []).filter(isFolder);
  if (!path) return roots;
  const parts = path.split(' / ');
  let starts = roots.filter((r) => r.title === parts[0]);
  if (starts.length === 0 && rootIndex !== undefined && Number.isInteger(rootIndex) && rootIndex >= 0 && roots[rootIndex]) starts = [roots[rootIndex]];
  const found: Node[] = [];
  const walk = (node: Node, depth: number) => {
    for (const c of node.children || []) {
      if (!isFolder(c) || c.title !== parts[depth]) continue;
      if (depth === parts.length - 1) found.push(c); else walk(c, depth + 1);
    }
  };
  for (const r of starts) {
    if (parts.length === 1) found.push(r); else walk(r, 1);
  }
  return found;
}

// skip はこのフォルダの中は見ない
function eachBookmark(node: Node, fn: (b: Node) => void, skip?: Node): void {
  for (const c of node.children || []) {
    if (c === skip) continue;
    if (isFolder(c)) eachBookmark(c, fn, skip); else fn(c);
  }
}

// 何をするかを決める。書き換えはしない
// names: パネルに出す対象の名前（押す前に、何が変わるか確かめられるように）
export function planOps(tree: Node[], payload: BookmarkPayload): BookmarkPlan {
  const out: BookmarkPlan = { folderLabel: payload.folder || '（ブックマーク全体）', remove: [], add: [], move: [], createSub: false, names: [] };
  const folders = findFolders(tree, payload.folder, payload.root);
  if (folders.length === 0) { out.error = `フォルダ「${payload.folder}」が見つかりません。何も変えていません。`; return out; }
  const codes = new Set((payload.codes || []).map((c) => String(c).toUpperCase()));

  if (payload.op === 'delete') {
    for (const f of folders) eachBookmark(f, (b) => { if (codes.has(dlsiteCode(b))) { out.remove.push(b.id); out.names.push(String(b.title || b.url)); } });
    return out;
  }

  const target = folders[0];
  out.parentId = target.id;

  if (payload.op === 'add') {
    const have = new Set<string>();
    eachBookmark(target, (b) => { const c = codeOf(b.url); if (c) have.add(c); });
    for (const it of payload.items || []) {
      const c = codeOf(it.code);
      if (!c || have.has(c) || typeof it.url !== 'string' || !DLSITE_RE.test(it.url) || codeOf(it.url) !== c) continue;
      have.add(c);
      out.add.push({ title: String(it.title || c), url: it.url });
      out.names.push(String(it.title || c));
    }
    return out;
  }

  // move
  const subName = (payload.sub || '').trim();
  if (!subName) { out.error = 'まとめる先のフォルダ名が空です。何も変えていません。'; return out; }
  out.sub = subName;
  const sub = (target.children || []).find((c) => isFolder(c) && c.title === subName);
  const have = new Set<string>();
  if (sub) { out.subId = sub.id; eachBookmark(sub, (b) => { const c = codeOf(b.url); if (c) have.add(c); }); } else out.createSub = true;
  eachBookmark(target, (b) => {
    const c = dlsiteCode(b);
    if (c && codes.has(c) && !have.has(c)) { have.add(c); out.move.push(b.id); out.names.push(String(b.title || b.url)); }
  }, sub);
  return out;
}

// パネルに出す名前：最初の limit 件と、残りの数
export function namesText(names: string[], limit = 5): string {
  const list = (names || []).slice(0, limit).map((n) => `・${n}`);
  if ((names || []).length > limit) list.push(`…ほか ${names.length - limit} 件`);
  return list.join('\n');
}

// 書き換えたあとの一言（Ludifolio の画面のボタン「Edge での実行が済んだ」に合わせる）
export function resultText(op: BookmarkPayload['op'], done: BookmarkDone, plan: BookmarkPlan): string {
  const parts: string[] = [];
  if (op === 'delete') parts.push(`${done.removed} 件を消しました。`);
  if (op === 'add') parts.push(`${done.added} 件を足しました。`);
  if (op === 'move') parts.push(`${done.moved} 件を「${plan.sub}」に移しました。`);
  if (done.failed) parts.push(`${done.failed} 件はできませんでした。`);
  parts.push('Ludifolio の画面に戻って「Edge での実行が済んだ」を押してください。');
  return parts.join('\n');
}

// この拡張機能の content script で、Ludifolio が開く www.dlsite.com/maniax/ のページからの頼みか
export function isTrustedSender(sender: Browser.runtime.MessageSender, extensionId: string): boolean {
  try {
    const u = new URL(sender.url as string);
    return sender.id === extensionId && u.origin === 'https://www.dlsite.com' && u.pathname.startsWith('/maniax/');
  } catch (_e) { return false; }
}
