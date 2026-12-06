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

export interface SelftestReport {
  ok: boolean;
  pipeName: string;
  bootConfigVerified: boolean;
  engineId: string;
  capabilities: string[];
  rttMs: number;
}

export type LaunchMode = "oep" | "proxy" | "pid" | "wait_external";
export type GlossaryDisplayMode = "original" | "translated" | "bilingual";
export type LocaleMode = "auto" | "force_ja" | "off";

export interface DetectionWarning {
  code: string;
  severity: "info" | "warn" | "error";
  message: string;
}

export interface GameConfig {
  launchMode: LaunchMode;
  engineOverride: string | null;
  glossaryPath: string | null;
  glossaryMode: GlossaryDisplayMode;
  extraArgs: string[];
  wolfRuntimeVersion: string | null;
  localeMode?: LocaleMode;
  localeEmulatorPath?: string | null;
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

export interface SessionSummary {
  sessionId: string;
  transport: string;
  ready: SessionReadyParams | null;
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

export interface WolfRuntimeCatalogItem {
  version: string;
  exeName: string;
  notes: string;
}

export interface WolfRuntimeManifest {
  version: string;
  importedAtUnix: number;
  exeName: string;
  files: Record<string, string>;
}

export interface WolfRuntimeOverview {
  officialUrl: string;
  catalog: WolfRuntimeCatalogItem[];
  imported: WolfRuntimeManifest[];
  runtimesDir: string;
}

export interface WolfSignatureFile {
  schemaVersion: number;
  engine: string;
  targetVersion: string;
  peTimestamp?: string;
}

function isTauriEnv(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function getAppInfo(): Promise<AppInfo> {
  if (!isTauriEnv()) {
    return { name: "Gemikami Atelier", version: "0.2.0-preview", license: "GPL-3.0-only", arch: "browser" };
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

export async function runIpcSelftest(): Promise<SelftestReport> {
  if (!isTauriEnv()) throw new Error("Named Pipe IPC selftest requires Tauri desktop host.");
  return invoke<SelftestReport>("run_ipc_selftest");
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

export async function listWolfRuntimes(): Promise<WolfRuntimeOverview> {
  if (!isTauriEnv()) {
    return {
      officialUrl: "https://www.silversecond.com/WolfRPGEditor/",
      catalog: [],
      imported: [],
      runtimesDir: "",
    };
  }
  return invoke<WolfRuntimeOverview>("list_wolf_runtimes");
}

export async function importWolfRuntime(version: string, sourcePath: string): Promise<WolfRuntimeManifest> {
  return invoke<WolfRuntimeManifest>("import_wolf_runtime", { version, sourcePath });
}

export async function removeWolfRuntime(version: string): Promise<boolean> {
  return invoke<boolean>("remove_wolf_runtime", { version });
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
