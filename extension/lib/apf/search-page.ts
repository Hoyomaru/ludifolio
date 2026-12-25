// AS の検索結果のページの整理：タイトルから版・作品コード・日付を読み、作品ごとにまとめて最新版に印を付ける（整理バー）。
import { addStyle, badge, el, FETCH_TIMEOUT_MS, fmtDate, nextPageUrl } from './dom';
import {
  baseTitle, codeOf, isCode, isRequest, LIST_SEL, orderGroup, PATCH_RE, parseDates, parseVersion, revDateOf, ROW_SEL, tier,
} from './parse';
import type { ApfRow } from './types';
import { type ApfContext, workBadges } from './works';

const MAX_EXTRA_PAGES = 5;      // 「残りのページも読み込む」で追加取得する最大ページ数
const PAGE_DELAY_MS = 1200;     // ページ取得の間隔（サイトに負荷をかけないため）

// 検索結果の行に読んだ結果（行の data-apf-done と組で持つ）
const rowInfo = new WeakMap<HTMLElement, ApfRow>();
// 「作品ごと」の並びで、作品の見出しの行に、その作品の行
const groupOfHead = new WeakMap<HTMLElement, ApfRow[]>();

function analyze(li: HTMLElement): ApfRow | null {
  if (li.dataset.apfDone) return rowInfo.get(li) || null;
  const a = li.querySelector('.contentRow-title a');
  if (!a) return null;
  const title = (a.textContent || '').replace(/\s+/g, ' ').trim();
  const time = li.querySelector<HTMLElement>('time[data-timestamp]');
  const tags = [...li.querySelectorAll('.tagItem')].map(t => (t.textContent || '').trim()).join(' ');
  const forum = li.querySelector('.contentRow-minor a[href^="/forums/"]')?.textContent?.trim() || '';
  const pv = parseVersion(title);
  const dates = parseDates(title);
  if (pv.dateVer) dates.push(pv.dateVer), dates.sort();
  const info: ApfRow = {
    li,
    title,
    version: pv.version,
    dateVer: pv.dateVer,
    dates,
    href: a.getAttribute('href') || '',
    code: codeOf(title, a.getAttribute('href') || ''),
    posted: time ? Number(time.dataset.timestamp) : 0,
    isPatch: PATCH_RE.test(title) || PATCH_RE.test(tags),
    isRequest: isRequest(title, forum),
    origIndex: Number(li.dataset.apfIndex ?? 0),
    lastDate: dates[dates.length - 1] || null,
    group: '',
  };
  info.group = info.code || baseTitle(title) || title;
  rowInfo.set(li, info);
  li.dataset.apfDone = '1';
  return info;
}

const SORTS = [['group', '作品ごと（最新を上に）'], ['posted', '投稿が新しい順'], ['orig', '元の順番']] as const;
type SortKey = (typeof SORTS)[number][0];
// 保存してある並び順。今はないもの（4.1.1 までの「バージョンが新しい順」など）は「作品ごと」に戻す
export function savedSort(v: unknown): SortKey {
  return SORTS.find(([k]) => k === v)?.[0] ?? 'group';
}
interface BarState { sort: SortKey; dim: boolean; hideOld: boolean; hideReq: boolean; filter: string }

