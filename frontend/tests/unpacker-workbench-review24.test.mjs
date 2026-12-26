// Run from the repo root with node --test frontend/tests/unpacker-workbench-review24.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import * as vue from "vue";
import ts from "typescript";

const storeSource = readFileSync(
  new URL("../src/stores/unpackerWorkbench.ts", import.meta.url),
  "utf8"
);
const componentSource = readFileSync(
  new URL("../src/components/unpacker/UnpackWorkbenchTab.vue", import.meta.url),
  "utf8"
).match(/<script setup[^>]*>([\s\S]*?)<\/script>/)[1];

const { outputText: storeOutput } = ts.transpileModule(storeSource, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
});
const { outputText: componentOutput } = ts.transpileModule(componentSource, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
});

function makeAnalysis(path, overrides = {}) {
  const fileName = path.split(/[\\/]/).pop() || path;
  return {
    path,
    fileName,
    size: 1024,
    kind: "zip",
    label: "ZIP",
    detail: "",
    encryptedHint: false,
    extensionSpoofed: false,
    hasUnsafeEntries: false,
    zones: [],
    preview: [],
    previewSkippedReason: null,
    volumeInfo: null,
    ...overrides,
  };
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

function setupUnpackWorkbench(apiOverrides = {}, options = {}) {
  const listeners = new Map();
  const calls = [];
  const savedSettingsCalls = [];
  const eventsOrder = [];
  let dragUnlistenCount = 0;
  let dragListener = null;
  let dragAttachCount = 0;
  let listenCallCount = 0;

  const win = options.windowObj ?? { __TAURI_INTERNALS__: {} };

  const defaultApi = {
    pickUnpackFiles: async () => [],
    pickUnpackFolder: async () => null,
    unpackAnalyzePaths: async (paths) => paths.map((p) => makeAnalysis(p)),
    unpackCancel: async () => {},
    unpackIsRunning: async () => {
      eventsOrder.push("unpackIsRunning");
      return false;
    },
    unpackOpenDir: async () => {},
    unpackSaveSettings: async (s) => {
      eventsOrder.push("unpackSaveSettings");
      savedSettingsCalls.push(s);
      return s;
    },
    unpackStart: async (req) => {
      calls.push(req);
    },
  };
  const api = { ...defaultApi, ...apiOverrides };

  const eventMock = {
    listen: async (name, cb) => {
      listenCallCount++;
      eventsOrder.push(`listen:${name}`);
      listeners.set(name, cb);
      return () => listeners.delete(name);
    },
  };

  const storeExports = {};
  const initStore = new Function("require", "exports", "window", storeOutput);
  initStore(
    (name) => {
      if (name === "vue") return vue;
      if (name === "@tauri-apps/api/event") return eventMock;
      if (name === "../api/tauri") return api;
      throw new Error(`Unexpected store import: ${name}`);
    },
    storeExports,
    win
  );
  storeExports.resetUnpackerWorkbenchState();

  function createComponentInstance() {
    const mountedCbs = [];
    const unmountedCbs = [];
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
    const mocks = {
      vue: {
        ...vue,
        onMounted(fn) {
          mountedCbs.push(fn);
        },
        onUnmounted(fn) {
          unmountedCbs.push(fn);
        },
      },
      "vue-i18n": { useI18n: () => ({ t: (key, params) => (params ? `${key}:${JSON.stringify(params)}` : key) }) },
      "@tauri-apps/api/webview": {
        getCurrentWebview: () => ({
          onDragDropEvent: async (cb) => {
            dragAttachCount++;
            dragListener = cb;
            return () => {
              dragUnlistenCount++;
              if (dragListener === cb) dragListener = null;
            };
          },
        }),
      },
      "@tauri-apps/api/event": eventMock,
      "../../stores/app": {
        useAppStore: () => vue.reactive({ libraryError: "", addGame: async () => true }),
      },
      "../../stores/unpackerWorkbench": storeExports,
      "../../api/tauri": api,
      "lucide-vue-next": {},
    };
    const init = new Function(
      "require",
      "exports",
      "window",
      "defineProps",
      "defineEmits",
      componentOutput +
        "\nreturn { queuePaths, analyses, analyzing, running, progress, lastBatch, manualPassword, resumePasswords, expandedPreviews, expandedLogs, addedExePaths, errorMsg, noticeMsg, hasNeedsPassword, canClearResults, isDragOver, allowPackage, cardKey, isPathInFlight, addPaths, analyzeQueue, removeFromQueue, clearQueue, clearResults, startExtract, resumeResultWithPassword, retryFailedWithPassword, onAllowPackageChange, handleUnpackFinished: wb.handleUnpackFinished };"
    );
    const ui = init(
      (name) => {
        assert.ok(Object.hasOwn(mocks, name), `Unexpected component import: ${name}`);
        return mocks[name];
      },
      {},
      win,
      () => props,
      () => () => {}
    );
    return {
      ui,
      props,
      async mount() {
        for (const fn of mountedCbs) await fn();
      },
      unmount() {
        for (const fn of unmountedCbs) fn();
      },
    };
  }

  const primary = createComponentInstance();
  return {
    ui: primary.ui,
    store: storeExports,
    calls,
    savedSettingsCalls,
    eventsOrder,
    listeners,
    mount: primary.mount,
    unmount: primary.unmount,
    remount: createComponentInstance,
    getDragStats: () => ({
      attachCount: dragAttachCount,
      unlistenCount: dragUnlistenCount,
      active: dragListener !== null,
      listenCallCount,
    }),
    emitDrag: (payload) => {
      if (dragListener) dragListener({ payload });
    },
  };
}

// ---------------------------------------------------------------------------
// Existing review24 regression tests (now running against real store + tab)
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// New queue lifecycle, accumulation, concurrency, and persistence tests
// ---------------------------------------------------------------------------

test("scenario 1: sequential drag A -> extract A -> drag B -> extract B sends only [B] and prepends B", async () => {
  const { ui, calls } = setupUnpackWorkbench();
  await ui.addPaths(["C:/in/a.zip"]);
  await ui.startExtract();
  assert.deepEqual(calls[0].paths, ["C:/in/a.zip"]);

  ui.handleUnpackFinished({
    taskId: "batch-a",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [makeResult({ srcPath: "\\\\?\\C:\\in\\a.zip", fileName: "a.zip", ok: true })],
  });

  assert.deepEqual(ui.queuePaths.value, []);
  assert.deepEqual(ui.analyses.value, []);
  assert.equal(ui.lastBatch.value.results.length, 1);

  await ui.addPaths(["C:/in/b.zip"]);
  await ui.startExtract();
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[1].paths, ["C:/in/b.zip"]);

  ui.handleUnpackFinished({
    taskId: "batch-b",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [makeResult({ srcPath: "C:/in/b.zip", fileName: "b.zip", ok: true })],
  });

  assert.deepEqual(ui.queuePaths.value, []);
  assert.equal(ui.lastBatch.value.results.length, 2);
  assert.equal(ui.lastBatch.value.results[0].fileName, "b.zip");
  assert.equal(ui.lastBatch.value.results[1].fileName, "a.zip");
  assert.equal(ui.lastBatch.value.succeeded, 2);
  assert.equal(ui.lastBatch.value.failed, 0);
});

