<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import {
  CheckCircle2,
  XCircle,
  ExternalLink,
  FolderOpen,
  Trash2,
  Gamepad2,
  RefreshCw,
} from "lucide-vue-next";
import { useAppStore } from "../../stores/app";
import {
  openExternalUrl,
  pickToolExe,
  unpackClearHistory,
  unpackListHistory,
  unpackOpenDir,
  unpackScanGames,
  type DetectedGameCandidate,
  type UnpackEngineInfo,
  type UnpackHistoryEntry,
  type UnpackSettings,
} from "../../api/tauri";

const props = defineProps<{
  settings: UnpackSettings;
  engines: UnpackEngineInfo[];
}>();

const emit = defineEmits<{
  (e: "save-settings", next: UnpackSettings): void;
  (e: "refresh-engines"): void;
}>();

const { t } = useI18n();
const store = useAppStore();

const history = ref<UnpackHistoryEntry[]>([]);
const scannedByHistory = ref<Record<string, DetectedGameCandidate[]>>({});
const addedExes = ref<Record<string, boolean>>({});
const errorMsg = ref("");

async function loadHistory() {
  try {
    history.value = await unpackListHistory();
  } catch {
    history.value = [];
  }
}

async function handleClearHistory() {
  await unpackClearHistory();
  history.value = [];
}

function customFieldForEngine(id: string): keyof UnpackSettings | null {
  if (id === "7z") return "custom7zPath";
  if (id === "unrar") return "customUnrarPath";
  if (id === "winrar") return "customWinrarPath";
  if (id === "mkvextract") return "customMkvextractPath";
  return null;
}

async function handlePickEnginePath(eng: UnpackEngineInfo) {
  const field = customFieldForEngine(eng.id);
  if (!field) return;
  const exe = await pickToolExe(t("unpacker.engines.pickTitle", { name: eng.name }));
  if (!exe) return;
  emit("save-settings", {
    ...props.settings,
    [field]: exe,
  });
}

function handleClearEnginePath(eng: UnpackEngineInfo) {
  const field = customFieldForEngine(eng.id);
  if (!field) return;
  emit("save-settings", {
    ...props.settings,
    [field]: "",
  });
}

async function handleScanHistoryDir(entry: UnpackHistoryEntry) {
  const games = await unpackScanGames(entry.outputDir);
  scannedByHistory.value[entry.id] = games;
}

async function handleAddGame(exePath: string) {
  errorMsg.value = "";
  const added = await store.addGame(exePath);
  if (added) {
    addedExes.value[exePath] = true;
  } else {
    errorMsg.value = store.libraryError || "添加到游戏库失败";
  }
}

function formatTime(unixSecs: number): string {
  if (!unixSecs) return "";
  return new Date(unixSecs * 1000).toLocaleString();
}

onMounted(() => {
  void loadHistory();
});
</script>

