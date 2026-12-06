<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { ShieldCheck, FolderInput, Trash2, CheckCircle2, ExternalLink, Search } from "lucide-vue-next";
import {
  importWolfRuntime,
  listWolfRuntimes,
  listWolfSignatures,
  probeWolfExe,
  removeWolfRuntime,
  type WolfProbeReport,
  type WolfRuntimeOverview,
  type WolfSignatureFile,
} from "../api/tauri";

const { t, tm } = useI18n();

const overview = ref<WolfRuntimeOverview | null>(null);
const signatures = ref<WolfSignatureFile[]>([]);
const versionInput = ref("3.50");
const sourceInput = ref("");
const importing = ref(false);
const errorMsg = ref<string | null>(null);
const probeExeInput = ref("");
const probing = ref(false);
const probeReport = ref<WolfProbeReport | null>(null);
const probeError = ref<string | null>(null);

async function load() {
  const [ov, sigs] = await Promise.all([listWolfRuntimes(), listWolfSignatures()]);
  overview.value = ov;
  signatures.value = sigs;
}

onMounted(() => {
  void load();
});

async function handleImport() {
  if (!versionInput.value.trim() || !sourceInput.value.trim()) return;
  importing.value = true;
  errorMsg.value = null;
  try {
    await importWolfRuntime(versionInput.value.trim(), sourceInput.value.trim());
    sourceInput.value = "";
    await load();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    importing.value = false;
  }
}

async function handleRemove(version: string) {
  await removeWolfRuntime(version);
  await load();
}

async function handleProbe() {
  if (!probeExeInput.value.trim()) return;
  probing.value = true;
  probeError.value = null;
  probeReport.value = null;
  try {
    probeReport.value = await probeWolfExe(probeExeInput.value.trim());
  } catch (err) {
    probeError.value = err instanceof Error ? err.message : String(err);
  } finally {
    probing.value = false;
  }
}
</script>

