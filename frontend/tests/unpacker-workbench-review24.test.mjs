// Run from the repo root with node --test frontend/tests/unpacker-workbench-review24.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import * as vue from "vue";
import ts from "typescript";

function setupUnpackWorkbench(apiOverrides = {}) {
  const file = new URL("../src/components/unpacker/UnpackWorkbenchTab.vue", import.meta.url);
  const source = readFileSync(file, "utf8").match(/<script setup[^>]*>([\s\S]*?)<\/script>/)[1];
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  });
  const listeners = new Map();
  const calls = [];
  const defaultApi = {
    pickUnpackFiles: async () => [],
    pickUnpackFolder: async () => null,
    unpackAnalyzePaths: async () => [],
    unpackCancel: async () => {},
    unpackIsRunning: async () => false,
    unpackOpenDir: async () => {},
    unpackStart: async (req) => {
      calls.push(req);
    },
  };
  const mocks = {
    vue: { ...vue, onMounted() {}, onUnmounted() {} },
    "vue-i18n": { useI18n: () => ({ t: (key) => key }) },
    "@tauri-apps/api/webview": {
      getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
    },
    "@tauri-apps/api/event": {
      listen: async (name, cb) => {
        listeners.set(name, cb);
        return () => listeners.delete(name);
      },
    },
    "../../stores/app": {
      useAppStore: () => vue.reactive({ libraryError: "", addGame: async () => true }),
    },
    "../../api/tauri": { ...defaultApi, ...apiOverrides },
    "lucide-vue-next": {},
  };
  const props = vue.reactive({
    settings: {
      conflictPolicy: "overwrite",
      folderNamingMode: "same",
      recursiveExtract: true,
      maxDepth: 5,
      useCustomOutputDir: false,
      customOutputDir: "",
      autoSubfolder: false,
      allowPackageUnpack: false,
    },
  });
  const init = new Function(
    "require",
    "exports",
    "defineProps",
    "defineEmits",
    outputText +
      "\nreturn { lastBatch, running, manualPassword, resumePasswords, errorMsg, startExtract, resumeResultWithPassword, retryFailedWithPassword, handleUnpackFinished };"
  );
  const ui = init(
    (name) => {
      assert.ok(Object.hasOwn(mocks, name), name);
      return mocks[name];
    },
    {},
    () => props,
    () => () => {}
  );
  return { ui, calls, listeners };
}

function makeResult(overrides = {}) {
  return {
    srcPath: "C:/out/a.zip",
    fileName: "a.zip",
    outputDir: "C:/out",
    ok: false,
    needsPassword: false,
    innerPaused: false,
    pendingPasswordPaths: [],
    resumeToken: undefined,
    blockedPackage: false,
    cancelled: false,
    layers: 1,
    files: 1,
    skippedConflicts: 0,
    blockedEntries: 0,
    elapsedSec: 0.1,
    passwordUsed: "",
    engineUsed: "7-Zip",
    message: "",
    logs: [],
    detectedGames: [],
    ...overrides,
  };
}

test("review24 wrong password retry keeps resume token and innerPaused state", async () => {
  const { ui, calls } = setupUnpackWorkbench();
  ui.lastBatch.value = {
    taskId: "t1",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/out/game.zip",
        fileName: "game.zip",
        needsPassword: true,
        innerPaused: true,
        pendingPasswordPaths: ["C:/out/part.zip"],
        resumeToken: "tok-1",
      }),
    ],
  };

  await ui.resumeResultWithPassword(ui.lastBatch.value.results[0], "wrong");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].resumeToken, "tok-1");
  assert.equal(calls[0].reuseExactOutDir, true);
  assert.equal(calls[0].deleteSourceOnSuccess, true);

  ui.handleUnpackFinished({
    taskId: "t2",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/out/part.zip",
        fileName: "part.zip",
        needsPassword: true,
        innerPaused: true,
        pendingPasswordPaths: ["C:/out/part.zip"],
        resumeToken: "tok-1",
        message: "wrong password",
      }),
    ],
  });

  const card = ui.lastBatch.value.results[0];
  assert.equal(card.srcPath, "C:/out/game.zip");
  assert.equal(card.innerPaused, true);
  assert.equal(card.needsPassword, true);
  assert.equal(card.resumeToken, "tok-1");
  assert.deepEqual(card.pendingPasswordPaths, ["C:/out/part.zip"]);

  await ui.resumeResultWithPassword(card, "correct");
  assert.equal(calls.length, 2);
  assert.equal(calls[1].resumeToken, "tok-1");
  assert.equal(calls[1].reuseExactOutDir, true);
  assert.deepEqual(calls[1].paths, ["C:/out/part.zip"]);
});

