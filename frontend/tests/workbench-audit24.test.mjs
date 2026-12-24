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
    " markGlossaryDirty, handleSaveGlossaryTerms, saveRowTranslation, isGlossaryDirty, noticeMsg, errorMsg, toggleLockRow };");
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

test("review24 older glossary save finishing last must not discard a newer save", async () => {
  const pending = [];
  let disk = {};
  const ui = setupWorkbench({
    async queryTranslationEntries() {
      return { entries: [], totalMatched: 0, termGlossary: disk };
    },
    async saveTermGlossary(_pid, _title, map) {
      await new Promise((resolve) => pending.push(resolve));
      disk = map;
    },
  });
  await ui.loadEntries();
  ui.termRows.value = [{ term: "Town", target: "城镇" }];
  ui.markGlossaryDirty();
  const older = ui.handleSaveGlossaryTerms();
  ui.termRows.value[0].target = "小镇";
  ui.markGlossaryDirty();
  const newer = ui.handleSaveGlossaryTerms();
  if (pending.length === 2) {
    pending[1]();
    await newer;
    pending[0]();
    await older;
  } else {
    pending[0]();
    await older;
    if (pending.length > 1) pending[1]();
    await newer;
  }
  assert.equal(ui.termRows.value[0].target, "小镇",
    "last edit lost, disk=" + disk.Town + ", dirty=" + ui.isGlossaryDirty.value);
  assert.ok(disk.Town === "小镇" || ui.isGlossaryDirty.value);
});

test("review24 three rapid glossary edits coalesce into two serialized saves", async () => {
  const pending = [];
  const savedSnapshots = [];
  let disk = {};
  const ui = setupWorkbench({
    async queryTranslationEntries() {
      return { entries: [], totalMatched: 0, termGlossary: disk };
    },
    async saveTermGlossary(_pid, _title, map) {
      savedSnapshots.push({ ...map });
      await new Promise((resolve) => pending.push(resolve));
      disk = { ...map };
    },
  });
  await ui.loadEntries();
  ui.termRows.value = [{ term: "Town", target: "v1" }];
  ui.markGlossaryDirty();
  const p1 = ui.handleSaveGlossaryTerms();
  ui.termRows.value[0].target = "v2";
  ui.markGlossaryDirty();
  const p2 = ui.handleSaveGlossaryTerms();
  ui.termRows.value[0].target = "v3";
  ui.markGlossaryDirty();
  const p3 = ui.handleSaveGlossaryTerms();

  assert.equal(pending.length, 1);
  pending[0]();
  await p1;
  assert.equal(pending.length, 2);
  pending[1]();
  await Promise.all([p2, p3]);

  assert.equal(savedSnapshots.length, 2);
  assert.equal(savedSnapshots[0].Town, "v1");
  assert.equal(savedSnapshots[1].Town, "v3");
  assert.equal(disk.Town, "v3");
  assert.equal(ui.isGlossaryDirty.value, false);
});

test("review24 glossary save error does not abort queued save", async () => {
  const pending = [];
  let disk = {};
  const ui = setupWorkbench({
    async queryTranslationEntries() {
      return { entries: [], totalMatched: 0, termGlossary: disk };
    },
    async saveTermGlossary(_pid, _title, map) {
      await new Promise((resolve, reject) => pending.push({ resolve, reject }));
      disk = { ...map };
    },
  });
  await ui.loadEntries();
  ui.termRows.value = [{ term: "Town", target: "first" }];
  ui.markGlossaryDirty();
  const p1 = ui.handleSaveGlossaryTerms();
  ui.termRows.value[0].target = "second";
  ui.markGlossaryDirty();
  const p2 = ui.handleSaveGlossaryTerms();

  pending[0].reject(new Error("boom-1"));
  await p1;
  assert.match(ui.errorMsg.value, /boom-1/);
  assert.equal(pending.length, 2);
  pending[1].resolve();
  await p2;
  assert.equal(disk.Town, "second");
  assert.equal(ui.isGlossaryDirty.value, false);
});