<template>
  <div class="space-y-6">
    <div>
      <h1 class="text-xl font-semibold text-white">{{ t("runtimes.title") }}</h1>
      <p class="mt-1 text-sm text-slate-400">{{ t("runtimes.subtitle") }}</p>
    </div>

    <div class="rounded-xl border border-emerald-500/25 bg-emerald-500/5 p-4 text-sm text-emerald-200">
      <div class="flex items-start gap-3">
        <ShieldCheck class="mt-0.5 h-5 w-5 shrink-0 text-emerald-400" />
        <div>
          <p>{{ t("runtimes.cleanRoomNote") }}</p>
          <p v-if="overview?.officialUrl" class="mt-1.5 flex items-center gap-1.5 text-xs text-emerald-300">
            <ExternalLink class="h-3.5 w-3.5" />
            <span class="font-mono">{{ overview.officialUrl }}</span>
          </p>
        </div>
      </div>
    </div>

    <!-- Guided Import Form -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/50 p-5 space-y-4">
      <h2 class="text-sm font-semibold text-white">{{ t("runtimes.wizardTitle") }}</h2>
      <ul class="space-y-1.5 text-xs text-slate-300">
        <li v-for="(step, idx) in (tm('runtimes.wizardSteps') as string[])" :key="idx">
          {{ step }}
        </li>
      </ul>

      <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-4">
        <input
          v-model="versionInput"
          type="text"
          :placeholder="t('runtimes.versionPlaceholder')"
          class="rounded-lg border border-slate-800 bg-slate-950 px-3 py-2 font-mono text-xs text-white outline-none focus:border-indigo-500"
        />
        <input
          v-model="sourceInput"
          type="text"
          :placeholder="t('runtimes.sourcePlaceholder')"
          class="rounded-lg border border-slate-800 bg-slate-950 px-3 py-2 font-mono text-xs text-white outline-none focus:border-indigo-500 sm:col-span-2"
        />
        <button
          type="button"
          :disabled="importing"
          class="flex items-center justify-center gap-1.5 rounded-lg bg-indigo-600 px-3 py-2 text-xs font-medium text-white hover:bg-indigo-500 disabled:opacity-50"
          @click="handleImport"
        >
          <FolderInput class="h-4 w-4" />
          {{ importing ? t("runtimes.importing") : t("runtimes.importBtn") }}
        </button>
      </div>
      <p v-if="errorMsg" class="font-mono text-xs text-rose-400">{{ errorMsg }}</p>
      <p class="text-[11px] text-amber-300/90">{{ t("runtimes.saveIsolationNote") }}</p>
    </div>

    <!-- Imported Runtimes -->
    <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
      <div class="rounded-xl border border-slate-800 bg-slate-900/50 p-4 space-y-3">
        <h3 class="text-sm font-semibold text-white">{{ t("runtimes.importedTitle") }}</h3>
        <div v-if="!overview || overview.imported.length === 0" class="text-xs text-slate-400">
          {{ t("runtimes.noneImported") }}
        </div>
        <div v-else class="space-y-2">
          <div
            v-for="rt in overview.imported"
            :key="rt.version"
            class="flex items-center justify-between rounded-lg border border-slate-800 bg-slate-950/60 px-3 py-2 text-xs"
          >
            <div>
              <div class="flex items-center gap-1.5 font-semibold text-emerald-300">
                <CheckCircle2 class="h-3.5 w-3.5" />
                WOLF {{ rt.version }} ({{ rt.exeName }})
              </div>
              <div class="font-mono text-[11px] text-slate-400">
                {{ Object.keys(rt.files).length }} files · SHA-256 verified
              </div>
            </div>
            <button
              type="button"
              class="rounded border border-rose-500/30 p-1 text-rose-300 hover:bg-rose-500/15"
              @click="handleRemove(rt.version)"
            >
              <Trash2 class="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </div>

      <!-- AOB Signatures Inventory -->
      <div class="rounded-xl border border-slate-800 bg-slate-900/50 p-4 space-y-3">
        <h3 class="text-sm font-semibold text-white">{{ t("runtimes.aobTitle") }}</h3>
        <div class="space-y-2">
          <div
            v-for="sig in signatures"
            :key="sig.targetVersion"
            class="flex items-center justify-between rounded-lg border border-slate-800 bg-slate-950/60 px-3 py-2 text-xs"
          >
            <span class="font-medium text-slate-200">WOLF {{ sig.targetVersion }}</span>
            <span class="font-mono text-[11px] text-slate-400">{{ sig.peTimestamp || "generic" }}</span>
          </div>
        </div>
      </div>
    </div>

    <!-- WOLF Probe (okm-wolf-probe) -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/50 p-5 space-y-3">
      <h2 class="text-sm font-semibold text-white">{{ t("runtimes.probeTitle") }}</h2>
      <div class="flex flex-col gap-2 sm:flex-row">
        <input
          v-model="probeExeInput"
          type="text"
          :placeholder="t('runtimes.probePlaceholder')"
          class="flex-1 rounded-lg border border-slate-800 bg-slate-950 px-3 py-2 font-mono text-xs text-white outline-none focus:border-indigo-500"
          @keydown.enter="handleProbe"
        />
        <button
          type="button"
          :disabled="probing"
          class="inline-flex items-center justify-center gap-1.5 rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white hover:bg-indigo-500 disabled:opacity-50"
          @click="handleProbe"
        >
          <Search class="h-3.5 w-3.5" />
          {{ probing ? t("runtimes.probing") : t("runtimes.probeBtn") }}
        </button>
      </div>
      <p v-if="probeError" class="font-mono text-xs text-rose-400">{{ probeError }}</p>
      <div v-if="probeReport" class="rounded-lg border border-slate-800 bg-slate-950/70 p-3 text-xs space-y-2">
        <div class="flex flex-wrap gap-4 font-mono text-slate-300">
          <span>Arch: {{ probeReport.arch }}</span>
          <span>PE: {{ probeReport.peTimestampHex }}</span>
          <span>Packer: {{ probeReport.packer }}</span>
        </div>
        <div v-if="probeReport.versionHints.length > 0" class="font-mono text-[11px] text-slate-400">
          Hints: {{ probeReport.versionHints.join(" | ") }}
        </div>
        <div v-if="probeReport.matchedSignature" class="text-emerald-300 font-medium">
          {{ t("runtimes.probeMatched") }}: WOLF {{ probeReport.matchedSignature }} ({{ probeReport.patternHits.length }} hits)
        </div>
        <div v-else class="text-amber-300">
          {{ t("runtimes.probeNoMatch") }}
        </div>
        <pre v-if="probeReport.suggestedTemplateJson" class="max-h-48 overflow-auto rounded bg-slate-900 p-2 font-mono text-[11px] text-slate-300">{{ probeReport.suggestedTemplateJson }}</pre>
      </div>
    </div>
  </div>
</template>
