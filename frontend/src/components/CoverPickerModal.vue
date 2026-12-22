<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import {
  AlertTriangle,
  Image as ImageIcon,
  Loader2,
  RefreshCw,
  Search,
  Trash2,
  Upload,
  X,
} from "lucide-vue-next";
import {
  pickCoverImageFile,
  searchGameCoverCandidates,
  type CoverCandidate,
  type GameEntry,
} from "../api/tauri";
import { useAppStore } from "../stores/app";

const props = defineProps<{ game: GameEntry }>();
const emit = defineEmits<{ close: [] }>();

const { t } = useI18n();
const store = useAppStore();

const query = ref(props.game.title);
const applyOfficialTitle = ref(false);
const loading = ref(false);
const applyingId = ref<string | null>(null);
const busyAction = ref(false);
const errorMsg = ref<string | null>(null);
const candidates = ref<CoverCandidate[]>([]);

function sourceLabel(src: string): string {
  if (src === "dlsite") return "DLsite";
  if (src === "steam") return "Steam";
  if (src === "vndb") return "VNDB";
  if (src === "local_title") return t("library.coverSourceLocal");
  if (src === "exe_icon") return t("library.coverSourceIcon");
  return t("library.coverSourceManual");
}

function sourceBadgeClass(src: string): string {
  if (src === "dlsite") return "bg-sky-500/20 text-sky-200 ring-sky-400/40";
  if (src === "steam") return "bg-indigo-500/20 text-indigo-200 ring-indigo-400/40";
  if (src === "vndb") return "bg-violet-500/20 text-violet-200 ring-violet-400/40";
  if (src === "local_title") return "bg-emerald-500/20 text-emerald-200 ring-emerald-400/40";
  return "bg-amber-500/20 text-amber-200 ring-amber-400/40";
}

async function runSearch() {
  loading.value = true;
  errorMsg.value = null;
  try {
    candidates.value = await searchGameCoverCandidates(props.game.id, query.value.trim());
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    loading.value = false;
  }
}

async function handleSelect(cand: CoverCandidate) {
  if (applyingId.value || busyAction.value) return;
  applyingId.value = cand.id;
  errorMsg.value = null;
  try {
    await store.applyCoverCandidate({
      gameId: props.game.id,
      source: cand.source,
      imageUrl: cand.imageUrl,
      localPath: cand.localPath,
      officialTitle: cand.officialTitle,
      applyTitle: applyOfficialTitle.value && Boolean(cand.officialTitle),
    });
    emit("close");
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    applyingId.value = null;
  }
}

async function handleAutoMatch() {
  if (busyAction.value) return;
  busyAction.value = true;
  errorMsg.value = null;
  try {
    const res = await store.autoFetchCover(props.game.id, true);
    if (res?.hasCover) {
      emit("close");
    } else {
      errorMsg.value = t("library.coverNotFound");
    }
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    busyAction.value = false;
  }
}

async function handleUploadLocal() {
  if (busyAction.value) return;
  busyAction.value = true;
  errorMsg.value = null;
  try {
    const path = await pickCoverImageFile();
    if (!path) return;
    await store.uploadCoverFile(props.game.id, path);
    emit("close");
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    busyAction.value = false;
  }
}

async function handleClear() {
  if (busyAction.value) return;
  busyAction.value = true;
  errorMsg.value = null;
  try {
    await store.clearCover(props.game.id);
    emit("close");
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    busyAction.value = false;
  }
}

onMounted(() => {
  void runSearch();
});
</script>

