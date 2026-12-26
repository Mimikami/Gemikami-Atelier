<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { getCurrentWebview } from "@tauri-apps/api/webview";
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
  useUnpackerWorkbenchStore,
  type UnpackResultCard,
  type UnpackRunOptions,
} from "../../stores/unpackerWorkbench";
import {
  pickUnpackFiles,
  pickUnpackFolder,
  unpackOpenDir,
  unpackSaveSettings,
  type UnpackConflictPolicy,
  type UnpackFolderNamingMode,
  type UnpackSettings,
} from "../../api/tauri";

const props = defineProps<{
  settings: UnpackSettings;
}>();

const emit = defineEmits<{
  (e: "save-settings", next: UnpackSettings): void;
  (e: "settings-saved", saved: UnpackSettings): void;
}>();

const { t } = useI18n();
const store = useAppStore();
const wb = useUnpackerWorkbenchStore();

const {
  queuePaths,
  analyses,
  analyzing,
  running,
  progress,
  lastBatch,
  manualPassword,
  resumePasswords,
  expandedPreviews,
  expandedLogs,
  addedExePaths,
  errorMsg,
  noticeMsg,
  hasNeedsPassword,
  canClearResults,
  cardKey,
  isPathInFlight,
  ensureUnpackBackendListeners,
  removeFromQueue,
  clearQueue,
  clearResults,
  cancelExtract,
} = wb;

const showPassword = ref(false);
const isDragOver = ref(false);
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

let unlistenDrag: (() => void) | null = null;
let disposed = false;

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

function buildSettingsPayload(): UnpackSettings {
  return {
    ...props.settings,
    conflictPolicy: conflictPolicy.value,
    folderNamingMode: namingMode.value,
    recursiveExtract: recursive.value,
    maxDepth: Math.max(1, Math.min(10, Number(maxDepth.value) || 5)),
    useCustomOutputDir: useCustomOut.value,
    customOutputDir: customOutDir.value,
    autoSubfolder: autoSubfolder.value,
    allowPackageUnpack: allowPackage.value,
  };
}

function buildRunOptions(): UnpackRunOptions {
  return {
    outRoot: useCustomOut.value && customOutDir.value.trim() ? customOutDir.value.trim() : null,
    subfolder: useCustomOut.value ? autoSubfolder.value : false,
    recursive: recursive.value,
    maxDepth: Math.max(1, Math.min(10, Number(maxDepth.value) || 5)),
    naming: namingMode.value,
    conflict: conflictPolicy.value,
    allowPackageUnpack: allowPackage.value,
  };
}

async function persistPrefs(): Promise<void> {
  const next = buildSettingsPayload();
  if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
    const saved = await unpackSaveSettings(next);
    emit("settings-saved", saved);
  } else {
    emit("save-settings", next);
  }
}

async function analyzeQueue(paths: string[], rollbackOnErrorPaths?: string[]) {
  await wb.analyzeQueue(paths, rollbackOnErrorPaths, t("unpacker.workbench.emptyFolderHint"));
}

async function addPaths(incoming: string[]) {
  await wb.addPaths(incoming, t("unpacker.workbench.emptyFolderHint"));
}

