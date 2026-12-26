import { invoke } from "@tauri-apps/api/core";

export interface AppInfo {
  name: string;
  version: string;
  license: string;
  arch: string;
}

export interface EngineMetadata {
  id: string;
  displayName: string;
  phase: number;
  archNotes: string;
  hookLang: string;
}

export type LaunchMode = "oep" | "proxy" | "pid" | "wait_external";
export type GlossaryDisplayMode = "original" | "translated" | "bilingual";
export type LocaleMode = "auto" | "force_ja" | "off";

export interface DetectionWarning {
  code: string;
  severity: "info" | "warn" | "error";
  message: string;
}

export type TranslationLaunchMode = "original" | "local" | "local-plus-ai";
export type LookaheadPreset = "off" | "light" | "balanced" | "aggressive";

export interface GameConfig {
  launchMode: LaunchMode;
  engineOverride: string | null;
  glossaryPath: string | null;
  glossaryMode: GlossaryDisplayMode;
  extraArgs: string[];
  wolfRuntimeVersion: string | null;
  localeMode?: LocaleMode;
  localeEmulatorPath?: string | null;
  translationLaunchMode?: TranslationLaunchMode;
  lookaheadPresetOverride?: LookaheadPreset | null;
  preloadSceneOverride?: boolean | null;
}

export interface GameEntry {
  id: string;
  title: string;
  exePath: string;
  workDir: string;
  detectedEngine: string;
  is64Bit: boolean;
  packer: string;
  engineDetail: string | null;
  warnings: DetectionWarning[];
  config: GameConfig;
  exeExists?: boolean;
  coverSource?: string | null;
  hasCover?: boolean;
}

export interface CoverApplyResult {
  gameId: string;
  hasCover: boolean;
  coverSource: string | null;
  dataUrl: string | null;
  officialTitle: string | null;
}

export interface CoverCandidate {
  id: string;
  source: string;
  label: string;
  officialTitle: string | null;
  workId: string | null;
  imageUrl: string | null;
  localPath: string | null;
  previewDataUrl: string | null;
}

export interface ProcessInfo {
  pid: number;
  name: string;
  exePath: string | null;
  is64Bit: boolean | null;
}

export interface ProxyManifest {
  marker: string;
  proxyKind: "version-dll" | "winmm-dll";
  proxySha256: string;
  hookDllPath: string;
  pipeName: string;
  engineId: string;
}

export interface ProxyStatus {
  deployed: boolean;
  proxyKind: "version-dll" | "winmm-dll" | null;
  foreignConflict: string | null;
  manifest: ProxyManifest | null;
}

export interface GlossaryPreviewRow {
  original: string;
  translated: string;
  formatted: string;
}

export interface GlossaryPreview {
  totalEntries: number;
  matchedEntries: number;
  rows: GlossaryPreviewRow[];
}

export interface SessionReadyParams {
  engineId: string;
  engineVersion: string;
  gameTitle: string;
  capabilities: string[];
}

export interface SessionMeta {
  gameId?: string | null;
  gameTitle?: string | null;
  gameDir?: string | null;
  pid?: number | null;
  glossaryPath?: string | null;
  translationLaunchMode?: TranslationLaunchMode | null;
  lookaheadPresetOverride?: LookaheadPreset | null;
  preloadSceneOverride?: boolean | null;
}

export interface SessionSummary {
  sessionId: string;
  transport: string;
  ready: SessionReadyParams | null;
  meta?: SessionMeta | null;
}

export interface RmFlagsState {
  godMode: boolean;
  noEncounter: boolean;
  through: boolean;
  clickTeleport: boolean;
  menuEnabled: boolean;
  saveEnabled: boolean;
  formationEnabled: boolean;
  showFollowers: boolean;
  alwaysDash: boolean;
  unlockEquip: boolean;
  unlockChoices: boolean;
  touchMove: boolean;
  fixResourceError: boolean;
  globalSpeed: boolean;
}

export interface RmGodSettings {
  hpLock: boolean;
  hpValue: number;
  hpMax: boolean;
  mpLock: boolean;
  mpValue: number;
  mpMax: boolean;
  tpLock: boolean;
  tpValue: number;
  tpMax: boolean;
}

export interface OverviewState {
  currency: number;
  mapId?: number;
  mapName: string;
  playerX?: number;
  playerY?: number;
  sceneName?: string;
  playTime?: number;
  playTimeStr?: string;
  inBattle: boolean;
  godMode?: boolean;
  noEncounter?: boolean;
  flags?: Partial<RmFlagsState>;
  godSettings?: Partial<RmGodSettings>;
  speedRate?: number;
  moveSpeedBonus?: number;
  expRate?: number;
  fontSizeOffset?: number;
  activeLockCount: number;
}

export interface InventoryEntry {
  id: number;
  name: string;
  description: string;
  count: number;
  iconIndex: number | null;
}

export interface ActorSummary {
  id: number;
  name: string;
  nickname: string;
  profile?: string;
  classId?: number;
  className: string;
  inParty: boolean;
  level: number;
  maxLevel?: number;
  exp: number;
  hp: number;
  maxHp: number;
  mp: number;
  maxMp: number;
  tp: number;
  maxTp: number;
  params: number[];
  paramPlus?: number[];
  equips?: { slotId: number; id: number; name: string; kind: "weapon" | "armor" }[];
  states?: { id: number; name: string }[];
  skills?: { id: number; name: string }[];
}