// 検索結果の整理を始める（検索結果がなければ何もしない）
export function startSearchPage(ctx: ApfContext): void {
  const listEl = document.querySelector<HTMLElement>(LIST_SEL);
  if (!listEl?.querySelector(ROW_SEL)) return;
  const list: HTMLElement = listEl;
  let rows: ApfRow[] = [];
  // 整理バーの設定（このページの localStorage）
  let state: BarState = { sort: 'group', dim: true, hideOld: false, hideReq: true, filter: '' };
  try { state = Object.assign(state, JSON.parse(localStorage.getItem('apf-state') as string)); } catch { /* 読めなければ初めの設定 */ }
  state.sort = savedSort(state.sort);
  const save = () => { try { localStorage.setItem('apf-state', JSON.stringify(state)); } catch {} };

  let statusEl: Element | null = null;
  const status = (t: string) => { if (statusEl) statusEl.textContent = t; };

  function renderBadges(info: ApfRow, groupSize: number, isLatest: boolean, basis: string, latest: ApfRow | null) {
    info.li.querySelector('.apf-badges')?.remove();
    const box = document.createElement('div');
    box.className = 'apf-badges';
    if (info.isRequest) box.appendChild(badge('リクエスト', 'apf-old'));
    else if (groupSize > 1) {
      if (isLatest) box.appendChild(badge(`★ 最新（${groupSize}件中・${basis}で判定）`, 'apf-latest'));
      else if (info.weak) box.appendChild(badge('本文だけで一致（タイトルにコードなし）', 'apf-old'));
      else if (latest && tier(info) < tier(latest)) box.appendChild(badge('版不明（最新と比べられない）', 'apf-old'));
      else box.appendChild(badge('旧版', 'apf-old'));
    }
    if (info.version) box.appendChild(badge('v' + info.version, 'apf-ver'));
    else if (info.dateVer) box.appendChild(badge('日付版 ' + info.dateVer, 'apf-ver'));
    else box.appendChild(badge('バージョン表記なし', 'apf-nover'));
    if (info.lastDate) box.appendChild(badge('タイトル日付 ' + info.lastDate));
    if (info.posted) box.appendChild(badge('投稿 ' + fmtDate(info.posted)));
    if (info.code) box.appendChild(badge(info.code));
    if (info.isPatch) box.appendChild(badge('パッチ/翻訳'));
    if (info.code) box.append(...workBadges(ctx, info.code));
    info.li.classList.toggle('apf-row-latest', groupSize > 1 && isLatest);
    info.li.querySelector('.contentRow-title')?.after(box);
  }

  // 検索語に入っている作品コード（RJ番号で検索したときなど）
  function queryCodes(): string[] {
    const p = new URLSearchParams(location.search);
    const q = [p.get('q'), p.get('keywords'), document.querySelector<HTMLInputElement>('input[name=keywords]')?.value].filter(Boolean).join(' ');
    return (q.match(/\b(?:RJ|VJ|BJ|RE)\d{6,8}\b/gi) || []).map(c => c.toUpperCase());
  }

  function collect() {
    rows = [...list.querySelectorAll<HTMLElement>(ROW_SEL)].map((li, i) => {
      if (li.dataset.apfIndex == null) li.dataset.apfIndex = String(i);
      return analyze(li);
    }).filter((r): r is ApfRow => !!r);
    // 途中で切れたタイトルは、ほかの結果や検索語のコードと照らして同じ作品にまとめる
    const qc = queryCodes();
    const known = [...new Set([...qc, ...rows.map(r => r.code).filter((c): c is string => !!c)])];
    for (const r of rows) {
      if (r.code) continue;
      const c = codeOf(r.title, r.href, known);
      if (c) { r.code = c; r.group = c; r.weak = false; }
      // 作品コード1つで検索したとき、タイトルにもURLにもコードがない結果は本文で当たったもの。
      // 作品名の書き方の違いで別グループに分かれないよう、検索したコードのグループに入れる（最新の候補にはしない）
      else if (qc.length === 1) { r.group = qc[0]; r.weak = true; }
    }
  }

  // 比べるのに更新情報がほしい作品の分を DLsite から取り、取れたら判定し直す（1ページで1作品1回まで）
  const revTried = new Set<string>();
  async function loadRevisions(codes: string[]) {
    let got = false, failed = 0;
    for (const c of codes) {
      revTried.add(c);
      status(`DLsite の更新情報を取得中…（${c}）`);
      try { if ((await ctx.revs.get(c))?.length) got = true; } catch { failed++; }
    }
    if (got) refresh();
    else status(failed ? `DLsite の更新情報を取得できませんでした（${failed}件）` : 'DLsite に更新情報がありませんでした');
  }

  function refresh() {
    // グループごとに最新を判定
    // 「リクエストを隠す」ときは、リクエストスレッドを作品グループに数えない
    const groups = new Map<string, ApfRow[]>();
    for (const r of rows) {
      if (state.hideReq && r.isRequest) {
        r.isLatest = false; r.groupSize = 1; renderBadges(r, 1, false, '', null);
        continue;
      }
      const g = groups.get(r.group);
      if (g) g.push(r); else groups.set(r.group, [r]);
    }
    const wantRevs: string[] = [];
    for (const [k, g] of groups) {
      // バージョン番号と日付版は、DLsite の更新情報があればそれで比べる
      const revs = isCode(k) ? ctx.revs.cached(k) : null;
      for (const r of g) r.revDate = revDateOf(r, revs);
      const o = orderGroup(g);
      if (o.mixed && isCode(k) && !ctx.revs.fresh(k) && !revTried.has(k)) wantRevs.push(k);
      groups.set(k, o.list);
      for (const r of o.list) { r.isLatest = r === o.latest; r.groupSize = g.length; renderBadges(r, g.length, r.isLatest, o.basis, o.latest); }
    }
    if (wantRevs.length) Promise.resolve().then(() => loadRevisions(wantRevs));   // 下の状態表示のあとに「取得中」を出す

    // 並べ替え
    for (const e of list.querySelectorAll('.apf-group-head')) e.remove();
    let ordered: HTMLElement[];
    if (state.sort === 'group') {
      // 作品グループ同士は「グループ内で一番新しい投稿日」順（別作品のバージョン番号は比べられないため）
      const lastPost = (g: ApfRow[]) => Math.max(...g.map(r => r.posted));
      const gs = [...groups.values()].sort((a, b) => lastPost(b) - lastPost(a));
      ordered = [];
      for (const g of gs) {
        if (g.length > 1) {
          const head = document.createElement('li');
          head.className = 'apf-group-head';
          head.textContent = `▼ ${g.find(r => r.code)?.code || g[0].title.slice(0, 60)}　— ${g.length}件`;
          groupOfHead.set(head, g);
          ordered.push(head);
        }
        ordered.push(...g.map(r => r.li));
      }
      ordered.push(...rows.filter(r => state.hideReq && r.isRequest).map(r => r.li));
    } else if (state.sort === 'posted') {
      ordered = [...rows].sort((a, b) => b.posted - a.posted).map(r => r.li);
    } else {
      ordered = [...rows].sort((a, b) => a.origIndex - b.origIndex).map(r => r.li);
    }
    for (const e of ordered) list.appendChild(e);

    // 絞り込み・薄く表示
    const q = state.filter.trim().toLowerCase();
    let shown = 0;
    for (const r of rows) {
      const hit = !q || r.title.toLowerCase().includes(q);
      const hide = !hit || (state.hideReq && r.isRequest) || (state.hideOld && (r.groupSize || 0) > 1 && !r.isLatest);
      r.li.classList.toggle('apf-hidden', hide);
      r.li.classList.toggle('apf-dim', !hide && state.dim && !r.isPatch);
      if (!hide) shown++;
    }
    for (const h of list.querySelectorAll<HTMLElement>('.apf-group-head')) {
      h.classList.toggle('apf-hidden', (groupOfHead.get(h) || []).every(r => r.li.classList.contains('apf-hidden')));
    }
    const reqs = rows.filter(r => r.isRequest).length;
    status(`${rows.length}件中 ${shown}件を表示 ／ 作品グループ ${groups.size}` +
      (reqs ? ` ／ リクエスト ${reqs}件${state.hideReq ? '（非表示）' : ''}` : ''));
  }

  // 次に読むページ（まだ 1 度も読んでいなければ undefined。最後まで読んだら null）
  let nextUrl: string | null | undefined;
  async function loadMore(btn: HTMLButtonElement) {
    btn.disabled = true;
    // 2 回目からは、前に読んだページの続きから読む（同じページを足さない）
    let url = nextUrl === undefined ? nextPageUrl(document) : nextUrl;
    let n = 0;
    while (url && n < MAX_EXTRA_PAGES) {
      status(`ページを読み込み中…（${n + 1}/${MAX_EXTRA_PAGES}）`);
      try {
        const res = await fetch(url, { credentials: 'same-origin', signal: AbortSignal.timeout(FETCH_TIMEOUT_MS) });
        if (!res.ok) throw new Error(String(res.status));
        const doc = new DOMParser().parseFromString(await res.text(), 'text/html');
        const base = rows.length;
        doc.querySelectorAll<HTMLElement>(`${LIST_SEL} > ${ROW_SEL}`).forEach((li, i) => {
          li.dataset.apfIndex = String(base + i);
          list.appendChild(document.adoptNode(li));
        });
        url = nextUrl = nextPageUrl(doc);
      } catch (e) {
        const err = e as Error;
        status('読み込みに失敗しました: ' + (err?.name === 'TimeoutError' ? `ASが ${FETCH_TIMEOUT_MS / 1000} 秒答えませんでした` : err.message));
        break;
      }
      n++;
      collect();
      refresh();
      if (url && n < MAX_EXTRA_PAGES) await new Promise(r => setTimeout(r, PAGE_DELAY_MS));
    }
    for (const p of document.querySelectorAll<HTMLElement>('.pageNav')) p.style.opacity = '.4';
    btn.textContent = url ? `さらに読み込む（あと最大${MAX_EXTRA_PAGES}ページ）` : '全ページ読み込み済み';
    btn.disabled = !url;
  }

  function buildBar(): HTMLElement {
    const check = (k: 'dim' | 'hideOld' | 'hideReq', text: string) =>
      el('label', {}, el('input', { type: 'checkbox', 'data-k': k, ...(state[k] ? { checked: '' } : {}) }), ' ' + text);
    const sort = el('select', { 'data-k': 'sort' },
      ...SORTS.map(([v, t]) => el('option', { value: v }, t)));
    (sort as HTMLSelectElement).value = state.sort;
    const filter = el('input', { type: 'text', 'data-k': 'filter', placeholder: 'タイトル内を絞り込み' }) as HTMLInputElement;
    filter.value = state.filter;
    const more = el('button', { type: 'button', 'data-act': 'more' }, '残りのページも読み込む') as HTMLButtonElement;
    statusEl = el('span', { class: 'apf-status' });
    const bar = el('div', { class: 'apf-bar' },
      el('b', {}, 'パッチ整理'),
      el('label', {}, '並び順 ', sort),
      check('dim', 'パッチ以外を薄く'),
      check('hideOld', '旧版を隠す'),
      check('hideReq', 'リクエストを隠す'),
      filter, more, statusEl);
    bar.addEventListener('input', e => {
      const t = e.target as HTMLInputElement | HTMLSelectElement;
      const k = t.dataset.k as keyof BarState | undefined;
      if (!k) return;
      (state as unknown as Record<string, unknown>)[k] = t instanceof HTMLInputElement && t.type === 'checkbox' ? t.checked : t.value;
      if (k !== 'filter') save();
      refresh();
    });
    if (!nextPageUrl(document)) { more.textContent = '全ページ表示中'; more.disabled = true; }
    more.addEventListener('click', () => loadMore(more));
    return bar;
  }

  addStyle();
  state.filter = '';
  (list.closest('.block') || list).before(buildBar());
  collect();
  refresh();
}