test("scenario 2: re-extracting same file A assigns distinct cardIds and isolates per-card state", async () => {
  const { ui } = setupUnpackWorkbench();
  await ui.addPaths(["C:/in/a.zip"]);
  await ui.startExtract();
  ui.handleUnpackFinished({
    taskId: "b1",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [makeResult({ srcPath: "C:/in/a.zip", fileName: "a.zip", needsPassword: true, logs: ["run1"] })],
  });

  const firstCard = ui.lastBatch.value.results[0];
  const k1 = ui.cardKey(firstCard);
  ui.resumePasswords.value[k1] = "pw-first";
  ui.expandedLogs.value[k1] = true;

  await ui.startExtract();
  ui.handleUnpackFinished({
    taskId: "b2",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [makeResult({ srcPath: "C:/in/a.zip", fileName: "a.zip", needsPassword: true, logs: ["run2"] })],
  });

  assert.equal(ui.lastBatch.value.results.length, 2);
  const secondCard = ui.lastBatch.value.results[0];
  const k2 = ui.cardKey(secondCard);
  assert.notEqual(k1, k2, "each result card must receive a unique cardId");
  ui.resumePasswords.value[k2] = "pw-second";
  assert.equal(ui.resumePasswords.value[k1], "pw-first");
  assert.equal(ui.resumePasswords.value[k2], "pw-second");
  assert.equal(ui.expandedLogs.value[k1], true);
  assert.equal(ui.expandedLogs.value[k2], undefined);

  // clearResults clears all result-scoped maps cleanly without touching queue
  ui.clearResults();
  assert.equal(ui.lastBatch.value, null);
  assert.deepEqual(ui.resumePasswords.value, {});
  assert.deepEqual(ui.expandedLogs.value, {});
  assert.deepEqual(ui.queuePaths.value, ["C:/in/a.zip"]);
});

