<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import {
  Activity,
  Check,
  CheckCircle2,
  Copy,
  ExternalLink,
  FileArchive,
  FolderOpen,
  Info,
  Monitor,
  Moon,
  Palette,
  Sun,
  XCircle,
} from "lucide-vue-next";
import appIcon from "../assets/app-icon.png";
import { useAppStore, type ThemeMode } from "../stores/app";
import { exportDebugLogs, getLogsDir, openExternalUrl, openLogsDir } from "../api/tauri";

const GITHUB_URL = "https://github.com/Mimikami/Gemikami-Atelier";

const { t } = useI18n();
const store = useAppStore();
const logsDir = ref("");
const exporting = ref(false);
const exportedZip = ref<string | null>(null);
const exportError = ref<string | null>(null);
const copiedRepo = ref(false);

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
                v{{ store.appInfo?.version ?? "0.2.5" }}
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