async function handlePrefChange(): Promise<void> {
  try {
    await persistPrefs();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function onAllowPackageChange() {
  try {
    await persistPrefs();
  } catch (err) {
    allowPackage.value = props.settings.allowPackageUnpack;
    errorMsg.value = err instanceof Error ? err.message : String(err);
    return;
  }
  if (queuePaths.value.length > 0) {
    await analyzeQueue(queuePaths.value);
  }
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
    await handlePrefChange();
  }
}

const hasClearableQueue = computed(
  () =>
    analyses.value.some((a) => !isPathInFlight(a.path)) ||
    queuePaths.value.some((p) => !isPathInFlight(p))
);

async function startExtract(overridePaths?: string[], preserveMerge = false) {
  await wb.startExtract(buildRunOptions(), overridePaths, preserveMerge, persistPrefs);
}

async function resumeResultWithPassword(r: UnpackResultCard, pwOverride?: string) {
  await wb.resumeResultWithPassword(r, buildRunOptions(), pwOverride, persistPrefs);
}

async function retryFailedWithPassword() {
  await wb.retryFailedWithPassword(buildRunOptions(), persistPrefs);
}

async function handleCancel() {
  await cancelExtract();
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
  disposed = false;
  await ensureUnpackBackendListeners();
  if (disposed) return;
  if ("__TAURI_INTERNALS__" in window) {
    const unlisten = await getCurrentWebview().onDragDropEvent((event) => {
      if (event.payload.type === "enter" || event.payload.type === "over") {
        isDragOver.value = true;
      } else if (event.payload.type === "leave") {
        isDragOver.value = false;
      } else if (event.payload.type === "drop") {
        isDragOver.value = false;
        if (event.payload.paths.length > 0) {
          void addPaths(event.payload.paths);
        }
      }
    });
    if (disposed) {
      unlisten();
    } else {
      unlistenDrag = unlisten;
    }
  }
});

onUnmounted(() => {
  disposed = true;
  isDragOver.value = false;
  unlistenDrag?.();
  unlistenDrag = null;
});
</script>