test("scenario 3: partial failure retains B and C, removes A, and inline retry removes B on success", async () => {
  const { ui, calls } = setupUnpackWorkbench();
  await ui.addPaths(["C:/in/a.zip", "C:/in/b.zip", "C:/in/c.apk"]);
  await ui.startExtract();

  ui.handleUnpackFinished({
    taskId: "partial",
    succeeded: 1,
    failed: 2,
    cancelled: false,
    results: [
      makeResult({ srcPath: "C:/in/a.zip", fileName: "a.zip", ok: true }),
      makeResult({ srcPath: "C:/in/b.zip", fileName: "b.zip", ok: false, needsPassword: true, pendingPasswordPaths: ["C:/in/b.zip"] }),
      makeResult({ srcPath: "C:/in/c.apk", fileName: "c.apk", ok: false, blockedPackage: true }),
    ],
  });

  assert.deepEqual(ui.queuePaths.value, ["C:/in/b.zip", "C:/in/c.apk"]);
  const bCard = ui.lastBatch.value.results.find((r) => r.fileName === "b.zip");
  ui.resumePasswords.value[ui.cardKey(bCard)] = "  open-sesame  ";
  await ui.resumeResultWithPassword(bCard);
  assert.equal(calls[1].manualPassword, "open-sesame");

  ui.handleUnpackFinished({
    taskId: "retry-b",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [makeResult({ srcPath: "C:/in/b.zip", fileName: "b.zip", ok: true, outputDir: "C:/out/b_final" })],
  });

  assert.deepEqual(ui.queuePaths.value, ["C:/in/c.apk"]);
  assert.equal(ui.lastBatch.value.succeeded, 2);
  assert.equal(ui.lastBatch.value.failed, 1);
});

test("scenario 4: innerPaused removed from queue on pause and card resume does not remove re-queued copy", async () => {
  const { ui } = setupUnpackWorkbench();
  await ui.addPaths(["C:/in/nested.zip"]);
  await ui.startExtract();
  ui.handleUnpackFinished({
    taskId: "p1",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/in/nested.zip",
        fileName: "nested.zip",
        needsPassword: true,
        innerPaused: true,
        pendingPasswordPaths: ["C:/out/inner.zip"],
        resumeToken: "tok-n",
      }),
    ],
  });
  assert.deepEqual(ui.queuePaths.value, []);

  // User re-queues same file path for a fresh run while resuming the old paused card.
  await ui.addPaths(["C:/in/nested.zip"]);
  assert.deepEqual(ui.queuePaths.value, ["C:/in/nested.zip"]);

  await ui.resumeResultWithPassword(ui.lastBatch.value.results[0], "innerpw");
  ui.handleUnpackFinished({
    taskId: "p2",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [makeResult({ srcPath: "C:/out/inner.zip", fileName: "inner.zip", ok: true })],
  });

  assert.equal(ui.lastBatch.value.results[0].ok, true);
  assert.deepEqual(ui.queuePaths.value, ["C:/in/nested.zip"], "resuming old innerPaused card must not touch newly queued item");
});

