// Ludifolio：AS Patch Finder（前は Tampermonkey のユーザースクリプト as-patch-finder.user.js）。
// 検索結果のタイトルからバージョン・作品コード・更新日を抜き出し、作品ごとにまとめて最新版をハイライトする。
// 作品コードのリストを順番に自動検索して、見つかったスレッドの URL を集める。
// 持っている作品・気になる作品の印を AS のページに、検索結果を DLsite の作品ページに出す。
// 動くページは entrypoints/apf.content.ts の matches（AS の search・forums・threads と、DLsite の作品ページ）。そこから startApf() を呼ぶ。
import { takeHash } from '../page-hash';
import { createAutoPanel } from './auto-panel';
import { el } from './dom';
import { showDlsiteBox } from './dlsite-box';
import { markForumPage } from './forum-page';
import { Revisions } from './revisions';
import { startSearchPage } from './search-page';
import { ApfData, openStore } from './store';
import type { ApfContext } from './works';

// 保存の写しを読み込み終えてから動く（保存を読むところは、すぐに値が返る前提で書かれているため）
export async function startApf(): Promise<void> {
  try {
    const kv = openStore();
    await kv.ready;
    const onAS = /(^|\.)anime-sharing\.com$/.test(location.hostname);
    const onSearch = onAS && location.pathname.startsWith('/search');
    const data = new ApfData(kv, onAS ? localStorage : null);
    const ctx: ApfContext = { data, revs: new Revisions(data) };

    // 部分ごとに分けて動かす（AS のページの形が変わって検索結果の整理が失敗しても、自動検索のパネルは開けるように）
    const part = (name: string, fn: () => void) => { try { fn(); } catch (e) { console.error(`[AS Patch Finder] ${name} で失敗しました`, e); } };
    if (onSearch) {
      part('検索結果の整理', () => startSearchPage(ctx));
      const panel = createAutoPanel(ctx);
      const checkHash = (hash: string) => { if (/^#apf-(auto|owned)/.test(hash)) part('自動検索のパネル', () => panel.open(hash)); };
      window.addEventListener('hashchange', () => checkHash(location.hash));
      // 開いたときの # は、ふつうは document_start で外してある（ext-version.content.ts）
      checkHash(takeHash() ?? location.hash);
      // 整理バーからも開けるようにする
      part('整理バーのボタン', () => {
        document.querySelector('.apf-bar .apf-status')?.before(el('button', { type: 'button', onclick: () => { location.hash = 'apf-auto'; } }, '自動検索…'));
      });
    } else if (onAS) {
      markForumPage(ctx);
    } else if (/(^|\.)dlsite\.com$/.test(location.hostname)) {
      showDlsiteBox(ctx);
    }
  } catch (e) {
    console.error('[Ludifolio] AS Patch Finder を始められませんでした', e);
  }
}