<template>
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-sm"
    @click.self="emit('close')"
  >
    <div class="flex max-h-[85vh] w-full max-w-3xl flex-col overflow-hidden rounded-2xl border border-slate-700/80 bg-slate-900 shadow-2xl">
      <!-- Header -->
      <div class="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
        <div class="min-w-0">
          <h2 class="flex items-center gap-2 text-base font-semibold text-white">
            <ImageIcon class="h-4 w-4 text-indigo-400" />
            {{ t("library.coverPickerTitle") }}
          </h2>
          <p class="mt-0.5 truncate text-xs text-slate-400">{{ game.title }}</p>
        </div>
        <button
          type="button"
          class="rounded-lg p-1.5 text-slate-400 transition hover:bg-slate-800 hover:text-white"
          @click="emit('close')"
        >
          <X class="h-4 w-4" />
        </button>
      </div>

      <!-- Controls -->
      <div class="space-y-3 border-b border-slate-800/80 bg-slate-950/40 px-5 py-3.5">
        <form class="flex flex-wrap items-center gap-2" @submit.prevent="runSearch">
          <div class="relative min-w-[200px] flex-1">
            <Search class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-400" />
            <input
              v-model="query"
              type="text"
              :placeholder="t('library.coverSearchPlaceholder')"
              class="w-full rounded-lg border border-slate-700 bg-slate-900 py-1.5 pl-8 pr-3 text-xs text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
            />
          </div>
          <button
            type="submit"
            :disabled="loading"
            class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-1.5 text-xs font-medium text-white transition hover:bg-indigo-500 disabled:opacity-50"
          >
            <Loader2 v-if="loading" class="h-3.5 w-3.5 animate-spin" />
            <Search v-else class="h-3.5 w-3.5" />
            {{ t("library.coverSearchBtn") }}
          </button>
        </form>

        <div class="flex flex-wrap items-center justify-between gap-2 text-xs">
          <label class="flex cursor-pointer items-center gap-2 text-slate-300 select-none">
            <input
              v-model="applyOfficialTitle"
              type="checkbox"
              class="h-3.5 w-3.5 rounded border-slate-600 bg-slate-900 text-indigo-500"
            />
            <span>{{ t("library.coverApplyOfficialTitle") }}</span>
          </label>
          <div class="flex flex-wrap items-center gap-2">
            <button
              type="button"
              :disabled="busyAction"
              class="inline-flex items-center gap-1 rounded-lg border border-slate-700 px-2.5 py-1 text-slate-200 transition hover:bg-slate-800 disabled:opacity-50"
              @click="handleAutoMatch"
            >
              <RefreshCw class="h-3 w-3" :class="{ 'animate-spin': busyAction }" />
              {{ t("library.coverAutoMatch") }}
            </button>
            <button
              type="button"
              :disabled="busyAction"
              class="inline-flex items-center gap-1 rounded-lg border border-indigo-500/40 bg-indigo-500/10 px-2.5 py-1 text-indigo-300 transition hover:bg-indigo-500/20 disabled:opacity-50"
              @click="handleUploadLocal"
            >
              <Upload class="h-3 w-3" />
              {{ t("library.coverUploadLocal") }}
            </button>
            <button
              v-if="game.hasCover"
              type="button"
              :disabled="busyAction"
              class="inline-flex items-center gap-1 rounded-lg border border-rose-500/35 px-2.5 py-1 text-rose-300 transition hover:bg-rose-500/15 disabled:opacity-50"
              @click="handleClear"
            >
              <Trash2 class="h-3 w-3" />
              {{ t("library.coverClear") }}
            </button>
          </div>
        </div>

        <p v-if="!store.updateSettings.allowOnlineCovers" class="text-[11px] text-amber-300">
          {{ t("library.coverOnlineDisabledHint") }}
        </p>

        <div
          v-if="errorMsg"
          class="flex items-start gap-2 rounded-lg border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-xs text-rose-200"
        >
          <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-400" />
          <span class="break-all">{{ errorMsg }}</span>
        </div>
      </div>

      <!-- Candidates Grid -->
      <div class="flex-1 overflow-y-auto p-5">
        <div
          v-if="loading"
          class="flex flex-col items-center justify-center gap-2 py-14 text-xs text-slate-400"
        >
          <Loader2 class="h-6 w-6 animate-spin text-indigo-400" />
          <span>{{ t("library.coverSearching") }}</span>
        </div>

        <div
          v-else-if="candidates.length === 0"
          class="flex flex-col items-center justify-center gap-2 rounded-xl border border-dashed border-slate-700 py-14 text-center text-xs text-slate-400"
        >
          <ImageIcon class="h-7 w-7 text-slate-500" />
          <span>{{ t("library.coverNoCandidates") }}</span>
        </div>

        <div v-else class="grid grid-cols-2 gap-3 sm:grid-cols-3">
          <button
            v-for="cand in candidates"
            :key="cand.id"
            type="button"
            :disabled="Boolean(applyingId) || busyAction"
            class="group flex flex-col overflow-hidden rounded-xl border border-slate-800 bg-slate-950/60 text-left transition hover:border-indigo-500/70 hover:ring-1 hover:ring-indigo-500/40 disabled:opacity-60"
            @click="handleSelect(cand)"
          >
            <div class="relative aspect-[4/3] w-full overflow-hidden cover-placeholder">
              <img
                v-if="cand.previewDataUrl"
                :src="cand.previewDataUrl"
                :alt="cand.label"
                class="h-full w-full transition duration-200 group-hover:scale-[1.03]"
                :class="cand.source === 'exe_icon' ? 'object-contain p-5' : 'object-cover'"
              />
              <div
                v-else
                class="flex h-full w-full items-center justify-center text-[11px] text-slate-400"
              >
                <ImageIcon class="h-6 w-6 opacity-50" />
              </div>

              <span
                class="cover-on-image absolute left-2 top-2 rounded-md bg-slate-950/75 px-1.5 py-0.5 text-[10px] font-medium ring-1 backdrop-blur-sm"
                :class="sourceBadgeClass(cand.source)"
              >
                {{ sourceLabel(cand.source) }}
              </span>

              <div
                v-if="applyingId === cand.id"
                class="absolute inset-0 flex items-center justify-center bg-black/55"
              >
                <Loader2 class="h-5 w-5 animate-spin text-white" />
              </div>
            </div>

            <div class="p-2.5">
              <div class="line-clamp-2 text-xs font-medium text-slate-200" :title="cand.label">
                {{ cand.label }}
              </div>
              <div v-if="cand.workId" class="mt-0.5 font-mono text-[10px] text-slate-400">
                {{ cand.workId }}
              </div>
            </div>
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