test("scenario 5: cancelled batch keeps cancelled and not-started items; empty cancelled batch flags cancelled", async () => {
  const { ui } = setupUnpackWorkbench();
  await ui.addPaths(["C:/in/a.zip", "C:/in/b.zip", "C:/in/c.zip"]);
  await ui.startExtract();

  ui.handleUnpackFinished({
    taskId: "cancel-mixed",
    succeeded: 1,
    failed: 1,
    cancelled: true,
    results: [
      makeResult({ srcPath: "C:/in/a.zip", fileName: "a.zip", ok: true }),
      makeResult({ srcPath: "C:/in/b.zip", fileName: "b.zip", ok: false, cancelled: true }),
    ],
  });

  assert.deepEqual(ui.queuePaths.value, ["C:/in/b.zip", "C:/in/c.zip"]);
  assert.equal(ui.lastBatch.value.cancelled, true);

  ui.clearResults();
  ui.handleUnpackFinished({
    taskId: "cancel-empty",
    succeeded: 0,
    failed: 0,
    cancelled: true,
    results: [],
  });
  assert.equal(ui.lastBatch.value.cancelled, true);
  assert.equal(ui.lastBatch.value.results.length, 0);
  assert.deepEqual(ui.queuePaths.value, ["C:/in/b.zip", "C:/in/c.zip"]);
});

test("scenario 6: queuing B while A is running protects A in-flight and next start sends only [B]", async () => {
  const { ui, calls } = setupUnpackWorkbench();
  await ui.addPaths(["C:/in/a.zip"]);
  await ui.startExtract();
  assert.equal(ui.running.value, true);
  assert.equal(ui.isPathInFlight("C:/in/a.zip"), true);

  await ui.addPaths(["C:/in/b.zip"]);
  assert.deepEqual(ui.queuePaths.value, ["C:/in/a.zip", "C:/in/b.zip"]);
  // Removing in-flight item A is blocked; removing queued B works (we re-add after checking).
  ui.removeFromQueue("C:/in/a.zip");
  assert.deepEqual(ui.queuePaths.value, ["C:/in/a.zip", "C:/in/b.zip"]);
  // clearQueue protects in-flight A and clears only B.
  ui.clearQueue();
  assert.deepEqual(ui.queuePaths.value, ["C:/in/a.zip"]);
  await ui.addPaths(["C:/in/b.zip"]);

  ui.handleUnpackFinished({
    taskId: "run-a",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [makeResult({ srcPath: "C:/in/a.zip", fileName: "a.zip", ok: true })],
  });

  assert.equal(ui.running.value, false);
  assert.equal(ui.isPathInFlight("C:/in/a.zip"), false);
  assert.deepEqual(ui.queuePaths.value, ["C:/in/b.zip"]);

  await ui.startExtract();
  assert.deepEqual(calls[1].paths, ["C:/in/b.zip"]);
});

test("scenario 7: tab-switch persistence keeps state & backend listeners while unlistening drag", async () => {
  const env = setupUnpackWorkbench();
  await env.mount();
  assert.equal(env.getDragStats().active, true);
  // Backend listeners must subscribe BEFORE unpackIsRunning().
  assert.ok(env.eventsOrder.indexOf("listen:unpack:finished") >= 0);
  assert.ok(env.eventsOrder.indexOf("listen:unpack:finished") < env.eventsOrder.indexOf("unpackIsRunning"));

  await env.ui.addPaths(["C:/in/a.zip"]);
  await env.ui.startExtract();

  // Switch away from UnpackWorkbenchTab
  env.unmount();
  assert.equal(env.getDragStats().unlistenCount, 1);
  assert.equal(env.getDragStats().active, false);

  // Backend finishes while tab is unmounted
  env.listeners.get("unpack:finished")({
    payload: {
      taskId: "bg-done",
      succeeded: 1,
      failed: 0,
      cancelled: false,
      results: [makeResult({ srcPath: "C:/in/a.zip", fileName: "a.zip", ok: true })],
    },
  });

  // Switch back (new component instance mounted)
  const remounted = env.remount();
  await remounted.mount();
  assert.equal(env.getDragStats().attachCount, 2);
  assert.equal(env.getDragStats().active, true);
  assert.equal(env.getDragStats().listenCallCount, 2, "backend listeners must remain singleton");
  assert.deepEqual(remounted.ui.queuePaths.value, []);
  assert.equal(remounted.ui.running.value, false);
  assert.equal(remounted.ui.lastBatch.value.results.length, 1);
  assert.equal(remounted.ui.lastBatch.value.results[0].fileName, "a.zip");
});