test("review24 single-card merge updates resumed card without losing sibling paused card", async () => {
  const { ui } = setupUnpackWorkbench();
  const cardA = makeResult({
    srcPath: "C:/out/a.zip",
    fileName: "a.zip",
    outputDir: "C:/out",
    needsPassword: true,
    innerPaused: true,
    pendingPasswordPaths: ["C:/out/pending_a.zip"],
    resumeToken: "tok-a",
    logs: ["outer-a"],
    detectedGames: [{ exePath: "C:/out/gameA.exe", title: "A", engineId: "mvmz", engineDetail: null, arch: "x64", is64Bit: true, recognized: true }],
  });
  const cardB = makeResult({
    srcPath: "C:/out/b.zip",
    fileName: "b.zip",
    outputDir: "C:/out",
    needsPassword: true,
    innerPaused: true,
    pendingPasswordPaths: ["C:/out/pending_b.zip"],
    resumeToken: "tok-b",
    logs: ["outer-b"],
  });
  ui.lastBatch.value = {
    taskId: "batch1",
    succeeded: 0,
    failed: 2,
    cancelled: false,
    results: [cardA, cardB],
  };

  await ui.resumeResultWithPassword(cardA, "pwA");
  ui.handleUnpackFinished({
    taskId: "resume-a",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/out/pending_a.zip",
        fileName: "pending_a.zip",
        outputDir: "C:/out",
        ok: true,
        layers: 1,
        files: 3,
        logs: ["inner-a"],
        passwordUsed: "pwA",
        detectedGames: [{ exePath: "C:/out/gameA2.exe", title: "A2", engineId: "renpy", engineDetail: null, arch: "x64", is64Bit: true, recognized: true }],
      }),
    ],
  });

  assert.equal(ui.lastBatch.value.results.length, 2);
  assert.equal(ui.lastBatch.value.succeeded, 1);
  assert.equal(ui.lastBatch.value.failed, 1);
  assert.equal(ui.lastBatch.value.results[0].srcPath, "C:/out/a.zip");
  assert.equal(ui.lastBatch.value.results[0].ok, true);
  assert.equal(ui.lastBatch.value.results[0].innerPaused, false);
  assert.deepEqual(ui.lastBatch.value.results[0].pendingPasswordPaths, []);
  assert.equal(ui.lastBatch.value.results[0].resumeToken, undefined);
  assert.deepEqual(ui.lastBatch.value.results[0].logs, ["outer-a", "inner-a"]);
  assert.equal(ui.lastBatch.value.results[0].detectedGames.length, 2);

  // Sibling card B is completely intact.
  assert.equal(ui.lastBatch.value.results[1].srcPath, "C:/out/b.zip");
  assert.equal(ui.lastBatch.value.results[1].innerPaused, true);
  assert.equal(ui.lastBatch.value.results[1].resumeToken, "tok-b");
  assert.deepEqual(ui.lastBatch.value.results[1].pendingPasswordPaths, ["C:/out/pending_b.zip"]);
});

