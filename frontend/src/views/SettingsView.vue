<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import {
  Activity,
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Copy,
  Download,
  ExternalLink,
  FileArchive,
  FolderOpen,
  Info,
  Monitor,
  Moon,
  Palette,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Sun,
  X,
  XCircle,
} from "lucide-vue-next";
import appIcon from "../assets/app-icon.png";
import { useAppStore, type ThemeMode } from "../stores/app";
import { exportDebugLogs, getLogsDir, openExternalUrl, openLogsDir } from "../api/tauri";

const GITHUB_URL = "https://github.com/Mimikami/Gemikami-Atelier";
const RELEASES_URL = "https://github.com/Mimikami/Gemikami-Atelier/releases";

const MIRROR_PRESETS: { labelKey?: string; label?: string; value: string }[] = [
  { labelKey: "settings.updateMirrorDirect", value: "" },
  { label: "gh-proxy.com", value: "https://gh-proxy.com/" },
  { label: "hk.gh-proxy.com", value: "https://hk.gh-proxy.com/" },
  { label: "gh-proxy.org", value: "https://gh-proxy.org/" },
  { label: "geekertao.top", value: "https://ghfile.geekertao.top/" },
  { label: "ghproxy.net", value: "https://ghproxy.net/" },
];

const { t } = useI18n();
const store = useAppStore();
const logsDir = ref("");
const exporting = ref(false);
const exportedZip = ref<string | null>(null);
const exportError = ref<string | null>(null);
const copiedRepo = ref(false);

const showNetworkOptions = ref(false);
const proxyDraft = ref("");
const mirrorDraft = ref("");
const savingNetwork = ref(false);
const networkSavedNotice = ref(false);
const networkError = ref<string | null>(null);

const hasStagedForLatest = computed(
  () =>
    !!store.stagedUpdate &&
    !!store.updateCheck &&
    store.stagedUpdate.version === store.updateCheck.latestVersion
);

const hasActiveSessions = computed(() => store.sessions.length > 0);

watch(
  () => store.updateSettings,
  (s) => {
    proxyDraft.value = s.proxyUrl || "";
    mirrorDraft.value = s.mirrorPrefix || "";
  },
  { immediate: true, deep: true }
);