export interface BackupReport {
  backupDir: string;
  fileCount: number;
  totalBytes: number;
}

export interface EnemyUnit {
  index: number;
  enemyId: number;
  name: string;
  hp: number;
  maxHp: number;
  mp: number;
  maxMp: number;
  alive: boolean;
}

export interface LockRule {
  id: string;
  targetKind:
    | "currency"
    | "actorStat"
    | "variable"
    | "switch"
    | "wolfCell"
    | "storeKey"
    | "srpgUnitStat"
    | "item"
    | "weapon"
    | "armor";
  targetPath: Record<string, string | number>;
  mode: "exact" | "min" | "max";
  value: number | boolean | string;
  enabled: boolean;
}

export interface LanWebUiStatus {
  running: boolean;
  url: string | null;
  pin: string | null;
  port: number | null;
}

export interface WolfSignatureFile {
  schemaVersion: number;
  engine: string;
  targetVersion: string;
  peTimestamp?: string;
}

export const TRANSLATION_DISABLED_ENGINES = new Set<string>(["wolf-rpg", "krkr"]);

export function isTranslationSupportedEngine(engineId?: string | null): boolean {
  if (!engineId) return true;
  return !TRANSLATION_DISABLED_ENGINES.has(engineId);
}

function isTauriEnv(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function getAppInfo(): Promise<AppInfo> {
  if (!isTauriEnv()) {
    return { name: "Gemikami Atelier", version: "0.2.7-preview", license: "GPL-3.0-only", arch: "browser" };
  }
  return invoke<AppInfo>("get_app_info");
}

export async function listEngines(): Promise<EngineMetadata[]> {
  if (!isTauriEnv()) {
    return [
      { id: "rm-mvmz", displayName: "RPG Maker MV / MZ", phase: 1, archNotes: "x86 / x64", hookLang: "C++20 + JS" },
      { id: "rm-rgss", displayName: "RPG Maker XP / VX / VXAce (RGSS)", phase: 1, archNotes: "x86", hookLang: "Rust" },
      { id: "wolf-rpg", displayName: "WOLF RPG Editor (2.x / 3.x)", phase: 1, archNotes: "x86", hookLang: "C++20" },
    ];
  }
  return invoke<EngineMetadata[]>("list_engines");
}

export async function listLibrary(): Promise<GameEntry[]> {
  if (!isTauriEnv()) return [];
  return invoke<GameEntry[]>("list_library");
}

export async function addGameToLibrary(exePath: string): Promise<GameEntry> {
  if (!isTauriEnv()) throw new Error("Adding games requires Tauri desktop host.");
  return invoke<GameEntry>("add_game_to_library", { exePath });
}

export async function pickGameExe(): Promise<string | null> {
  if (!isTauriEnv()) return null;
  return invoke<string | null>("pick_game_exe");
}

export async function updateGameConfig(gameId: string, config: GameConfig): Promise<GameEntry> {
  if (!isTauriEnv()) throw new Error("Updating config requires Tauri desktop host.");
  return invoke<GameEntry>("update_game_config", { gameId, config });
}

export async function renameGameInLibrary(gameId: string, title: string): Promise<GameEntry> {
  if (!isTauriEnv()) throw new Error("Renaming game requires Tauri desktop host.");
  return invoke<GameEntry>("rename_game_in_library", { gameId, title });
}

export async function relocateGameInLibrary(gameId: string, exePath: string): Promise<GameEntry> {
  if (!isTauriEnv()) throw new Error("Relocating game requires Tauri desktop host.");
  return invoke<GameEntry>("relocate_game_in_library", { gameId, exePath });
}

export async function removeGameFromLibrary(gameId: string): Promise<void> {
  if (!isTauriEnv()) return;
  return invoke<void>("remove_game_from_library", { gameId });
}

export async function listProcesses(): Promise<ProcessInfo[]> {
  if (!isTauriEnv()) return [];
  return invoke<ProcessInfo[]>("list_processes");
}

export async function inspectProxyStatus(gameDir: string): Promise<ProxyStatus> {
  if (!isTauriEnv()) return { deployed: false, proxyKind: null, foreignConflict: null, manifest: null };
  return invoke<ProxyStatus>("inspect_proxy_status", { gameDir });
}

export async function uninstallGameProxy(gameDir: string): Promise<boolean> {
  if (!isTauriEnv()) return false;
  return invoke<boolean>("uninstall_game_proxy", { gameDir });
}

export async function previewGlossaryFile(path: string, mode: GlossaryDisplayMode, query: string): Promise<GlossaryPreview> {
  if (!isTauriEnv()) throw new Error("Reading local files requires Tauri desktop host.");
  return invoke<GlossaryPreview>("preview_glossary_file", { path, mode, query });
}

export async function previewGlossaryText(rawJson: string, mode: GlossaryDisplayMode, query: string): Promise<GlossaryPreview> {
  if (!isTauriEnv()) {
    const parsed = JSON.parse(rawJson) as Record<string, unknown>;
    const rows: GlossaryPreviewRow[] = [];
    for (const [k, v] of Object.entries(parsed)) {
      if (k.startsWith("MTool_Meta_DO_NOT_REMOVE") || typeof v !== "string") continue;
      if (query && !k.toLowerCase().includes(query.toLowerCase()) && !v.toLowerCase().includes(query.toLowerCase())) continue;
      const formatted = mode === "original" ? k : mode === "translated" ? v : v === k ? k : `${v} / ${k}`;
      rows.push({ original: k, translated: v, formatted });
    }
    return { totalEntries: Object.keys(parsed).length, matchedEntries: rows.length, rows: rows.slice(0, 200) };
  }
  return invoke<GlossaryPreview>("preview_glossary_text", { rawJson, mode, query });
}

export async function listSessions(): Promise<SessionSummary[]> {
  if (!isTauriEnv()) return [];
  return invoke<SessionSummary[]>("list_sessions");
}

export async function disconnectSession(sessionId: string): Promise<boolean> {
  if (!isTauriEnv()) return false;
  return invoke<boolean>("disconnect_session", { sessionId });
}

export async function disconnectAllSessions(): Promise<number> {
  if (!isTauriEnv()) return 0;
  return invoke<number>("disconnect_all_sessions");
}

export async function rpcCall<T = unknown>(sessionId: string, method: string, params: Record<string, unknown>): Promise<T> {
  if (!isTauriEnv()) throw new Error("RPC calls require Tauri desktop host.");
  try {
    return await invoke<T>("rpc_call", { sessionId, method, params });
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    void appendFrontendLog("error", "rpc", `${method}: ${msg}`);
    throw err;
  }
}

export async function appendFrontendLog(level: string, source: string, message: string): Promise<void> {
  if (!isTauriEnv()) return;
  try {
    await invoke<void>("append_frontend_log", { level, source, message });
  } catch {
    // ignore logging transport failure
  }
}

export async function getLogsDir(): Promise<string> {
  if (!isTauriEnv()) return "";
  return invoke<string>("get_logs_dir");
}

export async function openLogsDir(): Promise<void> {
  if (!isTauriEnv()) return;
  return invoke<void>("open_logs_dir");
}

export async function openExternalUrl(url: string): Promise<void> {
  if (!isTauriEnv()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  await invoke<void>("open_external_url", { url });
}

export async function exportDebugLogs(): Promise<string> {
  if (!isTauriEnv()) throw new Error("Exporting debug logs requires Tauri desktop host.");
  return invoke<string>("export_debug_logs");
}

export async function startDemoSession(engineId: string): Promise<string> {
  if (!isTauriEnv()) throw new Error("Demo session requires Tauri desktop host.");
  return invoke<string>("start_demo_session", { engineId });
}

export async function startLanWebUi(): Promise<LanWebUiStatus> {
  if (!isTauriEnv()) return { running: false, url: null, pin: null, port: null };
  return invoke<LanWebUiStatus>("start_lan_webui");
}

export async function stopLanWebUi(): Promise<LanWebUiStatus> {
  if (!isTauriEnv()) return { running: false, url: null, pin: null, port: null };
  return invoke<LanWebUiStatus>("stop_lan_webui");
}

export async function getLanWebUiStatus(): Promise<LanWebUiStatus> {
  if (!isTauriEnv()) return { running: false, url: null, pin: null, port: null };
  return invoke<LanWebUiStatus>("get_lan_webui_status");
}

export async function listWolfSignatures(): Promise<WolfSignatureFile[]> {
  if (!isTauriEnv()) return [];
  return invoke<WolfSignatureFile[]>("list_wolf_signatures");
}

export interface WolfPatternHit {
  name: string;
  fileOffset: number;
  kind: string;
  resolvedOperand: number | null;
}

export interface WolfProbeReport {
  exePath: string;
  sha256: string;
  arch: string;
  peTimestampHex: string;
  packer: string;
  versionHints: string[];
  matchedSignature: string | null;
  patternHits: WolfPatternHit[];
  suggestedTemplateJson: string | null;
}

export async function probeWolfExe(exePath: string): Promise<WolfProbeReport> {
  if (!isTauriEnv()) throw new Error("WOLF probe requires Tauri desktop host.");
  return invoke<WolfProbeReport>("probe_wolf_exe", { exePath });
}

export interface LaunchLogEntry {
  timestampMs: number;
  level: string;
  message: string;
}

export interface LaunchResult {
  pid: number | null;
  pipeName: string;
  wsUrl: string;
  cdpPort: number | null;
  mode: LaunchMode;
  message: string;
}

export async function launchGame(gameId: string): Promise<LaunchResult> {
  if (!isTauriEnv()) throw new Error("Launching games requires Tauri desktop host.");
  return invoke<LaunchResult>("launch_game", { gameId });
}

export async function attachProcess(
  pid: number,
  engineId: string,
  cdpPort: number | null = null
): Promise<LaunchResult> {
  if (!isTauriEnv()) throw new Error("Attaching processes requires Tauri desktop host.");
  return invoke<LaunchResult>("attach_process", { pid, engineId, cdpPort });
}

export async function getLaunchLogs(): Promise<LaunchLogEntry[]> {
  if (!isTauriEnv()) return [];
  return invoke<LaunchLogEntry[]>("get_launch_logs");
}

export async function clearLaunchLogs(): Promise<void> {
  if (!isTauriEnv()) return;
  return invoke<void>("clear_launch_logs");
}

export async function backupGameSaves(gameId: string, gameDir: string): Promise<BackupReport> {
  if (!isTauriEnv()) throw new Error("Backup requires Tauri desktop host.");
  return invoke<BackupReport>("backup_game_saves", { gameId, gameDir });
}

export async function openGameBackupsDir(gameId: string): Promise<void> {
  if (!isTauriEnv()) return;
  return invoke<void>("open_game_backups_dir", { gameId });
}

export async function saveLockPreset(gameId: string, rules: LockRule[]): Promise<string> {
  if (!isTauriEnv()) throw new Error("Lock presets require Tauri desktop host.");
  return invoke<string>("save_lock_preset", { gameId, rules });
}

export async function loadLockPreset(gameId: string): Promise<LockRule[]> {
  if (!isTauriEnv()) return [];
  return invoke<LockRule[]>("load_lock_preset", { gameId });
}

// ---------- AI Translation & Providers ----------

export type AiProtocol = "openai-compatible" | "gemini-native" | "anthropic-native";

export interface AiProviderPreset {
  presetId: string;
  name: string;
  protocol: AiProtocol;
  defaultBaseUrl: string;
  defaultModel: string;
  requiresApiKey: boolean;
  isLocal: boolean;
  docHint: string;
}

export interface PromptPreset {
  id: string;
  name: string;
  description: string;
  systemPrompt: string;
}

export interface AiProviderPublic {
  id: string;
  name: string;
  presetId: string | null;
  protocol: AiProtocol;
  baseUrl: string;
  hasApiKey: boolean;
  apiKeyMasked: string;
  model: string;
  customHeaders: Record<string, string>;
  proxyUrl: string | null;
  temperature: number;
  maxTokens: number | null;
  timeoutSecs: number;
  batchSize: number;
  concurrency: number;
  isCustom: boolean;
}

export interface SaveAiProviderInput {
  id?: string | null;
  name: string;
  presetId?: string | null;
  protocol: AiProtocol;
  baseUrl: string;
  apiKey?: string | null;
  model: string;
  customHeaders: Record<string, string>;
  proxyUrl?: string | null;
  temperature: number;
  maxTokens?: number | null;
  timeoutSecs: number;
  batchSize: number;
  concurrency: number;
  isCustom: boolean;
}

export interface AiProviderSettingsPublic {
  activeProviderId: string | null;
  providers: AiProviderPublic[];
  defaultSourceLang: string;
  defaultTargetLang: string;
  promptPreset: string;
  customSystemPrompt: string;
  preserveCharacterNames: boolean;
  lookaheadPreset: LookaheadPreset;
  preloadSceneEnabled: boolean;
}

export interface ProviderTestResult {
  ok: boolean;
  latencyMs: number;
  sampleOutput: string | null;
  error: string | null;
}

export type TranslationStatus = "untranslated" | "machine" | "reviewed";

export interface TranslationEntry {
  original: string;
  translated: string;
  context: string;
  status: TranslationStatus;
  locked: boolean;
  warning: string | null;
  updatedAt: number;
}

export interface TranslationProjectSummary {
  projectId: string;
  title: string;
  total: number;
  translated: number;
  untranslated: number;
  reviewed: number;
  warnings: number;
  termCount: number;
  updatedAt: number;
}

export interface TranslationEntriesPage {
  summary: TranslationProjectSummary;
  sourceLang: string;
  targetLang: string;
  effectiveSourceLang?: string;
  effectiveTargetLang?: string;
  termGlossary: Record<string, string>;
  totalMatched: number;
  entries: TranslationEntry[];
}

export type ExportFormat = "manual-trans-json" | "project-json" | "csv" | "txt-lines" | "txt-bilingual";
export type ImportFormat = "auto" | ExportFormat;
export type ImportMergeMode = "fill-untranslated" | "overwrite-unlocked" | "overwrite-all";

export interface ImportReport {
  detectedFormat: string;
  totalInFile: number;
  updated: number;
  added: number;
  skippedLocked: number;
  skippedExisting: number;
}

export interface ExtractReport {
  staticFound: number;
  runtimeFound: number;
  added: number;
  totalEntries: number;
  note: string | null;
}

export type BatchScope = "untranslated-only" | "all-unlocked" | "selected";

export interface BatchJobStatus {
  projectId: string;
  running: boolean;
  total: number;
  completed: number;
  failed: number;
  skipped?: number;
  lastError: string | null;
}

export type RealtimeMode = "off" | "local-only" | "local-plus-ai";

export interface RealtimeTranslationStatus {
  sessionId: string;
  projectId: string;
  mode: RealtimeMode;
  providerId: string | null;
  providerName?: string | null;
  aiPaused?: boolean;
  needsResync?: boolean;
  dictSize: number;
  hitCount: number;
  missCount: number;
  capturedCount: number;
  aiTranslatedCount: number;
  lastError: string | null;
}

export async function listAiProviderPresets(): Promise<AiProviderPreset[]> {
  if (!isTauriEnv()) return [];
  return invoke<AiProviderPreset[]>("list_ai_provider_presets");
}

export async function listPromptPresets(): Promise<PromptPreset[]> {
  if (!isTauriEnv()) return [];
  return invoke<PromptPreset[]>("list_prompt_presets");
}

export async function getAiProviderSettings(): Promise<AiProviderSettingsPublic> {
  if (!isTauriEnv()) {
    return {
      activeProviderId: null,
      providers: [],
      defaultSourceLang: "auto",
      defaultTargetLang: "zh-CN",
      promptPreset: "rpg",
      customSystemPrompt: "",
      preserveCharacterNames: true,
      lookaheadPreset: "balanced",
      preloadSceneEnabled: false,
    };
  }
  return invoke<AiProviderSettingsPublic>("get_ai_provider_settings");
}

export async function saveAiProvider(input: SaveAiProviderInput): Promise<AiProviderSettingsPublic> {
  return invoke<AiProviderSettingsPublic>("save_ai_provider", { input });
}

export async function deleteAiProvider(id: string): Promise<AiProviderSettingsPublic> {
  return invoke<AiProviderSettingsPublic>("delete_ai_provider", { id });
}

export async function setActiveAiProvider(id: string | null): Promise<AiProviderSettingsPublic> {
  return invoke<AiProviderSettingsPublic>("set_active_ai_provider", { id });
}

export async function saveAiGlobalPrefs(
  defaultSourceLang: string,
  defaultTargetLang: string,
  promptPreset: string,
  customSystemPrompt: string,
  preserveCharacterNames?: boolean,
  lookaheadPreset?: LookaheadPreset,
  preloadSceneEnabled?: boolean
): Promise<AiProviderSettingsPublic> {
  return invoke<AiProviderSettingsPublic>("save_ai_global_prefs", {
    defaultSourceLang,
    defaultTargetLang,
    promptPreset,
    customSystemPrompt,
    preserveCharacterNames,
    lookaheadPreset,
    preloadSceneEnabled,
  });
}

export async function testAiProvider(providerId: string): Promise<ProviderTestResult> {
  return invoke<ProviderTestResult>("test_ai_provider", { providerId });
}

export async function fetchAiProviderModels(providerId: string): Promise<string[]> {
  return invoke<string[]>("fetch_ai_provider_models", { providerId });
}

export async function listTranslationProjects(): Promise<TranslationProjectSummary[]> {
  if (!isTauriEnv()) return [];
  return invoke<TranslationProjectSummary[]>("list_translation_projects");
}

export async function deleteTranslationProject(projectId: string): Promise<boolean> {
  return invoke<boolean>("delete_translation_project", { projectId });
}

export interface TranslationProjectUpdatedPayload {
  projectId: string;
  added: number;
  updated: number;
  totalEntries: number;
}

export async function queryTranslationEntries(
  projectId: string,
  title: string,
  query: string,
  statusFilter: string,
  offset: number,
  limit: number,
  sortBy: "default" | "recent" = "default"
): Promise<TranslationEntriesPage> {
  return invoke<TranslationEntriesPage>("query_translation_entries", {
    projectId,
    title,
    query,
    statusFilter,
    offset,
    limit,
    sortBy,
  });
}

export async function setTranslationProjectLangs(
  projectId: string,
  title: string,
  sourceLang: string,
  targetLang: string
): Promise<[string, string]> {
  return invoke<[string, string]>("set_translation_project_langs", {
    projectId,
    title,
    sourceLang,
    targetLang,
  });
}

export async function extractGameText(
  projectId: string,
  title: string,
  gameDir: string | null,
  engineId: string | null,
  sessionId: string | null
): Promise<ExtractReport> {
  return invoke<ExtractReport>("extract_game_text", {
    projectId,
    title,
    gameDir,
    engineId,
    sessionId,
  });
}

export interface ClearProjectEntriesReport {
  cleared: number;
  keptLocked: number;
  totalEntries: number;
}

export async function clearTranslationProjectEntries(
  projectId: string,
  title: string
): Promise<ClearProjectEntriesReport> {
  return invoke<ClearProjectEntriesReport>("clear_translation_project_entries", {
    projectId,
    title,
  });
}

export async function upsertTranslationEntry(
  projectId: string,
  title: string,
  original: string,
  translated: string,
  context: string | null = null,
  locked: boolean | null = null,
  status: TranslationStatus | null = null
): Promise<TranslationEntry> {
  return invoke<TranslationEntry>("upsert_translation_entry", {
    projectId,
    title,
    original,
    translated,
    context,
    locked,
    status,
  });
}

export async function deleteTranslationEntries(
  projectId: string,
  title: string,
  originals: string[]
): Promise<number> {
  return invoke<number>("delete_translation_entries", { projectId, title, originals });
}

export async function saveTermGlossary(
  projectId: string,
  title: string,
  termGlossary: Record<string, string>
): Promise<TranslationProjectSummary> {
  return invoke<TranslationProjectSummary>("save_term_glossary", {
    projectId,
    title,
    termGlossary,
  });
}

export async function translateSingleEntry(
  projectId: string,
  title: string,
  original: string,
  providerId: string | null = null
): Promise<TranslationEntry> {
  return invoke<TranslationEntry>("translate_single_entry", {
    projectId,
    title,
    original,
    providerId,
  });
}

export async function getProjectDictionary(
  projectId: string,
  title: string
): Promise<Record<string, string>> {
  return invoke<Record<string, string>>("get_project_dictionary", { projectId, title });
}

export async function exportTranslationFile(
  projectId: string,
  title: string,
  filePath: string,
  format: ExportFormat,
  onlyTranslated: boolean
): Promise<string> {
  return invoke<string>("export_translation_file", {
    projectId,
    title,
    filePath,
    format,
    onlyTranslated,
  });
}

export async function exportTranslationRaw(
  projectId: string,
  title: string,
  format: ExportFormat,
  onlyTranslated: boolean
): Promise<string> {
  return invoke<string>("export_translation_raw", {
    projectId,
    title,
    format,
    onlyTranslated,
  });
}

export async function importTranslationFile(
  projectId: string,
  title: string,
  filePath: string,
  format: ImportFormat,
  mergeMode: ImportMergeMode,
  addMissing: boolean
): Promise<ImportReport> {
  return invoke<ImportReport>("import_translation_file", {
    projectId,
    title,
    filePath,
    format,
    mergeMode,
    addMissing,
  });
}

export async function importTranslationRaw(
  projectId: string,
  title: string,
  rawText: string,
  format: ImportFormat,
  mergeMode: ImportMergeMode,
  addMissing: boolean
): Promise<ImportReport> {
  return invoke<ImportReport>("import_translation_raw", {
    projectId,
    title,
    rawText,
    format,
    mergeMode,
    addMissing,
  });
}

export async function pickOpenTranslationFile(): Promise<string | null> {
  if (!isTauriEnv()) return null;
  return invoke<string | null>("pick_open_translation_file");
}

export async function pickSaveTranslationFile(
  defaultName: string,
  defaultExt: string
): Promise<string | null> {
  if (!isTauriEnv()) return null;
  return invoke<string | null>("pick_save_translation_file", { defaultName, defaultExt });
}

export async function startBatchTranslation(
  projectId: string,
  title: string,
  providerId: string | null,
  scope: BatchScope,
  selectedOriginals: string[] = []
): Promise<BatchJobStatus> {
  return invoke<BatchJobStatus>("start_batch_translation", {
    projectId,
    title,
    providerId,
    scope,
    selectedOriginals,
  });
}

export async function cancelBatchTranslation(projectId: string): Promise<boolean> {
  return invoke<boolean>("cancel_batch_translation", { projectId });
}

export async function getBatchTranslationStatus(projectId: string): Promise<BatchJobStatus | null> {
  return invoke<BatchJobStatus | null>("get_batch_translation_status", { projectId });
}

export async function setSessionTranslation(
  sessionId: string,
  projectId: string,
  title: string,
  mode: RealtimeMode,
  providerId: string | null
): Promise<RealtimeTranslationStatus> {
  return invoke<RealtimeTranslationStatus>("set_session_translation", {
    sessionId,
    projectId,
    title,
    mode,
    providerId,
  });
}

export async function getSessionTranslationStatus(
  sessionId: string
): Promise<RealtimeTranslationStatus | null> {
  return invoke<RealtimeTranslationStatus | null>("get_session_translation_status", { sessionId });
}

export async function syncSessionTranslationDict(
  sessionId: string,
  projectId: string,
  title: string
): Promise<number> {
  return invoke<number>("sync_session_translation_dict", { sessionId, projectId, title });
}

export async function getFullExternalGlossary(): Promise<Record<string, string>> {
  if (!isTauriEnv()) return {};
  return invoke<Record<string, string>>("get_full_external_glossary");
}

export interface ConfigCorruptionIssue {
  kind: string;
  path: string;
  error: string;
}

export async function getConfigCorruptions(): Promise<ConfigCorruptionIssue[]> {
  if (!isTauriEnv()) return [];
  return invoke<ConfigCorruptionIssue[]>("get_config_corruptions");
}

export async function reloadCorruptedConfig(kind: string): Promise<void> {
  if (!isTauriEnv()) return;
  return invoke<void>("reload_corrupted_config", { kind });
}

export async function backupAndResetCorruptedConfig(kind: string): Promise<string> {
  if (!isTauriEnv()) return "";
  return invoke<string>("backup_and_reset_corrupted_config", { kind });
}

export async function applyGlossaryToRunningGames(): Promise<number> {
  if (!isTauriEnv()) return 0;
  return invoke<number>("apply_glossary_to_running_games");
}

// ---------- Smart Unpacker ----------

export type UnpackConflictPolicy = "overwrite" | "skip" | "rename";
export type UnpackFolderNamingMode = "same" | "unpacked" | "zh";
export type UnpackEngineKind =
  | "seven_zip"
  | "un_rar"
  | "win_rar"
  | "bsdtar"
  | "mkv_extract"
  | "builtin_zip";

export interface UnpackSettings {
  autoSavePassword: boolean;
  autoSubfolder: boolean;
  folderNamingMode: UnpackFolderNamingMode;
  conflictPolicy: UnpackConflictPolicy;
  recursiveExtract: boolean;
  maxDepth: number;
  useCustomOutputDir: boolean;
  customOutputDir: string;
  allowPackageUnpack: boolean;
  custom7zPath: string;
  customUnrarPath: string;
  customWinrarPath: string;
  customMkvextractPath: string;
}

export interface UnpackEngineInfo {
  id: string;
  name: string;
  kind: UnpackEngineKind;
  path: string;
  available: boolean;
  source: string;
  downloadUrl: string;
}

export interface UnpackXrayZone {
  role: string;
  label: string;
  start: number;
  end: number;
  pct: number;
}

export interface UnpackVolumeInfo {
  family: string;
  stem: string;
  foundCount: number;
  indices: number[];
  missingIndices: number[];
  missingMessage: string | null;
  volumePaths: string[];
  isComplete: boolean;
}

export interface UnpackArchiveEntryPreview {
  path: string;
  size: number;
  isDir: boolean;
  encrypted: boolean;
  unsafePath: boolean;
}

export interface UnpackAnalysisReport {
  path: string;
  fileName: string;
  size: number;
  kind: string;
  realArchiveKind: string;
  label: string;
  detail: string;
  isPackage: boolean;
  packageBlocked: boolean;
  extensionSpoofed: boolean;
  encryptedHint: boolean;
  payloadOffset: number;
  shellEnd: number;
  preps: string[];
  volumeInfo: UnpackVolumeInfo | null;
  zones: UnpackXrayZone[];
  preview: UnpackArchiveEntryPreview[];
  previewSkippedReason: string | null;
  mkvAttachmentCount: number;
  hasUnsafeEntries: boolean;
}

export interface UnpackPasswordEntry {
  id: string;
  password: string;
  label: string;
  category: string;
  pinned: boolean;
  order: number;
  hit_count: number;
  last_used_at: number;
}

export interface UnpackPasswordImportReport {
  added: number;
  skipped: number;
  total: number;
}

export interface UnpackHistoryEntry {
  id: string;
  timestamp: number;
  fileName: string;
  srcPath: string;
  outputDir: string;
  ok: boolean;
  layers: number;
  files: number;
  blockedEntries: number;
  elapsedSec: number;
  passwordUsed: string;
  usedPassword?: boolean;
  message: string;
  engineUsed: string;
}

export interface UnpackExtractRequest {
  paths: string[];
  outRoot?: string | null;
  subfolder: boolean;
  manualPassword: string;
  recursive: boolean;
  maxDepth: number;
  naming: UnpackFolderNamingMode;
  conflict: UnpackConflictPolicy;
  allowPackageUnpack: boolean;
  reuseExactOutDir?: boolean;
  deleteSourceOnSuccess?: boolean;
  resumeToken?: string;
}

export interface UnpackProgressEvent {
  taskId: string;
  itemIndex: number;
  itemTotal: number;
  fileName: string;
  depth: number;
  stage: string;
  engine: string;
  percent: number;
  message: string;
}

export interface DetectedGameCandidate {
  exePath: string;
  title: string;
  engineId: string;
  engineDetail: string | null;
  arch: string;
  is64Bit: boolean;
  recognized: boolean;
}

export interface SingleExtractResult {
  srcPath: string;
  sourcePaths?: string[];
  fileName: string;
  outputDir: string;
  ok: boolean;
  needsPassword: boolean;
  innerPaused: boolean;
  pendingPasswordPaths: string[];
  resumeToken?: string;
  blockedPackage: boolean;
  cancelled: boolean;
  layers: number;
  files: number;
  skippedConflicts: number;
  blockedEntries: number;
  elapsedSec: number;
  passwordUsed: string;
  engineUsed: string;
  message: string;
  logs: string[];
  detectedGames: DetectedGameCandidate[];
}

export interface BatchExtractResult {
  taskId: string;
  succeeded: number;
  failed: number;
  cancelled: boolean;
  results: SingleExtractResult[];
  warnings?: string[];
}

export async function unpackGetSettings(): Promise<UnpackSettings> {
  return invoke<UnpackSettings>("unpack_get_settings");
}

export async function unpackSaveSettings(settings: UnpackSettings): Promise<UnpackSettings> {
  return invoke<UnpackSettings>("unpack_save_settings", { settings });
}

export async function unpackListEngines(): Promise<UnpackEngineInfo[]> {
  if (!isTauriEnv()) return [];
  return invoke<UnpackEngineInfo[]>("unpack_list_engines");
}

export async function unpackAnalyzePaths(paths: string[]): Promise<UnpackAnalysisReport[]> {
  if (!isTauriEnv()) return [];
  return invoke<UnpackAnalysisReport[]>("unpack_analyze_paths", { paths });
}

export async function unpackListPasswords(): Promise<UnpackPasswordEntry[]> {
  if (!isTauriEnv()) return [];
  return invoke<UnpackPasswordEntry[]>("unpack_list_passwords");
}

export async function unpackUpsertPassword(
  id: string | null,
  password: string,
  label: string,
  category: string,
  pinned: boolean
): Promise<UnpackPasswordEntry> {
  return invoke<UnpackPasswordEntry>("unpack_upsert_password", {
    id,
    password,
    label,
    category,
    pinned,
  });
}

export async function unpackDeletePassword(id: string): Promise<boolean> {
  return invoke<boolean>("unpack_delete_password", { id });
}

export async function unpackTogglePinPassword(id: string): Promise<UnpackPasswordEntry | null> {
  return invoke<UnpackPasswordEntry | null>("unpack_toggle_pin_password", { id });
}

export async function unpackImportPasswordsFile(
  filePath: string
): Promise<UnpackPasswordImportReport> {
  return invoke<UnpackPasswordImportReport>("unpack_import_passwords_file", { filePath });
}

export async function unpackExportPasswordsFile(
  filePath: string,
  format: "json" | "txt"
): Promise<void> {
  return invoke<void>("unpack_export_passwords_file", { filePath, format });
}

export async function unpackListHistory(): Promise<UnpackHistoryEntry[]> {
  if (!isTauriEnv()) return [];
  return invoke<UnpackHistoryEntry[]>("unpack_list_history");
}

export async function unpackClearHistory(): Promise<void> {
  return invoke<void>("unpack_clear_history");
}

export async function unpackStart(request: UnpackExtractRequest): Promise<string> {
  return invoke<string>("unpack_start", { request });
}

export async function unpackCancel(): Promise<boolean> {
  return invoke<boolean>("unpack_cancel");
}

export async function unpackIsRunning(): Promise<boolean> {
  if (!isTauriEnv()) return false;
  return invoke<boolean>("unpack_is_running");
}

export async function unpackScanGames(dirPath: string): Promise<DetectedGameCandidate[]> {
  if (!isTauriEnv()) return [];
  return invoke<DetectedGameCandidate[]>("unpack_scan_games", { dirPath });
}

export async function unpackOpenDir(path: string): Promise<void> {
  return invoke<void>("unpack_open_dir", { path });
}

export async function pickUnpackFiles(): Promise<string[]> {
  if (!isTauriEnv()) return [];
  return invoke<string[]>("pick_unpack_files");
}

export async function pickUnpackFolder(title?: string): Promise<string | null> {
  if (!isTauriEnv()) return null;
  return invoke<string | null>("pick_unpack_folder", { title: title ?? null });
}

export async function pickToolExe(title?: string): Promise<string | null> {
  if (!isTauriEnv()) return null;
  return invoke<string | null>("pick_tool_exe", { title: title ?? null });
}

export async function pickOpenPasswordDict(): Promise<string | null> {
  if (!isTauriEnv()) return null;
  return invoke<string | null>("pick_open_password_dict");
}

export async function pickSavePasswordDict(
  defaultName: string,
  defaultExt: "json" | "txt"
): Promise<string | null> {
  if (!isTauriEnv()) return null;
  return invoke<string | null>("pick_save_password_dict", { defaultName, defaultExt });
}

export interface UpdateSettings {
  autoCheckOnStartup: boolean;
  proxyUrl: string;
  mirrorPrefix: string;
  allowOnlineCovers: boolean;
}

export interface UpdateCheckResult {
  currentVersion: string;
  latestVersion: string;
  hasUpdate: boolean;
  releaseName: string;
  releaseNotes: string;
  publishedAt: string;
  htmlUrl: string;
  assetName: string;
  assetSize: number;
  downloadUrl: string;
  expectedSha256: string | null;
  canAutoUpdate: boolean;
  autoUpdateBlockReason: string | null;
}

export interface UpdateProgressEvent {
  stage: "downloading" | "verifying" | "extracting" | "ready" | string;
  downloadedBytes: number;
  totalBytes: number | null;
  percent: number;
  message: string;
}

export interface StagedUpdateInfo {
  version: string;
  stageDir: string;
  payloadDir: string;
  sha256: string;
  fileCount: number;
}

export interface LastUpdateError {
  timestamp: string;
  version: string;
  error: string;
}

export async function getUpdateSettings(): Promise<UpdateSettings> {
  if (!isTauriEnv()) {
    return { autoCheckOnStartup: true, proxyUrl: "", mirrorPrefix: "", allowOnlineCovers: true };
  }
  return invoke<UpdateSettings>("get_update_settings");
}

export async function saveUpdateSettings(settings: UpdateSettings): Promise<UpdateSettings> {
  return invoke<UpdateSettings>("save_update_settings", { settings });
}

export async function getLastUpdateError(): Promise<LastUpdateError | null> {
  if (!isTauriEnv()) return null;
  return invoke<LastUpdateError | null>("get_last_update_error");
}

export async function clearLastUpdateError(): Promise<void> {
  if (!isTauriEnv()) return;
  return invoke<void>("clear_last_update_error");
}

export async function confirmUpdateStartup(): Promise<boolean> {
  if (!isTauriEnv()) return false;
  return invoke<boolean>("confirm_update_startup");
}

export async function checkForUpdates(): Promise<UpdateCheckResult> {
  return invoke<UpdateCheckResult>("check_for_updates");
}

export async function downloadAndStageUpdate(
  check: UpdateCheckResult
): Promise<StagedUpdateInfo> {
  return invoke<StagedUpdateInfo>("download_and_stage_update", { check });
}

export async function cancelUpdateDownload(): Promise<boolean> {
  return invoke<boolean>("cancel_update_download");
}

export async function applyStagedUpdateAndRestart(): Promise<void> {
  return invoke<void>("apply_staged_update_and_restart");
}

export async function getGameCoverDataUrl(gameId: string): Promise<string | null> {
  if (!isTauriEnv()) return null;
  return invoke<string | null>("get_game_cover_data_url", { gameId });
}

export async function autoFetchGameCover(
  gameId: string,
  force = false
): Promise<CoverApplyResult> {
  return invoke<CoverApplyResult>("auto_fetch_game_cover", { gameId, force });
}

export async function searchGameCoverCandidates(
  gameId: string,
  query: string
): Promise<CoverCandidate[]> {
  if (!isTauriEnv()) return [];
  return invoke<CoverCandidate[]>("search_game_cover_candidates", { gameId, query });
}

export async function applyGameCoverCandidate(payload: {
  gameId: string;
  source: string;
  imageUrl?: string | null;
  localPath?: string | null;
  officialTitle?: string | null;
  applyTitle?: boolean;
}): Promise<CoverApplyResult> {
  return invoke<CoverApplyResult>("apply_game_cover_candidate", {
    gameId: payload.gameId,
    source: payload.source,
    imageUrl: payload.imageUrl ?? null,
    localPath: payload.localPath ?? null,
    officialTitle: payload.officialTitle ?? null,
    applyTitle: Boolean(payload.applyTitle),
  });
}

export async function uploadGameCoverFile(
  gameId: string,
  filePath: string
): Promise<CoverApplyResult> {
  return invoke<CoverApplyResult>("upload_game_cover_file", { gameId, filePath });
}

export async function clearGameCover(gameId: string): Promise<void> {
  return invoke<void>("clear_game_cover", { gameId });
}

export async function pickCoverImageFile(): Promise<string | null> {
  if (!isTauriEnv()) return null;
  return invoke<string | null>("pick_cover_image_file");
}
