<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import {
  AlertTriangle,
  BookOpen,
  Download,
  Lock,
  Play,
  Plus,
  Search,
  Sparkles,
  Square,
  Trash2,
  Unlock,
  Upload,
} from "lucide-vue-next";
import { useAppStore } from "../../stores/app";
import {
  cancelBatchTranslation,
  deleteTranslationEntries,
  deleteTranslationProject,
  exportTranslationFile,
  exportTranslationRaw,
  extractGameText,
  getBatchTranslationStatus,
  importTranslationFile,
  importTranslationRaw,
  isTranslationSupportedEngine,
  pickOpenTranslationFile,
  pickSaveTranslationFile,
  clearTranslationProjectEntries,
  queryTranslationEntries,
  saveTermGlossary,
  setTranslationProjectLangs,
  startBatchTranslation,
  syncSessionTranslationDict,
  translateSingleEntry,
  upsertTranslationEntry,
  type BatchScope,
  type ExportFormat,
  type ImportFormat,
  type ImportMergeMode,
  type TranslationEntriesPage,
  type TranslationEntry,
} from "../../api/tauri";

const { t } = useI18n();
const store = useAppStore();

const searchQuery = ref("");
const statusFilter = ref("all");
const sortBy = ref<"default" | "recent">("default");
const offset = ref(0);
const limit = 80;
const pageData = ref<TranslationEntriesPage | null>(null);
const loading = ref(false);
const noticeMsg = ref<string | null>(null);
const errorMsg = ref<string | null>(null);

const selectedProviderId = ref<string>(store.aiSettings?.activeProviderId ?? "");
const batchScope = ref<BatchScope>("untranslated-only");
const extracting = ref(false);
const clearingEntries = ref(false);
const confirmClearEntries = ref(false);
const rowBusy = ref<Record<string, boolean>>({});
const customRuntimeSessionId = ref<string>("");
const loadedProjectId = ref<string | null>(null);
let loadSeq = 0;

// Custom project modal & delete confirmation
const showNewProj = ref(false);
const newProjTitle = ref("");
const confirmDeleteProj = ref(false);
const showLangEditor = ref(false);
const editSourceLang = ref("");
const editTargetLang = ref("");
let batchPollTimer: ReturnType<typeof setInterval> | null = null;
let autoRefreshTimer: ReturnType<typeof setTimeout> | null = null;

// Term glossary panel
const showGlossaryPanel = ref(false);
const termRows = ref<{ term: string; target: string }[]>([]);
const glossaryDirtyByProject = ref<Record<string, boolean>>({});
const glossaryDraftsByProject = ref<Record<string, { term: string; target: string }[]>>({});
const glossaryVersionByProject = ref<Record<string, number>>({});

// Unsaved per-project row drafts keyed by `${projectId}\0${original}`
const rowDrafts = ref<Record<string, string>>({});

function draftKey(pid: string, orig: string): string {
  return `${pid}\0${orig}`;
}

function hasRowDraft(entry: TranslationEntry): boolean {
  return Object.prototype.hasOwnProperty.call(
    rowDrafts.value,
    draftKey(currentProject.value.id, entry.original)
  );
}

function onRowDraftInput(entry: TranslationEntry) {
  rowDrafts.value = {
    ...rowDrafts.value,
    [draftKey(currentProject.value.id, entry.original)]: entry.translated,
  };
}

function markGlossaryDirty() {
  const pid = currentProject.value.id;
  glossaryVersionByProject.value = {
    ...glossaryVersionByProject.value,
    [pid]: (glossaryVersionByProject.value[pid] ?? 0) + 1,
  };
  glossaryDirtyByProject.value = { ...glossaryDirtyByProject.value, [pid]: true };
  glossaryDraftsByProject.value = {
    ...glossaryDraftsByProject.value,
    [pid]: termRows.value.map((r) => ({ ...r })),
  };
}

const isGlossaryDirty = computed(() => Boolean(glossaryDirtyByProject.value[currentProject.value.id]));

// Import / Export modals
const showImportModal = ref(false);
const importFormat = ref<ImportFormat>("auto");
const importMergeMode = ref<ImportMergeMode>("fill-untranslated");
const importAddMissing = ref(true);
const importRawText = ref("");

const showExportModal = ref(false);
const exportFormat = ref<ExportFormat>("manual-trans-json");
const exportOnlyTranslated = ref(false);
const exportPreviewText = ref("");

const maskedLibraryIds = computed(
  () =>
    new Set(
      store.library
        .filter((g) => !isTranslationSupportedEngine(g.config.engineOverride || g.detectedEngine))
        .map((g) => g.id)
    )
);

const projectOptions = computed(() => {
  const map = new Map<string, { id: string; title: string; gameDir: string | null; engineId: string | null }>();
  for (const g of store.library) {
    if (maskedLibraryIds.value.has(g.id)) continue;
    map.set(g.id, {
      id: g.id,
      title: g.title,
      gameDir: g.workDir,
      engineId: g.config.engineOverride || g.detectedEngine,
    });
  }
  for (const p of store.translationProjects) {
    if (maskedLibraryIds.value.has(p.projectId)) continue;
    if (!map.has(p.projectId)) {
      map.set(p.projectId, {
        id: p.projectId,
        title: p.title,
        gameDir: null,
        engineId: null,
      });
    }
  }
  if (!map.has(store.activeTranslationProjectId) && !maskedLibraryIds.value.has(store.activeTranslationProjectId)) {
    map.set(store.activeTranslationProjectId, {
      id: store.activeTranslationProjectId,
      title: t("translation.defaultProjectTitle"),
      gameDir: null,
      engineId: null,
    });
  }
  if (map.size === 0) {
    map.set("custom-default", {
      id: "custom-default",
      title: t("translation.defaultProjectTitle"),
      gameDir: null,
      engineId: null,
    });
  }
  return Array.from(map.values());
});

watch(
  [() => store.activeTranslationProjectId, maskedLibraryIds, projectOptions],
  ([activeId]) => {
    if (maskedLibraryIds.value.has(activeId) || !projectOptions.value.some((p) => p.id === activeId)) {
      store.activeTranslationProjectId = projectOptions.value[0]?.id ?? "custom-default";
    }
  },
  { immediate: true }
);

const currentProject = computed(
  () =>
    projectOptions.value.find((p) => p.id === store.activeTranslationProjectId) ?? {
      id: store.activeTranslationProjectId,
      title: store.activeTranslationProjectId,
      gameDir: null,
      engineId: null,
    }
);

const isLibraryGame = computed(() =>
  store.library.some((g) => g.id === currentProject.value.id)
);

const transCapableSessions = computed(() =>
  store.readySessions.filter(
    (s) =>
      Boolean(s.ready?.capabilities.includes("translation.runtime")) &&
      isTranslationSupportedEngine(s.ready?.engineId)
  )
);