test("scenario 8: depth-1 retry updates outputDir, clears stale needsPassword, and forwards sourcePaths", async () => {
  const { ui, calls } = setupUnpackWorkbench();
  await ui.addPaths(["C:/in/part_a.dat", "C:/in/part_b.dat"]);
  await ui.startExtract();

  ui.handleUnpackFinished({
    taskId: "ren-fail",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/in/part_a.dat",
        sourcePaths: ["C:/in/part_a.dat", "C:/in/part_b.dat"],
        fileName: "part_a.dat",
        outputDir: "C:/out/old",
        ok: false,
        needsPassword: true,
        innerPaused: false,
        pendingPasswordPaths: ["C:/in/part_a.dat"],
      }),
    ],
  });

  await ui.resumeResultWithPassword(ui.lastBatch.value.results[0], "try-pw");
  assert.deepEqual(calls[1].paths, ["C:/in/part_a.dat", "C:/in/part_b.dat"]);

  // Non-password failure must clear stale needsPassword and update outputDir
  ui.handleUnpackFinished({
    taskId: "ren-corrupt",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/in/part_a.dat",
        sourcePaths: ["C:/in/part_a.dat", "C:/in/part_b.dat"],
        fileName: "part_a.dat",
        outputDir: "C:/out/new_dir",
        ok: false,
        needsPassword: false,
        innerPaused: false,
        pendingPasswordPaths: [],
        message: "corrupt archive",
      }),
    ],
  });

  const updated = ui.lastBatch.value.results[0];
  assert.equal(updated.outputDir, "C:/out/new_dir");
  assert.equal(updated.needsPassword, false);
  assert.deepEqual(updated.pendingPasswordPaths, []);
  assert.deepEqual(ui.queuePaths.value, ["C:/in/part_a.dat", "C:/in/part_b.dat"]);

  // Also verify renamed split volumes are ALL removed when retry succeeds
  ui.lastBatch.value.results[0].needsPassword = true;
  ui.manualPassword.value = "good-pw";
  await ui.retryFailedWithPassword();
  assert.deepEqual(calls[2].paths, ["C:/in/part_a.dat", "C:/in/part_b.dat"]);
  ui.handleUnpackFinished({
    taskId: "ren-ok",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/in/part_a.dat",
        sourcePaths: ["C:/in/part_a.dat", "C:/in/part_b.dat"],
        fileName: "part_a.dat",
        outputDir: "C:/out/final",
        ok: true,
      }),
    ],
  });
  assert.deepEqual(ui.queuePaths.value, []);
});

