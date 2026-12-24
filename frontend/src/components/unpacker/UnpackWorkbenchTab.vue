<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { listen } from "@tauri-apps/api/event";
import {
  FileArchive,
  FolderOpen,
  Upload,
  Play,
  Square,
  Trash2,
  Eye,
  EyeOff,
  Lock,
  ShieldAlert,
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Gamepad2,
  FolderOutput,
  RefreshCw,
} from "lucide-vue-next";
import { useAppStore } from "../../stores/app";
import {
  pickUnpackFiles,
  pickUnpackFolder,
  unpackAnalyzePaths,
  unpackCancel,
  unpackIsRunning,
  unpackOpenDir,
  unpackStart,
  type BatchExtractResult,
  type UnpackAnalysisReport,
  type UnpackConflictPolicy,
  type UnpackFolderNamingMode,
  type UnpackProgressEvent,
  type UnpackSettings,
} from "../../api/tauri";

const props = defineProps<{
  settings: UnpackSettings;
}>();

const emit = defineEmits<{
  (e: "save-settings", next: UnpackSettings): void;
}>();

const { t } = useI18n();
const store = useAppStore();

const queuePaths = ref<string[]>([]);
const analyses = ref<UnpackAnalysisReport[]>([]);
const analyzing = ref(false);
const running = ref(false);
const errorMsg = ref("");

const manualPassword = ref("");
const showPassword = ref(false);
const conflictPolicy = ref<UnpackConflictPolicy>(props.settings.conflictPolicy);
const namingMode = ref<UnpackFolderNamingMode>(props.settings.folderNamingMode);
const recursive = ref(props.settings.recursiveExtract);
const maxDepth = ref(props.settings.maxDepth);
const useCustomOut = ref(props.settings.useCustomOutputDir);
const customOutDir = ref(props.settings.customOutputDir);
const autoSubfolder = ref(props.settings.autoSubfolder);
const allowPackage = ref(props.settings.allowPackageUnpack);

watch(
  () => props.settings,
  (s) => {
    conflictPolicy.value = s.conflictPolicy;
    namingMode.value = s.folderNamingMode;
    recursive.value = s.recursiveExtract;
    maxDepth.value = s.maxDepth;
    useCustomOut.value = s.useCustomOutputDir;
    customOutDir.value = s.customOutputDir;
    autoSubfolder.value = s.autoSubfolder;
    allowPackage.value = s.allowPackageUnpack;
  },
  { deep: true }
);

const progress = ref<UnpackProgressEvent | null>(null);
const lastBatch = ref<BatchExtractResult | null>(null);
const expandedPreviews = ref<Record<string, boolean>>({});
const expandedLogs = ref<Record<string, boolean>>({});
const addedExePaths = ref<Record<string, boolean>>({});
const resumePasswords = ref<Record<string, string>>({});

type ResumeMergeState =
  | {
      mode: "resume-card";
      srcPath: string;
      pendingPathKeys: string[];
      fileName: string;
      outputDir: string;
    }
  | {
      mode: "retry-depth1";
      targetSrcPaths: string[];
    };

const normalizePathKey = (p: string) => p.replace(/\\/g, "/").toLowerCase();

let activeResumeMerge: ResumeMergeState | null = null;

let unlistenDrag: (() => void) | null = null;
let unlistenProgress: (() => void) | null = null;
let unlistenFinished: (() => void) | null = null;

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(2)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

function formatHex(n: number): string {
  return `0x${n.toString(16).toUpperCase()}`;
}

function zoneBarClass(role: string): string {
  if (role === "shell") return "bg-amber-500/80";
  if (role === "payload") return "bg-indigo-500";
  if (role === "tail") return "bg-emerald-500/80";
  return "bg-slate-600";
}

function persistPrefs() {
  emit("save-settings", {
    ...props.settings,
    conflictPolicy: conflictPolicy.value,
    folderNamingMode: namingMode.value,
    recursiveExtract: recursive.value,
    maxDepth: Math.max(1, Math.min(10, Number(maxDepth.value) || 5)),
    useCustomOutputDir: useCustomOut.value,
    customOutputDir: customOutDir.value,
    autoSubfolder: autoSubfolder.value,
    allowPackageUnpack: allowPackage.value,
  });
}

async function analyzeQueue(paths: string[]) {
  if (paths.length === 0) {
    analyses.value = [];
    return;
  }
  analyzing.value = true;
  errorMsg.value = "";
  try {
    const res = await unpackAnalyzePaths(paths);
    analyses.value = res;
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    analyzing.value = false;
  }
}

async function addPaths(incoming: string[]) {
  if (incoming.length === 0) return;
  const seen = new Set(queuePaths.value.map((p) => p.toLowerCase()));
  for (const p of incoming) {
    const key = p.toLowerCase();
    if (!seen.has(key)) {
      seen.add(key);
      queuePaths.value.push(p);
    }
  }
  await analyzeQueue(queuePaths.value);
}

