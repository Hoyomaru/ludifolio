// AS Patch Finder の保存。
// - openStore：起動時に browser.storage.local の apf-* を手元の写しに読み込み、get はその写しから、すぐに返す。
//   set は写しと browser.storage.local の両方に書く。ほかのタブの書き込みは storage.onChanged で写しに取り込む。
//   （前の版で Tampermonkey の GM_getValue・GM_setValue の代わりをしていた apf-shim.js を、そのまま移したもの）
// - ApfData：保存の中身（JSON の文字列。前の版と同じ形）を読み書きする。自動検索の保存（apf-auto）は mutateAuto を通して変える。
import { browser } from 'wxt/browser';
import type { ApfAuto, ApfLocal, ApfMark } from './types';

const PREFIX = 'apf-';

export interface KvStore {
  // 写しを読み込み終えたら済む。読めなかったら失敗する（空の写しのまま書くと、保存してある結果を消してしまう）
  ready: Promise<void>;
  get(key: string): unknown;
  set(key: string, value: unknown): void;
  // 書き終えたとき（書けなければ e に理由）。書き込みはあとから済むので、set の失敗はここでしか分からない
  onSave: (key: string, e: Error | null) => void;
}

export function openStore(): KvStore {
  const copy: Record<string, unknown> = {};
  // 自分で書いて、まだ onChanged で戻ってきていない値（キーごとに書いた順）
  const pending: Record<string, unknown[]> = {};

  const ready = browser.storage.local.get(null).then((all) => {
    for (const [k, v] of Object.entries(all)) if (k.startsWith(PREFIX)) copy[k] = v;
  });

  // ほかのタブの書き込みを写しに取り込む。
  // 自分の書き込みがまだ戻ってきていない間は、写しのほうが新しい（その書き込みがあとで保存を上書きする）ので取り込まない
  browser.storage.onChanged.addListener((changes, area) => {
    if (area !== 'local') return;
    for (const [k, c] of Object.entries(changes)) {
      if (!k.startsWith(PREFIX)) continue;
      const mine = pending[k];
      if (mine?.length) {
        const i = mine.indexOf(c.newValue);
        if (i >= 0) mine.splice(0, i + 1);
        if (mine.length) continue;
      }
      if ('newValue' in c) copy[k] = c.newValue; else delete copy[k];
    }
  });

  const store: KvStore = {
    ready,
    onSave: () => {},
    get: (key) => (Object.hasOwn(copy, key) ? copy[key] : undefined),
    set(key, value) {
      copy[key] = value;
      if (!pending[key]) pending[key] = [];
      pending[key].push(value);
      browser.storage.local.set({ [key]: value }).then(() => store.onSave(key, null), (e) => {
        const mine = pending[key], i = mine ? mine.indexOf(value) : -1;
        if (i >= 0) mine?.splice(i, 1);
        console.error('[Ludifolio] 保存に失敗しました', key, e);
        store.onSave(key, e instanceof Error ? e : new Error(String(e)));
      });
    },
  };
  return store;
}

export const AUTO_KEY = 'apf-auto';
export const MARKS_KEY = 'apf-marks';
export const LOCAL_KEY = 'apf-local';
export const REV_KEY = 'apf-rev';

// 保存の中身を読み書きする。
// 自動検索の結果・印・手元の版・DLsite の更新情報は拡張機能の保存領域（browser.storage.local）に置く
// （AS と DLsite の両方のページから読めるように）。1.6.0 までは AS のページのブラウザ保存領域（localStorage）にあったので、
// AS のページで初めて読むときに移す（legacy に AS のページの localStorage を渡す。ほかのページでは null）
export class ApfData {
  // 自動検索の保存。変えるときは必ず mutateAuto を通す
  readonly auto: ApfAuto;
  // 保存できなかったとき（e に理由）と、そのあと全部保存できたとき（null）に呼ぶ（画面に知らせる）
  onSave: (e: Error | null) => void = () => {};
  private readonly unsaved = new Set<string>();

  constructor(private readonly kv: KvStore, private readonly legacy: Storage | null) {
    this.auto = this.loadAuto();
    kv.onSave = (key, e) => this.saved(key, e);
  }
  private saved(key: string, e: Error | null): void {
    if (e) this.unsaved.add(key); else if (!this.unsaved.delete(key)) return;
    if (e || !this.unsaved.size) this.onSave(e);
  }

  // 保存したときの形（JSON から読んだまま）
  load(key: string): unknown {
    const v = this.kv.get(key);
    if (v != null) return typeof v === 'string' ? JSON.parse(v) : v;
    if (!this.legacy) return null;
    let old: unknown = null;
    try { old = JSON.parse(this.legacy.getItem(key) as string); } catch { old = null; }
    if (old != null) this.kv.set(key, JSON.stringify(old));
    return old;
  }
  save(key: string, v: unknown): void {
    this.kv.set(key, JSON.stringify(v));
  }

  // 作品ごとの印 { 作品コード: { s: 'done'（確認済み）| 'skip'（見送り）, at } } と、
  // 手元の版 { 作品コード: { v: '1.02', src: 'folder'（フォルダ名から）| 'hand'（手で入力） } }。
  // 別のタブで書き換えられていても消さないよう、書くときは読み直してから1件だけ変える
  readMap<T>(key: string): Record<string, T> {
    try { return (this.load(key) as Record<string, T> | null) || {}; } catch { return {}; }
  }
  readMarks(): Record<string, ApfMark> { return this.readMap(MARKS_KEY); }
  readLocals(): Record<string, ApfLocal> { return this.readMap(LOCAL_KEY); }
  // value が null なら消す
  updateMap<T>(key: string, code: string, value: T | null): Record<string, T> {
    const m = this.readMap<T>(key);
    if (value == null) delete m[code]; else m[code] = value;
    try { this.save(key, m); } catch {}
    return m;
  }

  loadAuto(): ApfAuto {
    let a: Partial<ApfAuto> | null;
    try { a = this.load(AUTO_KEY) as Partial<ApfAuto> | null; } catch { a = null; }
    // titles: { 作品コード: 作品名 }（作品名検索に使う。貼り付けで読み込む）
    // lists: 検索するリスト。wish = 気になる（持っていない）作品、owned = 持っている作品（更新の確認用）。
    //        queue は今選んでいるリスト（list）の中身
    const out: ApfAuto = Object.assign(
      { queue: [], results: {}, titles: {}, useTitles: true, interval: 8, staleDays: 30, list: 'wish' as const, lists: null as unknown as ApfAuto['lists'] },
      a || {});
    if (!out.lists) out.lists = { wish: out.queue, owned: [] };     // 1.6.0 までのリストは「気になる」にする
    return out;
  }
  private saveAuto(): void {
    this.auto.lists[this.auto.list] = this.auto.queue;
    try { this.save(AUTO_KEY, this.auto); }
    catch (e) { this.saved(AUTO_KEY, e as Error); }
  }
  // auto を変えるときは必ずこれを通す。保存領域から読み直してから fn で変えて書く
  // （AS のタブを 2 つ開いていても、片方の保存で、もう片方の検索結果や設定を消さないように）
  mutateAuto(fn: (a: ApfAuto) => void): void {
    const fresh = this.loadAuto();
    for (const k of Object.keys(this.auto)) delete (this.auto as unknown as Record<string, unknown>)[k];
    Object.assign(this.auto, fresh);
    fn(this.auto);
    this.saveAuto();
  }
}
