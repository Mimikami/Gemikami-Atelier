<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Languages, RefreshCw, ExternalLink, Sparkles, AlertTriangle } from "lucide-vue-next";
import { useAppStore } from "../../stores/app";
import {
  extractGameText,
  getSessionTranslationStatus,
  isTranslationSupportedEngine,
  setSessionTranslation,
  syncSessionTranslationDict,
  type RealtimeMode,
} from "../../api/tauri";

const props = defineProps<{
  sessionId: string;
  gameTitle: string;
}>();

const { t } = useI18n();
const store = useAppStore();

const mode = ref<RealtimeMode>("off");
const projectId = ref(store.resolveSessionGame(props.sessionId).gameId);
const providerId = ref<string>("");
const busy = ref(false);
const extracting = ref(false);
const noticeMsg = ref<string | null>(null);
const errorMsg = ref<string | null>(null);

const liveStatus = computed(() => store.realtimeStatusMap[props.sessionId] ?? null);
const needsResync = computed(() => Boolean(liveStatus.value?.needsResync));

const maskedLibraryIds = computed(
  () =>
    new Set(
      store.library
        .filter((g) => !isTranslationSupportedEngine(g.config.engineOverride || g.detectedEngine))
        .map((g) => g.id)
    )
);

const projectOptions = computed(() => {
  const map = new Map<string, string>();
  for (const g of store.library) {
    if (maskedLibraryIds.value.has(g.id)) continue;
    map.set(g.id, g.title);
  }
  for (const p of store.translationProjects) {
    if (maskedLibraryIds.value.has(p.projectId)) continue;
    if (!map.has(p.projectId)) {
      map.set(p.projectId, p.title);
    }
  }
  if (!map.has(projectId.value) && !maskedLibraryIds.value.has(projectId.value)) {
    map.set(projectId.value, props.gameTitle || projectId.value);
  }
  if (map.size === 0) {
    map.set("custom-default", t("translation.defaultProjectTitle"));
  }
  return Array.from(map.entries()).map(([id, title]) => ({ id, title }));
});

watch(
  [maskedLibraryIds, projectOptions],
  () => {
    if (maskedLibraryIds.value.has(projectId.value) || !projectOptions.value.some((o) => o.id === projectId.value)) {
      projectId.value = projectOptions.value[0]?.id ?? "custom-default";
    }
  },
  { immediate: true }
);

const selectedTitle = computed(
  () => projectOptions.value.find((o) => o.id === projectId.value)?.title || props.gameTitle || projectId.value
);

const missingExplicitProvider = computed(() => {
  if (!providerId.value) return false;
  return !(store.aiSettings?.providers ?? []).some((p) => p.id === providerId.value);
});

const syncingFromLive = ref(false);

async function syncInitialStatus() {
  const st = await getSessionTranslationStatus(props.sessionId);
  if (st) {
    syncingFromLive.value = true;
    mode.value = st.mode;
    projectId.value = st.projectId;
    providerId.value = st.providerId ?? "";
    store.realtimeStatusMap = { ...store.realtimeStatusMap, [props.sessionId]: st };
    setTimeout(() => {
      syncingFromLive.value = false;
    }, 0);
  }
}

onMounted(() => {
  void syncInitialStatus();
});

watch(
  () => liveStatus.value?.mode,
  (nextMode) => {
    if (nextMode) mode.value = nextMode;
  }
);

watch(
  () => props.sessionId,
  (sid) => {
    projectId.value = store.resolveSessionGame(sid).gameId;
    void syncInitialStatus();
  }
);

async function applyMode(nextMode: RealtimeMode) {
  const prevActiveProjectId = store.activeTranslationProjectId;
  busy.value = true;
  errorMsg.value = null;
  noticeMsg.value = null;
  try {
    const res = await setSessionTranslation(
      props.sessionId,
      projectId.value,
      selectedTitle.value,
      nextMode,
      providerId.value || null
    );
    mode.value = res.mode;
    store.activeTranslationProjectId = res.projectId || projectId.value;
    store.realtimeStatusMap = { ...store.realtimeStatusMap, [props.sessionId]: res };
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
    const refreshed = await getSessionTranslationStatus(props.sessionId).catch(() => null);
    if (refreshed) {
      store.realtimeStatusMap = { ...store.realtimeStatusMap, [props.sessionId]: refreshed };
    }
    const prev = refreshed ?? liveStatus.value;
    syncingFromLive.value = true;
    mode.value = prev?.mode ?? "off";
    if (prev) {
      projectId.value = prev.projectId;
      providerId.value = prev.providerId ?? "";
      store.activeTranslationProjectId = prev.projectId;
    } else {
      store.activeTranslationProjectId = prevActiveProjectId;
    }
    setTimeout(() => {
      syncingFromLive.value = false;
    }, 0);
  } finally {
    busy.value = false;
  }
}