test("scenario 9: empty folder notice, error rollback, and out-of-order analyzeQueue safety", async () => {
  let resolveFirst;
  let resolveSecond;
  let callNum = 0;

  const { ui, eventsOrder } = setupUnpackWorkbench({
    unpackAnalyzePaths: (paths) => {
      callNum++;
      eventsOrder.push(`analyze:${paths.join(",")}`);
      if (paths.includes("C:/empty")) {
        return Promise.resolve(paths.filter((p) => p !== "C:/empty").map((p) => makeAnalysis(p)));
      }
      if (paths.includes("C:/boom.zip")) {
        return Promise.reject(new Error("analyze boom"));
      }
      if (callNum === 3) {
        return new Promise((res) => {
          resolveFirst = () => res(paths.map((p) => makeAnalysis(p)));
        });
      }
      if (callNum === 4) {
        return new Promise((res) => {
          resolveSecond = () => res(paths.map((p) => makeAnalysis(p)));
        });
      }
      return Promise.resolve(paths.map((p) => makeAnalysis(p)));
    },
  });

  // 1) Empty folder drop leaves no zombie queuePaths and sets noticeMsg
  await ui.addPaths(["C:/empty"]);
  assert.deepEqual(ui.queuePaths.value, []);
  assert.deepEqual(ui.analyses.value, []);
  assert.ok(ui.noticeMsg.value.includes("emptyFolderHint"));

  // 2) Error rollback removes only newly appended broken path
  await ui.addPaths(["C:/boom.zip"]);
  assert.deepEqual(ui.queuePaths.value, []);
  assert.equal(ui.errorMsg.value, "analyze boom");

  // 3) Out-of-order analyzeQueue responses: older slow response must NOT overwrite newer state
  const p1 = ui.addPaths(["C:/slow.zip"]);
  const p2 = ui.addPaths(["C:/fast.zip"]);
  resolveSecond();
  await p2;
  assert.deepEqual(ui.queuePaths.value, ["C:/slow.zip", "C:/fast.zip"]);
  resolveFirst();
  await p1;
  assert.deepEqual(ui.queuePaths.value, ["C:/slow.zip", "C:/fast.zip"]);

  // 4) Toggling allowPackage awaits unpackSaveSettings before re-analyzing
  eventsOrder.length = 0;
  ui.allowPackage.value = true;
  await ui.onAllowPackageChange();
  assert.equal(eventsOrder[0], "unpackSaveSettings");
  assert.ok(eventsOrder[1].startsWith("analyze:"));

  // 5) Whitespace-only manualPassword does not trigger retryFailedWithPassword
  ui.lastBatch.value = {
    taskId: "ws",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [makeResult({ srcPath: "C:/slow.zip", fileName: "slow.zip", needsPassword: true })],
  };
  ui.manualPassword.value = "   ";
  await ui.retryFailedWithPassword();
  assert.equal(ui.running.value, false);
});

test("scenario 10: completed item during in-flight analyzeQueue does not resurrect into queue", async () => {
  let resolveAnalyze;
  const { ui } = setupUnpackWorkbench({
    unpackAnalyzePaths: (paths) => {
      if (paths.includes("C:/in/b.zip")) {
        return new Promise((res) => {
          resolveAnalyze = () => res(paths.map((p) => makeAnalysis(p)));
        });
      }
      return Promise.resolve(paths.map((p) => makeAnalysis(p)));
    },
  });

  await ui.addPaths(["C:/in/a.zip"]);
  await ui.startExtract();
  const pendingAddB = ui.addPaths(["C:/in/b.zip"]);

  // A finishes while analyzeQueue([A, B]) is still in flight
  ui.handleUnpackFinished({
    taskId: "a-done",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [makeResult({ srcPath: "C:/in/a.zip", fileName: "a.zip", ok: true })],
  });
  assert.deepEqual(ui.queuePaths.value, ["C:/in/b.zip"]);

  // Now the stale analyzeQueue response returns [A, B] -> A must stay suppressed!
  resolveAnalyze();
  await pendingAddB;
  assert.deepEqual(ui.queuePaths.value, ["C:/in/b.zip"]);
  assert.deepEqual(ui.analyses.value.map((a) => a.path), ["C:/in/b.zip"]);
});

