// Ludifolio：拡張機能が古いままのとき、自分を読み込み直して、開こうとしていたページを開き直す（entrypoints/background.ts が使う）。
// 展開して読み込んだ拡張機能は、フォルダの中身を新しくしても、読み込み直すまで前の版のまま動く。Ludifolio が URL に付けた版で
// 古いと分かったとき（entrypoints/ext-version.content.ts）に頼まれる。できないときは断り、ページに前からの知らせを出してもらう。
import { type Browser, browser } from 'wxt/browser';
import { compareVersions } from './ext-version';

// content script から service worker への頼み。url は、開こうとしていたページ（# の中身も全部）
export interface SelfUpdateRequest {
  type: 'self-update';
  want: string;
  url: string;
}
// 答え。searching：別のタブで自動検索をしているので、今は読み込み直せない
export interface SelfUpdateResponse {
  reloading: boolean;
  searching?: boolean;
}
// service worker から AS のページ（自動検索のパネル）への問い合わせ。検索の途中なら true が返る
export const SEARCHING_QUESTION = 'apf-searching';

// 保存（browser.storage.local）の記録。to：読み込み直そうとした版（同じ版へは 1 回だけ試す）、reopen：開き直すページ
const KEY = 'self-update';
interface SelfUpdateRecord {
  to: string;
  reopen?: { url: string; tabId: number; windowId: number; index: number; active: boolean };
}
// 答えがページに届いてから読み込み直すまでの間
const RELOAD_DELAY_MS = 300;

const readRecord = async (): Promise<SelfUpdateRecord | undefined> =>
  (await browser.storage.local.get(KEY))[KEY] as SelfUpdateRecord | undefined;

// 拡張機能のフォルダにある manifest.json の版（読めなければ null）。fetch は、読むたびに今のファイルの中身を返す
async function versionOnDisk(): Promise<string | null> {
  try {
    const m = await (await fetch(browser.runtime.getURL('/manifest.json' as never), { cache: 'no-store' })).json();
    return typeof m?.version === 'string' ? m.version : null;
  } catch { return null; }
}

// ほかのタブで自動検索の途中か（読み込み直すと、その検索が保存できなくなる）。この拡張機能が動いていないタブは答えない
async function searchingElsewhere(tabId: number): Promise<boolean> {
  const tabs = await browser.tabs.query({});
  const answers = await Promise.all(tabs.filter((t) => t.id != null && t.id !== tabId)
    .map((t) => browser.tabs.sendMessage(t.id as number, { type: SEARCHING_QUESTION }).catch(() => false)));
  return answers.includes(true);
}

// 頼まれたら、読み込み直してよいかを確かめて答える。よければ、答えたあとで読み込み直す。
// writing：お気に入りを書き換えている途中か
export async function selfUpdate(req: SelfUpdateRequest, tab: Browser.tabs.Tab, writing: () => boolean): Promise<SelfUpdateResponse> {
  const no: SelfUpdateResponse = { reloading: false };
  if (tab.id == null || compareVersions(req.want, browser.runtime.getManifest().version) <= 0) return no;
  // 読み込んでいるフォルダが、開いた Ludifolio のものでない（別のフォルダに展開した など）なら、読み込み直しても変わらない
  if (await versionOnDisk() !== req.want) return no;
  if ((await readRecord())?.to === req.want) return no;
  if (await searchingElsewhere(tab.id)) return { reloading: false, searching: true };
  if (writing()) return no;
  const record: SelfUpdateRecord = {
    to: req.want,
    reopen: { url: req.url, tabId: tab.id, windowId: tab.windowId, index: tab.index, active: tab.active },
  };
  await browser.storage.local.set({ [KEY]: record });
  setTimeout(() => browser.runtime.reload(), RELOAD_DELAY_MS);
  return { reloading: true };
}

// 読み込み直したあと（onInstalled）：頼まれたページを同じ場所に開き直し、前のタブを閉じる。
// 前のタブを読み込み直すのでなく開き直すのは、# で渡されたリストと合言葉を、前のページのスクリプトに見せないため
export async function reopenAfterUpdate(): Promise<void> {
  const record = await readRecord();
  if (!record?.reopen) return;
  const { url, tabId, windowId, index, active } = record.reopen;
  // 開き直すのは 1 回だけ。リストと合言葉を保存に残さない
  await browser.storage.local.set({ [KEY]: { to: record.to } satisfies SelfUpdateRecord });
  await browser.tabs.create({ url, windowId, index, active }).catch(() => browser.tabs.create({ url }));
  await browser.tabs.remove(tabId).catch(() => {});
}