const matchingLibrarySession = computed(() => {
  if (!isLibraryGame.value) return null;
  const matches = transCapableSessions.value.filter(
    (s) => s.meta?.gameId === currentProject.value.id
  );
  return (
    matches.find((s) => s.sessionId === store.activeSessionId) ??
    matches[0] ??
    null
  );
});

const activeTransSession = computed(() => {
  if (isLibraryGame.value) {
    return matchingLibrarySession.value;
  }
  return (
    transCapableSessions.value.find(
      (s) => s.sessionId === customRuntimeSessionId.value
    ) ?? null
  );
});

watch(transCapableSessions, (list) => {
  if (
    customRuntimeSessionId.value &&
    !list.some((s) => s.sessionId === customRuntimeSessionId.value)
  ) {
    customRuntimeSessionId.value = "";
  }
});

const batchStatus = computed(() => store.batchProgressMap[currentProject.value.id] ?? null);

async function loadEntries(silent = false, clampedRetry = false) {
  if (!silent) loading.value = true;
  errorMsg.value = null;
  const seq = ++loadSeq;
  const reqPid = currentProject.value.id;
  try {
    const res = await queryTranslationEntries(
      reqPid,
      currentProject.value.title,
      searchQuery.value,
      statusFilter.value,
      offset.value,
      limit,
      sortBy.value
    );
    if (seq !== loadSeq || reqPid !== currentProject.value.id) {
      return;
    }
    if (
      !clampedRetry &&
      offset.value > 0 &&
      res.entries.length === 0 &&
      offset.value >= res.totalMatched
    ) {
      const nextOffset =
        res.totalMatched === 0 ? 0 : Math.floor((res.totalMatched - 1) / limit) * limit;
      if (nextOffset !== offset.value) {
        offset.value = nextOffset;
        await loadEntries(silent, true);
        return;
      }
    }
    const mergedEntries = res.entries.map((entry) => {
      const key = draftKey(reqPid, entry.original);
      if (Object.prototype.hasOwnProperty.call(rowDrafts.value, key)) {
        return { ...entry, translated: rowDrafts.value[key] };
      }
      return entry;
    });
    pageData.value = { ...res, entries: mergedEntries };
    loadedProjectId.value = reqPid;
    if (glossaryDirtyByProject.value[reqPid]) {
      termRows.value = (glossaryDraftsByProject.value[reqPid] ?? []).map((r) => ({ ...r }));
    } else {
      termRows.value = Object.entries(res.termGlossary || {}).map(([term, target]) => ({
        term,
        target,
      }));
    }
  } catch (err) {
    if (seq !== loadSeq || reqPid !== currentProject.value.id) {
      return;
    }
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    if (seq === loadSeq) loading.value = false;
  }
}

onMounted(() => {
  if (!selectedProviderId.value && store.aiSettings?.activeProviderId) {
    selectedProviderId.value = store.aiSettings.activeProviderId;
  }
  void loadEntries();
  void syncBatchStatusOnce();
});

onUnmounted(() => {
  stopBatchPolling();
  if (autoRefreshTimer !== null) {
    clearTimeout(autoRefreshTimer);
    autoRefreshTimer = null;
  }
});

function stopBatchPolling() {
  if (batchPollTimer !== null) {
    clearInterval(batchPollTimer);
    batchPollTimer = null;
  }
}

function startBatchPolling(pid: string) {
  stopBatchPolling();
  batchPollTimer = setInterval(() => {
    void (async () => {
      const st = await getBatchTranslationStatus(pid);
      if (st) {
        store.batchProgressMap = { ...store.batchProgressMap, [pid]: st };
        if (!st.running) {
          stopBatchPolling();
          await loadEntries();
          await store.refreshTranslationMeta();
        }
      }
    })();
  }, 1500);
}

async function syncBatchStatusOnce() {
  const pid = currentProject.value.id;
  try {
    const st = await getBatchTranslationStatus(pid);
    if (st) {
      store.batchProgressMap = { ...store.batchProgressMap, [pid]: st };
      if (st.running) {
        startBatchPolling(pid);
      }
    }
  } catch {
    // ignore if non-Tauri
  }
}

watch(
  () => [store.activeTranslationProjectId, statusFilter.value, sortBy.value],
  ([nextPid], [prevPid]) => {
    offset.value = 0;
    confirmDeleteProj.value = false;
    confirmClearEntries.value = false;
    if (nextPid !== prevPid) {
      pageData.value = null;
      loadedProjectId.value = null;
      customRuntimeSessionId.value = "";
      if (glossaryDirtyByProject.value[nextPid]) {
        termRows.value = (glossaryDraftsByProject.value[nextPid] ?? []).map((r) => ({ ...r }));
      } else {
        termRows.value = [];
      }
    }
    void loadEntries();
    void syncBatchStatusOnce();
  }
);

function scheduleSilentRefresh() {
  if (autoRefreshTimer !== null) clearTimeout(autoRefreshTimer);
  autoRefreshTimer = setTimeout(() => {
    autoRefreshTimer = null;
    void loadEntries(true);
  }, 400);
}

watch(
  () => store.projectRevisionMap[currentProject.value.id] ?? 0,
  (rev) => {
    if (rev > 0) scheduleSilentRefresh();
  }
);

watch(
  () =>
    Object.values(store.realtimeStatusMap)
      .filter((s) => s.projectId === currentProject.value.id)
      .map((s) => `${s.capturedCount}:${s.aiTranslatedCount}`)
      .join("|"),
  (val, prev) => {
    if (val && val !== prev) scheduleSilentRefresh();
  }
);

watch(
  () => batchStatus.value?.completed,
  () => {
    if (batchStatus.value) void loadEntries();
  }
);

watch(
  () => batchStatus.value?.running,
  (running, prev) => {
    if (running) {
      startBatchPolling(currentProject.value.id);
    } else if (prev && !running) {
      stopBatchPolling();
      void loadEntries();
      void store.refreshTranslationMeta();
    }
  }
);