watch([projectId, providerId], ([nextPid]) => {
  if (syncingFromLive.value) return;
  if (mode.value !== "off" && !busy.value) {
    void applyMode(mode.value);
    return;
  }
  store.activeTranslationProjectId = nextPid;
});

async function handleExtractInGame() {
  extracting.value = true;
  errorMsg.value = null;
  noticeMsg.value = null;
  try {
    const libGame = store.library.find((g) => g.id === projectId.value) ?? null;
    const sessGameId = store.resolveSessionGame(props.sessionId).gameId;
    if (libGame && libGame.id !== sessGameId) {
      errorMsg.value = t("translation.extractProjectMismatch");
      return;
    }
    store.activeTranslationProjectId = projectId.value;
    const engineId = libGame ? (libGame.config.engineOverride || libGame.detectedEngine) : null;
    const rep = await extractGameText(
      projectId.value,
      selectedTitle.value,
      libGame?.workDir ?? null,
      engineId,
      props.sessionId
    );
    noticeMsg.value = t("translation.extractDone", {
      staticCount: rep.staticFound,
      runtimeCount: rep.runtimeFound,
      added: rep.added,
      total: rep.totalEntries,
    }) + (rep.note ? `（${rep.note}）` : "");
    await store.refreshTranslationMeta();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    extracting.value = false;
  }
}

async function handleSyncDict() {
  busy.value = true;
  errorMsg.value = null;
  noticeMsg.value = null;
  try {
    const count = await syncSessionTranslationDict(props.sessionId, projectId.value, selectedTitle.value);
    const refreshed = await getSessionTranslationStatus(props.sessionId).catch(() => null);
    if (refreshed) {
      store.realtimeStatusMap = { ...store.realtimeStatusMap, [props.sessionId]: refreshed };
    } else if (store.realtimeStatusMap[props.sessionId]) {
      const nextMap = { ...store.realtimeStatusMap };
      delete nextMap[props.sessionId];
      store.realtimeStatusMap = nextMap;
    }
    noticeMsg.value = t("translation.pushedToGame", { count });
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
    const refreshed = await getSessionTranslationStatus(props.sessionId).catch(() => null);
    if (refreshed) {
      store.realtimeStatusMap = { ...store.realtimeStatusMap, [props.sessionId]: refreshed };
    }
  } finally {
    busy.value = false;
  }
}

function openWorkbench() {
  store.activeTranslationProjectId = projectId.value;
  store.activeTab = "glossary";
}
</script>