async function handleToggleAutoCheck(ev: Event) {
  const checked = (ev.target as HTMLInputElement).checked;
  networkError.value = null;
  try {
    await store.saveUpdateSettingsAction({
      ...store.updateSettings,
      autoCheckOnStartup: checked,
    });
  } catch (err) {
    networkError.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleSaveNetworkSettings() {
  savingNetwork.value = true;
  networkError.value = null;
  networkSavedNotice.value = false;
  try {
    await store.saveUpdateSettingsAction({
      ...store.updateSettings,
      proxyUrl: proxyDraft.value.trim(),
      mirrorPrefix: mirrorDraft.value.trim(),
    });
    networkSavedNotice.value = true;
    setTimeout(() => {
      networkSavedNotice.value = false;
    }, 2000);
  } catch (err) {
    networkError.value = err instanceof Error ? err.message : String(err);
  } finally {
    savingNetwork.value = false;
  }
}

function isMirrorPresetActive(val: string): boolean {
  const cur = mirrorDraft.value.trim().replace(/\/+$/, "").toLowerCase();
  const target = val.trim().replace(/\/+$/, "").toLowerCase();
  return cur === target;
}

async function handleSelectMirrorPreset(val: string) {
  mirrorDraft.value = val;
  await handleSaveNetworkSettings();
}

function formatBytesMb(bytes: number): string {
  if (!bytes || bytes <= 0) return "";
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

const themeCards: { id: ThemeMode; titleKey: string; descKey: string; icon: unknown }[] = [
  { id: "system", titleKey: "settings.themeSystem", descKey: "settings.themeSystemDesc", icon: Monitor },
  { id: "light", titleKey: "settings.themeLight", descKey: "settings.themeLightDesc", icon: Sun },
  { id: "dark", titleKey: "settings.themeDark", descKey: "settings.themeDarkDesc", icon: Moon },
];

onMounted(() => {
  void getLogsDir().then((d) => {
    logsDir.value = d;
  });
});

async function handleExport() {
  exporting.value = true;
  exportedZip.value = null;
  exportError.value = null;
  try {
    exportedZip.value = await exportDebugLogs();
  } catch (err) {
    exportError.value = err instanceof Error ? err.message : String(err);
  } finally {
    exporting.value = false;
  }
}

async function handleCopyRepo() {
  try {
    await navigator.clipboard.writeText(GITHUB_URL);
    copiedRepo.value = true;
    setTimeout(() => {
      copiedRepo.value = false;
    }, 2000);
  } catch {
    // ignore clipboard errors
  }
}
</script>

<template>
  <div class="space-y-6">
    <div>
      <h1 class="text-xl font-semibold text-white">{{ t("settings.title") }}</h1>
    </div>

    <!-- Appearance & Theme -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-5 space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 class="flex items-center gap-2 text-base font-semibold text-white">
            <Palette class="h-4 w-4 text-indigo-400" />
            {{ t("settings.themeTitle") }}
          </h2>
          <p class="mt-1 text-sm text-slate-400">{{ t("settings.themeDesc") }}</p>
        </div>
        <span
          v-if="store.themeMode === 'system'"
          class="rounded-full border border-indigo-500/30 bg-indigo-500/10 px-2.5 py-0.5 text-xs font-medium text-indigo-300"
        >
          {{ store.resolvedTheme === "dark" ? t("settings.themeCurrentDark") : t("settings.themeCurrentLight") }}
        </span>
      </div>

      <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <button
          v-for="card in themeCards"
          :key="card.id"
          type="button"
          class="flex items-start gap-3 rounded-xl border p-3.5 text-left transition-all"
          :class="
            store.themeMode === card.id
              ? 'border-indigo-500 bg-indigo-500/10 ring-1 ring-indigo-500/40'
              : 'border-slate-800 bg-slate-950/60 hover:border-slate-700 hover:bg-slate-800/40'
          "
          @click="store.setThemeMode(card.id)"
        >
          <div
            class="mt-0.5 rounded-lg p-2"
            :class="
              store.themeMode === card.id
                ? 'bg-indigo-600 text-white'
                : 'bg-slate-800 text-slate-300'
            "
          >
            <component :is="card.icon" class="h-4 w-4" />
          </div>
          <div class="min-w-0 flex-1">
            <div class="flex items-center justify-between gap-2">
              <span class="text-sm font-semibold text-white">{{ t(card.titleKey) }}</span>
              <span
                v-if="card.id === 'dark'"
                class="h-2.5 w-2.5 rounded-full bg-indigo-500 ring-2 ring-amber-400/60"
              />
              <span
                v-else-if="card.id === 'light'"
                class="h-2.5 w-2.5 rounded-full bg-amber-400 ring-2 ring-indigo-400/50"
              />
            </div>
            <p class="mt-0.5 text-xs text-slate-400">{{ t(card.descKey) }}</p>
          </div>
        </button>
      </div>
    </div>

    <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-5">
      <div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <h2 class="flex items-center gap-2 text-base font-semibold text-white">
            <Activity class="h-4 w-4 text-indigo-400" />
            {{ t("settings.selftestTitle") }}
          </h2>
          <p class="mt-1 text-sm text-slate-400">{{ t("settings.selftestDesc") }}</p>
        </div>

        <button
          type="button"
          :disabled="store.selftestLoading"
          class="shrink-0 rounded-lg bg-indigo-600 px-4 py-2 text-sm font-medium text-white transition hover:bg-indigo-500 disabled:opacity-50"
          @click="store.triggerSelftest()"
        >
          {{ store.selftestLoading ? t("settings.running") : t("settings.runSelftest") }}
        </button>
      </div>

      <div
        v-if="store.selftestResult"
        class="mt-5 rounded-lg border border-emerald-500/30 bg-emerald-500/10 p-4 text-sm"
      >
        <div class="flex items-center gap-2 font-semibold text-emerald-300">
          <CheckCircle2 class="h-4 w-4" />
          {{ t("settings.pass") }}
        </div>
        <dl class="mt-3 grid grid-cols-1 gap-2 text-xs sm:grid-cols-2">
          <div>
            <dt class="text-slate-400">{{ t("settings.pipeName") }}</dt>
            <dd class="font-mono text-slate-200">{{ store.selftestResult.pipeName }}</dd>
          </div>
          <div>
            <dt class="text-slate-400">{{ t("settings.bootConfig") }}</dt>
            <dd class="font-mono text-slate-200">{{ store.selftestResult.bootConfigVerified }}</dd>
          </div>
          <div>
            <dt class="text-slate-400">{{ t("settings.engineId") }}</dt>
            <dd class="font-mono text-slate-200">{{ store.selftestResult.engineId }}</dd>
          </div>
          <div>
            <dt class="text-slate-400">{{ t("settings.rtt") }}</dt>
            <dd class="font-mono text-slate-200">{{ store.selftestResult.rttMs.toFixed(3) }} ms</dd>
          </div>
          <div class="sm:col-span-2">
            <dt class="text-slate-400">{{ t("settings.capabilities") }}</dt>
            <dd class="font-mono text-slate-200">{{ store.selftestResult.capabilities.join(", ") }}</dd>
          </div>
        </dl>
      </div>

      <div
        v-if="store.selftestError"
        class="mt-5 rounded-lg border border-rose-500/30 bg-rose-500/10 p-4 text-sm text-rose-200"
      >
        <div class="flex items-center gap-2 font-semibold">
          <XCircle class="h-4 w-4 text-rose-400" />
          {{ t("settings.fail") }}
        </div>
        <p class="mt-1 font-mono text-xs">{{ store.selftestError }}</p>
      </div>
    </div>

    <!-- Diagnostics & Debug Logs -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-5 space-y-4">
      <div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <h2 class="flex items-center gap-2 text-base font-semibold text-white">
            <FileArchive class="h-4 w-4 text-indigo-400" />
            {{ t("settings.logsTitle") }}
          </h2>
          <p class="mt-1 text-sm text-slate-400">{{ t("settings.logsDesc") }}</p>
          <p v-if="logsDir" class="mt-1 font-mono text-xs text-slate-500">
            {{ t("settings.logsDirLabel") }}: {{ logsDir }}
          </p>
        </div>

        <div class="flex shrink-0 flex-wrap items-center gap-2">
          <button
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3.5 py-2 text-xs font-medium text-slate-200 hover:bg-slate-800"
            @click="openLogsDir()"
          >
            <FolderOpen class="h-4 w-4" />
            {{ t("settings.openLogsDir") }}
          </button>
          <button
            type="button"
            :disabled="exporting"
            class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white hover:bg-indigo-500 disabled:opacity-50"
            @click="handleExport()"
          >
            <FileArchive class="h-4 w-4" />
            {{ exporting ? t("settings.exporting") : t("settings.exportDebugZip") }}
          </button>
        </div>
      </div>

      <p v-if="exportedZip" class="rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-3 py-2 font-mono text-xs text-emerald-300">
        {{ t("settings.exportedTo", { path: exportedZip }) }}
      </p>
      <p v-if="exportError" class="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 font-mono text-xs text-rose-300">
        {{ exportError }}
      </p>
    </div>

    <!-- Software Updates -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-5 space-y-4">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div class="min-w-0 space-y-1">
          <div class="flex flex-wrap items-center gap-2">
            <h2 class="flex items-center gap-2 text-base font-semibold text-white">
              <Download class="h-4 w-4 text-indigo-400" />
              {{ t("settings.updateTitle") }}
            </h2>
            <span class="rounded-full border border-slate-700 bg-slate-950/70 px-2 py-0.5 text-[11px] font-medium text-slate-300">
              v{{ store.appInfo?.version ?? "0.3.0" }}
            </span>
            <span
              v-if="store.updateCheck?.hasUpdate"
              class="rounded-full border border-amber-400/40 bg-amber-500/15 px-2 py-0.5 text-[11px] font-medium text-amber-300"
            >
              {{ t("settings.updateAvailable", { version: store.updateCheck.latestVersion }) }}
            </span>
            <span
              v-else-if="store.updateCheck && !store.updateCheck.hasUpdate"
              class="rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2 py-0.5 text-[11px] font-medium text-emerald-300"
            >
              {{ t("settings.updateUpToDate") }}
            </span>
          </div>
          <p class="text-sm text-slate-400">{{ t("settings.updateDesc") }}</p>
        </div>

        <div class="flex shrink-0 flex-wrap items-center gap-2">
          <button
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-2 text-xs font-medium text-slate-200 transition hover:bg-slate-800"
            @click="showNetworkOptions = !showNetworkOptions"
          >
            {{ t("settings.updateNetworkToggle") }}
            <ChevronUp v-if="showNetworkOptions" class="h-3.5 w-3.5" />
            <ChevronDown v-else class="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            :disabled="store.updateChecking || store.updateDownloading"
            class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white transition hover:bg-indigo-500 disabled:opacity-50"
            @click="store.checkUpdates(false)"
          >
            <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': store.updateChecking }" />
            {{ store.updateChecking ? t("settings.updateChecking") : t("settings.updateCheckBtn") }}
          </button>
        </div>
      </div>

      <label class="flex w-fit cursor-pointer items-center gap-2 text-xs text-slate-300 select-none">
        <input
          type="checkbox"
          :checked="store.updateSettings.autoCheckOnStartup"
          class="h-3.5 w-3.5 rounded border-slate-600 bg-slate-900 text-indigo-500"
          @change="handleToggleAutoCheck"
        />
        <span>{{ t("settings.updateAutoCheck") }}</span>
      </label>

      <!-- Collapsible Network / Proxy / Mirror Options -->
      <div
        v-if="showNetworkOptions"
        class="rounded-lg border border-slate-800 bg-slate-950/60 p-4 space-y-3"
      >
        <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div>
            <label class="mb-1 block text-xs font-medium text-slate-300">
              {{ t("settings.updateProxyLabel") }}
            </label>
            <input
              v-model="proxyDraft"
              type="text"
              placeholder="http://127.0.0.1:7890"
              class="w-full rounded-lg border border-slate-700 bg-slate-900 px-3 py-1.5 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
            />
          </div>
          <div>
            <label class="mb-1 block text-xs font-medium text-slate-300">
              {{ t("settings.updateMirrorLabel") }}
            </label>
            <input
              v-model="mirrorDraft"
              type="text"
              placeholder="https://gh-proxy.com/"
              class="w-full rounded-lg border border-slate-700 bg-slate-900 px-3 py-1.5 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
            />
          </div>
        </div>
        <div class="flex flex-wrap items-center gap-1.5">
          <span class="text-[11px] text-slate-400">{{ t("settings.updateMirrorPresetsLabel") }}</span>
          <button
            v-for="preset in MIRROR_PRESETS"
            :key="preset.value || 'direct'"
            type="button"
            :disabled="savingNetwork"
            :title="preset.value || ''"
            class="rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition disabled:opacity-50"
            :class="
              isMirrorPresetActive(preset.value)
                ? 'border-indigo-500/60 bg-indigo-500/20 text-indigo-200'
                : 'border-slate-700 bg-slate-900/70 text-slate-300 hover:border-slate-600 hover:bg-slate-800'
            "
            @click="handleSelectMirrorPreset(preset.value)"
          >
            {{ preset.labelKey ? t(preset.labelKey) : preset.label }}
          </button>
        </div>
        <div class="flex flex-wrap items-center justify-between gap-2">
          <span class="flex items-center gap-1.5 text-[11px] text-slate-400">
            <ShieldCheck class="h-3.5 w-3.5 text-emerald-400" />
            {{ t("settings.updateShaHint") }}
          </span>
          <div class="flex items-center gap-2">
            <span v-if="networkSavedNotice" class="text-[11px] text-emerald-300">
              {{ t("settings.updateNetworkSaved") }}
            </span>
            <button
              type="button"
              :disabled="savingNetwork"
              class="rounded-lg bg-slate-800 px-3 py-1.5 text-xs font-medium text-slate-100 ring-1 ring-slate-700 transition hover:bg-slate-700 disabled:opacity-50"
              @click="handleSaveNetworkSettings"
            >
              {{ t("settings.updateSaveNetwork") }}
            </button>
          </div>
        </div>
        <p v-if="networkError" class="text-xs text-rose-300">{{ networkError }}</p>
      </div>

      <!-- Last rollback error alert -->
      <div
        v-if="store.lastUpdateError"
        class="flex items-start justify-between gap-3 rounded-lg border border-rose-500/30 bg-rose-500/10 p-3 text-xs text-rose-200"
      >
        <div class="min-w-0 space-y-0.5">
          <div class="flex items-center gap-1.5 font-semibold text-rose-300">
            <AlertTriangle class="h-3.5 w-3.5" />
            {{ t("settings.updateLastErrorTitle", { version: store.lastUpdateError.version }) }}
          </div>
          <p class="break-all font-mono text-[11px]">{{ store.lastUpdateError.error }}</p>
        </div>
        <button
          type="button"
          class="rounded p-1 text-rose-300 hover:bg-rose-500/20"
          @click="store.dismissLastUpdateError()"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>

      <!-- Check/Download error -->
      <div
        v-if="store.updateError"
        class="flex items-start gap-2 rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2.5 text-xs text-rose-200"
      >
        <XCircle class="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-400" />
        <span class="break-all">{{ store.updateError }}</span>
      </div>

      <!-- New version details -->
      <div
        v-if="store.updateCheck?.hasUpdate"
        class="rounded-lg border border-indigo-500/30 bg-indigo-950/20 p-4 space-y-3"
      >
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div class="flex flex-wrap items-center gap-2">
            <span class="text-sm font-semibold text-white">
              {{ store.updateCheck.releaseName || `v${store.updateCheck.latestVersion}` }}
            </span>
            <span v-if="store.updateCheck.publishedAt" class="text-[11px] text-slate-400">
              {{ store.updateCheck.publishedAt }}
            </span>
            <span v-if="store.updateCheck.assetSize" class="text-[11px] text-slate-400">
              · {{ formatBytesMb(store.updateCheck.assetSize) }}
            </span>
          </div>
          <span
            v-if="store.updateCheck.expectedSha256"
            class="inline-flex items-center gap-1 rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2 py-0.5 text-[10px] font-medium text-emerald-300"
          >
            <ShieldCheck class="h-3 w-3" />
            SHA-256
          </span>
        </div>

        <div
          v-if="store.updateCheck.releaseNotes"
          class="max-h-48 overflow-y-auto whitespace-pre-wrap rounded-lg border border-slate-800 bg-slate-950/70 p-3 text-xs leading-relaxed text-slate-300"
        >{{ store.updateCheck.releaseNotes }}</div>

        <div
          v-if="store.updateCheck.autoUpdateBlockReason"
          class="flex items-start gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-200"
        >
          <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
          <span>{{ store.updateCheck.autoUpdateBlockReason }}</span>
        </div>

        <!-- Download progress -->
        <div v-if="store.updateDownloading && store.updateProgress" class="space-y-1.5">
          <div class="flex items-center justify-between text-xs text-slate-300">
            <span>{{ store.updateProgress.message || t("settings.updateDownloading") }}</span>
            <span class="font-mono">{{ store.updateProgress.percent }}%</span>
          </div>
          <div class="h-2 overflow-hidden rounded-full bg-slate-800">
            <div
              class="h-full rounded-full bg-indigo-500 transition-all duration-150"
              :style="{ width: `${store.updateProgress.percent}%` }"
            />
          </div>
        </div>

        <!-- Active session warning when staged -->
        <div
          v-if="hasStagedForLatest && hasActiveSessions"
          class="flex items-start gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-200"
        >
          <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
          <span>{{ t("settings.updateCloseGameFirst") }}</span>
        </div>

        <div class="flex flex-wrap items-center gap-2 pt-1">
          <button
            v-if="hasStagedForLatest"
            type="button"
            :disabled="hasActiveSessions"
            class="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-4 py-2 text-xs font-medium text-white transition hover:bg-emerald-500 disabled:opacity-50"
            @click="store.applyUpdateNow()"
          >
            <RotateCcw class="h-3.5 w-3.5" />
            {{ t("settings.updateRestartApply") }}
          </button>
          <button
            v-else-if="store.updateDownloading"
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg border border-rose-500/40 px-3.5 py-2 text-xs font-medium text-rose-200 transition hover:bg-rose-500/15"
            @click="store.cancelUpdate()"
          >
            <X class="h-3.5 w-3.5" />
            {{ t("settings.updateCancel") }}
          </button>
          <button
            v-else-if="store.updateCheck.canAutoUpdate"
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white transition hover:bg-indigo-500"
            @click="store.downloadUpdate()"
          >
            <Download class="h-3.5 w-3.5" />
            {{ t("settings.updateDownloadBtn") }}
          </button>
          <button
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3.5 py-2 text-xs font-medium text-slate-200 transition hover:bg-slate-800"
            @click="openExternalUrl(store.updateCheck.htmlUrl || RELEASES_URL)"
          >
            <ExternalLink class="h-3.5 w-3.5" />
            {{ t("settings.updateOpenReleases") }}
          </button>
        </div>
      </div>

      <div v-else class="flex items-center justify-end">
        <button
          type="button"
          class="inline-flex items-center gap-1.5 text-xs text-slate-400 transition hover:text-indigo-300"
          @click="openExternalUrl(RELEASES_URL)"
        >
          <ExternalLink class="h-3.5 w-3.5" />
          {{ t("settings.updateOpenReleases") }}
        </button>
      </div>
    </div>

    <!-- About -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/60 overflow-hidden">
      <div class="atelier-about-banner flex flex-col gap-4 border-b border-slate-800/80 p-5 sm:flex-row sm:items-center sm:justify-between">
        <div class="flex items-center gap-3.5">
          <img
            :src="appIcon"
            alt="Gemikami Atelier"
            class="h-12 w-12 shrink-0 rounded-xl object-cover shadow-md ring-1 ring-amber-400/40"
          />
          <div>
            <div class="flex flex-wrap items-center gap-2">
              <h2 class="flex items-center gap-1.5 text-base font-semibold text-white">
                <Info class="h-4 w-4 text-indigo-400" />
                {{ t("settings.aboutTitle") }} · {{ t("app.name") }}
              </h2>
              <span class="rounded-full border border-indigo-500/30 bg-indigo-500/15 px-2 py-0.5 text-[11px] font-medium text-indigo-300">
                v{{ store.appInfo?.version ?? "0.3.0" }}
              </span>
              <span class="rounded-full border border-amber-400/30 bg-amber-400/10 px-2 py-0.5 text-[11px] font-medium text-amber-300">
                GPL-3.0
              </span>
            </div>
            <p class="mt-1 text-xs text-slate-300">{{ t("settings.aboutDesc") }}</p>
          </div>
        </div>
      </div>

      <div class="flex flex-col gap-3 p-5 sm:flex-row sm:items-center sm:justify-between">
        <div class="min-w-0">
          <div class="text-xs font-medium text-slate-400">{{ t("settings.aboutRepoLabel") }}</div>
          <div class="mt-0.5 truncate font-mono text-xs text-indigo-300">{{ GITHUB_URL }}</div>
        </div>
        <div class="flex shrink-0 flex-wrap items-center gap-2">
          <button
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-1.5 text-xs font-medium text-slate-200 transition hover:bg-slate-800"
            @click="handleCopyRepo"
          >
            <Check v-if="copiedRepo" class="h-3.5 w-3.5 text-emerald-400" />
            <Copy v-else class="h-3.5 w-3.5" />
            {{ copiedRepo ? t("settings.copied") : t("settings.copyUrl") }}
          </button>
          <button
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-1.5 text-xs font-medium text-white transition hover:bg-indigo-500"
            @click="openExternalUrl(GITHUB_URL)"
          >
            <ExternalLink class="h-3.5 w-3.5" />
            {{ t("settings.openGithub") }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
