// AS Patch Finder の検索結果の整理（lib/apf/search-page.ts）のうち、保存してある設定の読み方のテスト
//   cd extension && npm test
import assert from 'node:assert/strict';
import { test } from 'vitest';
import { savedSort } from '../lib/apf/search-page';

test('今ある並び順は、保存したまま使う', () => {
  for (const k of ['group', 'posted', 'orig']) assert.equal(savedSort(k), k);
});

test('なくした並び順や読めない値は「作品ごと」に戻す', () => {
  for (const v of ['version', '', undefined, null, 1]) assert.equal(savedSort(v), 'group');
});
