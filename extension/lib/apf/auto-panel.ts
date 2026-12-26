// 自動検索：作品コード（RJ番号など）を1件ずつ検索して、見つかったスレッドのURLを集める（AS の検索のページのパネル）
//   開き方: https://www.anime-sharing.com/search/#apf-auto            … パネルだけ開く
//           https://www.anime-sharing.com/search/#apf-auto=RJ01,RJ02 … このリストで検索対象を置き換えて開く
//   （# より後ろはサーバーに送られないので、リストそのものがASに渡ることはありません）
import { browser } from 'wxt/browser';
import { SEARCHING_QUESTION } from '../self-update';
import { addCss, addStyle, badge, el, FETCH_TIMEOUT_MS, fmtDate, nextPageUrl } from './dom';
import { bgFetch } from './fetch';
import {
  canFinishNow, compareLocal, cutCode, dayOf, diffResults, droppedCodes, errorResult, FLOOD_MAX_TIMES, floodWaitMs, hasCodeIn, isStoreCode, LIST_SEL, markActive,
  mergeChanges, needsRevisions, orphanCodes, parseOwnedList, parseRest, rankThreads, retryAfterSec, returnNote, returnPayload, returnTarget, ROW_SEL, saveNote, searchPageKind,
  setReturnTarget, splitRest, splitReturn, titleKeyword, titleMatches,
} from './parse';
import { LOCAL_KEY, MARKS_KEY } from './store';
import type { ApfListName, ApfLocal, ApfLocalCmp, ApfResult, ApfThread } from './types';
import {
  type ApfContext, changeText, CMP_TEXT, cmpBadge, dlsiteUrl, LIST_NAMES, latestBadge, MARK_TEXT, markButtons,
} from './works';

const CODE_RE_G = /\b(?:RJ|VJ|BJ|RE)\d{6,8}\b/gi;
const MAX_RESULT_PAGES = 3;      // 1作品あたり見る検索結果のページ数
const LOCK_KEY = 'apf-auto-lock';
const LOCK_TTL_MS = 90000;  // ロックの期限（裏のタブではタイマーが遅れるので、待ちの中でも更新する）
// 送るのはいつもリスト全部の結果なので、1 件ごとには送らず、30 秒に 1 回までにする（リストが大きいと、
// 送るたびに Ludifolio が全部を読み直して画面が止まるため）。最初の 1 件と、止めたとき・終わったときは必ず送る
const OWNED_SEND_EVERY_MS = 30 * 1000;

// 列：作品コード・種類・見つけ方・最新・バージョン・パッチ/翻訳・新着/更新・URL・タイトル・印・リスト・手元の版・手元と比べて・
// 投稿日・DLsite の更新日・DLsite の版（最後の 2 つは、更新情報を取った作品の、最新のスレッドの行だけ。いちばん新しい更新のもの）
// （Ludifolio の「ASの結果を読み込む」は見出しの名前で列を探す。後ろに列を足すのはかまわない）
const TSV_HEAD = ['作品コード', '種類', '見つけ方', '最新', 'バージョン', 'パッチ/翻訳', '新着/更新', 'URL', 'タイトル',
  '印', 'リスト', '手元の版', '手元と比べて', '投稿日', 'DLsite の更新日', 'DLsite の版'];

const autoCss = `
  .apf-auto{margin:0 0 14px;padding:10px 12px;border:1px solid rgba(127,127,127,.4);border-radius:6px;font-size:13px}
  .apf-auto h3{margin:0 0 6px;font-size:15px}
  .apf-auto .apf-row{display:flex;flex-wrap:wrap;gap:8px;align-items:center;margin:6px 0}
  .apf-auto button,.apf-auto select,.apf-auto input{font:inherit;padding:3px 8px;border-radius:4px;
    border:1px solid rgba(127,127,127,.5);background:transparent;color:inherit}
  .apf-auto button{cursor:pointer}
  .apf-auto button.apf-primary{background:#15803d;color:#fff;border-color:#15803d;font-weight:bold}
  .apf-auto input[type=number]{width:4.5em}
  .apf-auto textarea{width:100%;min-height:90px;font:12px monospace;box-sizing:border-box;
    background:transparent;color:inherit;border:1px solid rgba(127,127,127,.5);border-radius:4px}
  .apf-auto .apf-prog{height:6px;border-radius:3px;background:rgba(127,127,127,.25);overflow:hidden}
  .apf-auto .apf-prog > div{height:100%;background:#16a34a}
  .apf-auto table{border-collapse:collapse;width:100%;margin-top:6px}
  .apf-auto td,.apf-auto th{border-top:1px solid rgba(127,127,127,.25);padding:4px 6px;vertical-align:top;text-align:left}
  .apf-auto td.apf-code{white-space:nowrap;font-family:monospace}
  .apf-auto .apf-t{margin:1px 0}
  .apf-auto .apf-t a{word-break:break-all}
  .apf-auto .apf-weak{opacity:.6}
  .apf-auto .apf-msg{opacity:.85}
  .apf-auto .apf-new{background:#c2410c;color:#fff;border-color:#c2410c;font-weight:bold;white-space:normal}
  .apf-auto .apf-mks{display:flex;gap:4px;margin-top:4px}
  .apf-auto input.apf-local{width:7.5em;margin-top:4px;font-size:11px;padding:1px 4px}
  .apf-auto tr.apf-marked td{opacity:.55}
`;

// 「多すぎる」と言われた（sec 秒待つ）
class Flood extends Error {
  constructor(readonly sec: number) { super('flood'); }
}

function importCodes(text: string): string[] {
  return [...new Set((text.match(CODE_RE_G) || []).map(s => s.toUpperCase()))];
}
// 「RJ番号 [タブ] 作品名」の行から作品名を読む。作品コードごとの作品名
function importTitles(text: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of text.split(/\r?\n/)) {
    const m = line.match(/^\s*((?:RJ|VJ|BJ|RE)\d{6,8})\t+(.+?)\s*$/i);
    if (m) out[m[1].toUpperCase()] = m[2];
  }
  return out;
}