test("review24 retryFailedWithPassword never funnels depth-2 innerPaused card into plain startExtract", async () => {
  const { ui, calls } = setupUnpackWorkbench();
  ui.manualPassword.value = "secret";
  ui.lastBatch.value = {
    taskId: "mixed",
    succeeded: 0,
    failed: 2,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/out/depth1.zip",
        fileName: "depth1.zip",
        needsPassword: true,
        innerPaused: false,
        pendingPasswordPaths: ["C:/out/depth1.zip"],
      }),
      makeResult({
        srcPath: "C:/out/depth2.zip",
        fileName: "depth2.zip",
        needsPassword: true,
        innerPaused: true,
        pendingPasswordPaths: ["C:/out/inner.zip"],
        resumeToken: "tok-d2",
      }),
    ],
  };

  await ui.retryFailedWithPassword();
  assert.equal(calls.length, 1);
  assert.deepEqual(calls[0].paths, ["C:/out/inner.zip"]);
  assert.equal(calls[0].resumeToken, "tok-d2");
  assert.equal(calls[0].reuseExactOutDir, true);
  assert.equal(calls[0].deleteSourceOnSuccess, true);

  ui.handleUnpackFinished({
    taskId: "d2-done",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/out/inner.zip",
        fileName: "inner.zip",
        ok: true,
      }),
    ],
  });

  // Depth-1 failure card must still be preserved!
  assert.equal(ui.lastBatch.value.results.length, 2);
  assert.equal(ui.lastBatch.value.results[0].srcPath, "C:/out/depth1.zip");
  assert.equal(ui.lastBatch.value.results[0].ok, false);
  assert.equal(ui.lastBatch.value.results[1].ok, true);

  // Next retry targets ONLY depth-1 failure and updates it in place.
  await ui.retryFailedWithPassword();
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[1].paths, ["C:/out/depth1.zip"]);
  assert.equal(calls[1].resumeToken, undefined);

  ui.handleUnpackFinished({
    taskId: "d1-done",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/out/depth1.zip",
        fileName: "depth1.zip",
        ok: true,
      }),
    ],
  });

  assert.equal(ui.lastBatch.value.succeeded, 2);
  assert.equal(ui.lastBatch.value.failed, 0);
});

test("review24 deeper re-pause replaces consumed pending archive with child pending archive", async () => {
  const { ui, calls } = setupUnpackWorkbench();
  ui.lastBatch.value = {
    taskId: "t1",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/out/game.zip",
        fileName: "game.zip",
        needsPassword: true,
        innerPaused: true,
        pendingPasswordPaths: ["C:/out/part.zip"],
        resumeToken: "tok-1",
      }),
    ],
  };

  await ui.resumeResultWithPassword(ui.lastBatch.value.results[0], "pw1");
  ui.handleUnpackFinished({
    taskId: "t2",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:\\out\\part.zip",
        fileName: "part.zip",
        needsPassword: true,
        innerPaused: true,
        pendingPasswordPaths: ["C:\\out\\deep.zip"],
        resumeToken: "tok-2",
      }),
    ],
  });

  const card = ui.lastBatch.value.results[0];
  assert.equal(card.srcPath, "C:/out/game.zip");
  assert.equal(card.innerPaused, true);
  assert.equal(card.resumeToken, "tok-2");
  assert.deepEqual(card.pendingPasswordPaths, ["C:\\out\\deep.zip"]);

  await ui.resumeResultWithPassword(card, "pw2");
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[1].paths, ["C:\\out\\deep.zip"]);
  assert.equal(calls[1].resumeToken, "tok-2");
});

test("review24 multi-pending resume retains only still-failing path across slash formats", async () => {
  const { ui } = setupUnpackWorkbench();
  ui.lastBatch.value = {
    taskId: "t1",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/out/bundle.zip",
        fileName: "bundle.zip",
        needsPassword: true,
        innerPaused: true,
        pendingPasswordPaths: ["C:/out/p1.zip", "C:/out/p2.zip"],
        resumeToken: "tok-m",
      }),
    ],
  };

  await ui.resumeResultWithPassword(ui.lastBatch.value.results[0], "pw1");
  ui.handleUnpackFinished({
    taskId: "t2",
    succeeded: 1,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:\\out\\p1.zip",
        fileName: "p1.zip",
        ok: true,
      }),
      makeResult({
        srcPath: "C:\\out\\p2.zip",
        fileName: "p2.zip",
        ok: false,
        needsPassword: true,
        innerPaused: true,
        pendingPasswordPaths: ["C:\\out\\p2.zip"],
        resumeToken: "tok-m",
      }),
    ],
  });

  const card = ui.lastBatch.value.results[0];
  assert.equal(card.ok, false);
  assert.equal(card.innerPaused, true);
  assert.equal(card.resumeToken, "tok-m");
  assert.deepEqual(card.pendingPasswordPaths, ["C:/out/p2.zip"]);
});