test("review24 independent projects save glossaries concurrently without blocking", async () => {
  const pending = {};
  const disk = {};
  const ui = setupWorkbench({
    async queryTranslationEntries(pid) {
      return { entries: [], totalMatched: 0, termGlossary: disk[pid] ?? {} };
    },
    async saveTermGlossary(pid, _title, map) {
      await new Promise((resolve) => {
        pending[pid] = resolve;
      });
      disk[pid] = { ...map };
    },
  });
  ui.store.activeTranslationProjectId = "pA";
  await ui.loadEntries();
  ui.termRows.value = [{ term: "A", target: "甲" }];
  ui.markGlossaryDirty();
  const saveA = ui.handleSaveGlossaryTerms();

  ui.store.activeTranslationProjectId = "pB";
  await ui.loadEntries();
  ui.termRows.value = [{ term: "B", target: "乙" }];
  ui.markGlossaryDirty();
  const saveB = ui.handleSaveGlossaryTerms();

  assert.equal(typeof pending.pA, "function");
  assert.equal(typeof pending.pB, "function");
  pending.pB();
  await saveB;
  pending.pA();
  await saveA;
  assert.equal(disk.pA.A, "甲");
  assert.equal(disk.pB.B, "乙");
});

test("review24 overlapping saveRowTranslation calls on same row serialize and keep latest value", async () => {
  const pending = [];
  const saved = [];
  const ui = setupWorkbench({
    async queryTranslationEntries() {
      return {
        entries: [{ original: "Hello", translated: "", context: "message", status: "untranslated", locked: false, warning: null }],
        totalMatched: 1,
        termGlossary: {},
      };
    },
    async upsertTranslationEntry(_pid, _title, orig, translated) {
      saved.push(translated);
      await new Promise((resolve) => pending.push(resolve));
      return { original: orig, translated, context: "message", status: "reviewed", locked: true, warning: null };
    },
  });
  await ui.loadEntries();
  const row = ui.pageData.value.entries[0];
  row.translated = "你好";
  const r1 = ui.saveRowTranslation(row);
  row.translated = "您好";
  const r2 = ui.saveRowTranslation(row);
  assert.equal(pending.length, 1);
  pending[0]();
  await r1;
  assert.equal(pending.length, 2);
  pending[1]();
  await r2;
  assert.deepEqual(saved, ["你好", "您好"]);
  assert.equal(row.translated, "您好");
  assert.equal(row.status, "reviewed");
  assert.equal(row.locked, true);
});

test("recheck24 double save on clean glossary then switch must not erase terms", async () => {
  const disk = { audit24: { Town: "小镇", Forest: "森林" }, other: { Book: "书" } };
  const writes = [];
  let release;
  const wait = new Promise(resolve => { release = resolve; });
  const ui = setupWorkbench({
    async queryTranslationEntries(pid) {
      return { entries: [], totalMatched: 0, termGlossary: { ...disk[pid] } };
    },
    async saveTermGlossary(pid, _title, map) {
      writes.push([pid, { ...map }]);
      await wait;
      disk[pid] = { ...map };
    },
  });
  await ui.loadEntries();
  assert.equal(ui.termRows.value.length, 2);
  assert.equal(ui.isGlossaryDirty.value, false);
  const older = ui.handleSaveGlossaryTerms();
  const newer = ui.handleSaveGlossaryTerms();
  ui.store.activeTranslationProjectId = "other";
  await vue.nextTick();
  await ui.loadEntries();
  release();
  await Promise.all([older, newer]);
  assert.deepEqual(disk.other, { Book: "书" });
  assert.deepEqual(disk.audit24, { Town: "小镇", Forest: "森林" }, JSON.stringify(writes));
});

test("recheck24 queued glossary save must not commit a later unsaved edit", async () => {
  let disk = { Town: "旧值" };
  let release;
  const wait = new Promise(resolve => { release = resolve; });
  const ui = setupWorkbench({
    async queryTranslationEntries() {
      return { entries: [], totalMatched: 0, termGlossary: { ...disk } };
    },
    async saveTermGlossary(_pid, _title, map) {
      await wait;
      disk = { ...map };
    },
  });
  await ui.loadEntries();
  ui.termRows.value[0].target = "城镇";
  ui.markGlossaryDirty();
  const older = ui.handleSaveGlossaryTerms();
  ui.termRows.value[0].target = "小镇";
  ui.markGlossaryDirty();
  const newer = ui.handleSaveGlossaryTerms();
  // Editing the next draft, no third save.
  ui.termRows.value[0].target = "";
  ui.markGlossaryDirty();
  release();
  await Promise.all([older, newer]);
  assert.deepEqual({
    disk, draft: ui.termRows.value[0]?.target, dirty: ui.isGlossaryDirty.value,
  }, { disk: { Town: "小镇" }, draft: "", dirty: true });
});
