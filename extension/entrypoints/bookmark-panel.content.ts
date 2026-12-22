// Ludifolio のブックマーク係：DLsite のページで、Ludifolio から渡された中身を読み、
// 右下に「何をするか」（対象の作品名つき）と「実行する」ボタンを出す。押されたときだけ書き換えを頼む。
import { browser } from 'wxt/browser';
import { type BookmarkPlan, type BookmarkResponse, namesText, parsePayload, resultText } from '../lib/bookmark-ops';
import { takeHash } from '../lib/page-hash';

const CSS = `
  :host { color-scheme: light dark; }
  .box { font: 14px/1.6 "Yu Gothic UI", "Meiryo", sans-serif; color: light-dark(#1f2328, #e5e7eb); background: light-dark(#fff, #161a20);
    border: 1px solid light-dark(#8c959f, #4b5563); border-radius: 8px; box-shadow: 0 4px 16px rgba(0,0,0,.25);
    padding: 12px 14px; width: 360px; }
  .title { font-weight: bold; margin-bottom: 6px; }
  .msg { white-space: pre-wrap; margin-bottom: 8px; }
  .names { white-space: pre-wrap; margin: 0 0 10px; padding: 6px 8px; border-radius: 6px; background: light-dark(#f6f8fa, #1b2028);
    max-height: 9.6em; overflow: auto; font-size: 13px; }
  .names:empty { display: none; }
  .err { color: light-dark(#cf222e, #fca5a5); }
  .row { display: flex; gap: 8px; justify-content: flex-end; }
  button { font: inherit; padding: 4px 14px; border-radius: 6px; border: 1px solid light-dark(#8c959f, #4b5563);
    background: light-dark(#f6f8fa, #1b2028); color: inherit; cursor: pointer; }
  button.go { background: #1f6feb; border-color: #1f6feb; color: #fff; }
  button:focus-visible { outline: 2px solid #8cc4ff; outline-offset: 2px; }
  button[hidden] { display: none; }
`;

// 要素を作る（class と中の文字だけ）
function make<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, text = ''): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

export default defineContentScript({
  matches: ['https://www.dlsite.com/maniax/*'],
  runAt: 'document_idle',
  // WXT が「始まった」をページへ postMessage で知らせるのをやめる（ページのスクリプトに拡張機能の ID を見せない）
  noScriptStartedPostMessage: true,
  main() {
    // ふつうは document_start で # から外してある（ext-version.content.ts）
    const hash = takeHash() ?? location.hash;
    const payload = parsePayload(hash);
    if (!payload) return;
    // ページを再読み込みしても、もう一度出ないように # を消す
    history.replaceState(null, '', location.pathname + location.search);

    // ページのスクリプトから触れないように、閉じた shadow root の中に出す
    const host = document.createElement('div');
    host.style.cssText = 'position:fixed;right:16px;bottom:16px;z-index:2147483647;';
    const shadow = host.attachShadow({ mode: 'closed' });
    const style = document.createElement('style');
    style.textContent = CSS;
    const box = make('div', 'box');
    box.setAttribute('role', 'dialog');
    box.setAttribute('aria-labelledby', 't');
    const title = make('div', 'title', 'Ludifolio：ブックマーク係');
    title.id = 't';
    const msg = make('div', 'msg', 'お気に入りを調べています…');
    msg.setAttribute('role', 'status');
    const names = make('div', 'names');
    const go = make('button', 'go', '実行する');
    go.hidden = true;
    const no = make('button', 'no', 'やめる');
    const row = make('div', 'row');
    row.append(go, no);
    box.append(title, msg, names, row);
    shadow.append(style, box);
    document.documentElement.appendChild(host);

    const close = () => host.remove();
    const show = (text: string, isErr?: boolean) => { msg.textContent = text; msg.classList.toggle('err', !!isErr); };
    no.addEventListener('click', (e) => { if (e.isTrusted) close(); });

    // 対象の数と、パネルに出す文
    const describe = (p: BookmarkPlan): [number, string] => {
      const where = `お気に入り「${p.folderLabel}」`;
      if (payload.op === 'delete') return [p.remove.length, `${where}から次の ${p.remove.length} 件を消します。`];
      if (payload.op === 'add') return [p.add.length, `${where}に次の ${p.add.length} 件を足します。`];
      return [p.move.length, `${where}の中の次の ${p.move.length} 件を「${p.sub}」に移します。` + (p.createSub ? `\n（「${p.sub}」は新しく作ります）` : '')];
    };
    // 頼んで答えを受け取る（送れない・答えがないときは undefined）
    const ask = (type: 'plan' | 'apply'): Promise<BookmarkResponse | undefined> =>
      browser.runtime.sendMessage({ type, hash }).catch(() => undefined);

    ask('plan').then((res) => {
      if (!res || res.error || !res.plan) { show('お気に入りを読めませんでした。何も変えていません。', true); no.textContent = '閉じる'; return; }
      const p = res.plan;
      if (p.error) { show(p.error, true); no.textContent = '閉じる'; return; }
      const [n, text] = describe(p);
      if (n === 0) { show(`お気に入り「${p.folderLabel}」に当てはまるものはありません。何も変えていません。`); no.textContent = '閉じる'; return; }
      show(text + '\n押すまでは何も変わりません。');
      names.textContent = namesText(p.names);
      go.hidden = false;
      go.focus();
    });

    go.addEventListener('click', (e) => {
      if (!e.isTrusted) return; // ページのスクリプトからの「押した」は受け付けない
      go.hidden = true; no.hidden = true;
      show('書き換えています…');
      ask('apply').then((res) => {
        no.hidden = false; no.textContent = '閉じる';
        names.textContent = '';
        if (!res || res.error || !res.plan || !res.done) { show('書き換えられませんでした。', true); no.focus(); return; }
        if (res.plan.error) { show(res.plan.error, true); no.focus(); return; }
        show(resultText(payload.op, res.done, res.plan), res.done.failed > 0);
        no.focus();
      });
    });
  },
});