test("scenario 11: reverse TOCTOU on unpackIsRunning, listen rollback, and IPC failure still mounts drag", async () => {
  // 1) Stale unpackIsRunning() returning true after unpack:finished must NOT deadlock running=true
  let resolveIsRunning;
  let signalIsRunningStarted;
  const isRunningStarted = new Promise((res) => {
    signalIsRunningStarted = res;
  });
  const env1 = setupUnpackWorkbench({
    unpackIsRunning: () => {
      signalIsRunningStarted();
      return new Promise((res) => {
        resolveIsRunning = res;
      });
    },
  });
  const mountP = env1.mount();
  await isRunningStarted;
  env1.listeners.get("unpack:finished")({
    payload: {
      taskId: "race-fin",
      succeeded: 1,
      failed: 0,
      cancelled: false,
      results: [makeResult({ srcPath: "C:/in/a.zip", fileName: "a.zip", ok: true })],
    },
  });
  assert.equal(env1.ui.running.value, false);
  resolveIsRunning(true);
  await mountP;
  assert.equal(env1.ui.running.value, false, "stale unpackIsRunning=true must not clobber finished state");
  assert.equal(env1.getDragStats().active, true);

  // 2) unpackIsRunning rejection must not block attaching onDragDropEvent
  const env2 = setupUnpackWorkbench({
    unpackIsRunning: async () => {
      throw new Error("ipc transient");
    },
  });
  await env2.mount();
  assert.equal(env2.getDragStats().active, true, "drag listener must still attach if unpackIsRunning fails");

  // 3) If second listen() fails, first unlisten must be called before retrying
  let progUnlistens = 0;
  let attempt = 0;
  const win = { __TAURI_INTERNALS__: {} };
  const eventMock = {
    listen: async (name, cb) => {
      attempt++;
      if (name === "unpack:progress") {
        return () => {
          progUnlistens++;
        };
      }
      if (attempt === 2) {
        throw new Error("listen finished failed");
      }
      return () => {};
    },
  };
  const storeExports = {};
  new Function("require", "exports", "window", storeOutput)(
    (n) => {
      if (n === "vue") return vue;
      if (n === "@tauri-apps/api/event") return eventMock;
      if (n === "../api/tauri") {
        return {
          unpackAnalyzePaths: async () => [],
          unpackCancel: async () => {},
          unpackIsRunning: async () => false,
          unpackStart: async () => {},
        };
      }
      throw new Error(`Unexpected: ${n}`);
    },
    storeExports,
    win
  );
  storeExports.resetUnpackerWorkbenchState();
  await assert.rejects(() => storeExports.ensureUnpackBackendListeners(), /listen finished failed/);
  assert.equal(progUnlistens, 1, "progress listener must be cleaned up when finished listener registration fails");
  await storeExports.ensureUnpackBackendListeners();
});