async function handleSaveProjectLangs(useGlobal = false) {
  errorMsg.value = null;
  try {
    const src = useGlobal ? "" : editSourceLang.value.trim();
    const tgt = useGlobal ? "" : editTargetLang.value.trim();
    await setTranslationProjectLangs(
      currentProject.value.id,
      currentProject.value.title,
      src,
      tgt
    );
    showLangEditor.value = false;
    await loadEntries();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

function toggleLangEditor() {
  if (!showLangEditor.value && pageData.value) {
    editSourceLang.value = pageData.value.sourceLang || "";
    editTargetLang.value = pageData.value.targetLang || "";
  }
  showLangEditor.value = !showLangEditor.value;
}

async function handleCreateCustomProject() {
  const title = newProjTitle.value.trim();
  if (!title) return;
  const asciiPart = title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 20);
  const suffix = Date.now().toString(36).slice(-5);
  const slug = asciiPart ? `custom-${asciiPart}-${suffix}` : `custom-${suffix}`;
  await upsertTranslationEntry(slug, title, "サンプルテキスト", "", "custom", false, "untranslated");
  await store.refreshTranslationMeta();
  store.activeTranslationProjectId = slug;
  newProjTitle.value = "";
  showNewProj.value = false;
  await loadEntries();
}

async function handleDeleteProject() {
  const pid = currentProject.value.id;
  errorMsg.value = null;
  try {
    await deleteTranslationProject(pid);
    confirmDeleteProj.value = false;
    stopBatchPolling();
    const nextMap = { ...store.batchProgressMap };
    delete nextMap[pid];
    store.batchProgressMap = nextMap;
    await store.refreshTranslationMeta();
    const fallbackId =
      projectOptions.value.find((p) => p.id !== pid)?.id ??
      store.translationProjects.find((p) => p.projectId !== pid && !maskedLibraryIds.value.has(p.projectId))?.projectId ??
      "custom-default";
    store.activeTranslationProjectId = fallbackId;
    noticeMsg.value = t("translation.projectDeleted");
    await loadEntries();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleExtractText() {
  extracting.value = true;
  noticeMsg.value = null;
  errorMsg.value = null;
  const target = { ...currentProject.value };
  const boundSess = activeTransSession.value;
  try {
    const rep = await extractGameText(
      target.id,
      target.title,
      target.gameDir,
      target.engineId,
      boundSess?.sessionId ?? null
    );
    const msg = t("translation.extractDone", {
      staticCount: rep.staticFound,
      runtimeCount: rep.runtimeFound,
      added: rep.added,
      total: rep.totalEntries,
    });
    if (rep.added === 0 && rep.staticFound === 0 && rep.runtimeFound === 0 && rep.note) {
      errorMsg.value = rep.note;
    } else {
      noticeMsg.value = rep.note ? `${msg}（${rep.note}）` : msg;
    }
    await loadEntries();
    await store.refreshTranslationMeta();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    extracting.value = false;
  }
}

async function handleClearProjectEntries() {
  clearingEntries.value = true;
  confirmClearEntries.value = false;
  noticeMsg.value = null;
  errorMsg.value = null;
  try {
    const rep = await clearTranslationProjectEntries(
      currentProject.value.id,
      currentProject.value.title
    );
    stopBatchPolling();
    offset.value = 0;
    if (rep.cleared > 0) {
      noticeMsg.value =
        rep.keptLocked > 0
          ? t("translation.clearAllDoneWithLocked", {
              cleared: rep.cleared,
              locked: rep.keptLocked,
            })
          : t("translation.clearAllDone", { cleared: rep.cleared });
    } else if (rep.keptLocked > 0) {
      noticeMsg.value = t("translation.clearAllOnlyLocked", { locked: rep.keptLocked });
    } else {
      noticeMsg.value = t("translation.clearAllEmpty");
    }
    await loadEntries();
    await store.refreshTranslationMeta();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    clearingEntries.value = false;
  }
}

async function handleStartBatch() {
  errorMsg.value = null;
  noticeMsg.value = null;
  try {
    const st = await startBatchTranslation(
      currentProject.value.id,
      currentProject.value.title,
      selectedProviderId.value || null,
      batchScope.value,
      []
    );
    store.batchProgressMap = { ...store.batchProgressMap, [st.projectId]: st };
    if (st.total === 0) {
      noticeMsg.value = t("translation.batchNothingToTranslate");
    } else if (st.running) {
      startBatchPolling(st.projectId);
    }
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleCancelBatch() {
  await cancelBatchTranslation(currentProject.value.id);
}

type DeferredWaiter = { resolve: () => void; reject: (err: unknown) => void };
const glossarySaveStateByProject: Record<
  string,
  { inFlight: boolean; queued: DeferredWaiter[] }
> = {};
const rowSaveStateByKey: Record<
  string,
  {
    inFlight: boolean;
    queued: {
      entry: TranslationEntry;
      title: string;
      savedText: string;
      waiters: DeferredWaiter[];
    } | null;
  }
> = {};

function getGlossarySaveState(pid: string) {
  let state = glossarySaveStateByProject[pid];
  if (!state) {
    state = { inFlight: false, queued: [] };
    glossarySaveStateByProject[pid] = state;
  }
  return state;
}

function getRowSaveState(rowKey: string) {
  let state = rowSaveStateByKey[rowKey];
  if (!state) {
    state = { inFlight: false, queued: null };
    rowSaveStateByKey[rowKey] = state;
  }
  return state;
}

function snapshotGlossaryMap(): Record<string, string> {
  const map: Record<string, string> = {};
  for (const r of termRows.value) {
    if (r.term.trim() && r.target.trim()) map[r.term.trim()] = r.target.trim();
  }
  return map;
}

function snapshotGlossaryMapFromDraft(pid: string): Record<string, string> {
  const rows = glossaryDraftsByProject.value[pid] ?? [];
  const map: Record<string, string> = {};
  for (const r of rows) {
    if (r.term.trim() && r.target.trim()) map[r.term.trim()] = r.target.trim();
  }
  return map;
}

function runRowSaveTurn(
  targetPid: string,
  title: string,
  entry: TranslationEntry,
  savedText: string,
  key: string,
  state: {
    inFlight: boolean;
    queued: {
      entry: TranslationEntry;
      title: string;
      savedText: string;
      waiters: DeferredWaiter[];
    } | null;
  },
  waiters: DeferredWaiter[]
): Promise<void> {
  rowBusy.value[entry.original] = true;
  const nextLocked = savedText.trim() ? true : entry.locked;
  let savePromise: Promise<TranslationEntry>;
  try {
    savePromise = Promise.resolve(
      upsertTranslationEntry(
        targetPid,
        title,
        entry.original,
        savedText,
        entry.context,
        nextLocked,
        savedText.trim() ? "reviewed" : "untranslated"
      )
    );
  } catch (syncErr) {
    savePromise = Promise.reject(syncErr);
  }
  return savePromise.then(
    (saved) => {
      entry.status = saved.status;
      entry.locked = saved.locked;
      entry.warning = saved.warning;
      if (
        Object.prototype.hasOwnProperty.call(rowDrafts.value, key) &&
        rowDrafts.value[key] === savedText
      ) {
        const next = { ...rowDrafts.value };
        delete next[key];
        rowDrafts.value = next;
      }
      if (state.queued) {
        const nextTurn = state.queued;
        state.queued = null;
        void runRowSaveTurn(
          targetPid,
          nextTurn.title,
          nextTurn.entry,
          nextTurn.savedText,
          key,
          state,
          nextTurn.waiters
        );
        for (const w of waiters) w.resolve();
        return;
      }
      state.inFlight = false;
      rowBusy.value[entry.original] = false;
      for (const w of waiters) w.resolve();
    },
    (err) => {
      if (currentProject.value.id === targetPid) {
        errorMsg.value = err instanceof Error ? err.message : String(err);
      }
      if (state.queued) {
        const nextTurn = state.queued;
        state.queued = null;
        void runRowSaveTurn(
          targetPid,
          nextTurn.title,
          nextTurn.entry,
          nextTurn.savedText,
          key,
          state,
          nextTurn.waiters
        );
        for (const w of waiters) w.resolve();
        return;
      }
      state.inFlight = false;
      rowBusy.value[entry.original] = false;
      for (const w of waiters) w.resolve();
    }
  );
}

function saveRowTranslation(entry: TranslationEntry): Promise<void> {
  const targetPid = loadedProjectId.value;
  if (!targetPid || targetPid !== currentProject.value.id) return Promise.resolve();
  const title = currentProject.value.title;
  const savedText = entry.translated;
  const key = draftKey(targetPid, entry.original);
  const state = getRowSaveState(key);
  if (state.inFlight) {
    return new Promise<void>((resolve, reject) => {
      if (state.queued) {
        state.queued.entry = entry;
        state.queued.title = title;
        state.queued.savedText = savedText;
        state.queued.waiters.push({ resolve, reject });
      } else {
        state.queued = {
          entry,
          title,
          savedText,
          waiters: [{ resolve, reject }],
        };
      }
    });
  }
  state.inFlight = true;
  return runRowSaveTurn(targetPid, title, entry, savedText, key, state, []);
}

async function toggleLockRow(entry: TranslationEntry) {
  const targetPid = loadedProjectId.value;
  if (!targetPid || targetPid !== currentProject.value.id) return;
  const nextLocked = !entry.locked;
  errorMsg.value = null;
  try {
    const saved = await upsertTranslationEntry(
      targetPid,
      currentProject.value.title,
      entry.original,
      entry.translated,
      entry.context,
      nextLocked,
      entry.status
    );
    entry.locked = saved.locked;
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function translateOneRow(entry: TranslationEntry) {
  const targetPid = loadedProjectId.value;
  if (!targetPid || targetPid !== currentProject.value.id || entry.locked) return;
  rowBusy.value[entry.original] = true;
  errorMsg.value = null;
  try {
    const saved = await translateSingleEntry(
      targetPid,
      currentProject.value.title,
      entry.original,
      selectedProviderId.value || null
    );
    entry.translated = saved.translated;
    entry.status = saved.status;
    entry.warning = saved.warning;
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    rowBusy.value[entry.original] = false;
  }
}

async function deleteRow(entry: TranslationEntry) {
  const targetPid = loadedProjectId.value;
  if (!targetPid || targetPid !== currentProject.value.id) return;
  errorMsg.value = null;
  try {
    await deleteTranslationEntries(targetPid, currentProject.value.title, [entry.original]);
    await loadEntries();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

function runGlossarySaveTurn(
  pid: string,
  title: string,
  state: { inFlight: boolean; queued: DeferredWaiter[] },
  map: Record<string, string>,
  saveVersion: number,
  waiters: DeferredWaiter[],
  preserveError = false
): Promise<void> {
  if (!preserveError && currentProject.value.id === pid) {
    errorMsg.value = null;
  }
  let savePromise: Promise<unknown>;
  try {
    savePromise = Promise.resolve(saveTermGlossary(pid, title, map));
  } catch (syncErr) {
    savePromise = Promise.reject(syncErr);
  }
  return savePromise.then(
    async () => {
      if (state.queued.length > 0) {
        const nextWaiters = state.queued.splice(0);
        const nextMap =
          currentProject.value.id === pid
            ? snapshotGlossaryMap()
            : snapshotGlossaryMapFromDraft(pid);
        const nextVersion = glossaryVersionByProject.value[pid] ?? 0;
        // Synchronously start next turn BEFORE resolving current turn so callers
        // that await turn 1 and immediately inspect pending[1] never deadlock.
        void runGlossarySaveTurn(pid, title, state, nextMap, nextVersion, nextWaiters, false);
        for (const w of waiters) w.resolve();
        return;
      }
      state.inFlight = false;
      if ((glossaryVersionByProject.value[pid] ?? 0) === saveVersion) {
        const nextDirty = { ...glossaryDirtyByProject.value };
        delete nextDirty[pid];
        glossaryDirtyByProject.value = nextDirty;
        const nextDrafts = { ...glossaryDraftsByProject.value };
        delete nextDrafts[pid];
        glossaryDraftsByProject.value = nextDrafts;
      }
      if (currentProject.value.id === pid) {
        noticeMsg.value = t("translation.termsSaved", { count: Object.keys(map).length });
        await loadEntries();
      }
      for (const w of waiters) w.resolve();
    },
    (err) => {
      if (currentProject.value.id === pid) {
        errorMsg.value = err instanceof Error ? err.message : String(err);
      }
      if (state.queued.length > 0) {
        const nextWaiters = state.queued.splice(0);
        const nextMap =
          currentProject.value.id === pid
            ? snapshotGlossaryMap()
            : snapshotGlossaryMapFromDraft(pid);
        const nextVersion = glossaryVersionByProject.value[pid] ?? 0;
        void runGlossarySaveTurn(pid, title, state, nextMap, nextVersion, nextWaiters, true);
        for (const w of waiters) w.resolve();
        return;
      }
      state.inFlight = false;
      for (const w of waiters) w.resolve();
    }
  );
}

function handleSaveGlossaryTerms(): Promise<void> {
  const pid = currentProject.value.id;
  const title = currentProject.value.title;
  const state = getGlossarySaveState(pid);
  if (state.inFlight) {
    return new Promise<void>((resolve, reject) => {
      state.queued.push({ resolve, reject });
    });
  }
  state.inFlight = true;
  return runGlossarySaveTurn(
    pid,
    title,
    state,
    snapshotGlossaryMap(),
    glossaryVersionByProject.value[pid] ?? 0,
    [],
    false
  );
}

async function handleImportFromFile() {
  errorMsg.value = null;
  try {
    const path = await pickOpenTranslationFile();
    if (!path) return;
    const rep = await importTranslationFile(
      currentProject.value.id,
      currentProject.value.title,
      path,
      importFormat.value,
      importMergeMode.value,
      importAddMissing.value
    );
    noticeMsg.value = t("translation.importDone", {
      fmt: rep.detectedFormat,
      updated: rep.updated,
      added: rep.added,
      skipped: rep.skippedLocked + rep.skippedExisting,
    });
    showImportModal.value = false;
    await loadEntries();
    await store.refreshTranslationMeta();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleImportFromRaw() {
  if (!importRawText.value.trim()) return;
  errorMsg.value = null;
  try {
    const rep = await importTranslationRaw(
      currentProject.value.id,
      currentProject.value.title,
      importRawText.value,
      importFormat.value,
      importMergeMode.value,
      importAddMissing.value
    );
    noticeMsg.value = t("translation.importDone", {
      fmt: rep.detectedFormat,
      updated: rep.updated,
      added: rep.added,
      skipped: rep.skippedLocked + rep.skippedExisting,
    });
    showImportModal.value = false;
    importRawText.value = "";
    await loadEntries();
    await store.refreshTranslationMeta();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

function sanitizeExportFileName(raw: string, fallback: string): string {
  let name = raw
    .replace(/[<>:"/\\|?*\u0000-\u001F]/g, "_")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/[. ]+$/g, "");
  if (!name) name = fallback || "translation";
  if (/^(con|prn|aux|nul|com[1-9]|lpt[1-9])$/i.test(name)) {
    name = `${name}_`;
  }
  return name.slice(0, 120);
}

function defaultExtForFormat(fmt: ExportFormat): { name: string; ext: string } {
  const base = sanitizeExportFileName(currentProject.value.title, currentProject.value.id);
  if (fmt === "manual-trans-json") return { name: `${base}.json`, ext: "json" };
  if (fmt === "project-json") return { name: `${base}_project.json`, ext: "json" };
  if (fmt === "csv") return { name: `${base}.csv`, ext: "csv" };
  return { name: `${base}.txt`, ext: "txt" };
}

async function handleExportToFile() {
  errorMsg.value = null;
  try {
    const def = defaultExtForFormat(exportFormat.value);
    const outPath = await pickSaveTranslationFile(def.name, def.ext);
    if (!outPath) return;
    const saved = await exportTranslationFile(
      currentProject.value.id,
      currentProject.value.title,
      outPath,
      exportFormat.value,
      exportOnlyTranslated.value
    );
    noticeMsg.value = t("translation.exportDone", { path: saved });
    showExportModal.value = false;
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleExportPreview() {
  exportPreviewText.value = await exportTranslationRaw(
    currentProject.value.id,
    currentProject.value.title,
    exportFormat.value,
    exportOnlyTranslated.value
  );
}

async function handleApplyToModifierGlossary() {
  await store.applyTranslationProjectToGlossary(currentProject.value.id, currentProject.value.title);
  noticeMsg.value = t("translation.appliedToModifier");
}

async function handlePushToRunningGame() {
  if (!activeTransSession.value) return;
  errorMsg.value = null;
  try {
    const count = await syncSessionTranslationDict(
      activeTransSession.value.sessionId,
      currentProject.value.id,
      currentProject.value.title
    );
    noticeMsg.value = t("translation.pushedToGame", { count });
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}
</script>

<template>
  <div class="space-y-4">
    <!-- Top Project & Action Bar -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex flex-wrap items-center gap-2">
          <select
            v-model="store.activeTranslationProjectId"
            class="rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs font-medium text-white outline-none focus:border-indigo-500"
          >
            <option v-for="p in projectOptions" :key="p.id" :value="p.id">
              {{ p.title }} {{ p.engineId ? `[${p.engineId}]` : "" }}
            </option>
          </select>
          <button
            type="button"
            class="inline-flex items-center gap-1 rounded-lg border border-slate-700 px-2.5 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
            @click="showNewProj = !showNewProj; confirmDeleteProj = false"
          >
            <Plus class="h-3.5 w-3.5" />
            {{ t("translation.newProject") }}
          </button>
          <template v-if="!isLibraryGame && currentProject.id !== 'custom-default'">
            <button
              v-if="!confirmDeleteProj"
              type="button"
              class="inline-flex items-center gap-1 rounded-lg border border-rose-500/30 px-2.5 py-1.5 text-xs text-rose-300 hover:bg-rose-500/15"
              @click="confirmDeleteProj = true"
            >
              <Trash2 class="h-3.5 w-3.5" />
              {{ t("translation.deleteProject") }}
            </button>
            <template v-else>
              <button
                type="button"
                class="rounded-lg bg-rose-600 px-2.5 py-1.5 text-xs font-medium text-white hover:bg-rose-500"
                @click="handleDeleteProject"
              >
                {{ t("translation.confirmDeleteProject") }}
              </button>
              <button
                type="button"
                class="rounded-lg border border-slate-700 px-2.5 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
                @click="confirmDeleteProj = false"
              >
                {{ t("translation.cancel") }}
              </button>
            </template>
          </template>
        </div>

        <div v-if="pageData" class="flex flex-wrap items-center gap-3 text-xs text-slate-400">
          <button
            type="button"
            class="rounded border border-slate-700 bg-slate-950/70 px-2 py-0.5 text-[11px] text-slate-300 hover:bg-slate-800"
            @click="toggleLangEditor"
          >
            {{ pageData.effectiveSourceLang || pageData.sourceLang || "auto" }}
            →
            {{ pageData.effectiveTargetLang || pageData.targetLang || "zh-CN" }}
            <span class="ml-1 text-slate-500">
              ({{ (pageData.sourceLang || pageData.targetLang) ? t("translation.langOverride") : t("translation.langFollowGlobal") }})
            </span>
          </button>
          <span>{{ t("translation.statTotal") }}: <strong class="text-white">{{ pageData.summary.total }}</strong></span>
          <span>{{ t("translation.statTranslated") }}: <strong class="text-emerald-300">{{ pageData.summary.translated }}</strong></span>
          <span>{{ t("translation.statUntranslated") }}: <strong class="text-amber-300">{{ pageData.summary.untranslated }}</strong></span>
          <span>{{ t("translation.statReviewed") }}: <strong class="text-indigo-300">{{ pageData.summary.reviewed }}</strong></span>
        </div>
      </div>

      <div v-if="showLangEditor && pageData" class="flex flex-wrap items-center gap-2 rounded-lg border border-slate-800 bg-slate-950/70 px-3 py-2 text-xs">
        <span class="text-slate-400">{{ t("translation.langOverrideLabel") }}:</span>
        <input
          v-model="editSourceLang"
          type="text"
          :placeholder="store.aiSettings?.defaultSourceLang || 'auto'"
          class="w-24 rounded border border-slate-700 bg-slate-900 px-2 py-1 text-xs text-white"
        />
        <span class="text-slate-500">→</span>
        <input
          v-model="editTargetLang"
          type="text"
          :placeholder="store.aiSettings?.defaultTargetLang || 'zh-CN'"
          class="w-24 rounded border border-slate-700 bg-slate-900 px-2 py-1 text-xs text-white"
        />
        <button
          type="button"
          class="rounded bg-indigo-600 px-2.5 py-1 text-xs font-medium text-white hover:bg-indigo-500"
          @click="handleSaveProjectLangs(false)"
        >
          {{ t("translation.saveLangsBtn") }}
        </button>
        <button
          type="button"
          class="rounded border border-slate-700 px-2.5 py-1 text-xs text-slate-300 hover:bg-slate-800"
          @click="handleSaveProjectLangs(true)"
        >
          {{ t("translation.langFollowGlobal") }}
        </button>
      </div>

      <div v-if="showNewProj" class="flex items-center gap-2 pt-1">
        <input
          v-model="newProjTitle"
          type="text"
          :placeholder="t('translation.newProjectPlaceholder')"
          class="w-64 rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-white"
          @keydown.enter="handleCreateCustomProject"
        />
        <button
          type="button"
          class="rounded-lg bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-indigo-500"
          @click="handleCreateCustomProject"
        >
          {{ t("translation.createBtn") }}
        </button>
      </div>

      <!-- Toolbar Buttons -->
      <div class="flex flex-wrap items-center gap-2 pt-1">
        <button
          type="button"
          :disabled="extracting"
          class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 bg-slate-950/70 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800 disabled:opacity-50"
          @click="handleExtractText"
        >
          <Sparkles class="h-3.5 w-3.5 text-amber-400" />
          {{ extracting ? t("translation.extracting") : t("translation.extractBtn") }}
        </button>

        <select
          v-if="!isLibraryGame && transCapableSessions.length > 0"
          v-model="customRuntimeSessionId"
          class="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-200 outline-none focus:border-indigo-500"
          :title="t('translation.runtimeSourceLabel')"
        >
          <option value="">{{ t("translation.noRuntimeSession") }}</option>
          <option v-for="s in transCapableSessions" :key="s.sessionId" :value="s.sessionId">
            {{ s.ready?.gameTitle || s.sessionId }} (PID {{ s.meta?.pid ?? "-" }})
          </option>
        </select>

        <span
          v-if="activeTransSession"
          class="rounded bg-indigo-500/15 px-2 py-1 text-[11px] text-indigo-300"
        >
          {{ t("translation.runtimeSourceLabel") }}: {{ activeTransSession.ready?.gameTitle || activeTransSession.sessionId }}
        </span>

        <template v-if="!confirmClearEntries">
          <button
            type="button"
            :disabled="clearingEntries || extracting"
            class="inline-flex items-center gap-1.5 rounded-lg border border-rose-500/30 bg-slate-950/70 px-3 py-1.5 text-xs text-rose-300 hover:bg-rose-500/15 disabled:opacity-50"
            @click="confirmClearEntries = true"
          >
            <Trash2 class="h-3.5 w-3.5 text-rose-400" />
            {{ clearingEntries ? t("translation.clearingAll") : t("translation.clearAllBtn") }}
          </button>
        </template>
        <template v-else>
          <button
            type="button"
            :disabled="clearingEntries"
            class="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-rose-500 disabled:opacity-50"
            @click="handleClearProjectEntries"
          >
            {{ t("translation.confirmClearAll") }}
          </button>
          <button
            type="button"
            :disabled="clearingEntries"
            class="rounded-lg border border-slate-700 px-2.5 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
            @click="confirmClearEntries = false"
          >
            {{ t("translation.cancel") }}
          </button>
        </template>

        <select
          v-model="selectedProviderId"
          class="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-200 outline-none focus:border-indigo-500"
        >
          <option value="">{{ t("translation.useActiveProvider") }}</option>
          <option v-for="p in store.aiSettings?.providers" :key="p.id" :value="p.id">
            {{ p.name }} ({{ p.model || p.protocol }})
          </option>
        </select>

        <select
          v-model="batchScope"
          class="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-200 outline-none focus:border-indigo-500"
        >
          <option value="untranslated-only">{{ t("translation.scopeUntranslated") }}</option>
          <option value="all-unlocked">{{ t("translation.scopeUnlocked") }}</option>
        </select>

        <button
          v-if="!batchStatus?.running"
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-indigo-500"
          @click="handleStartBatch"
        >
          <Play class="h-3.5 w-3.5" />
          {{ t("translation.batchStartBtn") }}
        </button>
        <button
          v-else
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-rose-500"
          @click="handleCancelBatch"
        >
          <Square class="h-3.5 w-3.5" />
          {{ t("translation.batchCancelBtn") }}
        </button>

        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
          @click="showImportModal = !showImportModal; showExportModal = false"
        >
          <Upload class="h-3.5 w-3.5" />
          {{ t("translation.importBtn") }}
        </button>

        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
          @click="showExportModal = !showExportModal; showImportModal = false"
        >
          <Download class="h-3.5 w-3.5" />
          {{ t("translation.exportBtn") }}
        </button>

        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
          @click="showGlossaryPanel = !showGlossaryPanel"
        >
          <BookOpen class="h-3.5 w-3.5 text-indigo-400" />
          {{ t("translation.termsBtn") }} ({{ termRows.length }})
        </button>

        <div class="ml-auto flex flex-wrap items-center gap-2">
          <button
            v-if="activeTransSession"
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg border border-indigo-500/30 bg-indigo-500/15 px-3 py-1.5 text-xs text-indigo-200 hover:bg-indigo-500/25"
            @click="handlePushToRunningGame"
          >
            {{ t("translation.pushToGame") }}
          </button>
          <button
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-3 py-1.5 text-xs text-emerald-300 hover:bg-emerald-500/20"
            @click="handleApplyToModifierGlossary"
          >
            {{ t("translation.applyToModifier") }}
          </button>
        </div>
      </div>

      <!-- Batch Progress -->
      <div v-if="batchStatus && batchStatus.total > 0" class="space-y-1.5 pt-1">
        <div class="flex items-center justify-between text-xs text-slate-300">
          <span>
            {{ batchStatus.running ? t("translation.batchRunning") : t("translation.batchFinished") }}:
            {{ batchStatus.completed }} / {{ batchStatus.total }}
            <span v-if="batchStatus.failed > 0" class="text-rose-400 ml-2">
              ({{ t("translation.batchFailed", { count: batchStatus.failed }) }})
            </span>
          </span>
          <span>{{ Math.min(100, Math.round(((batchStatus.completed + batchStatus.failed) / Math.max(1, batchStatus.total)) * 100)) }}%</span>
        </div>
        <div class="h-1.5 w-full overflow-hidden rounded-full bg-slate-800">
          <div
            class="h-full bg-indigo-500 transition-all"
            :style="{ width: `${Math.min(100, Math.round(((batchStatus.completed + batchStatus.failed) / Math.max(1, batchStatus.total)) * 100))}%` }"
          />
        </div>
        <div v-if="batchStatus.lastError" class="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 font-mono text-[11px] text-rose-300">
          {{ batchStatus.lastError }}
        </div>
      </div>

      <p v-if="noticeMsg" class="text-xs text-emerald-300">{{ noticeMsg }}</p>
      <p v-if="errorMsg" class="font-mono text-xs text-rose-400">{{ errorMsg }}</p>
    </div>

    <!-- Import Panel -->
    <div v-if="showImportModal" class="rounded-xl border border-indigo-500/30 bg-slate-900/80 p-4 space-y-3">
      <div class="flex items-center justify-between">
        <h3 class="text-sm font-semibold text-white">{{ t("translation.importTitle") }}</h3>
        <button type="button" class="text-xs text-slate-400 hover:text-white" @click="showImportModal = false">×</button>
      </div>
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-3 text-xs">
        <div>
          <label class="block text-slate-400 mb-1">{{ t("translation.format") }}</label>
          <select v-model="importFormat" class="w-full rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-white">
            <option value="auto">{{ t("translation.formatAuto") }}</option>
            <option value="manual-trans-json">ManualTransFile.json (MTool)</option>
            <option value="csv">CSV (UTF-8)</option>
            <option value="txt-lines">{{ t("translation.formatTxtLinesTsv") }}</option>
            <option value="txt-bilingual">TXT (===ORIG===/===TRANS===)</option>
            <option value="project-json">Project JSON</option>
          </select>
        </div>
        <div>
          <label class="block text-slate-400 mb-1">{{ t("translation.mergeMode") }}</label>
          <select v-model="importMergeMode" class="w-full rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-white">
            <option value="fill-untranslated">{{ t("translation.mergeFill") }}</option>
            <option value="overwrite-unlocked">{{ t("translation.mergeUnlocked") }}</option>
            <option value="overwrite-all">{{ t("translation.mergeAll") }}</option>
          </select>
        </div>
        <div class="flex items-end pb-1.5">
          <label class="inline-flex items-center gap-2 text-slate-300">
            <input v-model="importAddMissing" type="checkbox" class="accent-indigo-500" />
            <span>{{ t("translation.addMissing") }}</span>
          </label>
        </div>
      </div>
      <textarea
        v-model="importRawText"
        rows="4"
        :placeholder="t('translation.importPastePlaceholder')"
        class="w-full rounded-lg border border-slate-700 bg-slate-950 p-2.5 font-mono text-xs text-slate-200"
      />
      <div class="flex flex-wrap items-center gap-2">
        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-indigo-500"
          @click="handleImportFromFile"
        >
          <Upload class="h-3.5 w-3.5" />
          {{ t("translation.pickFileImport") }}
        </button>
        <button
          type="button"
          :disabled="!importRawText.trim()"
          class="rounded-lg border border-slate-700 px-3.5 py-1.5 text-xs text-slate-200 hover:bg-slate-800 disabled:opacity-40"
          @click="handleImportFromRaw"
        >
          {{ t("translation.importPastedBtn") }}
        </button>
      </div>
    </div>

    <!-- Export Panel -->
    <div v-if="showExportModal" class="rounded-xl border border-indigo-500/30 bg-slate-900/80 p-4 space-y-3">
      <div class="flex items-center justify-between">
        <h3 class="text-sm font-semibold text-white">{{ t("translation.exportTitle") }}</h3>
        <button type="button" class="text-xs text-slate-400 hover:text-white" @click="showExportModal = false">×</button>
      </div>
      <div class="flex flex-wrap items-center gap-4 text-xs">
        <select v-model="exportFormat" class="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-white">
          <option value="manual-trans-json">ManualTransFile.json (MTool)</option>
          <option value="csv">CSV (UTF-8 BOM, Excel)</option>
          <option value="txt-lines">{{ t("translation.formatTxtLines") }}</option>
          <option value="txt-bilingual">{{ t("translation.formatTxtBilingual") }}</option>
          <option value="project-json">{{ t("translation.formatProjectJsonFull") }}</option>
        </select>
        <label class="inline-flex items-center gap-2 text-slate-300">
          <input v-model="exportOnlyTranslated" type="checkbox" class="accent-indigo-500" />
          <span>{{ t("translation.onlyTranslated") }}</span>
        </label>
        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-indigo-500"
          @click="handleExportToFile"
        >
          <Download class="h-3.5 w-3.5" />
          {{ t("translation.saveToFile") }}
        </button>
        <button
          type="button"
          class="rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
          @click="handleExportPreview"
        >
          {{ t("translation.previewExport") }}
        </button>
      </div>
      <textarea
        v-if="exportPreviewText"
        v-model="exportPreviewText"
        readonly
        rows="5"
        class="w-full rounded-lg border border-slate-700 bg-slate-950 p-2.5 font-mono text-xs text-slate-300"
      />
    </div>

    <!-- Term Glossary Panel -->
    <div v-if="showGlossaryPanel" class="rounded-xl border border-slate-800 bg-slate-900/70 p-4 space-y-3">
      <div class="flex items-center justify-between">
        <div>
          <h3 class="text-sm font-semibold text-white">{{ t("translation.termsTitle") }}</h3>
          <p class="text-xs text-slate-400">{{ t("translation.termsDesc") }}</p>
        </div>
        <div class="flex gap-2">
          <button
            type="button"
            class="inline-flex items-center gap-1 rounded-lg border border-slate-700 px-2.5 py-1 text-xs text-slate-200 hover:bg-slate-800"
            @click="termRows.push({ term: '', target: '' }); markGlossaryDirty()"
          >
            <Plus class="h-3.5 w-3.5" />
            {{ t("translation.addTerm") }}
          </button>
          <button
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3 py-1 text-xs font-medium text-white hover:bg-indigo-500"
            @click="handleSaveGlossaryTerms"
          >
            <span v-if="isGlossaryDirty" class="h-1.5 w-1.5 rounded-full bg-amber-300" />
            {{ t("translation.saveTerms") }}
          </button>
        </div>
      </div>
      <div class="space-y-2 max-h-48 overflow-y-auto">
        <div v-for="(tr, idx) in termRows" :key="idx" class="flex gap-2">
          <input
            v-model="tr.term"
            type="text"
            :placeholder="t('translation.termOrig')"
            class="flex-1 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 text-xs text-white"
            @input="markGlossaryDirty()"
          />
          <input
            v-model="tr.target"
            type="text"
            :placeholder="t('translation.termTrans')"
            class="flex-1 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 text-xs text-white"
            @input="markGlossaryDirty()"
          />
          <button
            type="button"
            class="rounded px-2 text-xs text-slate-400 hover:bg-rose-500/20 hover:text-rose-300"
            @click="termRows.splice(idx, 1); markGlossaryDirty()"
          >
            ×
          </button>
        </div>
      </div>
    </div>

    <!-- Search & Status Filter -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="flex flex-wrap items-center gap-1.5">
        <button
          v-for="sf in ['all', 'untranslated', 'machine', 'reviewed', 'warning']"
          :key="sf"
          type="button"
          class="rounded-lg px-3 py-1 text-xs font-medium transition-colors"
          :class="
            statusFilter === sf
              ? 'bg-indigo-600 text-white'
              : 'border border-slate-800 bg-slate-900 text-slate-300 hover:bg-slate-800'
          "
          @click="statusFilter = sf"
        >
          {{ t(`translation.filters.${sf}`) }}
        </button>
        <button
          type="button"
          class="ml-1 rounded-lg border px-2.5 py-1 text-xs transition-colors"
          :class="
            sortBy === 'recent'
              ? 'border-emerald-500/40 bg-emerald-500/15 text-emerald-300'
              : 'border-slate-800 bg-slate-900 text-slate-400 hover:bg-slate-800 hover:text-slate-200'
          "
          @click="sortBy = sortBy === 'recent' ? 'default' : 'recent'"
        >
          {{ sortBy === "recent" ? t("translation.sortRecent") : t("translation.sortDefault") }}
        </button>
      </div>

      <div class="flex items-center gap-2">
        <div class="relative w-64">
          <Search class="pointer-events-none absolute top-2 left-3 h-4 w-4 text-slate-500" />
          <input
            v-model="searchQuery"
            type="text"
            :placeholder="t('translation.searchPlaceholder')"
            class="w-full rounded-lg border border-slate-800 bg-slate-900 py-1.5 pr-3 pl-9 text-xs text-slate-100 outline-none focus:border-indigo-500"
            @keydown.enter="offset = 0; loadEntries()"
          />
        </div>
        <button
          type="button"
          class="rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
          @click="offset = 0; loadEntries()"
        >
          {{ t("translation.searchBtn") }}
        </button>
      </div>
    </div>

    <!-- Entries Table -->
    <div class="overflow-hidden rounded-xl border border-slate-800 bg-slate-900/40">
      <table class="w-full text-left text-xs">
        <thead class="border-b border-slate-800 bg-slate-900/80 text-slate-400">
          <tr>
            <th class="w-[42%] px-3 py-2.5">{{ t("translation.colOriginal") }}</th>
            <th class="w-[42%] px-3 py-2.5">{{ t("translation.colTranslated") }}</th>
            <th class="px-3 py-2.5 text-right">{{ t("translation.colActions") }}</th>
          </tr>
        </thead>
        <tbody class="divide-y divide-slate-800/70">
          <tr v-if="!loading && (!pageData || pageData.entries.length === 0)">
            <td colspan="3" class="px-4 py-8 text-center text-slate-500">
              {{ t("translation.emptyEntries") }}
            </td>
          </tr>
          <tr
            v-for="entry in pageData?.entries ?? []"
            :key="entry.original"
            class="align-top hover:bg-slate-800/25"
          >
            <td class="px-3 py-2.5">
              <div class="whitespace-pre-wrap break-all font-mono text-slate-200">{{ entry.original }}</div>
              <div class="mt-1 flex flex-wrap items-center gap-1.5 text-[10px] text-slate-500">
                <span v-if="entry.context">{{ entry.context }}</span>
                <span
                  class="rounded px-1.5 py-0.5"
                  :class="
                    entry.status === 'reviewed'
                      ? 'bg-indigo-500/20 text-indigo-300'
                      : entry.status === 'machine'
                        ? 'bg-emerald-500/15 text-emerald-300'
                        : 'bg-slate-800 text-slate-400'
                  "
                >
                  {{ t(`translation.statusLabels.${entry.status}`) }}
                </span>
                <span
                  v-if="entry.warning"
                  class="inline-flex items-center gap-0.5 rounded bg-amber-500/15 px-1.5 py-0.5 text-amber-300"
                  :title="entry.warning"
                >
                  <AlertTriangle class="h-3 w-3" />
                  {{ entry.warning }}
                </span>
              </div>
            </td>
            <td class="px-3 py-2">
              <textarea
                v-model="entry.translated"
                rows="2"
                :placeholder="t('translation.editPlaceholder')"
                class="w-full rounded-lg border bg-slate-950/80 px-2.5 py-1.5 text-xs text-slate-100 outline-none focus:border-indigo-500"
                :class="hasRowDraft(entry) ? 'border-amber-500/60' : 'border-slate-800'"
                @input="onRowDraftInput(entry)"
                @change="saveRowTranslation(entry)"
              />
            </td>
            <td class="px-3 py-2.5 text-right whitespace-nowrap space-x-1">
              <button
                type="button"
                :title="entry.locked ? t('translation.unlock') : t('translation.lock')"
                class="rounded p-1.5 text-slate-400 hover:bg-slate-800"
                :class="entry.locked ? 'text-amber-300' : ''"
                @click="toggleLockRow(entry)"
              >
                <Lock v-if="entry.locked" class="h-3.5 w-3.5" />
                <Unlock v-else class="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                :disabled="rowBusy[entry.original] || entry.locked"
                :title="entry.locked ? t('translation.unlock') : t('translation.aiTranslateOne')"
                class="rounded p-1.5 text-indigo-300 hover:bg-indigo-500/20 disabled:opacity-40"
                @click="translateOneRow(entry)"
              >
                <Sparkles class="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                :title="t('translation.deleteEntry')"
                class="rounded p-1.5 text-slate-500 hover:bg-rose-500/20 hover:text-rose-300"
                @click="deleteRow(entry)"
              >
                <Trash2 class="h-3.5 w-3.5" />
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <!-- Pagination -->
    <div v-if="pageData && (pageData.totalMatched > limit || offset > 0)" class="flex items-center justify-between text-xs text-slate-400">
      <span>
        {{ offset + 1 }} - {{ Math.min(offset + limit, pageData.totalMatched) }} / {{ pageData.totalMatched }}
      </span>
      <div class="flex gap-2">
        <button
          type="button"
          :disabled="offset === 0"
          class="rounded-lg border border-slate-700 px-3 py-1 hover:bg-slate-800 disabled:opacity-40"
          @click="offset = Math.max(0, offset - limit); loadEntries()"
        >
          {{ t("translation.prevPage") }}
        </button>
        <button
          type="button"
          :disabled="offset + limit >= pageData.totalMatched"
          class="rounded-lg border border-slate-700 px-3 py-1 hover:bg-slate-800 disabled:opacity-40"
          @click="offset = offset + limit; loadEntries()"
        >
          {{ t("translation.nextPage") }}
        </button>
      </div>
    </div>
  </div>
</template>
