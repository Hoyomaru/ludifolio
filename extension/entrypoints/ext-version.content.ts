// Ludifolio：拡張機能が古いままになっていないかを確かめる。あわせて、# で渡されたリストや合言葉をページから隠す（lib/page-hash.ts）。
// Ludifolio は AS・DLsite を開く URL の # の後ろに「&gpt-ext=<Ludifolio の中にある拡張機能の版>」を付ける。
// document_start で、ページ（AS Patch Finder・ブックマーク係）が # を読む前にそれを外す。自分の版より新しければ、
// 拡張機能を読み込み直してこのページを開き直すよう service worker に頼む（lib/self-update.ts。展開して読み込んだ拡張機能は、
// ファイルを新しくしても自動では変わらない）。できなければ「edge://extensions で再読み込みを押してください」と出す。
import { browser } from 'wxt/browser';
import { compareVersions, splitExt } from '../lib/ext-version';
import { publicHash, stashHash } from '../lib/page-hash';
import type { SelfUpdateRequest, SelfUpdateResponse } from '../lib/self-update';

// 読み込み直すと答えたのに、この間このページが開き直されなければ、手で押すよう知らせる
const REOPEN_LIMIT_MS = 10_000;

export default defineContentScript({
  matches: ['https://www.anime-sharing.com/search/*', 'https://anime-sharing.com/search/*', 'https://www.dlsite.com/maniax/*'],
  runAt: 'document_start',
  // WXT が「始まった」をページへ postMessage で知らせるのをやめる（ページのスクリプトに拡張機能の ID を見せない）
  noScriptStartedPostMessage: true,
  main() {
    const { hash, want } = splitExt(location.hash);
    // 作品のリスト・合言葉・ブックマークの操作も、ページのスクリプト（アクセス解析など）が読む前に外す
    const shown = publicHash(hash);
    const url = location.href;
    const have = browser.runtime.getManifest().version;
    const old = want != null && compareVersions(want, have) > 0;
    // 古いときは、開き直すかが決まるまで渡さない（開き直す前のページが、リストを受け取って動き出さないように）
    const pass = () => { if (shown != null) stashHash(hash); };
    if (!old) pass();
    if (!want && shown == null) return;
    history.replaceState(history.state, '', location.pathname + location.search + (shown ?? hash));
    if (!old) return;

    const show = (searching = false) => {
      const host = document.createElement('div');
      const sh = host.attachShadow({ mode: 'closed' });
      const box = document.createElement('div');
      box.setAttribute('style', 'position:fixed;left:50%;top:12px;transform:translateX(-50%);z-index:2147483002;max-width:620px;' +
        'padding:10px 14px;background:#fffbeb;color:#111;border:2px solid #d97706;border-radius:8px;box-shadow:0 4px 16px rgba(0,0,0,.25);' +
        'font:13px/1.6 system-ui,"Yu Gothic UI",sans-serif');
      const t = document.createElement('div');
      t.textContent = `拡張機能「Ludifolio」が古いままです（入っているのは ${have}、Ludifolio の中にあるのは ${want}）。` + (searching
        ? '別のタブで自動検索をしているので、まだ切り替えていません。検索が終わるか「一時停止」を押してから、Ludifolio からもう一度開くと、自動で新しくなります。'
        : 'アドレスバーに edge://extensions と入れて開き、「Ludifolio」の「再読み込み」を押してから、Ludifolio からもう一度開いてください。');
      const b = document.createElement('button');
      b.type = 'button';
      b.textContent = '閉じる';
      b.setAttribute('style', 'margin-top:6px;font:inherit;padding:2px 12px;cursor:pointer');
      b.addEventListener('click', () => host.remove());
      box.append(t, b);
      sh.appendChild(box);
      document.documentElement.appendChild(host);
    };
    const showSoon = (searching?: boolean) => {
      if (document.body) show(searching); else document.addEventListener('DOMContentLoaded', () => show(searching), { once: true });
    };
    const req: SelfUpdateRequest = { type: 'self-update', want, url };
    browser.runtime.sendMessage(req).catch(() => undefined).then((r: SelfUpdateResponse | undefined) => {
      if (r?.reloading) { setTimeout(showSoon, REOPEN_LIMIT_MS); return; }
      pass();
      showSoon(r?.searching);
    });
  },
});