test("scenario 12: clearQueue cancels in-flight folder analysis, error rollback clears superseded zombies, and depth-1 retry sets inFlightKeys", async () => {
  // 1) clearQueue while folder analysis is pending prevents expanded children from resurrecting
  let resolveFolder;
  const env1 = setupUnpackWorkbench({
    unpackAnalyzePaths: (paths) => {
      if (paths.includes("C:/folder")) {
        return new Promise((res) => {
          resolveFolder = () =>
            res([makeAnalysis("C:/in/a.zip"), makeAnalysis("C:/folder/x.zip"), makeAnalysis("C:/folder/y.zip")]);
        });
      }
      return Promise.resolve(paths.map((p) => makeAnalysis(p)));
    },
  });
  await env1.ui.addPaths(["C:/in/a.zip"]);
  await env1.ui.startExtract();
  const folderP = env1.ui.addPaths(["C:/folder"]);
  env1.ui.clearQueue();
  assert.deepEqual(env1.ui.queuePaths.value, ["C:/in/a.zip"]);
  resolveFolder();
  await folderP;
  assert.deepEqual(env1.ui.queuePaths.value, ["C:/in/a.zip"]);
  assert.deepEqual(env1.ui.analyses.value.map((a) => a.path), ["C:/in/a.zip"]);

  // 2) Concurrent addPaths where the superseding request errors leaves queuePaths aligned with analyses
  let callIdx = 0;
  let resolveGood;
  const env2 = setupUnpackWorkbench({
    unpackAnalyzePaths: (paths) => {
      callIdx++;
      if (callIdx === 2) {
        return new Promise((res) => {
          resolveGood = () => res(paths.map((p) => makeAnalysis(p)));
        });
      }
      if (callIdx === 3) {
        return Promise.reject(new Error("bad archive"));
      }
      return Promise.resolve(paths.map((p) => makeAnalysis(p)));
    },
  });
  await env2.ui.addPaths(["C:/in/base.zip"]);
  const goodP = env2.ui.addPaths(["C:/in/good.zip"]);
  await env2.ui.addPaths(["C:/in/bad.zip"]);
  resolveGood();
  await goodP;
  assert.deepEqual(env2.ui.queuePaths.value, ["C:/in/base.zip"]);
  assert.deepEqual(env2.ui.analyses.value.map((a) => a.path), ["C:/in/base.zip"]);
  assert.equal(env2.ui.errorMsg.value, "bad archive");

  // 3) depth-1 retry marks retried paths as in-flight & removeFromQueue cleans normalized expandedPreviews keys
  const env3 = setupUnpackWorkbench({
    unpackSaveSettings: async () => {
      throw new Error("save failed");
    },
  });
  await env3.ui.addPaths(["C:/in/d1.zip", "C:/in/other.zip"]);
  env3.ui.expandedPreviews.value["C:\\in\\other.zip"] = true;
  env3.ui.removeFromQueue("C:/in/other.zip");
  assert.deepEqual(env3.ui.expandedPreviews.value, {});

  // allowPackage save error reverts checkbox
  env3.ui.allowPackage.value = true;
  await env3.ui.onAllowPackageChange();
  assert.equal(env3.ui.allowPackage.value, false);
  assert.equal(env3.ui.errorMsg.value, "save failed");

  // resumeResultWithPassword sets inFlightKeys on depth-1 failure
  const env3b = setupUnpackWorkbench();
  await env3b.ui.addPaths(["C:/in/d1.zip"]);
  env3b.ui.lastBatch.value = {
    taskId: "d1",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/in/d1.zip",
        sourcePaths: ["C:/in/d1.zip"],
        fileName: "d1.zip",
        needsPassword: true,
        innerPaused: false,
      }),
    ],
  };
  await env3b.ui.resumeResultWithPassword(env3b.ui.lastBatch.value.results[0], "pw");
  assert.equal(env3b.ui.isPathInFlight("C:/in/d1.zip"), true);
  env3b.ui.removeFromQueue("C:/in/d1.zip");
  assert.deepEqual(env3b.ui.queuePaths.value, ["C:/in/d1.zip"]);
  env3b.ui.handleUnpackFinished({
    taskId: "d1-ok",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [makeResult({ srcPath: "C:/in/d1.zip", sourcePaths: ["C:/in/d1.zip"], fileName: "d1.zip", ok: true })],
  });
  assert.equal(env3b.ui.isPathInFlight("C:/in/d1.zip"), false);
  assert.deepEqual(env3b.ui.queuePaths.value, []);

  // retryFailedWithPassword also sets inFlightKeys on depth-1 failure
  const env3c = setupUnpackWorkbench();
  await env3c.ui.addPaths(["C:/in/d2.zip"]);
  env3c.ui.manualPassword.value = "pw2";
  env3c.ui.lastBatch.value = {
    taskId: "d2",
    succeeded: 0,
    failed: 1,
    cancelled: false,
    results: [
      makeResult({
        srcPath: "C:/in/d2.zip",
        sourcePaths: ["C:/in/d2.zip"],
        fileName: "d2.zip",
        needsPassword: true,
        innerPaused: false,
      }),
    ],
  };
  await env3c.ui.retryFailedWithPassword();
  assert.equal(env3c.ui.isPathInFlight("C:/in/d2.zip"), true);
  env3c.ui.removeFromQueue("C:/in/d2.zip");
  assert.deepEqual(env3c.ui.queuePaths.value, ["C:/in/d2.zip"]);
  env3c.ui.handleUnpackFinished({
    taskId: "d2-ok",
    succeeded: 1,
    failed: 0,
    cancelled: false,
    results: [makeResult({ srcPath: "C:/in/d2.zip", sourcePaths: ["C:/in/d2.zip"], fileName: "d2.zip", ok: true })],
  });
  assert.equal(env3c.ui.isPathInFlight("C:/in/d2.zip"), false);
  assert.deepEqual(env3c.ui.queuePaths.value, []);
});