// 裏のタブでも止まりにくい待ち時間（ブラウザは裏タブの setTimeout を1分おきまで遅らせることがあるため Worker を使う）。
// Worker は初めて待つときに作る。作れない・あとで失敗したときは setTimeout で待つ（待ったまま止まらないように）
let sleepWorker: Worker | null = null;
let sleepWorkerUrl = '', sleepWorkerTried = false, sleepSeq = 0;
const sleepWaits = new Map<number, () => void>();
function stopSleepWorker() {
  try { sleepWorker?.terminate(); } catch {}
  if (sleepWorkerUrl) URL.revokeObjectURL(sleepWorkerUrl);
  sleepWorker = null; sleepWorkerUrl = '';
  // 待っているものは、すぐ終わらせる（呼ぶ側は時刻を見て、足りなければまた待つ）
  for (const res of sleepWaits.values()) res();
  sleepWaits.clear();
}
function getSleepWorker(): Worker | null {
  if (sleepWorkerTried) return sleepWorker;
  sleepWorkerTried = true;
  try {
    sleepWorkerUrl = URL.createObjectURL(new Blob(['onmessage=e=>setTimeout(()=>postMessage(e.data.id),e.data.ms)'], { type: 'text/javascript' }));
    const w = new Worker(sleepWorkerUrl);
    w.onmessage = e => { sleepWaits.get(e.data)?.(); sleepWaits.delete(e.data); };
    w.onerror = () => stopSleepWorker();
    sleepWorker = w;
  } catch { stopSleepWorker(); }
  return sleepWorker;
}
function sleep(ms: number): Promise<void> {
  return new Promise(res => {
    const w = getSleepWorker();
    if (!w) { setTimeout(res, ms); return; }
    const id = ++sleepSeq;
    sleepWaits.set(id, res);
    w.postMessage({ id, ms });
  });
}

