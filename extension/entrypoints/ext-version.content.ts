// Ludifolio：拡張機能が古いままになっていないかを確かめる。あわせて、# で渡されたリストや合言葉をページから隠す（lib/page-hash.ts）。
// Ludifolio は AS・DLsite を開く URL の # の後ろに「&gpt-ext=<Ludifolio の中にある拡張機能の版>」を付ける。
// document_start で、ページ（AS Patch Finder・ブックマーク係）が # を読む前にそれを外し、自分の版より新しければ
// 「edge://extensions で再読み込みを押してください」と出す（展開して読み込んだ拡張機能は、ファイルを新しくしても自動では変わらない）。
import { browser } from 'wxt/browser';
import { compareVersions, splitExt } from '../lib/ext-version';
import { publicHash, stashHash } from '../lib/page-hash';

export default defineContentScript({
  matches: ['https://www.anime-sharing.com/search/*', 'https://anime-sharing.com/search/*', 'https://www.dlsite.com/maniax/*'],
  runAt: 'document_start',
  // WXT が「始まった」をページへ postMessage で知らせるのをやめる（ページのスクリプトに拡張機能の ID を見せない）
  noScriptStartedPostMessage: true,
  main() {
    const { hash, want } = splitExt(location.hash);
    // 作品のリスト・合言葉・ブックマークの操作も、ページのスクリプト（アクセス解析など）が読む前に外す
    const shown = publicHash(hash);
    if (shown != null) stashHash(hash);
    if (!want && shown == null) return;
    history.replaceState(history.state, '', location.pathname + location.search + (shown ?? hash));
    if (!want) return;
    const have = browser.runtime.getManifest().version;
    if (compareVersions(want, have) <= 0) return;

    const show = () => {
      const host = document.createElement('div');
      const sh = host.attachShadow({ mode: 'closed' });
      const box = document.createElement('div');
      box.setAttribute('style', 'position:fixed;left:50%;top:12px;transform:translateX(-50%);z-index:2147483002;max-width:620px;' +
        'padding:10px 14px;background:#fffbeb;color:#111;border:2px solid #d97706;border-radius:8px;box-shadow:0 4px 16px rgba(0,0,0,.25);' +
        'font:13px/1.6 system-ui,"Yu Gothic UI",sans-serif');
      const t = document.createElement('div');
      t.textContent = `拡張機能「Ludifolio」が古いままです（入っているのは ${have}、Ludifolio の中にあるのは ${want}）。` +
        'アドレスバーに edge://extensions と入れて開き、「Ludifolio」の「再読み込み」を押してから、Ludifolio からもう一度開いてください。';
      const b = document.createElement('button');
      b.type = 'button';
      b.textContent = '閉じる';
      b.setAttribute('style', 'margin-top:6px;font:inherit;padding:2px 12px;cursor:pointer');
      b.addEventListener('click', () => host.remove());
      box.append(t, b);
      sh.appendChild(box);
      document.documentElement.appendChild(host);
    };
    if (document.body) show(); else document.addEventListener('DOMContentLoaded', show, { once: true });
  },
});
