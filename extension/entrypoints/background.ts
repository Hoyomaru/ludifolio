// Ludifolio の service worker。
// - ブックマーク係：お気に入りを実際に書き換える。entrypoints/bookmark-panel.content.ts からの「plan」（何をするか数える）と「apply」（書き換える）だけを受け付ける。
// - AS Patch Finder：lib/apf/fetch.ts から頼まれた通信（決まった 2 つの行き先だけ）。
// - 拡張機能が古いままのとき、自分を読み込み直して、頼まれたページを開き直す（lib/self-update.ts）。
// WXT が組み立てて background.js（service worker）にする。受け口を付けるのは main の中（組み立てのときに、このファイルを読むため）
import { type Browser, browser } from 'wxt/browser';
import type { ApfFetchRequest, ApfFetchResponse } from '../lib/apf/fetch';
import {
  type BookmarkDone, type BookmarkPayload, type BookmarkRequest, type BookmarkResponse, isTrustedSender, parsePayload, planOps,
} from '../lib/bookmark-ops';
import { reopenAfterUpdate, type SelfUpdateRequest, selfUpdate } from '../lib/self-update';

type Sender = Browser.runtime.MessageSender;

// この拡張機能の content script で、Ludifolio が開く www.dlsite.com/maniax/ のページからの頼みだけ受け付ける
const fromDlsite = (sender: Sender) => isTrustedSender(sender, browser.runtime.id);

// お気に入りを書き換えている途中の数（途中で自分を読み込み直さないため）
let writing = 0;

async function apply(payload: BookmarkPayload): Promise<BookmarkResponse> {
  const plan = planOps(await browser.bookmarks.getTree(), payload);
  const done: BookmarkDone = { removed: 0, added: 0, moved: 0, failed: 0 };
  if (plan.error) return { plan, done };
  for (const id of plan.remove) {
    try { await browser.bookmarks.remove(id); done.removed++; } catch (_e) { done.failed++; }
  }
  for (const b of plan.add) {
    try { await browser.bookmarks.create({ parentId: plan.parentId, title: b.title, url: b.url }); done.added++; } catch (_e) { done.failed++; }
  }
  if (plan.move.length > 0) {
    let subId = plan.subId;
    if (plan.createSub) {
      try { subId = (await browser.bookmarks.create({ parentId: plan.parentId, title: plan.sub })).id; } catch (_e) { done.failed += plan.move.length; return { plan, done }; }
    }
    for (const id of plan.move) {
      try { await browser.bookmarks.move(id, { parentId: subId }); done.moved++; } catch (_e) { done.failed++; }
    }
  }
  return { plan, done };
}

// ---------- AS Patch Finder の通信 ----------
// 受け付けるのは、AS か DLsite の作品ページで動くこの拡張機能の content script からの、次の 2 つだけ。
// - DLsite の更新情報の API（GET）
// - Ludifolio へ結果を送る http://127.0.0.1:<port>/api/as-results（POST。AS のページからだけ）
const AS_ORIGINS = ['https://www.anime-sharing.com', 'https://anime-sharing.com'];
function apfPageOf(sender: Sender): 'as' | 'dlsite' | '' {
  try {
    if (sender.id !== browser.runtime.id) return '';
    const u = new URL(sender.url as string);
    if (AS_ORIGINS.includes(u.origin)) return 'as';
    if (u.origin === 'https://www.dlsite.com') return 'dlsite';
  } catch (_e) { /* 読めない送り元は断る */ }
  return '';
}
function apfAllowed(page: 'as' | 'dlsite', req: ApfFetchRequest): boolean {
  let u: URL;
  try { u = new URL(req.url); } catch (_e) { return false; }
  const headers = Object.keys(req.headers || {});
  if (req.method === 'GET') {
    return u.origin === 'https://www.dlsite.com' && u.pathname === '/api/product/maniax/fetchRevision'
      && req.data == null && headers.length === 0;
  }
  if (req.method === 'POST') {
    const port = Number(u.port);
    return page === 'as' && u.protocol === 'http:' && u.hostname === '127.0.0.1' && port >= 1 && port <= 65535
      && u.pathname === '/api/as-results' && u.search === '' && typeof req.data === 'string'
      && headers.every((h) => h === 'Content-Type' || h === 'X-Owned-Token');
  }
  return false;
}
async function apfFetch(req: ApfFetchRequest): Promise<ApfFetchResponse> {
  const ctl = new AbortController();
  let timedOut = false;
  const timer = req.timeout > 0 ? setTimeout(() => { timedOut = true; ctl.abort(); }, req.timeout) : null;
  try {
    const r = await fetch(req.url, { method: req.method, headers: req.headers, body: req.data, credentials: 'omit', redirect: 'error', signal: ctl.signal });
    return { status: r.status, responseText: await r.text() };
  } catch (e) {
    return timedOut ? { timeout: true } : { error: String(e) };
  } finally {
    if (timer) clearTimeout(timer);
  }
}

// 読み込み直しを頼めるのは、Ludifolio が開くページ（AS と DLsite）で動くこの拡張機能の content script だけ。開き直すのも、そのページだけ
function mayReload(sender: Sender, req: SelfUpdateRequest): boolean {
  if (!apfPageOf(sender) || typeof req.want !== 'string' || typeof req.url !== 'string') return false;
  try { return new URL(req.url).origin === new URL(sender.url as string).origin; } catch (_e) { return false; }
}

export default defineBackground(() => {
  browser.runtime.onInstalled.addListener(() => { reopenAfterUpdate().catch((e) => console.error('[Ludifolio] ページを開き直せませんでした', e)); });
  browser.runtime.onMessage.addListener((m: unknown, sender, sendResponse) => {
    const msg = m as ApfFetchRequest | BookmarkRequest | SelfUpdateRequest | undefined;
    if (msg && msg.type === 'self-update') {
      if (!sender.tab || !mayReload(sender, msg)) { sendResponse({ reloading: false }); return false; }
      selfUpdate(msg, sender.tab, () => writing > 0).then(sendResponse, () => sendResponse({ reloading: false }));
      return true;
    }
    if (msg && msg.type === 'apf-fetch') {
      const page = apfPageOf(sender);
      if (!page || !apfAllowed(page, msg)) { sendResponse({ error: 'この行き先には送れません' }); return false; }
      apfFetch(msg).then(sendResponse);
      return true;
    }
    // ここから下はブックマーク係（plan・apply だけ。DLsite の maniax のページで #gpt-bookmarks= を読んだ bookmark-panel.content.ts から）
    const payload = msg ? parsePayload(msg.hash) : null;
    if (!msg || !fromDlsite(sender) || !payload) return false;
    if (msg.type === 'plan') {
      browser.bookmarks.getTree().then((t) => sendResponse({ plan: planOps(t, payload) }), (e) => sendResponse({ error: String(e) }));
      return true;
    }
    if (msg.type === 'apply') {
      writing++;
      apply(payload).finally(() => { writing--; }).then(sendResponse, (e) => sendResponse({ error: String(e) }));
      return true;
    }
    return false;
  });
});