// 自動検索の仕組みを用意する。パネルは open で開く（URL の # が #apf-auto・#apf-owned のとき。その # を渡す）
export function createAutoPanel(ctx: ApfContext): { open: (hash: string) => void } {
  const { data, revs } = ctx;
  const auto = data.auto;
  revs.sleep = sleep;
  const tabId = Math.random().toString(36).slice(2);
  let running = false, stopReq = false, panelView = 'unmarked';
  // 自動検索のパネル
  let panel: HTMLElement | null = null;
  let lockTimer: ReturnType<typeof setInterval> | undefined;
  let stopCtl: AbortController | null = null;         // 「一時停止」で、待っている検索の通信も打ち切る
  let returnFailed = false;   // 今回の検索で、Ludifolio に結果が届かなかったか（あとで届けば下ろす）
  let blockedToken = '';      // Ludifolio に断られた合言葉（起動し直した）。この送り先には、もう送らない
  const returnBlocked = () => !!blockedToken && returnTarget(auto, Date.now())?.token === blockedToken;
  const sendNote = () => returnNote(returnFailed, returnBlocked(), auto.list);
  let ownedSentAt = 0, ownedUnsent = false;
  let msgText = '';
  let saveFailed = '';        // 保存できなかったときの一言（保存できれば空）
  // 貼り付け欄の開閉と、入力中の文字（パネルを作り直しても消えないように覚えておく）
  let pasteOpen = false, pasteText = '';

  // 保存できなかったら、次に保存できるまで知らせの後ろに出し続ける（検索の途中は、知らせが 1 秒ごとに変わるため）
  data.onSave = e => {
    const next = e ? saveNote(e.message) : '';
    if (next === saveFailed) return;
    saveFailed = next;
    autoMsg(msgText);
  };
  const mutateAuto = data.mutateAuto.bind(data);

  // 「一時停止」：止める印を立て、待っている通信を打ち切る
  function requestStop() { stopReq = true; stopCtl?.abort(); }

  function autoMsg(t: string) {
    msgText = t;
    const m = panel?.querySelector('.apf-msg');
    if (m) m.textContent = t + sendNote() + saveFailed;
  }

  // 止めるボタンにすぐ反応できるよう、1秒ずつ待つ。待っている間もロックを更新する。label は待っている間に出す文
  async function wait(ms: number, label?: string) {
    const end = Date.now() + ms;
    while (!stopReq && Date.now() < end) {
      if (label) autoMsg(`${label}（あと${Math.ceil((end - Date.now()) / 1000)}秒）`);
      if (running) beatLock();
      await sleep(Math.min(1000, end - Date.now()));
    }
  }

  // 同じ検索を2つのタブで同時に走らせない（ロックは localStorage。www あり・なしは別のページなので、それぞれ）
  function lockHeldByOther(): boolean {
    try {
      const l = JSON.parse(localStorage.getItem(LOCK_KEY) as string);
      return !!l && l.id !== tabId && Date.now() - l.ts < LOCK_TTL_MS;
    } catch { return false; }
  }
  // 検索の途中か（このタブか、ほかのタブ）。途中なら理由を出して true を返す（what は「止めてから〜してください」の部分）。
  // リストや結果の保存は全部のタブで 1 つなので、ほかのタブで検索している間に入れ替えると、そのタブの検索の対象まで変わる
  function searching(what: string): boolean {
    const other = !running && lockHeldByOther();
    if (running || other) autoMsg(`${other ? '別のタブで検索中です。そのタブの検索を' : ''}止めてから${what}ください。`);
    return running || other;
  }
  function beatLock() { try { localStorage.setItem(LOCK_KEY, JSON.stringify({ id: tabId, ts: Date.now() })); } catch {} }
  function takeLock() {
    beatLock();
    lockTimer = setInterval(beatLock, 5000);
  }
  function releaseLock() {
    clearInterval(lockTimer);
    try { if (JSON.parse(localStorage.getItem(LOCK_KEY) as string)?.id === tabId) localStorage.removeItem(LOCK_KEY); } catch {}
  }
  // 拡張機能を読み込み直してよいかを聞かれたら、検索の途中かを答える（lib/self-update.ts）
  browser.runtime.onMessage.addListener((m: unknown, _sender, sendResponse) => {
    if ((m as { type?: string } | undefined)?.type === SEARCHING_QUESTION) sendResponse(running);
  });
  // タブを閉じたら、すぐにほかのタブで始められるようにする
  window.addEventListener('pagehide', () => { if (running) { requestStop(); releaseLock(); } stopSleepWorker(); });

  function isFresh(code: string): boolean {
    const r = auto.results[code];
    if (!r || r.error || Date.now() - r.at >= auto.staleDays * 86400000) return false;
    // RJ番号で見つからず、あとから作品名が読み込まれた作品は、作品名で探し直す
    if (auto.useTitles && !r.keyword && !r.threads.some(t => t.hasCode) && titleKeyword(auto.titles[code])) return false;
    return true;
  }
  const pending = () => auto.queue.filter(c => !isFresh(c));

  // ---- 1件分の検索 ----
  // AS が答えないときは FETCH_TIMEOUT_MS で打ち切る（TimeoutError）。「一時停止」でも打ち切る（AbortError）
  async function fetchDoc(url: string): Promise<Document> {
    const signals = [AbortSignal.timeout(FETCH_TIMEOUT_MS)];
    if (stopCtl) signals.push(stopCtl.signal);
    let res: Response;
    try {
      res = await fetch(url, { credentials: 'same-origin', signal: AbortSignal.any(signals) });
    } catch (e) {
      if ((e as Error)?.name === 'TimeoutError') throw new Error(`ASが ${FETCH_TIMEOUT_MS / 1000} 秒答えませんでした`);
      throw e;
    }
    // 429 は「多すぎる」、503 はメンテナンス中など。言われた待ち時間（Retry-After）があればそれだけ待つ
    if (res.status === 429 || res.status === 503) throw new Flood(retryAfterSec(res.headers.get('Retry-After')) ?? (res.status === 429 ? 300 : 60));
    if (!res.ok) throw new Error('HTTP ' + res.status);
    const doc = new DOMParser().parseFromString(await res.text(), 'text/html');
    // 「〇秒待ってください」はエラー表示の枠に出る（検索結果の本文に同じ文があっても反応しないように枠だけ見る）
    const notice = [...doc.querySelectorAll('.blockMessage, .overlay-content')].map(e => e.textContent).join(' ');
    const m = notice.match(/wait at least (\d+) seconds?/i);
    if (m) throw new Flood(Number(m[1]));
    return doc;
  }

  // into はスレッドの番号ごと（同じスレッドはまとめる）
  function parseResultRows(doc: Document, code: string, into: Map<string, ApfThread>) {
    if (searchPageKind(doc) === 'unknown') throw new Error('検索結果のページを読めませんでした（確認の画面か、ページの形が変わったかもしれません）');
    for (const li of doc.querySelectorAll(`${LIST_SEL} > ${ROW_SEL}`)) {
      const a = li.querySelector('.contentRow-title a');
      const href = a?.getAttribute('href') || '';
      const m = href.match(/^(\/threads\/[^/]*?\.?(\d+))\//);
      if (!m) continue;                                     // プロフィール投稿などは対象外
      const id = m[2];
      const title = (li.querySelector<HTMLAnchorElement>('a.thread-thumbnail-link')?.title || a?.textContent || '').replace(/\s+/g, ' ').trim();
      const minor = [...li.querySelectorAll('.contentRow-minor li')].map(x => (x.textContent || '').trim());
      const kind: ApfThread['kind'] = minor.some(t => t === 'Thread') ? 'thread' : 'post';
      const time = li.querySelector<HTMLElement>('time[data-timestamp]');
      const forum = li.querySelector('.contentRow-minor a[href^="/forums/"]')?.textContent?.trim() || '';
      const cur = into.get(id);
      const t: ApfThread = {
        url: location.origin + m[1] + '/',
        title,
        kind,
        forum,
        posted: kind === 'thread' && time ? Number(time.dataset.timestamp) : (cur?.posted || 0),
        hasCode: hasCodeIn(title, code) || hasCodeIn(href, code) || cutCode(title, code),
      };
      if (!cur) into.set(id, t);
      else {
        if (kind === 'thread') Object.assign(cur, { kind, posted: t.posted || cur.posted });
        cur.hasCode = cur.hasCode || t.hasCode;
        if (title.length > cur.title.length) cur.title = title;
      }
    }
  }

  async function searchCode(code: string): Promise<ApfThread[]> {
    const threads = new Map<string, ApfThread>();
    let url: string | null = `${location.origin}/search/search?keywords=${encodeURIComponent(code)}`;
    for (let p = 0; url && p < MAX_RESULT_PAGES; p++) {
      if (p) await sleep(2000);
      const doc = await fetchDoc(url);
      parseResultRows(doc, code, threads);
      url = nextPageUrl(doc);
    }
    return [...threads.values()];
  }

  // 作品名で検索（スレッドのタイトルだけを対象に、1ページ目だけ）。すでに見つかっているURLは除く。
  async function searchTitle(keyword: string, code: string, known: ApfThread[]): Promise<ApfThread[]> {
    const found = new Map<string, ApfThread>();
    const doc = await fetchDoc(`${location.origin}/search/search?keywords=${encodeURIComponent(keyword)}&c[title_only]=1`);
    parseResultRows(doc, code, found);
    const have = new Set(known.map(t => t.url));
    return [...found.values()]
      .filter(t => !have.has(t.url) && titleMatches(t.title, keyword))
      .map(t => Object.assign(t, { byTitle: true }));
  }

  async function runAuto() {
    if (running) return;
    if (lockHeldByOther()) { autoMsg('別のタブで検索中です。そちらを止めるか閉じてから開始してください。'); return; }
    running = true; stopReq = false; returnFailed = false;
    stopCtl = new AbortController();
    takeLock();
    renderPanel();
    let floods = 0;
    // 今回すでに試した作品。日数が0のときや、エラーが続く作品があっても、同じ作品に戻らず先へ進むため
    const tried = new Set<string>();
    const nextCode = () => pending().find(c => !tried.has(c));
    try {
      while (!stopReq) {
        // ほかのタブが検索を始めていたら（このタブのロックが切れていた間など）、こちらは止まる
        if (lockHeldByOther()) { autoMsg('別のタブで検索が始まったので、このタブの検索を止めました。'); break; }
        beatLock();
        const code = nextCode();
        if (!code) {
          const errors = auto.queue.filter(c => auto.results[c]?.error).length;
          const text = !tried.size ? `${auto.queue.length}件とも ${auto.staleDays}日以内に検索済みです。`
            : errors ? `すべて検索しました（エラー ${errors}件。「開始」でもう一度試せます）。` : 'すべて検索しました。';
          const all = await fillRevisions(text);
          if (returnTarget(auto, Date.now()) && !returnBlocked()) autoMsg(`${text}結果を Ludifolio に送っています…`);
          const sent = await sendToOwned(true);
          autoMsg(text + (all ? '' : 'DLsite の更新情報は、途中で止めました。') + sent +
            (tried.size ? '' : '検索し直すときは、「日以内に検索した作品は飛ばす」の日数を減らしてください。'));
          break;
        }
        autoMsg(`${code} を検索中…`);
        const prev = auto.results[code];
        try {
          // お店の番号はスレッドに書かれないので、番号では探さず、作品名だけで探す（作品名検索を切っていても）
          const store = isStoreCode(code);
          if (store && !titleKeyword(auto.titles[code])) throw new Error('作品名が短すぎるか、わからないので検索できません');
          const threads = store ? [] : await searchCode(code);
          // RJ番号の入ったスレッドが無ければ、作品名でも探す
          const kw = (store || auto.useTitles) && !threads.some(t => t.hasCode) ? titleKeyword(auto.titles[code]) : '';
          if (kw && store) threads.push(...await searchTitle(kw, code, []));
          else if (kw) {
            await wait(auto.interval * 1000, '作品名でも検索するまで待機中');
            if (stopReq) break;          // 途中で止めたら、この作品は次回やり直す
            autoMsg(`${code} を作品名でも検索中…`);
            threads.push(...await searchTitle(kw, code, threads));
          }
          // 比べるのに要るなら、DLsite の更新情報を取る（取れなくても検索結果は残す）
          let rv = revs.cached(code);
          if (!revs.fresh(code) && needsRevisions(code, rankThreads(threads, rv), localOf(code), rv, auto.list === 'owned')) {
            autoMsg(`${code} の DLsite 更新情報を取得中…`);
            try { rv = await revs.get(code); } catch {}
          }
          const diff = diffResults(prev, threads, rv);
          if (diff) diff.at = Date.now();     // 「確認済み」の印を、これより前に付けたものなら外すため
          const changes = mergeChanges(prev?.changes, diff);
          const found: ApfResult = Object.assign({ at: Date.now(), threads }, kw ? { keyword: kw } : {}, changes ? { changes } : {});
          mutateAuto(a => { a.results[code] = found; });
          floods = 0;
        } catch (e) {
          // 「一時停止」で通信を打ち切ったものはエラーにしない（この作品は次回やり直す）
          if (stopReq) break;
          if (e instanceof Flood) {
            floods++;
            // 続けて何度も断られる（メンテナンス中など）ときは、待ち続けずに止める
            if (floods >= FLOOD_MAX_TIMES) {
              autoMsg(`ASに続けて ${floods} 回「多すぎる」か「使えない」と言われたので止めました。時間をおいて「開始」を押してください。`);
              break;
            }
            // 待つ時間は言われた秒数より少し長めに。続けて言われたら間隔も広げる
            if (floods >= 2) mutateAuto(a => { a.interval = Math.min(60, a.interval + 4); });
            await wait(floodWaitMs(e.sec, floods), '検索が多すぎるとASに言われたので待っています');
            continue;
          }
          // エラーでも、前に見つけたスレッドと、まだ消していない新着・更新の印は残す
          const failed = errorResult(prev, (e as Error)?.message || e, Date.now());
          mutateAuto(a => { a.results[code] = failed; });
          if (/HTTP 40[13]/.test(failed.error || '')) {
            autoMsg('ASに断られました（' + failed.error + '）。このページを開き直して、普通に見られるか確かめてから再開してください。');
            break;
          }
        }
        tried.add(code);   // 「多すぎる」で待った作品はここに来ないので、もう一度検索される
        refreshPanel();
        sendToOwnedSoon();
        if (nextCode()) await wait(auto.interval * 1000, '次の検索まで待機中');
      }
    } finally {
      running = false;
      stopCtl = null;
      // 間引いてまだ送っていない結果があれば、止めたときに送る（すべて検索したときは、上で送り済み）
      if (ownedUnsent) sendToOwned(false);
      releaseLock();
      if (stopReq) autoMsg('一時停止しました。「開始」で続きから再開します。');
      renderPanel();
    }
  }

  // 前に検索した結果のうち、比べるのに DLsite の更新情報が要るのに、まだないか古いものを取る。検索し終えてから、送る前に呼ぶ。
  // 手元の版は検索したあとに変わる・わかることがあり、最近検索済みの作品は検索のときに取りに行かないため（「持っている」だけ）。
  // text は知らせの頭。戻り値: 最後まで進んだか（「一時停止」で止めたら false。検索は済んでいるので、止めた印は下ろす）
  async function fillRevisions(text: string): Promise<boolean> {
    if (auto.list !== 'owned') return true;
    const locals = data.readLocals();
    const codes = auto.queue.filter(c => {
      const threads = auto.results[c]?.threads;
      if (!threads?.length || revs.fresh(c)) return false;
      const rv = revs.cached(c);
      return needsRevisions(c, rankThreads(threads, rv), locals[c]?.v || '', rv, true);
    });
    await revs.getAll(codes, i => {
      if (stopReq) return false;
      beatLock();
      autoMsg(`${text}手元のものと比べるために、DLsite の更新情報を取得中…（${i + 1}/${codes.length}件）`);
      return true;
    });
    const all = !stopReq;
    stopReq = false;
    return all;
  }

  // ---- Ludifolio（Web の画面）へ直接送る ----
  //   #apf-owned=… か #apf-auto=… に &apf-return=<port>.<合言葉> を付けて開いたときだけ。届かなくても検索は続け、結果はパネルと TSV に残る
  function sendToOwnedSoon(now = Date.now()) {
    ownedUnsent = true;
    if (now - ownedSentAt < OWNED_SEND_EVERY_MS) return;
    sendToOwned(false);
  }
  // done はすべて検索し終えたか。返すのは知らせに付ける一言。
  // 届かなかったら returnFailed を立てる。知らせは autoMsg が毎回後ろに付ける（returnNote）
  async function sendToOwned(done: boolean): Promise<string> {
    ownedSentAt = Date.now(); ownedUnsent = false;
    const r = returnTarget(auto, Date.now());
    if (!r || returnBlocked()) return '';
    const x = await bgFetch({
      method: 'POST',
      url: `http://127.0.0.1:${r.port}/api/as-results`,
      headers: { 'Content-Type': 'application/json', 'X-Owned-Token': r.token },
      data: JSON.stringify(returnPayload(TSV_HEAD, exportRows(), done, auto.list)),
      timeout: 15000,
    });
    // 届いたら、前に届かなかった印を下ろす（届くようになったのに「届きませんでした」と出し続けない）
    if (x.kind === 'load' && x.status === 200) {
      const was = returnFailed;
      returnFailed = false;
      if (was && !done) autoMsg(msgText);
      return done ? '（Ludifolio に送りました）' : '';
    }
    // 合言葉を断られた（Ludifolio を起動し直した）ら、この送り先にはもう送らない（毎回すべての結果を送り直さない）
    if (x.kind === 'load' && x.status === 403) { blockedToken = r.token; autoMsg(msgText); return ''; }
    const first = !returnFailed;
    returnFailed = true;
    if (first && !done) autoMsg(msgText);
    return '';
  }

  // Ludifolio から開いたのに、全部が最近検索済みで「開始」を押せないとき：今ある結果を、調べ終わったものとして送る
  // （送らないと、Ludifolio は結果を待ったままになる）。検索するものがないので、runAuto は AS には何も聞かない
  function finishIfNothingLeft() {
    if (canFinishNow(auto, pending().length, Date.now())) runAuto();
  }

  // ---- 書き出し ----
  // 今のリストの全部の作品を、TSV_HEAD と同じ並びの行で返す（見つからなかった作品も 1 行）
  function exportRows(): string[][] {
    const lines: string[][] = [];
    const marks = data.readMarks(), locals = data.readLocals();
    const listName = ({ owned: '持っている', wish: '気になる' } as Record<ApfListName, string>)[auto.list];
    for (const c of auto.queue) {
      const r = auto.results[c];
      const mk = markActive(marks[c], r);
      const local = locals[c]?.v || '';
      const tail = [mk ? MARK_TEXT[mk].replace('✓ ', '') : '', listName, local];
      const blank = (what: string) => [c, what, '', '', '', '', '', '', '', ...tail, '', '', '', ''];
      if (!r) { lines.push(blank('未検索')); continue; }
      if (!r.threads.length) { lines.push(blank(r.error ? 'エラー' : 'なし')); continue; }
      const ch = r.changes ? changeText(r.changes) : '';
      const rv = revs.cached(c);
      for (const t of rankThreads(r.threads, rv).list) {
        lines.push([c, t.kind === 'thread' ? 'スレッド' : '投稿内',
          t.hasCode ? 'コード' : t.byTitle ? '作品名' : 'そのほか', t.isLatest ? '★' : '',
          t.version ? 'v' + t.version : t.dateVer || '', t.isPatch ? '○' : '', t.isLatest ? ch : '', t.url, t.title,
          ...tail, t.isLatest && local ? CMP_TEXT[compareLocal(local, t, rv)] : '',
          t.posted ? dayOf(t.posted) : '', (t.isLatest && rv?.[0]?.date) || '', (t.isLatest && rv?.[0]?.version) || '']);
      }
    }
    return lines;
  }
  function saveTsv() {
    const rows = [TSV_HEAD, ...exportRows()];
    const tsv = rows.map(r => r.map(x => String(x).replace(/[\t\r\n]+/g, ' ')).join('\t')).join('\r\n');
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob(['﻿' + tsv], { type: 'text/tab-separated-values' }));
    const d = new Date();
    a.download = `as-search-${d.getFullYear()}${String(d.getMonth() + 1).padStart(2, '0')}${String(d.getDate()).padStart(2, '0')}.tsv`;
    document.body.appendChild(a); a.click(); a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 5000);
  }

  // ---- 画面 ----
  const localOf = (code: string) => data.readLocals()[code]?.v || '';

  // 手元の版とASの最新を比べた結果（持っている作品のリストで使う）
  function localCmp(code: string, local: string | undefined): ApfLocalCmp | null {
    const r = auto.results[code];
    if (!local || !r?.threads.length) return null;
    const rv = revs.cached(code);
    return compareLocal(local, rankThreads(r.threads, rv).latest, rv);
  }

  // 件数の集計（パネルの見出しと、検索中の部分更新で使う）
  function panelStats() {
    const total = auto.queue.length;
    const left = pending().length;
    const marks = data.readMarks(), locals = data.readLocals();
    const found = auto.queue.filter(c => auto.results[c]?.threads.length);
    const staleMs = auto.staleDays * 86400000;
    return {
      total, left, done: total - left,
      found: found.length,
      urls: auto.queue.reduce((n, c) => n + (auto.results[c]?.threads.length || 0), 0),
      errors: auto.queue.filter(c => auto.results[c]?.error).length,
      changed: auto.queue.filter(c => auto.results[c]?.changes).length,
      // 見つかった作品のうち、「確認済み」「見送り」の印が付いていないもの
      unmarked: found.filter(c => !markActive(marks[c], auto.results[c])).length,
      // 前に検索してから日数がたって、もう一度検索する時期になった作品
      stale: auto.queue.filter(c => { const r = auto.results[c]; return r && !r.error && Date.now() - r.at >= staleMs; }).length,
      newer: auto.list === 'owned' ? auto.queue.filter(c => localCmp(c, locals[c]?.v) === 'newer').length : 0,
      etaMin: Math.ceil(left * (auto.interval + 1.5) / 60),
    };
  }
  type Stats = ReturnType<typeof panelStats>;
  const summaryText = (s: Stats) =>
    `対象 ${s.total}件 ／ 検索済み ${s.done}件 ／ 見つかった作品 ${s.found}件（スレッド ${s.urls}件・未確認 ${s.unmarked}件）` +
    (s.newer ? ` ／ 手元より新しい版あり ${s.newer}件` : '') +
    (s.changed ? ` ／ 新着・更新あり ${s.changed}件` : '') +
    (s.errors ? ` ／ エラー ${s.errors}件` : '') +
    (s.stale ? ` ／ ${auto.staleDays}日たって再検索の時期 ${s.stale}件` : '') +
    (s.left ? ` ／ 残り ${s.left}件（約${s.etaMin}分）` : '');
  const progWidth = (s: Stats) => `${s.total ? (s.done / s.total) * 100 : 0}%`;

  // 検索中は、件数・進み具合・結果の表だけを差し替える。
  // パネル全体を作り直すと、開いていた貼り付け欄が閉じたり、入力中の欄からフォーカスが外れたりするため
  // force でないときは、手元の版を入力中なら表は差し替えない（入力中の文字が消えないように）
  function refreshPanel(force = false) {
    const sum = panel?.querySelector('.apf-sum');
    const res = panel?.querySelector('.apf-res');
    const prog = panel?.querySelector<HTMLElement>('.apf-prog > div');
    if (!sum || !res || !prog) { renderPanel(); return; }
    const s = panelStats();
    sum.textContent = summaryText(s);
    prog.style.width = progWidth(s);
    if (!force && res.contains(document.activeElement) && document.activeElement?.tagName === 'INPUT') return;
    res.replaceChildren(resultTable());
  }

  function renderPanel() {
    if (!panel) return;
    const s = panelStats();
    const { total, left, done, changed } = s;
    const titleCount = auto.queue.filter(c => auto.titles[c]).length;
    // どちらのリストにも入っていない作品（片方のリストの結果は、もう片方を選んでいても消さない）
    const other: ApfListName = auto.list === 'owned' ? 'wish' : 'owned';
    const orphans = orphanCodes(auto.results, [...auto.queue, ...auto.lists[other]], auto.titles);

    const listSel = el('select', { onchange: e => switchList(e.target.value as ApfListName) },
      ...(Object.entries(LIST_NAMES) as [ApfListName, string][]).map(([v, t]) => el('option', { value: v, ...(auto.list === v ? { selected: '' } : {}) },
        `${t}（${(v === auto.list ? auto.queue : auto.lists[v]).length}件）`)));

    const startBtn = running
      ? el('button', { type: 'button', onclick: () => { requestStop(); autoMsg('止めています…'); } }, '一時停止')
      : el('button', { type: 'button', class: 'apf-primary', onclick: () => { runAuto(); }, ...(left ? {} : { disabled: '' }) },
          done ? '続きから開始' : '開始');

    const num = (key: 'interval' | 'staleDays', min: number, max: number, label: string, unit: string) => el('label', {}, label + ' ',
      el('input', { type: 'number', min, max, value: auto[key], oninput: e => {
        const v = Number(e.target.value);
        if (v >= min && v <= max) mutateAuto(a => { a[key] = v; });
      } }), unit);

    const ta = el('textarea', { oninput: e => { pasteText = e.target.value; } }) as HTMLTextAreaElement;
    ta.value = pasteText;
    const paste = el('div', { style: pasteOpen ? '' : 'display:none' },
      el('div', {}, 'RJ番号を貼り付けてください（ほかの文字が混ざっていてもOK）。検索対象がこのリストに置き換わります。前回までの検索結果は残ります。' +
        '「RJ番号 [タブ] 作品名」の行なら作品名も読み込み、RJ番号で見つからないときに作品名でも検索します（Ludifolio の「持っていない作品を AS で検索」がこの形でコピーします）。'),
      ta,
      el('div', { class: 'apf-row' },
        el('button', { type: 'button', onclick: () => {
          const text = ta.value;
          const codes = importCodes(text);
          if (!codes.length) { autoMsg('RJ番号が見つかりませんでした。'); return; }
          if (searching('入れ替えて')) return;
          const titles = importTitles(text);
          mutateAuto(a => { Object.assign(a.titles, titles); });
          pasteOpen = false; pasteText = '';
          setQueue(codes);
          const n = Object.keys(titles).length;
          if (n) autoMsg(`${msgText}（作品名 ${n}件も読み込みました）`);
        } }, 'このリストにする')));

    const views: [string, string][] = [['unmarked', '未確認の作品（見つかったもののうち印なし）'], ['found', '見つかった作品'], ['changed', '新着・更新あり'],
      ...(auto.list === 'owned' ? [['newer', '手元より新しい版あり'] as [string, string]] : []),
      ['marked', '確認済み・見送り'], ['none', '見つからなかった作品'], ['todo', 'まだの作品'], ['all', 'すべて']];
    if (!views.some(([v]) => v === panelView)) panelView = 'unmarked';
    const view = el('select', { onchange: e => { panelView = e.target.value; renderPanel(); } },
      ...views.map(([v, t]) => el('option', { value: v, ...(panelView === v ? { selected: '' } : {}) }, t)));

    panel.replaceChildren(
      el('h3', {}, '自動検索（作品コードで順番に検索）'),
      el('div', { class: 'apf-row' }, el('label', {}, 'リスト ', listSel),
        auto.list === 'owned' ? el('span', { class: 'apf-weak' },
          'Ludifolio の更新の画面の「AS で更新を調べる」で入ります。手元の版を入れると、ASの最新と比べます。') : null),
      el('div', { class: 'apf-row apf-sum' }, summaryText(s)),
      el('div', { class: 'apf-prog' }, el('div', { style: `width:${progWidth(s)}` })),
      el('div', { class: 'apf-row' },
        startBtn,
        num('interval', 3, 60, '間隔', '秒'),
        num('staleDays', 0, 365, '', '日以内に検索した作品は飛ばす'),
        el('button', { type: 'button', onclick: () => { pasteOpen = !pasteOpen; paste.style.display = pasteOpen ? '' : 'none'; } }, 'RJ番号を貼り付け…')),
      el('div', { class: 'apf-row' },
        el('label', {},
          el('input', { type: 'checkbox', ...(auto.useTitles ? { checked: '' } : {}),
            onchange: e => { const on = e.target.checked; mutateAuto(a => { a.useTitles = on; }); } }),
          ` RJ番号で見つからないときは作品名でも検索する（作品名 ${titleCount}/${total}件 読み込み済み）`)),
      paste,
      el('div', { class: 'apf-row' },
        el('button', { type: 'button', onclick: saveTsv }, 'ファイルに保存（TSV）'),
        el('button', { type: 'button', onclick: () => {
          if (searching('押して')) return;
          if (!confirm(`今のリスト（${LIST_NAMES[auto.list]}）の検索結果を消して、最初から検索し直せるようにします。よろしいですか？`)) return;
          mutateAuto(a => { for (const c of a.queue) delete a.results[c]; });
          renderPanel();
        } }, '結果を消す'),
        changed ? el('button', { type: 'button', onclick: () => {
          mutateAuto(a => { for (const c of a.queue) { const r = a.results[c]; if (r) delete r.changes; } });
          renderPanel();
        } }, '新着・更新の印を消す') : null,
        orphans.length ? el('button', { type: 'button', onclick: () => {
          if (searching('押して')) return;
          if (!confirm(`どちらのリストにも入っていない ${orphans.length}件の検索結果・作品名・印・手元の版を消します。よろしいですか？`)) return;
          // 押すまでの間にほかのタブでリストに入った作品は消さないよう、読み直した中身で数え直す
          let gone: string[] = [];
          mutateAuto(a => {
            gone = orphans.filter(c => !a.queue.includes(c) && !(a.lists[other] || []).includes(c));
            for (const c of gone) { delete a.results[c]; delete a.titles[c]; }
          });
          const marks = data.readMarks(), locals = data.readLocals();
          for (const c of gone) { delete marks[c]; delete locals[c]; }
          try { data.save(MARKS_KEY, marks); data.save(LOCAL_KEY, locals); } catch {}
          autoMsg(`${gone.length}件の古い結果を消しました。`); renderPanel();
        } }, `リストにない作品の結果を消す（${orphans.length}件）`) : null,
        el('label', {}, '表示 ', view)),
      el('div', { class: 'apf-msg' }, msgText + sendNote()),
      el('div', { class: 'apf-res' }, resultTable()));
  }

  function resultTable(): HTMLElement {
    const rows: HTMLElement[] = [];
    const marks = data.readMarks(), locals = data.readLocals();
    const owned = auto.list === 'owned';
    for (const c of auto.queue) {
      const r = auto.results[c];
      const mk = markActive(marks[c], r);
      const local = locals[c]?.v || '';
      const rk = r?.threads.length ? rankThreads(r.threads, revs.cached(c)) : null;
      const has = !!rk;
      const cmp = rk && local ? compareLocal(local, rk.latest, revs.cached(c)) : null;
      if (panelView === 'found' && !has) continue;
      if (panelView === 'unmarked' && (!has || mk)) continue;
      if (panelView === 'marked' && !mk) continue;
      if (panelView === 'changed' && !r?.changes) continue;
      if (panelView === 'newer' && cmp !== 'newer') continue;
      if (panelView === 'none' && (!r || has)) continue;
      if (panelView === 'todo' && r && !r.error) continue;
      const cell = !r ? el('span', { class: 'apf-weak' }, 'まだ')
        : r.error ? el('span', {}, 'エラー: ' + r.error)
        : !rk ? el('span', { class: 'apf-weak' }, 'なし')
        : rk.list.map(t => el('div', { class: 'apf-t' + (t.hasCode || t.byTitle ? '' : ' apf-weak') },
            t.isLatest ? latestBadge(rk) : null, t.isLatest ? ' ' : null,
            t.isLatest && cmp ? cmpBadge(cmp, local, t) : null, t.isLatest && cmp ? ' ' : null,
            t.byTitle ? badge('作品名で見つかった（要確認）') : null, t.byTitle ? ' ' : null,
            el('a', { href: t.url, target: '_blank', rel: 'noopener' }, t.title), ' ',
            t.version ? badge('v' + t.version, 'apf-ver') : t.dateVer ? badge('日付版 ' + t.dateVer, 'apf-ver') : null, ' ',
            t.isPatch ? badge('パッチ/翻訳') : null, ' ',
            badge(t.kind === 'thread' ? 'スレッド' : '投稿内で言及'), ' ',
            t.posted ? badge(fmtDate(t.posted)) : null, ' ',
            t.forum ? badge(t.forum) : null));
      // 手元の版（持っている作品のリストでは、いつでも入れられるようにする）
      const localBox = owned || local ? el('div', {},
        el('input', { type: 'text', class: 'apf-local', value: local, placeholder: '手元の版',
          title: '手元の版（1.02 / v1.02 / 23.11.13 / 2023-11-13 など）。空にすると消します',
          onchange: e => {
            const v = e.target.value.trim();
            data.updateMap<ApfLocal>(LOCAL_KEY, c, v ? { v, src: 'hand' } : null);
            refreshPanel(true);
          } })) : null;
      rows.push(el('tr', { class: mk ? 'apf-marked' : '' },
        el('td', { class: 'apf-code' },
          isStoreCode(c) ? c : el('a', { href: dlsiteUrl(c), target: '_blank', rel: 'noopener noreferrer' }, c), el('br'),
          isStoreCode(c) && auto.titles[c] ? el('div', { class: 'apf-weak' }, auto.titles[c]) : null,
          el('a', { href: `/search/search?keywords=${encodeURIComponent(isStoreCode(c) ? titleKeyword(auto.titles[c]) : c)}`, target: '_blank', class: 'apf-weak' }, 'ASで検索'),
          r ? el('div', { class: 'apf-weak' }, fmtDate(r.at / 1000)) : null,
          r?.changes ? el('div', {}, badge(changeText(r.changes), 'apf-new')) : null,
          r?.keyword ? el('div', { class: 'apf-weak' }, isStoreCode(c) ? '作品名で検索した' : '作品名でも検索した') : null,
          has || mk ? el('div', { class: 'apf-mks' }, markButtons(ctx, c, mk, () => refreshPanel(true))) : null,
          localBox),
        el('td', {}, cell)));
    }
    if (!rows.length) return el('div', { class: 'apf-weak', style: 'margin-top:6px' }, '表示するものがありません。');
    return el('table', {}, el('tbody', {}, rows));
  }

  // 選んでいるリストを切り替える（それぞれのリストの中身は残る）
  function switchList(name: ApfListName): boolean {
    if (searching('切り替えて')) { renderPanel(); return false; }
    if (name !== auto.list) {
      mutateAuto(a => { a.lists[a.list] = a.queue; a.list = name; a.queue = a.lists[name] || []; });
      autoMsg(`「${LIST_NAMES[name]}」のリストにしました（${auto.queue.length}件）。`);
    }
    renderPanel();
    return true;
  }
  // リンク（URL の #）で渡されたリストに置き換えてよいか。今のリストから外れる作品があるときだけ聞く。
  // # はどのサイトのリンクからでも付けられるので、踏んだだけでリストが消えないようにする
  function confirmReplace(list: ApfListName, codes: string[]): boolean {
    const current = list === auto.list ? auto.queue : (auto.lists[list] || []);
    const dropped = droppedCodes(current, codes);
    if (!dropped.length) return true;
    return confirm(`「${LIST_NAMES[list]}」のリスト（${current.length}件）を、開いたリンクのリスト（${codes.length}件）に置き換えます。\n`
      + `今のリストの ${dropped.length}件 が外れます（その作品の検索結果は残ります）。\n\n置き換えますか？`);
  }
  function keptMsg() { autoMsg('リンクのリストには置き換えませんでした（今のリストのままです）。'); }
  // list を省くと今のリスト
  function setQueue(codes: string[], list?: ApfListName) {
    if (searching('入れ替えて')) return;
    mutateAuto(a => {
      if (list && list !== a.list) { a.lists[a.list] = a.queue; a.list = list; }
      a.queue = codes;
    });
    const left = pending().length;
    autoMsg(`「${LIST_NAMES[auto.list]}」に ${codes.length}件を読み込みました（そのうち検索が必要なのは ${left}件）。「開始」を押すと検索します。`);
    renderPanel();
  }

  // Ludifolio から渡された手元の版（フォルダ名か、作品の中から読んだもの）を入れる。手で入れた版は上書きしない。
  // 版が読めなくなった作品は、前に Ludifolio から入れた版を消す
  function setFolderVersions(codes: string[], versions: Record<string, string>): number {
    const m = data.readLocals();
    for (const c of codes) {
      if (m[c]?.src === 'hand') continue;
      const v = versions[c];
      if (v) m[c] = { v, src: 'folder' };
      else if (m[c]?.src === 'folder') delete m[c];
    }
    try { data.save(LOCAL_KEY, m); } catch {}
    return Object.keys(versions).length;
  }

  // URL に入りきらなかったリストの残りを、Ludifolio から受け取る。受け取れなければ null
  async function fetchRest(ret: { port: number; token: string } | null, list: ApfListName, count: number): Promise<string[] | null> {
    if (!ret) return null;
    const x = await bgFetch({
      method: 'POST',
      url: `http://127.0.0.1:${ret.port}/api/as-results`,
      headers: { 'Content-Type': 'application/json', 'X-Owned-Token': ret.token },
      data: JSON.stringify({ list, rest: true }),
      timeout: 15000,
    });
    return x.kind === 'load' && x.status === 200 ? parseRest(x.responseText, count) : null;
  }

  function open(hash: string) {
    if (!panel) {
      addCss(autoCss);
      addStyle();   // バッジの見た目は整理機能と共用
      panel = el('div', { class: 'apf-auto' });
      const host = document.querySelector('.p-body-pageContent') || document.querySelector('.p-body-main') || document.body;
      host.prepend(panel);
    }
    const m = hash.match(/^#apf-(auto|owned)=(.*)$/);
    if (m) {
      history.replaceState(null, '', location.pathname + location.search + '#apf-auto');
      // Ludifolio から開いたときは、検索の結果をそちらへ直接送る（24 時間だけ）。送り先はリストごとに覚える
      const sp = splitReturn(m[2]);
      const which: ApfListName = m[1] === 'owned' ? 'owned' : 'wish';
      const { list, rest } = splitRest(sp.list);
      if (rest) {
        renderPanel();
        autoMsg(`リストの残り ${rest}件を Ludifolio から受け取っています…`);
        // 一部だけのリストには入れ替えない（足りないことに気づかないまま検索しないように）
        fetchRest(sp.ret, which, rest).then(more => {
          if (more) { if (!openList(which, [list, ...more].join(','), sp.ret)) renderPanel(); return; }
          autoMsg(`リストの残り ${rest}件を Ludifolio から受け取れなかったので、入れ替えませんでした（今のリストのままです）。Ludifolio から開き直してください。`);
        });
        return;
      }
      if (openList(which, list, sp.ret)) return;
    }
    renderPanel();
    // 前に検索してから日数がたった作品があれば知らせる
    const s = panelStats();
    if (!running && s.stale && !msgText) {
      autoMsg(`前の検索から${auto.staleDays}日以上たった作品が ${s.stale}件あります。「開始」で検索し直すと、新着・更新がわかります。`);
    }
  }

  // Ludifolio から渡されたリストに入れ替える。知らせを出して描いたら true（リストが空なら false）
  function openList(which: ApfListName, list: string, ret: { port: number; token: string } | null): boolean {
    // 検索の途中はリストを入れ替えないので、送り先も変えない（今のリストの結果を、新しい送り先に送らない）
    if (searching('、Ludifolio から開き直して')) { renderPanel(); return true; }
    const useReturn = () => {
      const to = ret ? Object.assign({ at: Date.now() }, ret) : null;
      mutateAuto(a => setReturnTarget(a, which, to));
      blockedToken = '';
    };
    if (which === 'owned') {
      // %xx は分けてから戻す（parseOwnedList が版ごとに戻す）
      const o = parseOwnedList(list);
      // 断られたら、リストも送り先もそのまま
      if (o.codes.length && !confirmReplace('owned', o.codes)) { keptMsg(); renderPanel(); return true; }
      useReturn();
      if (!o.codes.length) return false;
      mutateAuto(a => { Object.assign(a.titles, o.titles); });
      const n = setFolderVersions(o.codes, o.versions);
      setQueue(o.codes, 'owned');
      autoMsg(`${msgText}（手元の版 ${n}件 も受け取りました）`);
      finishIfNothingLeft();
      return true;
    }
    let text = list;
    try { text = decodeURIComponent(text); } catch { /* 壊れた %xx はそのまま読む */ }
    const codes = importCodes(text);
    if (!codes.length) return false;
    if (!confirmReplace('wish', codes)) { keptMsg(); renderPanel(); return true; }
    useReturn();
    setQueue(codes, 'wish');
    finishIfNothingLeft();
    return true;
  }

  return { open };
}
