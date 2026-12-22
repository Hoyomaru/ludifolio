// Ludifolio：Ludifolio が URL の # に入れて渡すもの（持っている作品のリストと合言葉・ブックマークの操作）を、ページから隠す。
// document_start（entrypoints/ext-version.content.ts）で # から外してここに置き、document_idle で動く側（AS Patch Finder・
// ブックマーク係）が 1 回だけ取り出す。同じ拡張機能の content script は、同じページで 1 つの global を分け合い、ページのスクリプトからは見えない。

const KEY = '__ludifolioHash';
type Shared = { [KEY]?: string };

// 隠すものなら、アドレスバーに残す # を返す（自動検索のパネルは、再読み込みしても開くように #apf-auto を残す）。隠さないものなら null
export function publicHash(hash: string): string | null {
  if (/^#apf-(auto|owned)=/.test(hash)) return '#apf-auto';
  if (hash.startsWith('#gpt-bookmarks=')) return '';
  return null;
}

export function stashHash(hash: string): void {
  (globalThis as Shared)[KEY] = hash;
}

// 置いてあれば取り出す（2 回目からは null）
export function takeHash(): string | null {
  const g = globalThis as Shared, h = g[KEY];
  delete g[KEY];
  return h ?? null;
}
