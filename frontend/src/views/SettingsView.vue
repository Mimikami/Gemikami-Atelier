<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Activity, CheckCircle2, XCircle, FileArchive, FolderOpen } from "lucide-vue-next";
import { useAppStore } from "../stores/app";
import { exportDebugLogs, getLogsDir, openLogsDir } from "../api/tauri";

const { t } = useI18n();
const store = useAppStore();
const logsDir = ref("");
const exporting = ref(false);
const exportedZip = ref<string | null>(null);
const exportError = ref<string | null>(null);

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
</script>

<template>
  <div class="space-y-6">
    <div>
      <h1 class="text-xl font-semibold text-white">{{ t("settings.title") }}</h1>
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
  </div>
</template>
