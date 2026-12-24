// Run from the repo root with node --test frontend/tests/workbench-audit24.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import * as vue from "vue";
import ts from "typescript";

// Execute actual <script setup> handlers using the installed Vue reactivity and mock IPC.
// No WebView, DOM rendering, live game, or user project data is needed.
function setupWorkbench(api) {
  const file = new URL("../src/components/translation/TranslationWorkbenchTab.vue", import.meta.url);
  const source = readFileSync(file, "utf8").match(/<script setup[^>]*>([\s\S]*?)<\/script>/)[1];
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  });
  const store = vue.reactive({
    activeTranslationProjectId: "audit24", library: [], translationProjects: [],
    readySessions: [], projectRevisionMap: {}, realtimeStatusMap: {}, batchProgressMap: {},
  });
  const mocks = {
    vue: { ...vue, onMounted() {}, onUnmounted() {} },
    "vue-i18n": { useI18n: () => ({ t: (key) => key }) },
    "../../stores/app": { useAppStore: () => store },
    "../../api/tauri": api,
    "lucide-vue-next": {},
  };
  const init = new Function("require", "exports", outputText +
    "\nreturn { store, loadEntries, offset, limit, pageData, deleteRow, termRows," +
    " markGlossaryDirty, handleSaveGlossaryTerms, isGlossaryDirty, noticeMsg, errorMsg, toggleLockRow };");
  return init((name) => {
    assert.ok(Object.hasOwn(mocks, name), name);
    return mocks[name];
  }, {});
}

test("audit24 deleting the only row of page 2 shows remaining rows", async () => {
  const rows = [];
  const ui = setupWorkbench({
    async queryTranslationEntries(_pid, _title, _q, _filter, offset, limit) {
      return { entries: rows.slice(offset, offset + limit), totalMatched: rows.length };
    },
    async deleteTranslationEntries(_pid, _title, [key]) {
      const idx = rows.findIndex((e) => e.original === key);
      assert.equal(idx, ui.limit);
      rows.splice(idx, 1);
      return 1;
    },
  });
  for (let i = 0; i <= ui.limit; ++i) rows.push({ original: "row-" + i, translated: "" });
  ui.offset.value = ui.limit;
  await ui.loadEntries();
  assert.equal(ui.pageData.value.entries.length, 1);
  await ui.deleteRow(ui.pageData.value.entries[0]);
  assert.equal(ui.errorMsg.value, null);
  assert.equal(ui.pageData.value.totalMatched, ui.limit);
  assert.ok(ui.pageData.value.entries.length > 0,
    "remaining=" + rows.length + ", offset=" + ui.offset.value + ", visible=0");
});

test("audit24 out-of-range offset resets to 0 when totalMatched is 0", async () => {
  const ui = setupWorkbench({
    async queryTranslationEntries(_pid, _title, _q, _filter, offset, limit) {
      return { entries: [].slice(offset, offset + limit), totalMatched: 0 };
    },
    async deleteTranslationEntries() {
      return 1;
    },
  });
  ui.offset.value = ui.limit * 2;
  await ui.loadEntries();
  assert.equal(ui.errorMsg.value, null);
  assert.equal(ui.offset.value, 0);
  assert.equal(ui.pageData.value.totalMatched, 0);
  assert.equal(ui.pageData.value.entries.length, 0);
});

test("audit24 glossary edits made while save is pending survive the refresh", async () => {
  let release;
  const pending = new Promise((resolve) => { release = resolve; });
  let disk = {};
  const ui = setupWorkbench({
    async queryTranslationEntries() {
      return { entries: [], totalMatched: 0, termGlossary: disk };
    },
    async saveTermGlossary(_pid, _title, map) {
      await pending;
      disk = map;
    },
  });
  await ui.loadEntries();
  ui.termRows.value = [{ term: "Town", target: "城镇" }];
  ui.markGlossaryDirty();
  const save = ui.handleSaveGlossaryTerms();
  ui.termRows.value[0].target = "小镇";
  ui.markGlossaryDirty();
  release();
  await save;
  assert.equal(ui.errorMsg.value, null);
  assert.equal(disk.Town, "城镇");
  assert.equal(ui.termRows.value[0].target, "小镇");
  assert.equal(ui.isGlossaryDirty.value, true);
});

test("audit24 glossary save finishing after project switch does not clobber active project", async () => {
  let release;
  const pending = new Promise((resolve) => { release = resolve; });
  let queriedPids = [];
  const ui = setupWorkbench({
    async queryTranslationEntries(pid) {
      queriedPids.push(pid);
      return {
        entries: [],
        totalMatched: 0,
        termGlossary: pid === "projB" ? { Hero: "勇者" } : {},
      };
    },
    async saveTermGlossary() {
      await pending;
    },
  });
  ui.store.activeTranslationProjectId = "projA";
  await ui.loadEntries();
  ui.termRows.value = [{ term: "Town", target: "城镇" }];
  ui.markGlossaryDirty();
  const save = ui.handleSaveGlossaryTerms();

  // Switch to projB before projA's save resolves
  ui.store.activeTranslationProjectId = "projB";
  await ui.loadEntries();
  assert.equal(ui.termRows.value[0].term, "Hero");
  queriedPids = [];
  ui.noticeMsg.value = null;

  release();
  await save;
  assert.equal(ui.noticeMsg.value, null);
  assert.deepEqual(queriedPids, []);
  assert.equal(ui.termRows.value[0].term, "Hero");
  assert.equal(ui.termRows.value[0].target, "勇者");
});
