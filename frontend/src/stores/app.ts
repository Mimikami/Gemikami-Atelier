import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { listen } from "@tauri-apps/api/event";
import {
  addGameToLibrary,
  attachProcess,
  backupAndResetCorruptedConfig,
  backupGameSaves,
  clearLaunchLogs,
  disconnectAllSessions,
  disconnectSession,
  getAppInfo,
  getAiProviderSettings,
  getConfigCorruptions,
  getFullExternalGlossary,
  getLanWebUiStatus,
  getLaunchLogs,
  getProjectDictionary,
  isTranslationSupportedEngine,
  launchGame,
  listAiProviderPresets,
  listEngines,
  listLibrary,
  listProcesses,
  listPromptPresets,
  listSessions,
  listTranslationProjects,
  previewGlossaryFile,
  previewGlossaryText,
  reloadCorruptedConfig,
  relocateGameInLibrary,
  removeGameFromLibrary,
  renameGameInLibrary,
  startDemoSession,
  startLanWebUi,
  stopLanWebUi,
  applyGameCoverCandidate,
  applyStagedUpdateAndRestart,
  autoFetchGameCover,
  cancelUpdateDownload,
  checkForUpdates,
  clearGameCover,
  clearLastUpdateError,
  confirmUpdateStartup,
  downloadAndStageUpdate,
  getGameCoverDataUrl,
  getLastUpdateError,
  getUpdateSettings,
  saveUpdateSettings,
  uploadGameCoverFile,
  updateGameConfig,
  type AiProviderPreset,
  type AiProviderSettingsPublic,
  type AppInfo,
  type BatchJobStatus,
  type ConfigCorruptionIssue,
  type CoverApplyResult,
  type EngineMetadata,
  type GameConfig,
  type GameEntry,
  type GlossaryDisplayMode,
  type GlossaryPreview,
  type LanWebUiStatus,
  type LastUpdateError,
  type LaunchLogEntry,
  type ProcessInfo,
  type PromptPreset,
  type RealtimeTranslationStatus,
  type SessionSummary,
  type StagedUpdateInfo,
  type TranslationProjectSummary,
  type TranslationProjectUpdatedPayload,
  type UpdateCheckResult,
  type UpdateProgressEvent,
  type UpdateSettings,
} from "../api/tauri";
import type { SupportedLocale } from "../i18n";

export type NavTab = "library" | "session" | "glossary" | "unpacker" | "settings";
export type ThemeMode = "system" | "light" | "dark";

const THEME_STORAGE_KEY = "gemikami.theme";

function loadStoredTheme(): ThemeMode {
  try {
    const raw = localStorage.getItem(THEME_STORAGE_KEY);
    if (raw === "light" || raw === "dark" || raw === "system") return raw;
  } catch {
    // ignore storage errors
  }
  return "system";
}

