// AS Patch Finder のデータの形（保存する形・画面で使う形）。
// 保存の形（apf-auto・apf-marks・apf-local・apf-rev）は前の版と同じにする（変えると前の保存が読めなくなる）。

// 版の情報（タイトルから読んだもの）
export interface ApfVersion {
  version: string | null;
  dateVer: string | null;
}
// 新しさを比べられるもの（検索結果の行・保存したスレッド）
export interface ApfComparable extends ApfVersion {
  posted: number;
  lastDate?: string | null;
  revDate?: string | null;
}
// 検索結果のページの 1 行（search-page.ts の analyze が作る）
export interface ApfRow extends ApfComparable {
  li: HTMLElement;
  title: string;
  dates: string[];
  href: string;
  code: string | null;
  isPatch: boolean;
  isRequest: boolean;
  origIndex: number;
  lastDate: string | null;
  group: string;
  weak?: boolean;
  isLatest?: boolean;
  groupSize?: number;
}
// DLsite の更新情報 1 件（新しい順に並べて持つ）
export interface ApfRevision {
  date: string;
  version: string | null;
}
// 自動検索で見つけたスレッド（保存する形）
export interface ApfThread {
  url: string;
  title: string;
  kind: 'thread' | 'post';
  forum: string;
  posted: number;
  hasCode: boolean;
  byTitle?: boolean;
}
// 保存したスレッドに、タイトルから読んだ版の情報を付けたもの（表示のたびに作る）
export interface ApfThreadInfo extends ApfThread, ApfComparable {
  lastDate: string | null;
  isPatch: boolean;
  isRequest: boolean;
  isLatest: boolean;
  revDate: string | null;
}
// 1 作品分のスレッドを並べ、最新を決めた結果
export interface ApfRanked {
  list: ApfThreadInfo[];
  latest: ApfThreadInfo | null;
  basis: string;
  patchOnly: boolean;
  byTitle: boolean;
  count: number;
  mixed: boolean;
}
// 前回と比べて変わったこと（新着・更新の印）
export interface ApfChanges {
  newCount: number;
  latestChanged: boolean;
  from: string;
  to: string;
  at?: number;
}
// 1 作品分の自動検索の結果
export interface ApfResult {
  at: number;
  threads: ApfThread[];
  error?: string;
  okAt?: number;
  keyword?: string;
  changes?: ApfChanges;
}
export type ApfListName = 'wish' | 'owned';
// Ludifolio へ結果を送る先（Ludifolio から開いたときだけ。24 時間）
export interface ApfReturnTo {
  port: number;
  token: string;
  at: number;
}
// 自動検索の保存（apf-auto）
export interface ApfAuto {
  queue: string[];
  results: Record<string, ApfResult>;
  titles: Record<string, string>;
  useTitles: boolean;
  interval: number;
  staleDays: number;
  list: ApfListName;
  lists: Record<ApfListName, string[]>;
  // 結果の送り先。リストごとに覚える（returnTo は「持っている」、returnWish は「気になる」）
  returnTo?: ApfReturnTo | null;
  returnWish?: ApfReturnTo | null;
}
// 作品の印（apf-marks）
export interface ApfMark {
  s: 'done' | 'skip';
  at: number;
}
// 手元の版（apf-local）
export interface ApfLocal {
  v: string;
  src: 'folder' | 'hand';
}
// DLsite の更新情報の保存（apf-rev）の 1 作品分
export interface ApfRevCache {
  at: number;
  revs: ApfRevision[];
}
// 手元の版と、AS の最新の版を比べた答え
export type ApfLocalCmp = 'newer' | 'same' | 'older' | 'unknown';