<template>
  <div class="space-y-5">
    <!-- Drop Zone -->
    <div
      class="flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed p-6 text-center transition-colors"
      :class="
        isDragOver
          ? 'border-indigo-400 bg-indigo-950/35'
          : 'border-slate-700 bg-slate-900/40'
      "
    >
      <div class="flex flex-wrap items-center justify-center gap-2.5">
        <button
          type="button"
          class="inline-flex items-center gap-2 rounded-lg bg-indigo-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-indigo-500"
          @click="handlePickFiles"
        >
          <FileArchive class="h-4 w-4" />
          {{ t("unpacker.workbench.pickFiles") }}
        </button>
        <button
          type="button"
          class="inline-flex items-center gap-2 rounded-lg border border-slate-700 bg-slate-900 px-4 py-2 text-sm font-medium text-slate-200 hover:bg-slate-800"
          @click="handlePickFolder"
        >
          <FolderOpen class="h-4 w-4" />
          {{ t("unpacker.workbench.pickFolder") }}
        </button>
        <button
          v-if="queuePaths.length > 0"
          type="button"
          :disabled="!hasClearableQueue"
          class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-2 text-xs text-slate-300 hover:bg-slate-800 disabled:opacity-50"
          @click="clearQueue"
        >
          <Trash2 class="h-3.5 w-3.5" />
          {{ t("unpacker.workbench.clearQueue") }}
        </button>
      </div>
      <div class="flex items-center gap-2 text-xs" :class="isDragOver ? 'text-indigo-200' : 'text-slate-400'">
        <Upload class="h-3.5 w-3.5 text-indigo-400" />
        <span>{{ isDragOver ? t("unpacker.workbench.dragOverHint") : t("unpacker.workbench.dropHint") }}</span>
      </div>
      <p v-if="analyzing" class="text-xs text-indigo-300">{{ t("unpacker.workbench.analyzing") }}</p>
      <p v-if="noticeMsg" class="text-xs text-amber-300">{{ noticeMsg }}</p>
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
            @change="handlePrefChange"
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
            @change="handlePrefChange"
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
            @change="handlePrefChange"
          />
        </label>
      </div>

      <div class="flex flex-wrap items-center justify-between gap-3 pt-1">
        <div class="flex flex-wrap items-center gap-4 text-xs text-slate-300">
          <label class="inline-flex cursor-pointer items-center gap-1.5">
            <input v-model="recursive" type="checkbox" class="accent-indigo-500" @change="handlePrefChange" />
            {{ t("unpacker.workbench.recursive") }}
          </label>
          <label class="inline-flex cursor-pointer items-center gap-1.5">
            <input
              v-model="allowPackage"
              type="checkbox"
              class="accent-amber-500"
              @change="onAllowPackageChange"
            />
            {{ t("unpacker.workbench.allowPackage") }}
          </label>
          <label class="inline-flex cursor-pointer items-center gap-1.5">
            <input v-model="useCustomOut" type="checkbox" class="accent-indigo-500" @change="handlePrefChange" />
            {{ t("unpacker.workbench.customOutput") }}
          </label>
          <template v-if="useCustomOut">
            <div class="flex items-center gap-1.5">
              <input
                v-model="customOutDir"
                type="text"
                :placeholder="t('unpacker.workbench.customOutputPlaceholder')"
                class="w-56 rounded-lg border border-slate-700 bg-slate-950/70 px-2 py-1 text-xs text-slate-100 outline-none"
                @change="handlePrefChange"
              />
              <button
                type="button"
                class="rounded-lg border border-slate-700 px-2 py-1 text-xs hover:bg-slate-800"
                @click="handlePickOutputDir"
              >
                <FolderOutput class="h-3.5 w-3.5" />
              </button>
              <label class="inline-flex cursor-pointer items-center gap-1 text-[11px] text-slate-400">
                <input v-model="autoSubfolder" type="checkbox" class="accent-indigo-500" @change="handlePrefChange" />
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
            :disabled="running || analyzing || analyses.length === 0"
            class="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-4 py-2 text-xs font-medium text-white shadow-sm hover:bg-emerald-500 disabled:opacity-50"
            @click="() => startExtract()"
          >
            <Play class="h-3.5 w-3.5" />
            {{
              analyses.length > 0
                ? t("unpacker.workbench.startWithCount", { count: analyses.length })
                : t("unpacker.workbench.start")
            }}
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
          :disabled="!manualPassword.trim()"
          class="rounded-lg bg-amber-600 px-3 py-1 font-medium text-white hover:bg-amber-500 disabled:opacity-50"
          @click="retryFailedWithPassword"
        >
          {{ t("unpacker.workbench.retryWithPassword") }}
        </button>
      </div>
    </div>

    <!-- Pending Queue / X-Ray Analysis Cards -->
    <div v-if="analyses.length > 0" class="space-y-3">
      <h2 class="text-xs font-semibold uppercase tracking-wider text-slate-400">
        {{ t("unpacker.workbench.xrayTitleWithCount", { count: analyses.length }) }}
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
              <span
                v-if="isPathInFlight(item.path)"
                class="inline-flex items-center gap-1 rounded bg-emerald-500/20 px-2 py-0.5 text-[11px] font-medium text-emerald-300"
              >
                <RefreshCw class="h-3 w-3 animate-spin" />
                {{ t("unpacker.workbench.inFlightBadge") }}
              </span>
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
            :disabled="isPathInFlight(item.path)"
            class="shrink-0 rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-rose-300 disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-slate-400"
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
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex items-center gap-3">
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
        <button
          type="button"
          :disabled="!canClearResults"
          class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-2.5 py-1 text-xs text-slate-300 hover:bg-slate-800 disabled:opacity-50"
          @click="clearResults"
        >
          <Trash2 class="h-3.5 w-3.5" />
          {{ t("unpacker.workbench.clearResults") }}
        </button>
      </div>

      <div
        v-if="lastBatch.cancelled && lastBatch.results.length === 0"
        class="flex items-center gap-2 rounded-xl border border-amber-500/35 bg-amber-950/20 px-4 py-3 text-xs text-amber-200"
      >
        <AlertTriangle class="h-4 w-4 shrink-0 text-amber-400" />
        <span>{{ t("unpacker.workbench.cancelledEmptyNotice") }}</span>
      </div>

      <div
        v-for="r in lastBatch.results"
        :key="cardKey(r)"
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
              @click="expandedLogs[cardKey(r)] = !expandedLogs[cardKey(r)]"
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
            v-model="resumePasswords[cardKey(r)]"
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
            :disabled="!(resumePasswords[cardKey(r)]?.trim() || manualPassword.trim())"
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
          v-if="expandedLogs[cardKey(r)]"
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