export const useAppStore = defineStore("app", () => {
  const activeTab = ref<NavTab>("library");
  const locale = ref<SupportedLocale>("zh-CN");
  const themeMode = ref<ThemeMode>(loadStoredTheme());
  const resolvedTheme = ref<"light" | "dark">("dark");
  let themeMediaBound = false;

  function applyTheme(mode: ThemeMode) {
    const prefersDark =
      typeof window !== "undefined" &&
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-color-scheme: dark)").matches;
    const resolved: "light" | "dark" =
      mode === "system" ? (prefersDark ? "dark" : "light") : mode;
    resolvedTheme.value = resolved;
    if (typeof document !== "undefined") {
      const root = document.documentElement;
      root.classList.remove("dark", "light");
      root.classList.add(resolved);
      root.style.colorScheme = resolved;
    }
  }

  function setThemeMode(mode: ThemeMode) {
    themeMode.value = mode;
    try {
      localStorage.setItem(THEME_STORAGE_KEY, mode);
    } catch {
      // ignore storage errors
    }
    applyTheme(mode);
  }

  function initTheme() {
    applyTheme(themeMode.value);
    if (!themeMediaBound && typeof window !== "undefined" && typeof window.matchMedia === "function") {
      themeMediaBound = true;
      const mq = window.matchMedia("(prefers-color-scheme: dark)");
      mq.addEventListener("change", () => {
        if (themeMode.value === "system") {
          applyTheme("system");
        }
      });
    }
  }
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
  const activeSession = computed(
    () =>
      readySessions.value.find((s) => s.sessionId === activeSessionId.value) ??
      readySessions.value[0] ??
      null
  );
  const hasActiveSession = computed(() => sessions.value.length > 0);
  const connectedGameId = computed<string | null>(() => {
    if (!hasActiveSession.value) return null;
    const directId = activeSession.value?.meta?.gameId ?? sessions.value[0]?.meta?.gameId ?? null;
    if (directId) return directId;
    const rawDir = activeSession.value?.meta?.gameDir ?? sessions.value[0]?.meta?.gameDir ?? null;
    if (rawDir) {
      const norm = rawDir.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
      const matched = library.value.find(
        (g) => g.workDir.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase() === norm
      );
      if (matched) return matched.id;
    }
    return activeGameId.value;
  });
  const connectedGameTitle = computed<string | null>(() => {
    if (!hasActiveSession.value) return null;
    const gid = connectedGameId.value;
    if (gid) {
      const g = library.value.find((item) => item.id === gid);
      if (g?.title) return g.title;
    }
    return (
      activeSession.value?.meta?.gameTitle ||
      activeSession.value?.ready?.gameTitle ||
      sessions.value[0]?.meta?.gameTitle ||
      null
    );
  });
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
  const failedLaunchGameId = ref<string | null>(null);

  const updateSettings = ref<UpdateSettings>({
    autoCheckOnStartup: true,
    proxyUrl: "",
    mirrorPrefix: "",
    allowOnlineCovers: true,
  });
  const coverDataMap = ref<Record<string, string>>({});
  const fetchingCoverIds = ref<Record<string, boolean>>({});
  const batchFetchingCovers = ref(false);
  const updateCheck = ref<UpdateCheckResult | null>(null);
  const updateChecking = ref(false);
  const updateError = ref<string | null>(null);
  const updateProgress = ref<UpdateProgressEvent | null>(null);
  const updateDownloading = ref(false);
  const updateApplying = ref(false);
  const stagedUpdate = ref<StagedUpdateInfo | null>(null);
  const lastUpdateError = ref<LastUpdateError | null>(null);
  let updateListenerBound = false;

  async function saveUpdateSettingsAction(next: UpdateSettings) {
    const saved = await saveUpdateSettings(next);
    updateSettings.value = saved;
    return saved;
  }

  async function checkUpdates(silent = false) {
    if (updateChecking.value) return;
    updateChecking.value = true;
    if (!silent) {
      updateError.value = null;
    }
    try {
      const res = await checkForUpdates();
      updateCheck.value = res;
      if (stagedUpdate.value && stagedUpdate.value.version !== res.latestVersion) {
        stagedUpdate.value = null;
      }
      if (!silent && !res.hasUpdate) {
        updateError.value = null;
      }
    } catch (err) {
      if (!silent) {
        updateError.value = err instanceof Error ? err.message : String(err);
      }
    } finally {
      updateChecking.value = false;
    }
  }

  async function downloadUpdate() {
    if (!updateCheck.value || updateDownloading.value) return;
    updateDownloading.value = true;
    updateError.value = null;
    updateProgress.value = {
      stage: "downloading",
      downloadedBytes: 0,
      totalBytes: updateCheck.value.assetSize || null,
      percent: 0,
      message: "",
    };
    try {
      const staged = await downloadAndStageUpdate(updateCheck.value);
      stagedUpdate.value = staged;
    } catch (err) {
      updateError.value = err instanceof Error ? err.message : String(err);
    } finally {
      updateDownloading.value = false;
    }
  }

  async function cancelUpdate() {
    await cancelUpdateDownload();
  }

  async function applyUpdateNow() {
    if (updateApplying.value) return;
    updateApplying.value = true;
    updateError.value = null;
    try {
      await applyStagedUpdateAndRestart();
    } catch (err) {
      updateApplying.value = false;
      updateError.value = err instanceof Error ? err.message : String(err);
    }
  }

  async function dismissLastUpdateError() {
    lastUpdateError.value = null;
    await clearLastUpdateError();
  }

  const glossaryMode = ref<GlossaryDisplayMode>("bilingual");
  const glossaryMap = ref<Record<string, string>>({});
  const glossaryPreview = ref<GlossaryPreview | null>(null);
  const glossaryError = ref<string | null>(null);

  const aiSettings = ref<AiProviderSettingsPublic | null>(null);
  const aiPresets = ref<AiProviderPreset[]>([]);
  const promptPresets = ref<PromptPreset[]>([]);
  const translationProjects = ref<TranslationProjectSummary[]>([]);
  const activeTranslationProjectId = ref<string>("custom-default");
  const batchProgressMap = ref<Record<string, BatchJobStatus>>({});
  const realtimeStatusMap = ref<Record<string, RealtimeTranslationStatus>>({});
  const projectRevisionMap = ref<Record<string, number>>({});
  const unpackPasswordsRevision = ref(0);
  const configCorruptions = ref<ConfigCorruptionIssue[]>([]);
  const configRecoveryNotice = ref<string | null>(null);
  const configRecoveryError = ref<string | null>(null);
  const autoBackupMap = ref<
    Record<
      string,
      {
        enabled: boolean;
        minutes: number;
        statusKey: string | null;
        statusParams?: Record<string, unknown>;
        error: string | null;
      }
    >
  >({});
  const autoBackupTimers = new Map<string, ReturnType<typeof setInterval>>();
  let refreshMetaTimer: ReturnType<typeof setTimeout> | null = null;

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

  async function confirmStartup() {
    try {
      const confirmed = await confirmUpdateStartup();
      if (confirmed || lastUpdateError.value) {
        lastUpdateError.value = await getLastUpdateError();
      }
    } catch {
      // Preserve rollback backup on confirmation failure so retry remains possible.
    }
  }

  async function bootstrap() {
    const [info, eng, lib, sess, aiSet, aiPre, prmPre, trProjs, corrupts, updSet, updErr] = await Promise.all([
      getAppInfo(),
      listEngines(),
      listLibrary(),
      listSessions(),
      getAiProviderSettings(),
      listAiProviderPresets(),
      listPromptPresets(),
      listTranslationProjects(),
      getConfigCorruptions(),
      getUpdateSettings(),
      getLastUpdateError(),
    ]);
    appInfo.value = info;
    engines.value = eng;
    library.value = lib;
    sessions.value = sess;
    aiSettings.value = aiSet;
    aiPresets.value = aiPre;
    promptPresets.value = prmPre;
    translationProjects.value = trProjs;
    configCorruptions.value = corrupts;
    updateSettings.value = updSet;
    lastUpdateError.value = updErr;
    void hydrateMissingCoverPreviews();
    if (lib.length > 0 && activeTranslationProjectId.value === "custom-default") {
      const firstSupported = lib.find((g) =>
        isTranslationSupportedEngine(g.config.engineOverride || g.detectedEngine)
      );
      if (firstSupported) {
        activeTranslationProjectId.value = firstSupported.id;
      }
    }
    syncSessionWatcher();

    if (!updateListenerBound) {
      updateListenerBound = true;
      try {
        await listen<UpdateProgressEvent>("okm:update-progress", (ev) => {
          if (ev.payload) {
            updateProgress.value = ev.payload;
          }
        });
      } catch {
        // non-Tauri preview
      }
      if (updSet.autoCheckOnStartup) {
        void checkUpdates(true);
      }
    }

    if (!sessionListenerBound) {
      sessionListenerBound = true;
      try {
        await listen<BatchJobStatus>("okm:translation-progress", (ev) => {
          if (ev.payload?.projectId) {
            batchProgressMap.value = {
              ...batchProgressMap.value,
              [ev.payload.projectId]: ev.payload,
            };
          }
        });
        await listen<RealtimeTranslationStatus>("okm:realtime-translation", (ev) => {
          if (ev.payload?.sessionId) {
            realtimeStatusMap.value = {
              ...realtimeStatusMap.value,
              [ev.payload.sessionId]: ev.payload,
            };
          }
        });
        await listen<TranslationProjectUpdatedPayload>("okm:translation-project-updated", (ev) => {
          if (ev.payload?.projectId) {
            const pid = ev.payload.projectId;
            projectRevisionMap.value = {
              ...projectRevisionMap.value,
              [pid]: (projectRevisionMap.value[pid] ?? 0) + 1,
            };
            if (refreshMetaTimer !== null) clearTimeout(refreshMetaTimer);
            refreshMetaTimer = setTimeout(() => {
              refreshMetaTimer = null;
              void refreshTranslationMeta();
            }, 600);
          }
        });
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

  async function addGame(exePath: string): Promise<GameEntry | null> {
    libraryError.value = null;
    try {
      const entry = await addGameToLibrary(exePath.trim());
      const idx = library.value.findIndex((g) => g.id === entry.id);
      if (idx >= 0) library.value[idx] = entry;
      else library.value.unshift(entry);
      selectedGameId.value = entry.id;
      if (entry.hasCover) {
        void loadCoverForGame(entry.id);
      } else {
        void autoFetchCover(entry.id, false);
      }
      return entry;
    } catch (err) {
      libraryError.value = err instanceof Error ? err.message : String(err);
      return null;
    }
  }

  async function saveGameConfig(gameId: string, config: GameConfig) {
    const updated = await updateGameConfig(gameId, config);
    const idx = library.value.findIndex((g) => g.id === updated.id);
    if (idx >= 0) library.value[idx] = updated;
  }

  async function renameGame(gameId: string, title: string): Promise<GameEntry> {
    const updated = await renameGameInLibrary(gameId, title);
    const idx = library.value.findIndex((g) => g.id === updated.id);
    if (idx >= 0) library.value[idx] = updated;
    const proj = translationProjects.value.find((p) => p.projectId === updated.id);
    if (proj) proj.title = updated.title;
    return updated;
  }

  async function loadCoverForGame(gameId: string) {
    try {
      const dataUrl = await getGameCoverDataUrl(gameId);
      if (dataUrl) {
        coverDataMap.value = { ...coverDataMap.value, [gameId]: dataUrl };
      } else if (gameId in coverDataMap.value) {
        const next = { ...coverDataMap.value };
        delete next[gameId];
        coverDataMap.value = next;
      }
    } catch {
      // ignore cover read error
    }
  }

  async function hydrateMissingCoverPreviews() {
    const needLoad = library.value.filter(
      (g) => g.hasCover && !coverDataMap.value[g.id]
    );
    await Promise.all(needLoad.map((g) => loadCoverForGame(g.id)));
  }

  function applyCoverResultToStore(result: CoverApplyResult) {
    const g = library.value.find((item) => item.id === result.gameId);
    if (g) {
      g.hasCover = result.hasCover;
      g.coverSource = result.coverSource;
      if (result.officialTitle && result.officialTitle.trim()) {
        // Updated only when backend explicitly renamed the game (applyTitle=true)
      }
    }
    if (result.dataUrl) {
      coverDataMap.value = { ...coverDataMap.value, [result.gameId]: result.dataUrl };
    } else if (!result.hasCover) {
      const next = { ...coverDataMap.value };
      delete next[result.gameId];
      coverDataMap.value = next;
    }
  }

  async function autoFetchCover(gameId: string, force = false): Promise<CoverApplyResult | null> {
    if (fetchingCoverIds.value[gameId]) return null;
    fetchingCoverIds.value = { ...fetchingCoverIds.value, [gameId]: true };
    try {
      const res = await autoFetchGameCover(gameId, force);
      applyCoverResultToStore(res);
      return res;
    } catch {
      return null;
    } finally {
      const next = { ...fetchingCoverIds.value };
      delete next[gameId];
      fetchingCoverIds.value = next;
    }
  }

  async function batchFetchMissingCovers() {
    if (batchFetchingCovers.value) return;
    batchFetchingCovers.value = true;
    try {
      const targets = library.value.filter((g) => !g.hasCover);
      for (const g of targets) {
        await autoFetchCover(g.id, false);
      }
    } finally {
      batchFetchingCovers.value = false;
    }
  }

  async function applyCoverCandidate(payload: {
    gameId: string;
    source: string;
    imageUrl?: string | null;
    localPath?: string | null;
    officialTitle?: string | null;
    applyTitle?: boolean;
  }): Promise<CoverApplyResult> {
    const res = await applyGameCoverCandidate(payload);
    applyCoverResultToStore(res);
    if (payload.applyTitle && res.officialTitle) {
      const g = library.value.find((item) => item.id === payload.gameId);
      if (g) g.title = res.officialTitle;
      const proj = translationProjects.value.find((p) => p.projectId === payload.gameId);
      if (proj) proj.title = res.officialTitle;
    }
    return res;
  }

  async function uploadCoverFile(gameId: string, filePath: string): Promise<CoverApplyResult> {
    const res = await uploadGameCoverFile(gameId, filePath);
    applyCoverResultToStore(res);
    return res;
  }

  async function clearCover(gameId: string) {
    await clearGameCover(gameId);
    const g = library.value.find((item) => item.id === gameId);
    if (g) {
      g.hasCover = false;
      g.coverSource = null;
    }
    const next = { ...coverDataMap.value };
    delete next[gameId];
    coverDataMap.value = next;
  }

  async function refreshLibrary() {
    try {
      library.value = await listLibrary();
      void hydrateMissingCoverPreviews();
    } catch {
      // ignore background refresh failures
    }
  }

  async function relocateGame(gameId: string, exePath: string): Promise<GameEntry> {
    const updated = await relocateGameInLibrary(gameId, exePath);
    const idx = library.value.findIndex((g) => g.id === updated.id);
    if (idx >= 0) library.value[idx] = updated;
    if (failedLaunchGameId.value === gameId) {
      launchError.value = null;
      failedLaunchGameId.value = null;
    }
    return updated;
  }

  function clearLaunchError() {
    launchError.value = null;
    failedLaunchGameId.value = null;
  }

  async function deleteGame(gameId: string) {
    await removeGameFromLibrary(gameId);
    library.value = library.value.filter((g) => g.id !== gameId);
    if (gameId in coverDataMap.value) {
      const next = { ...coverDataMap.value };
      delete next[gameId];
      coverDataMap.value = next;
    }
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
    for (const id of Array.from(autoBackupTimers.keys())) {
      if (!next.some((n) => n.sessionId === id)) {
        stopSessionAutoBackup(id);
      }
    }
    for (const id of Object.keys(autoBackupMap.value)) {
      if (!next.some((n) => n.sessionId === id)) {
        stopSessionAutoBackup(id);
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
    if (hasActiveSession.value) {
      launchError.value = "已有游戏处于连接状态，请先断开当前游戏";
      return;
    }
    launching.value = true;
    launchError.value = null;
    failedLaunchGameId.value = null;
    const g = library.value.find((item) => item.id === gameId);
    if (g) {
      activeGameId.value = g.id;
      activeGameDir.value = g.workDir;
      if (isTranslationSupportedEngine(g.config.engineOverride || g.detectedEngine)) {
        activeTranslationProjectId.value = g.id;
      }
    }
    try {
      await launchGame(gameId);
      activeTab.value = "session";
      await refreshLaunchLogs();
      pollSessionConnect();
    } catch (err) {
      failedLaunchGameId.value = gameId;
      launchError.value = err instanceof Error ? err.message : String(err);
      void refreshLibrary();
    } finally {
      launching.value = false;
    }
  }

  async function attachToPid(pid: number, engineId: string) {
    if (hasActiveSession.value) {
      launchError.value = "已有游戏处于连接状态，请先断开当前游戏";
      return;
    }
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
    stopSessionAutoBackup(sessionId);
    try {
      const nextRt = { ...realtimeStatusMap.value };
      delete nextRt[sessionId];
      realtimeStatusMap.value = nextRt;
      await disconnectSession(sessionId);
      await refreshSessions();
      if (activeSessionId.value === sessionId) {
        activeSessionId.value = readySessions.value[0]?.sessionId ?? null;
      }
      if (sessions.value.length === 0) {
        activeGameId.value = null;
        activeGameDir.value = null;
      }
    } finally {
      manualClosingIds.delete(sessionId);
    }
  }

  async function closeAllSessions() {
    for (const s of sessions.value) {
      manualClosingIds.add(s.sessionId);
      stopSessionAutoBackup(s.sessionId);
    }
    try {
      realtimeStatusMap.value = {};
      await disconnectAllSessions();
      await refreshSessions();
      activeSessionId.value = null;
      activeGameId.value = null;
      activeGameDir.value = null;
    } finally {
      manualClosingIds.clear();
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
      const fullMap = await getFullExternalGlossary();
      if (Object.keys(fullMap).length > 0) {
        glossaryMap.value = fullMap;
      } else {
        const map: Record<string, string> = {};
        for (const r of res.rows) map[r.original] = r.translated;
        glossaryMap.value = map;
      }
    } catch (err) {
      glossaryError.value = err instanceof Error ? err.message : String(err);
    }
  }

  async function loadGlossaryFromText(rawJson: string, query: string) {
    glossaryError.value = null;
    try {
      const res = await previewGlossaryText(rawJson, glossaryMode.value, query);
      glossaryPreview.value = res;
      const fullMap = await getFullExternalGlossary();
      if (Object.keys(fullMap).length > 0) {
        glossaryMap.value = fullMap;
      } else {
        const map: Record<string, string> = {};
        for (const r of res.rows) map[r.original] = r.translated;
        glossaryMap.value = map;
      }
    } catch (err) {
      glossaryError.value = err instanceof Error ? err.message : String(err);
    }
  }

  async function refreshTranslationMeta() {
    const [aiSet, projs] = await Promise.all([
      getAiProviderSettings(),
      listTranslationProjects(),
    ]);
    aiSettings.value = aiSet;
    translationProjects.value = projs;
  }

  async function applyTranslationProjectToGlossary(projectId: string, title: string) {
    const dict = await getProjectDictionary(projectId, title);
    glossaryMap.value = dict;
  }

  function resolveSessionGame(sessionId: string): { gameId: string; gameTitle: string; gameDir: string | null } {
    const sess = sessions.value.find((s) => s.sessionId === sessionId);
    if (sess?.meta?.gameId) {
      return {
        gameId: sess.meta.gameId,
        gameTitle: sess.meta.gameTitle || sess.ready?.gameTitle || sess.meta.gameId,
        gameDir: sess.meta.gameDir ?? null,
      };
    }
    const title = sess?.ready?.gameTitle?.trim() ?? "";
    if (title) {
      const matched = library.value.find((g) => g.title.toLowerCase() === title.toLowerCase());
      if (matched) {
        return {
          gameId: matched.id,
          gameTitle: matched.title,
          gameDir: matched.workDir,
        };
      }
    }
    return {
      gameId: `session-${sessionId.slice(0, 8)}`,
      gameTitle: title || "Game",
      gameDir: null,
    };
  }

  function getSessionAutoBackup(sessionId: string) {
    return (
      autoBackupMap.value[sessionId] ?? {
        enabled: false,
        minutes: 3,
        statusKey: null,
        error: null,
      }
    );
  }

  async function runSessionBackupNow(sessionId: string) {
    const cur = getSessionAutoBackup(sessionId);
    const { gameId, gameDir } = resolveSessionGame(sessionId);
    if (!gameDir) {
      autoBackupMap.value = {
        ...autoBackupMap.value,
        [sessionId]: { ...cur, statusKey: "workspace.backupNeedLibrary", statusParams: undefined, error: null },
      };
      return;
    }
    try {
      const rep = await backupGameSaves(gameId, gameDir);
      autoBackupMap.value = {
        ...autoBackupMap.value,
        [sessionId]: {
          ...cur,
          statusKey: rep.fileCount === 0 ? "workspace.backupNoSaves" : "workspace.backupDone",
          statusParams:
            rep.fileCount === 0 ? undefined : { count: rep.fileCount, dir: rep.backupDir },
          error: null,
        },
      };
    } catch (err) {
      autoBackupMap.value = {
        ...autoBackupMap.value,
        [sessionId]: {
          ...cur,
          error: err instanceof Error ? err.message : String(err),
        },
      };
    }
  }

  function configureSessionAutoBackup(sessionId: string, enabled: boolean, minutes: number) {
    const prevTimer = autoBackupTimers.get(sessionId);
    if (prevTimer !== undefined) {
      clearInterval(prevTimer);
      autoBackupTimers.delete(sessionId);
    }
    const clamped = Math.min(60, Math.max(1, Number(minutes) || 3));
    const cur = getSessionAutoBackup(sessionId);
    autoBackupMap.value = {
      ...autoBackupMap.value,
      [sessionId]: { ...cur, enabled, minutes: clamped },
    };
    if (enabled) {
      const timer = setInterval(() => {
        void runSessionBackupNow(sessionId);
      }, clamped * 60_000);
      autoBackupTimers.set(sessionId, timer);
    }
  }

  function stopSessionAutoBackup(sessionId: string) {
    const timer = autoBackupTimers.get(sessionId);
    if (timer !== undefined) {
      clearInterval(timer);
      autoBackupTimers.delete(sessionId);
    }
    if (Object.prototype.hasOwnProperty.call(autoBackupMap.value, sessionId)) {
      const next = { ...autoBackupMap.value };
      delete next[sessionId];
      autoBackupMap.value = next;
    }
  }

  async function reloadConfig(kind: string) {
    configRecoveryError.value = null;
    configRecoveryNotice.value = null;
    try {
      await reloadCorruptedConfig(kind);
      if (kind === "library") library.value = await listLibrary();
      else if (kind === "ai-providers") aiSettings.value = await getAiProviderSettings();
      else if (kind === "unpack-passwords") unpackPasswordsRevision.value += 1;
      configCorruptions.value = await getConfigCorruptions();
    } catch (err) {
      configRecoveryError.value = err instanceof Error ? err.message : String(err);
      configCorruptions.value = await getConfigCorruptions();
    }
  }

  async function resetCorruptedConfig(kind: string) {
    configRecoveryError.value = null;
    configRecoveryNotice.value = null;
    try {
      const bakPath = await backupAndResetCorruptedConfig(kind);
      if (kind === "library") library.value = await listLibrary();
      else if (kind === "ai-providers") aiSettings.value = await getAiProviderSettings();
      else if (kind === "unpack-passwords") unpackPasswordsRevision.value += 1;
      configCorruptions.value = await getConfigCorruptions();
      configRecoveryNotice.value = bakPath;
    } catch (err) {
      configRecoveryError.value = err instanceof Error ? err.message : String(err);
    }
  }

  return {
    activeTab,
    locale,
    configCorruptions,
    configRecoveryNotice,
    configRecoveryError,
    unpackPasswordsRevision,
    reloadConfig,
    resetCorruptedConfig,
    themeMode,
    resolvedTheme,
    setThemeMode,
    initTheme,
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
    activeSession,
    hasActiveSession,
    connectedGameId,
    connectedGameTitle,
    toast,
    showToast,
    dismissToast,
    lanStatus,
    launchLogs,
    launching,
    launchError,
    failedLaunchGameId,
    clearLaunchError,
    updateSettings,
    updateCheck,
    updateChecking,
    updateError,
    updateProgress,
    updateDownloading,
    updateApplying,
    stagedUpdate,
    lastUpdateError,
    saveUpdateSettingsAction,
    checkUpdates,
    downloadUpdate,
    cancelUpdate,
    applyUpdateNow,
    dismissLastUpdateError,
    glossaryMode,
    glossaryPreview,
    glossaryError,
    aiSettings,
    aiPresets,
    promptPresets,
    translationProjects,
    activeTranslationProjectId,
    batchProgressMap,
    realtimeStatusMap,
    projectRevisionMap,
    refreshTranslationMeta,
    applyTranslationProjectToGlossary,
    resolveSessionGame,
    autoBackupMap,
    getSessionAutoBackup,
    runSessionBackupNow,
    configureSessionAutoBackup,
    stopSessionAutoBackup,
    bootstrap,
    confirmStartup,
    addGame,
    coverDataMap,
    fetchingCoverIds,
    batchFetchingCovers,
    loadCoverForGame,
    autoFetchCover,
    batchFetchMissingCovers,
    applyCoverCandidate,
    uploadCoverFile,
    clearCover,
    refreshLibrary,
    saveGameConfig,
    renameGame,
    relocateGame,
    deleteGame,
    refreshProcesses,
    refreshSessions,
    refreshLaunchLogs,
    clearLogs,
    startGameFromLibrary,
    attachToPid,
    launchDemoSession,
    closeSession,
    closeAllSessions,
    refreshLanStatus,
    toggleLanWebUi,
    formatWithGlossary,
    loadGlossaryFromFile,
    loadGlossaryFromText,
  };
});
