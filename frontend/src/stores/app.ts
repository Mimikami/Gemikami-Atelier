import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { listen } from "@tauri-apps/api/event";
import {
  addGameToLibrary,
  attachProcess,
  clearLaunchLogs,
  disconnectSession,
  getAppInfo,
  getLanWebUiStatus,
  getLaunchLogs,
  launchGame,
  listEngines,
  listLibrary,
  listProcesses,
  listSessions,
  previewGlossaryFile,
  previewGlossaryText,
  removeGameFromLibrary,
  runIpcSelftest,
  startDemoSession,
  startLanWebUi,
  stopLanWebUi,
  updateGameConfig,
  type AppInfo,
  type EngineMetadata,
  type GameConfig,
  type GameEntry,
  type GlossaryDisplayMode,
  type GlossaryPreview,
  type LanWebUiStatus,
  type LaunchLogEntry,
  type ProcessInfo,
  type SelftestReport,
  type SessionSummary,
} from "../api/tauri";
import type { SupportedLocale } from "../i18n";

export type NavTab = "library" | "session" | "glossary" | "settings";

export const useAppStore = defineStore("app", () => {
  const activeTab = ref<NavTab>("library");
  const locale = ref<SupportedLocale>("zh-CN");
  const appInfo = ref<AppInfo | null>(null);
  const engines = ref<EngineMetadata[]>([]);
  const library = ref<GameEntry[]>([]);
  const libraryError = ref<string | null>(null);
  const selectedGameId = ref<string | null>(null);
  const activeGameId = ref<string | null>(null);
  const activeGameDir = ref<string | null>(null);
  const processes = ref<ProcessInfo[]>([]);
  const processesLoading = ref(false);

  const sessions = ref<SessionSummary[]>([]);
  const readySessions = computed(() => sessions.value.filter((s) => s.ready !== null));
  const activeSessionId = ref<string | null>(null);
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let sessionWatchTimer: ReturnType<typeof setInterval> | null = null;
  let toastTimer: ReturnType<typeof setTimeout> | null = null;
  let sessionListenerBound = false;
  const manualClosingIds = new Set<string>();
  const toast = ref<{ id: number; key: string; tone: "info" | "warn" } | null>(null);
  const lanStatus = ref<LanWebUiStatus | null>(null);
  const launchLogs = ref<LaunchLogEntry[]>([]);
  const launching = ref(false);
  const launchError = ref<string | null>(null);

  const selftestLoading = ref(false);
  const selftestResult = ref<SelftestReport | null>(null);
  const selftestError = ref<string | null>(null);

  const glossaryMode = ref<GlossaryDisplayMode>("bilingual");
  const glossaryMap = ref<Record<string, string>>({});
  const glossaryPreview = ref<GlossaryPreview | null>(null);
  const glossaryError = ref<string | null>(null);

  const selectedGame = computed(() =>
    library.value.find((g) => g.id === selectedGameId.value) ?? null
  );

  function showToast(key: string, tone: "info" | "warn" = "info", durationMs = 4500) {
    if (toastTimer !== null) {
      clearTimeout(toastTimer);
      toastTimer = null;
    }
    toast.value = { id: Date.now(), key, tone };
    toastTimer = setTimeout(() => {
      toast.value = null;
      toastTimer = null;
    }, durationMs);
  }

  function dismissToast() {
    if (toastTimer !== null) {
      clearTimeout(toastTimer);
      toastTimer = null;
    }
    toast.value = null;
  }

  function syncSessionWatcher() {
    if (sessions.value.length > 0) {
      if (sessionWatchTimer === null) {
        sessionWatchTimer = setInterval(() => {
          void refreshSessions();
        }, 2500);
      }
    } else if (sessionWatchTimer !== null) {
      clearInterval(sessionWatchTimer);
      sessionWatchTimer = null;
    }
  }

  async function bootstrap() {
    const [info, eng, lib, sess, lan] = await Promise.all([
      getAppInfo(),
      listEngines(),
      listLibrary(),
      listSessions(),
      getLanWebUiStatus(),
    ]);
    appInfo.value = info;
    engines.value = eng;
    library.value = lib;
    sessions.value = sess;
    lanStatus.value = lan;
    syncSessionWatcher();

    if (!sessionListenerBound) {
      sessionListenerBound = true;
      try {
        await listen<{ kind: string; sessionId?: string; pid?: number }>(
          "okm:session-event",
          (ev) => {
            const payload = ev.payload;
            if (!payload) return;
            if (payload.kind === "ready" || payload.kind === "closed") {
              void refreshSessions();
              if (payload.kind === "closed") {
                void refreshLaunchLogs();
              }
            } else if (payload.kind === "exitedEarly") {
              if (pollTimer !== null) {
                clearInterval(pollTimer);
                pollTimer = null;
              }
              void refreshSessions();
              void refreshLaunchLogs();
              showToast("session.autoDisconnected", "warn");
              if (readySessions.value.length === 0 && activeTab.value === "session") {
                activeTab.value = "library";
              }
            }
          }
        );
      } catch {
        // Non-Tauri preview environment fallback relies on sessionWatchTimer
      }
    }
  }

  async function addGame(exePath: string) {
    libraryError.value = null;
    try {
      const entry = await addGameToLibrary(exePath.trim());
      const idx = library.value.findIndex((g) => g.id === entry.id);
      if (idx >= 0) library.value[idx] = entry;
      else library.value.unshift(entry);
      selectedGameId.value = entry.id;
    } catch (err) {
      libraryError.value = err instanceof Error ? err.message : String(err);
    }
  }

  async function saveGameConfig(gameId: string, config: GameConfig) {
    const updated = await updateGameConfig(gameId, config);
    const idx = library.value.findIndex((g) => g.id === updated.id);
    if (idx >= 0) library.value[idx] = updated;
  }

  async function deleteGame(gameId: string) {
    await removeGameFromLibrary(gameId);
    library.value = library.value.filter((g) => g.id !== gameId);
    if (selectedGameId.value === gameId) selectedGameId.value = null;
  }

  async function refreshProcesses() {
    processesLoading.value = true;
    try {
      processes.value = await listProcesses();
    } finally {
      processesLoading.value = false;
    }
  }

  async function refreshSessions() {
    const prevReady = sessions.value.filter((s) => s.ready !== null);
    const next = await listSessions();
    sessions.value = next;

    const autoClosed = prevReady.filter(
      (p) =>
        !next.some((n) => n.sessionId === p.sessionId) &&
        !manualClosingIds.has(p.sessionId)
    );
    for (const id of Array.from(manualClosingIds)) {
      if (!next.some((n) => n.sessionId === id)) {
        manualClosingIds.delete(id);
      }
    }

    const cur = next.find((s) => s.sessionId === activeSessionId.value);
    if (!cur || cur.ready === null) {
      activeSessionId.value = readySessions.value[0]?.sessionId ?? null;
    }

    syncSessionWatcher();

    if (autoClosed.length > 0) {
      if (pollTimer !== null) {
        clearInterval(pollTimer);
        pollTimer = null;
      }
      void refreshLaunchLogs();
      if (readySessions.value.length === 0) {
        showToast("session.autoDisconnected", "info");
        if (activeTab.value === "session") {
          activeTab.value = "library";
        }
      } else {
        showToast("session.autoDisconnectedSwitched", "info");
      }
    }
  }

  async function refreshLaunchLogs() {
    launchLogs.value = await getLaunchLogs();
  }

  async function clearLogs() {
    await clearLaunchLogs();
    launchLogs.value = [];
  }

  function pollSessionConnect() {
    if (pollTimer !== null) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
    let ticks = 0;
    pollTimer = setInterval(async () => {
      ticks++;
      await Promise.all([refreshSessions(), refreshLaunchLogs()]);
      if (readySessions.value.length > 0 || ticks >= 100) {
        if (pollTimer !== null) {
          clearInterval(pollTimer);
          pollTimer = null;
        }
      }
    }, 600);
  }

  async function startGameFromLibrary(gameId: string) {
    launching.value = true;
    launchError.value = null;
    const g = library.value.find((item) => item.id === gameId);
    if (g) {
      activeGameId.value = g.id;
      activeGameDir.value = g.workDir;
    }
    try {
      await launchGame(gameId);
      activeTab.value = "session";
      await refreshLaunchLogs();
      pollSessionConnect();
    } catch (err) {
      launchError.value = err instanceof Error ? err.message : String(err);
    } finally {
      launching.value = false;
    }
  }

  async function attachToPid(pid: number, engineId: string) {
    launching.value = true;
    launchError.value = null;
    try {
      await attachProcess(pid, engineId, null);
      await refreshLaunchLogs();
      pollSessionConnect();
    } catch (err) {
      launchError.value = err instanceof Error ? err.message : String(err);
    } finally {
      launching.value = false;
    }
  }

  async function launchDemoSession(engineId: string) {
    const sid = await startDemoSession(engineId);
    await refreshSessions();
    activeSessionId.value = sid;
  }

  async function closeSession(sessionId: string) {
    manualClosingIds.add(sessionId);
    try {
      await disconnectSession(sessionId);
      await refreshSessions();
      if (activeSessionId.value === sessionId) {
        activeSessionId.value = readySessions.value[0]?.sessionId ?? null;
      }
    } finally {
      manualClosingIds.delete(sessionId);
    }
  }

  async function refreshLanStatus() {
    lanStatus.value = await getLanWebUiStatus();
  }

  async function toggleLanWebUi() {
    if (lanStatus.value?.running) {
      lanStatus.value = await stopLanWebUi();
    } else {
      lanStatus.value = await startLanWebUi();
    }
  }

  function formatWithGlossary(original: string): string {
    const tr = glossaryMap.value[original];
    if (!tr || glossaryMode.value === "original") return original;
    if (glossaryMode.value === "translated") return tr;
    return tr === original ? original : `${tr} / ${original}`;
  }

  async function loadGlossaryFromFile(path: string, query: string) {
    glossaryError.value = null;
    try {
      const res = await previewGlossaryFile(path, glossaryMode.value, query);
      glossaryPreview.value = res;
      const map: Record<string, string> = {};
      for (const r of res.rows) map[r.original] = r.translated;
      glossaryMap.value = map;
    } catch (err) {
      glossaryError.value = err instanceof Error ? err.message : String(err);
    }
  }

  async function loadGlossaryFromText(rawJson: string, query: string) {
    glossaryError.value = null;
    try {
      const res = await previewGlossaryText(rawJson, glossaryMode.value, query);
      glossaryPreview.value = res;
      const map: Record<string, string> = {};
      for (const r of res.rows) map[r.original] = r.translated;
      glossaryMap.value = map;
    } catch (err) {
      glossaryError.value = err instanceof Error ? err.message : String(err);
    }
  }

  async function triggerSelftest() {
    selftestLoading.value = true;
    selftestError.value = null;
    try {
      selftestResult.value = await runIpcSelftest();
    } catch (err) {
      selftestResult.value = null;
      selftestError.value = err instanceof Error ? err.message : String(err);
    } finally {
      selftestLoading.value = false;
    }
  }

  return {
    activeTab,
    locale,
    appInfo,
    engines,
    library,
    libraryError,
    selectedGameId,
    activeGameId,
    activeGameDir,
    selectedGame,
    processes,
    processesLoading,
    sessions,
    readySessions,
    activeSessionId,
    toast,
    showToast,
    dismissToast,
    lanStatus,
    launchLogs,
    launching,
    launchError,
    selftestLoading,
    selftestResult,
    selftestError,
    glossaryMode,
    glossaryPreview,
    glossaryError,
    bootstrap,
    addGame,
    saveGameConfig,
    deleteGame,
    refreshProcesses,
    refreshSessions,
    refreshLaunchLogs,
    clearLogs,
    startGameFromLibrary,
    attachToPid,
    launchDemoSession,
    closeSession,
    refreshLanStatus,
    toggleLanWebUi,
    formatWithGlossary,
    loadGlossaryFromFile,
    loadGlossaryFromText,
    triggerSelftest,
  };
});