<template>
  <div class="space-y-6">
    <div
      v-if="errorMsg"
      class="rounded-xl border border-rose-500/40 bg-rose-950/40 px-3.5 py-2 text-xs text-rose-200"
    >
      {{ errorMsg }}
    </div>
    <!-- Engines -->
    <section class="space-y-3">
      <div class="flex items-center justify-between">
        <h2 class="text-sm font-semibold text-white">{{ t("unpacker.engines.title") }}</h2>
        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-2.5 py-1 text-xs text-slate-300 hover:bg-slate-800"
          @click="emit('refresh-engines')"
        >
          <RefreshCw class="h-3.5 w-3.5" />
          {{ t("unpacker.engines.refresh") }}
        </button>
      </div>
      <div class="grid grid-cols-1 gap-2.5 md:grid-cols-2">
        <div
          v-for="eng in engines"
          :key="eng.id"
          class="rounded-xl border border-slate-800 bg-slate-900/60 p-3.5 space-y-2"
        >
          <div class="flex items-center justify-between gap-2">
            <div class="flex items-center gap-2 min-w-0">
              <CheckCircle2 v-if="eng.available" class="h-4 w-4 shrink-0 text-emerald-400" />
              <XCircle v-else class="h-4 w-4 shrink-0 text-slate-500" />
              <span class="truncate text-xs font-semibold text-white">{{ eng.name }}</span>
            </div>
            <span class="shrink-0 rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
              {{ eng.source }}
            </span>
          </div>
          <div class="truncate font-mono text-[11px] text-slate-400">
            {{ eng.path || t("unpacker.engines.notDetected") }}
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <button
              v-if="customFieldForEngine(eng.id)"
              type="button"
              class="rounded-lg border border-slate-700 px-2.5 py-1 text-[11px] text-slate-200 hover:bg-slate-800"
              @click="handlePickEnginePath(eng)"
            >
              {{ t("unpacker.engines.setPath") }}
            </button>
            <button
              v-if="customFieldForEngine(eng.id) && eng.source === 'custom'"
              type="button"
              class="rounded-lg border border-slate-700 px-2.5 py-1 text-[11px] text-slate-400 hover:bg-slate-800"
              @click="handleClearEnginePath(eng)"
            >
              {{ t("unpacker.engines.resetPath") }}
            </button>
            <button
              v-if="eng.downloadUrl"
              type="button"
              class="inline-flex items-center gap-1 rounded-lg border border-indigo-500/30 px-2.5 py-1 text-[11px] text-indigo-300 hover:bg-indigo-500/15"
              @click="openExternalUrl(eng.downloadUrl)"
            >
              <ExternalLink class="h-3 w-3" />
              {{ t("unpacker.engines.downloadGuide") }}
            </button>
          </div>
        </div>
      </div>
    </section>

    <!-- History -->
    <section class="space-y-3">
      <div class="flex items-center justify-between">
        <h2 class="text-sm font-semibold text-white">
          {{ t("unpacker.history.title") }} ({{ history.length }})
        </h2>
        <button
          v-if="history.length > 0"
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-2.5 py-1 text-xs text-slate-300 hover:bg-slate-800"
          @click="handleClearHistory"
        >
          <Trash2 class="h-3.5 w-3.5" />
          {{ t("unpacker.history.clear") }}
        </button>
      </div>

      <div
        v-if="history.length === 0"
        class="rounded-xl border border-slate-800 bg-slate-900/30 p-8 text-center text-xs text-slate-400"
      >
        {{ t("unpacker.history.empty") }}
      </div>
      <div v-else class="space-y-2">
        <div
          v-for="h in history"
          :key="h.id"
          class="rounded-xl border border-slate-800 bg-slate-900/60 p-3.5 space-y-2"
        >
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="min-w-0">
              <div class="flex flex-wrap items-center gap-2">
                <CheckCircle2 v-if="h.ok" class="h-3.5 w-3.5 text-emerald-400" />
                <XCircle v-else class="h-3.5 w-3.5 text-rose-400" />
                <span class="truncate text-xs font-semibold text-white">{{ h.fileName }}</span>
                <span
                  v-if="h.passwordUsed"
                  class="rounded bg-amber-500/20 px-1.5 py-0.5 font-mono text-[10px] text-amber-300"
                >
                  {{ h.passwordUsed }}
                </span>
                <span
                  v-else-if="h.usedPassword"
                  class="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-300"
                >
                  {{ t("unpacker.history.usedPasswordBadge") }}
                </span>
              </div>
              <div class="mt-0.5 text-[11px] text-slate-400">
                {{ formatTime(h.timestamp) }} · {{ h.message }}
              </div>
            </div>
            <div v-if="h.ok" class="flex shrink-0 items-center gap-2">
              <button
                type="button"
                class="inline-flex items-center gap-1 rounded-lg border border-slate-700 px-2.5 py-1 text-[11px] text-slate-200 hover:bg-slate-800"
                @click="unpackOpenDir(h.outputDir)"
              >
                <FolderOpen class="h-3 w-3" />
                {{ t("unpacker.workbench.openDir") }}
              </button>
              <button
                type="button"
                class="inline-flex items-center gap-1 rounded-lg border border-indigo-500/30 px-2.5 py-1 text-[11px] text-indigo-300 hover:bg-indigo-500/15"
                @click="handleScanHistoryDir(h)"
              >
                <Gamepad2 class="h-3 w-3" />
                {{ t("unpacker.history.scanGames") }}
              </button>
            </div>
          </div>

          <div
            v-if="scannedByHistory[h.id]"
            class="border-t border-slate-800 pt-2 space-y-1.5"
          >
            <div v-if="scannedByHistory[h.id].length === 0" class="text-[11px] text-slate-400">
              {{ t("unpacker.history.noGamesFound") }}
            </div>
            <div
              v-for="g in scannedByHistory[h.id]"
              :key="g.exePath"
              class="flex items-center justify-between gap-2 rounded-lg bg-slate-950/60 px-2.5 py-1.5"
            >
              <div class="min-w-0">
                <span class="text-xs font-medium text-white">{{ g.title }}</span>
                <span class="ml-2 font-mono text-[10px] text-slate-400">
                  {{ g.engineDetail || g.engineId }} · {{ g.is64Bit ? "x64" : "x86" }}
                </span>
              </div>
              <button
                type="button"
                :disabled="addedExes[g.exePath]"
                class="rounded px-2 py-0.5 text-[11px] font-medium"
                :class="
                  addedExes[g.exePath]
                    ? 'bg-slate-800 text-emerald-300'
                    : 'bg-indigo-600 text-white hover:bg-indigo-500'
                "
                @click="handleAddGame(g.exePath)"
              >
                {{
                  addedExes[g.exePath]
                    ? t("unpacker.workbench.addedToLibrary")
                    : t("unpacker.workbench.addToLibrary")
                }}
              </button>
            </div>
          </div>
        </div>
      </div>
    </section>
  </div>
</template>