async function handlePickFiles() {
  const files = await pickUnpackFiles();
  if (files.length > 0) {
    await addPaths(files);
  }
}

async function handlePickFolder() {
  const folder = await pickUnpackFolder(t("unpacker.workbench.pickFolderTitle"));
  if (folder) {
    await addPaths([folder]);
  }
}

async function handlePickOutputDir() {
  const dir = await pickUnpackFolder(t("unpacker.workbench.pickOutDirTitle"));
  if (dir) {
    customOutDir.value = dir;
    useCustomOut.value = true;
    persistPrefs();
  }
}

function removeFromQueue(path: string) {
  analyses.value = analyses.value.filter((a) => a.path !== path);
  queuePaths.value = analyses.value.map((a) => a.path);
}

function clearQueue() {
  queuePaths.value = [];
  analyses.value = [];
  lastBatch.value = null;
  errorMsg.value = "";
}

const hasNeedsPassword = computed(() =>
  Boolean(lastBatch.value?.results.some((r) => r.needsPassword))
);

async function startExtract(overridePaths?: string[], preserveMerge = false) {
  const targets = overridePaths ?? analyses.value.map((a) => a.path);
  if (targets.length === 0 || running.value) return;
  persistPrefs();
  errorMsg.value = "";
  progress.value = null;
  if (!preserveMerge) {
    activeResumeMerge = null;
    lastBatch.value = null;
  }
  running.value = true;
  try {
    await unpackStart({
      paths: targets,
      outRoot: useCustomOut.value && customOutDir.value.trim() ? customOutDir.value.trim() : null,
      subfolder: useCustomOut.value ? autoSubfolder.value : false,
      manualPassword: manualPassword.value,
      recursive: recursive.value,
      maxDepth: Math.max(1, Math.min(10, Number(maxDepth.value) || 5)),
      naming: namingMode.value,
      conflict: conflictPolicy.value,
      allowPackageUnpack: allowPackage.value,
    });
  } catch (err) {
    activeResumeMerge = null;
    running.value = false;
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function resumeResultWithPassword(r: BatchExtractResult["results"][number], pwOverride?: string) {
  if (running.value) return;
  const pw = (pwOverride ?? resumePasswords.value[r.srcPath] ?? manualPassword.value).trim();
  if (!pw) return;
  persistPrefs();
  errorMsg.value = "";
  progress.value = null;
  activeResumeMerge = {
    mode: "resume-card",
    srcPath: r.srcPath,
    pendingPathKeys: r.pendingPasswordPaths.map(normalizePathKey),
    fileName: r.fileName,
    outputDir: r.outputDir,
  };
  running.value = true;
  try {
    if (r.innerPaused && r.pendingPasswordPaths.length > 0) {
      await unpackStart({
        paths: r.pendingPasswordPaths,
        outRoot: r.outputDir,
        subfolder: false,
        manualPassword: pw,
        recursive: recursive.value,
        maxDepth: Math.max(1, Math.min(10, Number(maxDepth.value) || 5)),
        naming: namingMode.value,
        conflict: conflictPolicy.value,
        allowPackageUnpack: allowPackage.value,
        reuseExactOutDir: true,
        deleteSourceOnSuccess: true,
        resumeToken: r.resumeToken,
      });
    } else {
      await unpackStart({
        paths: [r.srcPath],
        outRoot: useCustomOut.value && customOutDir.value.trim() ? customOutDir.value.trim() : null,
        subfolder: useCustomOut.value ? autoSubfolder.value : false,
        manualPassword: pw,
        recursive: recursive.value,
        maxDepth: Math.max(1, Math.min(10, Number(maxDepth.value) || 5)),
        naming: namingMode.value,
        conflict: conflictPolicy.value,
        allowPackageUnpack: allowPackage.value,
      });
    }
  } catch (err) {
    activeResumeMerge = null;
    running.value = false;
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function retryFailedWithPassword() {
  if (!lastBatch.value || running.value) return;
  const pausedCards = lastBatch.value.results.filter(
    (r) => r.needsPassword && r.innerPaused && r.pendingPasswordPaths.length > 0
  );
  const depth1Failures = lastBatch.value.results.filter(
    (r) => r.needsPassword && !r.innerPaused
  );
  if (pausedCards.length > 0) {
    await resumeResultWithPassword(pausedCards[0], manualPassword.value);
    return;
  }
  if (depth1Failures.length > 0) {
    const retryPaths = depth1Failures.map((r) => r.srcPath);
    activeResumeMerge = {
      mode: "retry-depth1",
      targetSrcPaths: retryPaths,
    };
    await startExtract(retryPaths, true);
  }
}

function handleUnpackFinished(payload: BatchExtractResult) {
  const merge = activeResumeMerge;
  activeResumeMerge = null;
  if (merge && lastBatch.value) {
    const nextResults = lastBatch.value.results.map((item) => ({ ...item }));
    if (merge.mode === "resume-card") {
      const idx = nextResults.findIndex((item) => item.srcPath === merge.srcPath);
      if (idx >= 0) {
        const prev = nextResults[idx];
        const incoming = payload.results ?? [];
        if (incoming.length === 0) {
          nextResults[idx] = {
            ...prev,
            cancelled: payload.cancelled,
          };
        } else {
          const resolvedKeys = new Set<string>();
          for (const res of incoming) {
            const srcKey = normalizePathKey(res.srcPath);
            if (res.ok && !res.innerPaused && !res.cancelled) {
              resolvedKeys.add(srcKey);
            } else if (
              res.needsPassword &&
              res.innerPaused &&
              !res.cancelled &&
              res.pendingPasswordPaths.length > 0 &&
              !res.pendingPasswordPaths.some((p) => normalizePathKey(p) === srcKey)
            ) {
              // This pending archive finished extracting and re-paused on deeper child archive(s).
              resolvedKeys.add(srcKey);
            }
          }
          const pendingSeen = new Set<string>();
          const stillPending: string[] = [];
          const pushPending = (p: string) => {
            const key = normalizePathKey(p);
            if (!pendingSeen.has(key)) {
              pendingSeen.add(key);
              stillPending.push(p);
            }
          };
          for (const p of prev.pendingPasswordPaths) {
            if (!resolvedKeys.has(normalizePathKey(p))) {
              pushPending(p);
            }
          }
          for (const res of incoming) {
            if (res.needsPassword && res.innerPaused) {
              for (const p of res.pendingPasswordPaths) {
                pushPending(p);
              }
            }
          }
          const incomingGames = incoming.flatMap((x) => x.detectedGames ?? []);
          const seenGames = new Set<string>();
          const mergedGames = [...(prev.detectedGames ?? []), ...incomingGames].filter((g) => {
            const gk = g.exePath.toLowerCase();
            if (seenGames.has(gk)) return false;
            seenGames.add(gk);
            return true;
          });
          const anyCancelled = incoming.some((x) => x.cancelled);
          const anyNeedsPw = stillPending.length > 0 || incoming.some((x) => x.needsPassword);
          const allOk =
            incoming.every((x) => x.ok) && stillPending.length === 0 && !anyCancelled;
          const nextInnerPaused =
            stillPending.length > 0 &&
            (prev.innerPaused || incoming.some((x) => x.innerPaused));
          const nextResumeToken =
            incoming.find((x) => x.resumeToken)?.resumeToken ??
            (stillPending.length > 0 ? prev.resumeToken : undefined);
          nextResults[idx] = {
            ...prev,
            srcPath: merge.srcPath,
            fileName: merge.fileName,
            outputDir: merge.outputDir || prev.outputDir,
            ok: allOk,
            cancelled: anyCancelled,
            needsPassword: anyNeedsPw,
            innerPaused: nextInnerPaused,
            pendingPasswordPaths: stillPending,
            resumeToken: nextResumeToken,
            blockedPackage: incoming.some((x) => x.blockedPackage),
            layers: prev.layers + incoming.reduce((acc, x) => acc + x.layers, 0),
            files: prev.files + incoming.reduce((acc, x) => acc + x.files, 0),
            skippedConflicts:
              prev.skippedConflicts + incoming.reduce((acc, x) => acc + x.skippedConflicts, 0),
            blockedEntries:
              prev.blockedEntries + incoming.reduce((acc, x) => acc + x.blockedEntries, 0),
            elapsedSec: Number(
              (prev.elapsedSec + incoming.reduce((acc, x) => acc + x.elapsedSec, 0)).toFixed(2)
            ),
            passwordUsed: incoming.find((x) => x.passwordUsed)?.passwordUsed || prev.passwordUsed,
            engineUsed: incoming.find((x) => x.engineUsed)?.engineUsed || prev.engineUsed,
            message: incoming[incoming.length - 1]?.message || prev.message,
            logs: [...(prev.logs ?? []), ...incoming.flatMap((x) => x.logs ?? [])],
            detectedGames: mergedGames,
          };
        }
      }
    } else if (merge.mode === "retry-depth1") {
      const targetSet = new Set(merge.targetSrcPaths.map(normalizePathKey));
      const incomingByKey = new Map<string, BatchExtractResult["results"][number]>();
      for (const res of payload.results ?? []) {
        incomingByKey.set(normalizePathKey(res.srcPath), res);
      }
      for (let i = 0; i < nextResults.length; i++) {
        const key = normalizePathKey(nextResults[i].srcPath);
        if (targetSet.has(key) && incomingByKey.has(key)) {
          nextResults[i] = incomingByKey.get(key)!;
        }
      }
    }
    const succeeded = nextResults.filter((r) => r.ok).length;
    const failed = nextResults.length - succeeded;
    const cancelled = Boolean(payload.cancelled || nextResults.some((r) => r.cancelled));
    const warnings = [
      ...(lastBatch.value.warnings ?? []),
      ...(payload.warnings ?? []),
    ];
    lastBatch.value = {
      taskId: payload.taskId || lastBatch.value.taskId,
      succeeded,
      failed,
      cancelled,
      results: nextResults,
      warnings: warnings.length > 0 ? warnings : undefined,
    };
  } else {
    lastBatch.value = payload;
  }
  if (payload.warnings && payload.warnings.length > 0) {
    errorMsg.value = payload.warnings.join("；");
  }
  running.value = false;
  progress.value = null;
}

async function handleCancel() {
  await unpackCancel();
}

async function handleAddGame(exePath: string) {
  errorMsg.value = "";
  const added = await store.addGame(exePath);
  if (added) {
    addedExePaths.value[exePath] = true;
  } else {
    errorMsg.value = store.libraryError || "添加到游戏库失败";
  }
}

onMounted(async () => {
  running.value = await unpackIsRunning();
  if ("__TAURI_INTERNALS__" in window) {
    unlistenDrag = await getCurrentWebview().onDragDropEvent((event) => {
      if (event.payload.type === "drop" && event.payload.paths.length > 0) {
        void addPaths(event.payload.paths);
      }
    });
    unlistenProgress = await listen<UnpackProgressEvent>("unpack:progress", (event) => {
      progress.value = event.payload;
    });
    unlistenFinished = await listen<BatchExtractResult>("unpack:finished", (event) => {
      handleUnpackFinished(event.payload);
    });
  }
});

onUnmounted(() => {
  unlistenDrag?.();
  unlistenProgress?.();
  unlistenFinished?.();
});
</script>

<template>
  <div class="space-y-5">
    <!-- Drop Zone -->
    <div class="flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-slate-700 bg-slate-900/40 p-6 text-center">
      <div class="flex flex-wrap items-center justify-center gap-2.5">
        <button
          type="button"
          :disabled="running"
          class="inline-flex items-center gap-2 rounded-lg bg-indigo-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-indigo-500 disabled:opacity-50"
          @click="handlePickFiles"
        >
          <FileArchive class="h-4 w-4" />
          {{ t("unpacker.workbench.pickFiles") }}
        </button>
        <button
          type="button"
          :disabled="running"
          class="inline-flex items-center gap-2 rounded-lg border border-slate-700 bg-slate-900 px-4 py-2 text-sm font-medium text-slate-200 hover:bg-slate-800 disabled:opacity-50"
          @click="handlePickFolder"
        >
          <FolderOpen class="h-4 w-4" />
          {{ t("unpacker.workbench.pickFolder") }}
        </button>
        <button
          v-if="queuePaths.length > 0"
          type="button"
          :disabled="running"
          class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-2 text-xs text-slate-300 hover:bg-slate-800 disabled:opacity-50"
          @click="clearQueue"
        >
          <Trash2 class="h-3.5 w-3.5" />
          {{ t("unpacker.workbench.clearQueue") }}
        </button>
      </div>
      <div class="flex items-center gap-2 text-xs text-slate-400">
        <Upload class="h-3.5 w-3.5 text-indigo-400" />
        <span>{{ t("unpacker.workbench.dropHint") }}</span>
      </div>
      <p v-if="analyzing" class="text-xs text-indigo-300">{{ t("unpacker.workbench.analyzing") }}</p>
      <p v-if="errorMsg" class="font-mono text-xs text-rose-400">{{ errorMsg }}</p>
    </div>

    <!-- Options Bar -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/50 p-4 space-y-3">
      <div class="grid grid-cols-1 gap-3 md:grid-cols-4">
        <!-- Manual Password -->
        <label class="space-y-1 text-xs">
          <span class="text-slate-400">{{ t("unpacker.workbench.manualPassword") }}</span>
          <div class="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-950/70 px-2.5 py-1.5">
            <input
              v-model="manualPassword"
              :type="showPassword ? 'text' : 'password'"
              :placeholder="t('unpacker.workbench.manualPasswordPlaceholder')"
              class="w-full bg-transparent text-xs text-slate-100 outline-none placeholder:text-slate-500"
            />
            <button
              type="button"
              class="text-slate-400 hover:text-slate-200"
              @click="showPassword = !showPassword"
            >
              <EyeOff v-if="showPassword" class="h-3.5 w-3.5" />
              <Eye v-else class="h-3.5 w-3.5" />
            </button>
          </div>
        </label>

        <!-- Conflict Policy -->
        <label class="space-y-1 text-xs">
          <span class="text-slate-400">{{ t("unpacker.workbench.conflictPolicy") }}</span>
          <select
            v-model="conflictPolicy"
            class="w-full rounded-lg border border-slate-700 bg-slate-950/70 px-2.5 py-1.5 text-xs text-slate-100 outline-none"
            @change="persistPrefs"
          >
            <option value="overwrite">{{ t("unpacker.workbench.conflictOverwrite") }}</option>
            <option value="skip">{{ t("unpacker.workbench.conflictSkip") }}</option>
            <option value="rename">{{ t("unpacker.workbench.conflictRename") }}</option>
          </select>
        </label>

        <!-- Folder Naming -->
        <label class="space-y-1 text-xs">
          <span class="text-slate-400">{{ t("unpacker.workbench.namingMode") }}</span>
          <select
            v-model="namingMode"
            class="w-full rounded-lg border border-slate-700 bg-slate-950/70 px-2.5 py-1.5 text-xs text-slate-100 outline-none"
            @change="persistPrefs"
          >
            <option value="same">{{ t("unpacker.workbench.namingSame") }}</option>
            <option value="unpacked">{{ t("unpacker.workbench.namingUnpacked") }}</option>
            <option value="zh">{{ t("unpacker.workbench.namingZh") }}</option>
          </select>
        </label>

        <!-- Max Depth -->
        <label class="space-y-1 text-xs">
          <span class="text-slate-400">{{ t("unpacker.workbench.maxDepth") }}</span>
          <input
            v-model.number="maxDepth"
            type="number"
            min="1"
            max="10"
            class="w-full rounded-lg border border-slate-700 bg-slate-950/70 px-2.5 py-1.5 text-xs text-slate-100 outline-none"
            @change="persistPrefs"
          />
        </label>
      </div>

      <div class="flex flex-wrap items-center justify-between gap-3 pt-1">
        <div class="flex flex-wrap items-center gap-4 text-xs text-slate-300">
          <label class="inline-flex cursor-pointer items-center gap-1.5">
            <input v-model="recursive" type="checkbox" class="accent-indigo-500" @change="persistPrefs" />
            {{ t("unpacker.workbench.recursive") }}
          </label>
          <label class="inline-flex cursor-pointer items-center gap-1.5">
            <input
              v-model="allowPackage"
              type="checkbox"
              class="accent-amber-500"
              @change="
                () => {
                  persistPrefs();
                  if (queuePaths.length > 0) void analyzeQueue(queuePaths);
                }
              "
            />
            {{ t("unpacker.workbench.allowPackage") }}
          </label>
          <label class="inline-flex cursor-pointer items-center gap-1.5">
            <input v-model="useCustomOut" type="checkbox" class="accent-indigo-500" @change="persistPrefs" />
            {{ t("unpacker.workbench.customOutput") }}
          </label>
          <template v-if="useCustomOut">
            <div class="flex items-center gap-1.5">
              <input
                v-model="customOutDir"
                type="text"
                :placeholder="t('unpacker.workbench.customOutputPlaceholder')"
                class="w-56 rounded-lg border border-slate-700 bg-slate-950/70 px-2 py-1 text-xs text-slate-100 outline-none"
                @change="persistPrefs"
              />
              <button
                type="button"
                class="rounded-lg border border-slate-700 px-2 py-1 text-xs hover:bg-slate-800"
                @click="handlePickOutputDir"
              >
                <FolderOutput class="h-3.5 w-3.5" />
              </button>
              <label class="inline-flex cursor-pointer items-center gap-1 text-[11px] text-slate-400">
                <input v-model="autoSubfolder" type="checkbox" class="accent-indigo-500" @change="persistPrefs" />
                {{ t("unpacker.workbench.autoSubfolder") }}
              </label>
            </div>
          </template>
        </div>

        <div class="flex items-center gap-2">
          <button
            v-if="running"
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-4 py-2 text-xs font-medium text-white hover:bg-rose-500"
            @click="handleCancel"
          >
            <Square class="h-3.5 w-3.5" />
            {{ t("unpacker.workbench.cancel") }}
          </button>
          <button
            v-else
            type="button"
            :disabled="analyses.length === 0"
            class="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-4 py-2 text-xs font-medium text-white shadow-sm hover:bg-emerald-500 disabled:opacity-50"
            @click="() => startExtract()"
          >
            <Play class="h-3.5 w-3.5" />
            {{ t("unpacker.workbench.start") }}
          </button>
        </div>
      </div>
    </div>

    <!-- Live Progress -->
    <div
      v-if="running && progress"
      class="rounded-xl border border-indigo-500/40 bg-indigo-950/30 p-4 space-y-2"
    >
      <div class="flex flex-wrap items-center justify-between gap-2 text-xs">
        <div class="flex items-center gap-2 font-medium text-indigo-200">
          <RefreshCw class="h-3.5 w-3.5 animate-spin text-indigo-400" />
          <span>[{{ progress.itemIndex }}/{{ progress.itemTotal }}] {{ progress.fileName }}</span>
          <span class="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
            L{{ progress.depth }} · {{ progress.engine }}
          </span>
        </div>
        <span class="font-mono text-indigo-300">{{ progress.percent }}%</span>
      </div>
      <div class="h-2 w-full overflow-hidden rounded-full bg-slate-800">
        <div
          class="h-full rounded-full bg-indigo-500 transition-all duration-150"
          :style="{ width: `${Math.max(4, progress.percent)}%` }"
        />
      </div>
      <p class="text-[11px] text-slate-300">{{ progress.message }}</p>
    </div>

    <!-- Retry Manual Password Banner -->
    <div
      v-if="hasNeedsPassword && !running"
      class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/40 bg-amber-950/30 px-4 py-3 text-xs"
    >
      <div class="flex items-center gap-2 text-amber-200">
        <Lock class="h-4 w-4 shrink-0 text-amber-400" />
        <span>{{ t("unpacker.workbench.passwordMissBanner") }}</span>
      </div>
      <div class="flex items-center gap-2">
        <input
          v-model="manualPassword"
          type="text"
          :placeholder="t('unpacker.workbench.manualPasswordPlaceholder')"
          class="w-44 rounded-lg border border-amber-500/40 bg-slate-950/70 px-2.5 py-1 text-xs text-slate-100 outline-none"
        />
        <button
          type="button"
          :disabled="!manualPassword"
          class="rounded-lg bg-amber-600 px-3 py-1 font-medium text-white hover:bg-amber-500 disabled:opacity-50"
          @click="retryFailedWithPassword"
        >
          {{ t("unpacker.workbench.retryWithPassword") }}
        </button>
      </div>
    </div>

    <!-- X-Ray Analysis Cards -->
    <div v-if="analyses.length > 0" class="space-y-3">
      <h2 class="text-xs font-semibold uppercase tracking-wider text-slate-400">
        {{ t("unpacker.workbench.xrayTitle") }} ({{ analyses.length }})
      </h2>

      <div
        v-for="item in analyses"
        :key="item.path"
        class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3"
      >
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2">
              <span class="truncate text-sm font-semibold text-white">{{ item.fileName }}</span>
              <span class="rounded bg-indigo-500/20 px-2 py-0.5 text-[11px] font-medium text-indigo-300">
                {{ item.label }}
              </span>
              <span
                v-if="item.encryptedHint"
                class="inline-flex items-center gap-1 rounded bg-amber-500/20 px-2 py-0.5 text-[11px] text-amber-300"
              >
                <Lock class="h-3 w-3" /> {{ t("unpacker.workbench.badgeEncrypted") }}
              </span>
              <span
                v-if="item.extensionSpoofed"
                class="rounded bg-violet-500/20 px-2 py-0.5 text-[11px] text-violet-300"
              >
                {{ t("unpacker.workbench.badgeSpoofed") }}
              </span>
              <span
                v-if="item.hasUnsafeEntries"
                class="inline-flex items-center gap-1 rounded bg-rose-500/20 px-2 py-0.5 text-[11px] text-rose-300"
              >
                <ShieldAlert class="h-3 w-3" /> {{ t("unpacker.workbench.badgeUnsafe") }}
              </span>
            </div>
            <div class="mt-0.5 truncate font-mono text-[11px] text-slate-400">
              {{ item.path }} · {{ formatBytes(item.size) }}
            </div>
            <p v-if="item.detail" class="mt-1 text-xs text-slate-300">{{ item.detail }}</p>
          </div>
          <button
            type="button"
            class="shrink-0 rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-rose-300"
            @click="removeFromQueue(item.path)"
          >
            <Trash2 class="h-4 w-4" />
          </button>
        </div>

        <!-- X-Ray 3-zone bar -->
        <div v-if="item.zones.length > 0" class="space-y-1.5">
          <div class="flex h-3 w-full overflow-hidden rounded-full bg-slate-800">
            <div
              v-for="(z, zi) in item.zones"
              :key="zi"
              class="h-full transition-all"
              :class="zoneBarClass(z.role)"
              :style="{ width: `${Math.max(4, z.pct)}%` }"
              :title="`${z.label}: ${formatHex(z.start)} ~ ${formatHex(z.end)} (${z.pct}%)`"
            />
          </div>
          <div class="flex flex-wrap gap-3 text-[11px] text-slate-400">
            <span v-for="(z, zi) in item.zones" :key="zi" class="inline-flex items-center gap-1.5">
              <span class="h-2 w-2 rounded-full" :class="zoneBarClass(z.role)" />
              <span>{{ z.label }}</span>
              <span class="font-mono text-slate-500">
                {{ formatHex(z.start) }}~{{ formatHex(z.end) }} ({{ z.pct }}%)
              </span>
            </span>
          </div>
        </div>

        <!-- Missing volume alert -->
        <div
          v-if="item.volumeInfo && !item.volumeInfo.isComplete"
          class="flex items-center gap-2 rounded-lg border border-rose-500/30 bg-rose-950/30 px-3 py-2 text-xs text-rose-300"
        >
          <AlertTriangle class="h-4 w-4 shrink-0" />
          <span>{{ item.volumeInfo.missingMessage }}</span>
        </div>

        <!-- Archive Entry Preview -->
        <div v-if="item.preview.length > 0 || item.previewSkippedReason" class="border-t border-slate-800/80 pt-2">
          <button
            v-if="item.preview.length > 0"
            type="button"
            class="inline-flex items-center gap-1 text-xs text-indigo-300 hover:text-indigo-200"
            @click="expandedPreviews[item.path] = !expandedPreviews[item.path]"
          >
            <ChevronUp v-if="expandedPreviews[item.path]" class="h-3.5 w-3.5" />
            <ChevronDown v-else class="h-3.5 w-3.5" />
            {{ t("unpacker.workbench.previewToggle", { count: item.preview.length }) }}
          </button>
          <p v-if="item.previewSkippedReason" class="mt-1 text-[11px] text-slate-400">
            {{ item.previewSkippedReason }}
          </p>
          <div
            v-if="expandedPreviews[item.path]"
            class="mt-2 max-h-44 overflow-y-auto rounded-lg border border-slate-800 bg-slate-950/60 p-2 font-mono text-[11px]"
          >
            <div
              v-for="(pe, pi) in item.preview"
              :key="pi"
              class="flex items-center justify-between gap-2 py-0.5"
              :class="pe.unsafePath ? 'text-rose-300' : 'text-slate-300'"
            >
              <span class="truncate">
                <span v-if="pe.encrypted" class="mr-1 text-amber-400">[🔒]</span>
                <span v-if="pe.unsafePath" class="mr-1 text-rose-400">[!]</span>
                {{ pe.path }}
              </span>
              <span class="shrink-0 text-slate-500">{{ pe.isDir ? "DIR" : formatBytes(pe.size) }}</span>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Results Summary & Detected Games -->
    <div v-if="lastBatch" class="space-y-3">
      <div class="flex items-center justify-between">
        <h2 class="text-xs font-semibold uppercase tracking-wider text-slate-400">
          {{ t("unpacker.workbench.resultsTitle") }}
        </h2>
        <span class="text-xs text-slate-300">
          {{
            t("unpacker.workbench.batchSummary", {
              ok: lastBatch.succeeded,
              fail: lastBatch.failed,
            })
          }}
        </span>
      </div>

      <div
        v-for="r in lastBatch.results"
        :key="r.srcPath"
        class="rounded-xl border p-4 space-y-3"
        :class="
          r.ok
            ? 'border-emerald-500/30 bg-emerald-950/20'
            : r.innerPaused
              ? 'border-amber-500/40 bg-amber-950/25'
              : r.cancelled
                ? 'border-amber-500/35 bg-amber-950/15'
                : 'border-rose-500/30 bg-rose-950/20'
        "
      >
        <div class="flex flex-wrap items-start justify-between gap-3">
          <div class="min-w-0 space-y-1">
            <div class="flex flex-wrap items-center gap-2">
              <CheckCircle2 v-if="r.ok" class="h-4 w-4 shrink-0 text-emerald-400" />
              <Lock v-else-if="r.innerPaused" class="h-4 w-4 shrink-0 text-amber-400" />
              <AlertTriangle v-else-if="r.cancelled" class="h-4 w-4 shrink-0 text-amber-400" />
              <AlertTriangle v-else class="h-4 w-4 shrink-0 text-rose-400" />
              <span class="truncate text-sm font-semibold text-white">{{ r.fileName }}</span>
              <span
                v-if="r.innerPaused"
                class="rounded bg-amber-500/20 px-2 py-0.5 text-[11px] font-medium text-amber-300"
              >
                {{ t("unpacker.workbench.innerPausedBadge") }}
              </span>
              <span
                v-if="r.cancelled"
                class="rounded bg-amber-500/20 px-2 py-0.5 text-[11px] font-medium text-amber-300"
              >
                {{ t("unpacker.workbench.cancelledBadge") }}
              </span>
              <span
                v-if="r.cancelled && r.layers > 0"
                class="rounded bg-slate-700/70 px-2 py-0.5 text-[11px] font-medium text-slate-200"
              >
                {{ t("unpacker.workbench.sourcePreservedBadge") }}
              </span>
              <span
                v-if="r.passwordUsed"
                class="rounded bg-amber-500/20 px-2 py-0.5 font-mono text-[11px] text-amber-300"
              >
                {{ t("unpacker.workbench.passwordHit", { pw: r.passwordUsed }) }}
              </span>
              <span
                v-if="r.blockedEntries > 0"
                class="inline-flex items-center gap-1 rounded bg-rose-500/20 px-2 py-0.5 text-[11px] text-rose-300"
              >
                <ShieldAlert class="h-3 w-3" />
                {{ t("unpacker.workbench.blockedCount", { n: r.blockedEntries }) }}
              </span>
            </div>
            <p class="text-xs text-slate-300">{{ r.message }}</p>
            <p
              v-if="(r.ok || r.innerPaused || (r.cancelled && r.layers > 0)) && r.outputDir"
              class="truncate font-mono text-[11px] text-slate-400"
            >
              {{ r.outputDir }}
              <span v-if="r.engineUsed"> · {{ r.engineUsed }}</span>
              <span v-if="r.skippedConflicts > 0">
                · {{ t("unpacker.workbench.skippedCount", { n: r.skippedConflicts }) }}
              </span>
            </p>
          </div>
          <div class="flex shrink-0 items-center gap-2">
            <button
              v-if="(r.ok || r.innerPaused || (r.cancelled && r.layers > 0)) && r.outputDir"
              type="button"
              class="inline-flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs"
              :class="
                r.ok
                  ? 'border-emerald-500/40 text-emerald-200 hover:bg-emerald-500/20'
                  : 'border-amber-500/40 text-amber-200 hover:bg-amber-500/20'
              "
              @click="unpackOpenDir(r.outputDir)"
            >
              <FolderOpen class="h-3.5 w-3.5" />
              {{ t("unpacker.workbench.openDir") }}
            </button>
            <button
              v-if="r.logs.length > 0"
              type="button"
              class="rounded-lg border border-slate-700 px-2.5 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
              @click="expandedLogs[r.srcPath] = !expandedLogs[r.srcPath]"
            >
              {{ t("unpacker.workbench.toggleLogs") }}
            </button>
          </div>
        </div>

        <!-- Inline Password Resume Bar -->
        <div
          v-if="r.needsPassword && !running"
          class="flex flex-wrap items-center gap-2 rounded-lg border border-amber-500/30 bg-slate-950/50 px-3 py-2 text-xs"
        >
          <Lock class="h-3.5 w-3.5 shrink-0 text-amber-400" />
          <input
            v-model="resumePasswords[r.srcPath]"
            type="text"
            :placeholder="
              r.innerPaused
                ? t('unpacker.workbench.innerPasswordPlaceholder')
                : t('unpacker.workbench.manualPasswordPlaceholder')
            "
            class="min-w-48 flex-1 rounded-md border border-amber-500/30 bg-slate-900 px-2.5 py-1 text-xs text-slate-100 outline-none"
            @keydown.enter="resumeResultWithPassword(r)"
          />
          <button
            type="button"
            :disabled="!(resumePasswords[r.srcPath] || manualPassword)"
            class="rounded-md bg-amber-600 px-3 py-1 font-medium text-white hover:bg-amber-500 disabled:opacity-50"
            @click="resumeResultWithPassword(r)"
          >
            {{
              r.innerPaused
                ? t("unpacker.workbench.resumeInnerBtn")
                : t("unpacker.workbench.retryWithPassword")
            }}
          </button>
        </div>

        <div
          v-if="expandedLogs[r.srcPath]"
          class="max-h-32 overflow-y-auto rounded-lg bg-slate-950/60 p-2 font-mono text-[11px] text-slate-300 space-y-0.5"
        >
          <div v-for="(line, li) in r.logs" :key="li">{{ line }}</div>
        </div>

        <!-- Detected Games inside Extracted Output -->
        <div
          v-if="r.ok && r.detectedGames.length > 0"
          class="border-t border-emerald-500/20 pt-3 space-y-2"
        >
          <div class="flex items-center gap-1.5 text-xs font-medium text-emerald-200">
            <Gamepad2 class="h-3.5 w-3.5" />
            {{ t("unpacker.workbench.detectedGamesTitle") }}
          </div>
          <div class="grid grid-cols-1 gap-2 md:grid-cols-2">
            <div
              v-for="g in r.detectedGames"
              :key="g.exePath"
              class="flex items-center justify-between gap-2 rounded-lg border border-slate-800 bg-slate-900/70 px-3 py-2"
            >
              <div class="min-w-0">
                <div class="truncate text-xs font-semibold text-white">{{ g.title }}</div>
                <div class="truncate font-mono text-[10px] text-slate-400">
                  {{ g.engineDetail || g.engineId }} · {{ g.is64Bit ? "x64" : "x86" }}
                </div>
              </div>
              <button
                type="button"
                :disabled="addedExePaths[g.exePath]"
                class="shrink-0 rounded-lg px-2.5 py-1 text-[11px] font-medium transition-colors"
                :class="
                  addedExePaths[g.exePath]
                    ? 'bg-slate-800 text-emerald-300'
                    : 'bg-indigo-600 text-white hover:bg-indigo-500'
                "
                @click="handleAddGame(g.exePath)"
              >
                {{
                  addedExePaths[g.exePath]
                    ? t("unpacker.workbench.addedToLibrary")
                    : t("unpacker.workbench.addToLibrary")
                }}
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