<template>
  <div
    class="rounded-xl border px-4 py-3 space-y-2.5 transition-colors"
    :class="
      needsResync
        ? 'border-rose-500/60 bg-rose-500/10'
        : 'border-indigo-500/25 bg-slate-900/70'
    "
  >
    <div class="flex flex-wrap items-center justify-between gap-2.5">
      <div class="flex items-center gap-2 text-xs font-medium text-indigo-200">
        <Languages class="h-4 w-4 text-indigo-400" />
        <span>{{ t("translation.realtimeBarTitle") }}</span>
      </div>

      <div class="flex flex-wrap items-center gap-1.5">
        <button
          v-for="opt in (['off', 'local-only', 'local-plus-ai'] as RealtimeMode[])"
          :key="opt"
          type="button"
          :disabled="busy"
          class="rounded-lg px-2.5 py-1 text-xs font-medium transition-colors disabled:opacity-50"
          :class="
            mode === opt
              ? 'bg-indigo-600 text-white'
              : 'border border-slate-700 bg-slate-950/60 text-slate-300 hover:bg-slate-800'
          "
          @click="applyMode(opt)"
        >
          {{ t(`translation.realtimeModes.${opt}`) }}
        </button>
      </div>
    </div>

    <div class="flex flex-wrap items-center justify-between gap-2 text-xs">
      <div class="flex flex-wrap items-center gap-2">
        <select
          v-model="projectId"
          :disabled="busy"
          class="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 text-xs text-slate-200 outline-none focus:border-indigo-500"
        >
          <option v-for="opt in projectOptions" :key="opt.id" :value="opt.id">
            {{ opt.title }}
          </option>
        </select>

        <select
          v-if="store.aiSettings?.providers.length || providerId"
          v-model="providerId"
          :disabled="busy"
          class="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 text-xs text-slate-200 outline-none focus:border-indigo-500"
        >
          <option value="">{{ t("translation.useActiveProvider") }}</option>
          <option v-if="missingExplicitProvider" :value="providerId" disabled>
            {{ liveStatus?.providerName || providerId }} ({{ t("translation.providerMissing") }})
          </option>
          <option v-for="p in store.aiSettings?.providers ?? []" :key="p.id" :value="p.id">
            {{ p.name }} ({{ p.model || p.protocol }})
          </option>
        </select>

        <span
          v-if="liveStatus?.aiPaused"
          class="rounded bg-amber-500/20 px-2 py-0.5 text-[11px] font-medium text-amber-300"
        >
          {{ t("translation.aiPausedBadge") }}
        </span>

        <span
          v-if="needsResync"
          role="alert"
          class="inline-flex items-center gap-1 rounded border border-rose-500/50 bg-rose-500/25 px-2 py-0.5 text-[11px] font-semibold text-rose-200"
        >
          <AlertTriangle class="h-3.5 w-3.5 text-rose-400" />
          {{ t("translation.needsResyncBadge") }}
        </span>
      </div>

      <div class="flex flex-wrap items-center gap-3 text-[11px] text-slate-400">
        <template v-if="liveStatus && liveStatus.mode !== 'off'">
          <span>{{ t("translation.rtDict") }}: <strong class="text-slate-200">{{ liveStatus.dictSize }}</strong></span>
          <span>{{ t("translation.rtHits") }}: <strong class="text-emerald-300">{{ liveStatus.hitCount }}</strong></span>
          <span>{{ t("translation.rtCaptured") }}: <strong class="text-amber-300">{{ liveStatus.capturedCount }}</strong></span>
          <span v-if="liveStatus.mode === 'local-plus-ai'">
            {{ t("translation.rtAiDone") }}: <strong class="text-indigo-300">{{ liveStatus.aiTranslatedCount }}</strong>
          </span>
        </template>

        <button
          v-if="mode !== 'off' || needsResync"
          type="button"
          :disabled="busy"
          class="inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 text-xs transition-colors disabled:opacity-50"
          :class="
            needsResync
              ? 'border-rose-400 bg-rose-600 font-semibold text-white hover:bg-rose-500 shadow-sm shadow-rose-500/30'
              : 'border-slate-700 text-slate-200 hover:bg-slate-800'
          "
          @click="handleSyncDict"
        >
          <RefreshCw class="h-3.5 w-3.5" />
          {{ needsResync ? t("translation.resyncNow") : t("translation.syncDict") }}
        </button>

        <button
          type="button"
          :disabled="extracting"
          class="inline-flex items-center gap-1 rounded-lg border border-slate-700 px-2.5 py-1 text-xs text-slate-200 hover:bg-slate-800 disabled:opacity-50"
          @click="handleExtractInGame"
        >
          <Sparkles class="h-3.5 w-3.5 text-amber-400" />
          {{ extracting ? t("translation.extracting") : t("translation.extractFromGame") }}
        </button>

        <button
          type="button"
          class="inline-flex items-center gap-1 rounded-lg border border-indigo-500/30 bg-indigo-500/10 px-2.5 py-1 text-xs text-indigo-200 hover:bg-indigo-500/20"
          @click="openWorkbench"
        >
          <ExternalLink class="h-3.5 w-3.5" />
          {{ t("translation.openWorkbench") }}
        </button>
      </div>
    </div>

    <p
      v-if="needsResync"
      role="status"
      class="flex items-center gap-1.5 rounded-lg border border-rose-500/40 bg-rose-500/15 px-2.5 py-1.5 text-[11px] text-rose-200"
    >
      <AlertTriangle class="h-3.5 w-3.5 shrink-0 text-rose-400" />
      <span>{{ t("translation.needsResyncHint") }}</span>
    </p>
    <p v-if="noticeMsg" class="text-[11px] text-emerald-300">{{ noticeMsg }}</p>
    <p v-if="errorMsg || liveStatus?.lastError" class="font-mono text-[11px] text-rose-400">
      {{ errorMsg || liveStatus?.lastError }}
    </p>
  </div>
</template>
