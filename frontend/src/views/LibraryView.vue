<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { Upload, FolderOpen, SlidersHorizontal, Trash2, AlertTriangle, Play, Languages, Pencil, Check, X, Unplug, ArrowRight, Image as ImageIcon, Loader2, Sparkles, Gamepad2 } from "lucide-vue-next";
import { useAppStore } from "../stores/app";
import { isTranslationSupportedEngine, pickGameExe, type GameEntry, type TranslationLaunchMode } from "../api/tauri";
import GameConfigDrawer from "../components/GameConfigDrawer.vue";
import CoverPickerModal from "../components/CoverPickerModal.vue";

const { t } = useI18n();
const store = useAppStore();

const editingGame = ref<GameEntry | null>(null);
const coverPickerGame = ref<GameEntry | null>(null);
const picking = ref(false);
const missingCoverCount = computed(() => store.library.filter((g) => !g.hasCover).length);
const renamingId = ref<string | null>(null);
const relocatingId = ref<string | null>(null);
const renameDraft = ref("");
const renameSaving = ref(false);
const renameError = ref<string | null>(null);
const renameInputEl = ref<HTMLInputElement | HTMLInputElement[] | null>(null);
let unlistenDrag: (() => void) | null = null;

function isMissingGame(game: GameEntry): boolean {
  return game.exeExists === false;
}

function onWindowFocus() {
  void store.refreshLibrary();
}

async function handleRelocate(game: GameEntry) {
  if (relocatingId.value) return;
  relocatingId.value = game.id;
  try {
    const selected = await pickGameExe();
    if (selected) {
      await store.relocateGame(game.id, selected);
    }
  } catch (err) {
    store.failedLaunchGameId = game.id;
    store.launchError = err instanceof Error ? err.message : String(err);
  } finally {
    relocatingId.value = null;
  }
}

async function startRename(game: GameEntry) {
  renamingId.value = game.id;
  renameDraft.value = game.title;
  renameError.value = null;
  await nextTick();
  const el = Array.isArray(renameInputEl.value) ? renameInputEl.value[0] : renameInputEl.value;
  el?.focus();
  el?.select();
}

function cancelRename() {
  renamingId.value = null;
  renameDraft.value = "";
  renameError.value = null;
}

async function commitRename(game: GameEntry) {
  if (renameSaving.value || renamingId.value !== game.id) return;
  const nextTitle = renameDraft.value.trim();
  if (!nextTitle) {
    renameError.value = t("library.renameEmptyError");
    return;
  }
  if (nextTitle === game.title) {
    cancelRename();
    return;
  }
  renameSaving.value = true;
  renameError.value = null;
  try {
    const updated = await store.renameGame(game.id, nextTitle);
    if (editingGame.value?.id === updated.id) {
      editingGame.value = updated;
    }
    cancelRename();
  } catch (err) {
    renameError.value = err instanceof Error ? err.message : String(err);
  } finally {
    renameSaving.value = false;
  }
}

onMounted(async () => {
  void store.refreshLibrary();
  window.addEventListener("focus", onWindowFocus);
  if ("__TAURI_INTERNALS__" in window) {
    unlistenDrag = await getCurrentWebview().onDragDropEvent((event) => {
      if (event.payload.type === "drop" && event.payload.paths.length > 0) {
        const exe = event.payload.paths.find((p) => p.toLowerCase().endsWith(".exe")) ?? event.payload.paths[0];
        if (exe) {
          void store.addGame(exe);
        }
      }
    });
  }
});

onUnmounted(() => {
  window.removeEventListener("focus", onWindowFocus);
  if (unlistenDrag) {
    unlistenDrag();
  }
});

async function handlePickAndAdd() {
  if (picking.value) return;
  picking.value = true;
  try {
    const selected = await pickGameExe();
    if (selected) {
      await store.addGame(selected);
    }
  } finally {
    picking.value = false;
  }
}

const translationLaunchOptions: TranslationLaunchMode[] = ["original", "local", "local-plus-ai"];

function effectiveTranslationMode(game: GameEntry): TranslationLaunchMode {
  return game.config.translationLaunchMode ?? "original";
}

function isRuntimeTransSupported(game: GameEntry): boolean {
  const eng = game.config.engineOverride || game.detectedEngine;
  return isTranslationSupportedEngine(eng);
}

async function setGameTranslationMode(game: GameEntry, mode: TranslationLaunchMode) {
  await store.saveGameConfig(game.id, {
    ...game.config,
    translationLaunchMode: mode,
  });
}

function isConnectedGame(game: GameEntry): boolean {
  return store.hasActiveSession && store.connectedGameId === game.id;
}

function hasFullBleedCover(game: GameEntry): boolean {
  return Boolean(store.coverDataMap[game.id]) && game.coverSource !== "exe_icon";
}
</script>

<template>
  <div class="space-y-6">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div>
        <h1 class="text-xl font-semibold text-white">{{ t("library.title") }}</h1>
        <p class="mt-1 text-sm text-slate-400">{{ t("library.subtitle") }}</p>
      </div>
      <button
        v-if="store.library.length > 0"
        type="button"
        :disabled="store.batchFetchingCovers || missingCoverCount === 0"
        class="inline-flex shrink-0 items-center gap-1.5 rounded-lg border border-indigo-500/40 bg-indigo-500/10 px-3.5 py-2 text-xs font-medium text-indigo-300 transition hover:bg-indigo-500/20 disabled:cursor-not-allowed disabled:opacity-50"
        @click="store.batchFetchMissingCovers()"
      >
        <Loader2 v-if="store.batchFetchingCovers" class="h-3.5 w-3.5 animate-spin" />
        <Sparkles v-else class="h-3.5 w-3.5" />
        {{
          store.batchFetchingCovers
            ? t("library.coverBatchFetching")
            : missingCoverCount > 0
              ? t("library.coverBatchFetchBtn", { count: missingCoverCount })
              : t("library.coverAllReady")
        }}
      </button>
    </div>

    <!-- Add Game Bar + Drop Hint -->
    <div class="flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-slate-700 bg-slate-900/40 p-6 text-center">
      <button
        type="button"
        :disabled="picking"
        class="inline-flex items-center justify-center gap-2 rounded-lg bg-indigo-600 px-5 py-2.5 text-sm font-medium text-white shadow-sm hover:bg-indigo-500 disabled:opacity-50"
        @click="handlePickAndAdd"
      >
        <FolderOpen class="h-4 w-4" />
        {{ t("library.addBtn") }}
      </button>
      <div class="flex items-center gap-2 text-xs text-slate-400">
        <Upload class="h-3.5 w-3.5 text-indigo-400" />
        <span>{{ t("library.dropHint") }}</span>
      </div>
      <p v-if="store.launching" class="text-xs text-indigo-300">
        {{ t("library.launchingHint") }}
      </p>
      <p v-if="store.libraryError" class="font-mono text-xs text-rose-400">
        {{ store.libraryError }}
      </p>
    </div>

    <!-- Prominent Launch Error Banner -->
    <div
      v-if="store.launchError"
      class="flex items-start justify-between gap-3 rounded-xl border border-rose-500/45 bg-rose-500/15 px-4 py-3 text-xs text-rose-200"
    >
      <div class="flex min-w-0 items-start gap-2.5">
        <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
        <div class="min-w-0 space-y-0.5">
          <div class="font-semibold text-rose-300">{{ t("library.launchFailedTitle") }}</div>
          <p class="break-all font-mono text-[11px] leading-relaxed text-rose-100/95">
            {{ store.launchError }}
          </p>
        </div>
      </div>
      <button
        type="button"
        class="shrink-0 rounded-md p-1 text-rose-300 transition hover:bg-rose-500/20 hover:text-white"
        @click="store.clearLaunchError()"
      >
        <X class="h-4 w-4" />
      </button>
    </div>

    <!-- Active Session Banner -->
    <div
      v-if="store.hasActiveSession"
      class="flex flex-wrap items-center justify-between gap-3 rounded-xl border px-4 py-3 text-xs"
      :class="
        store.activeSession
          ? 'border-emerald-500/35 bg-emerald-500/10 text-emerald-200'
          : 'border-amber-500/35 bg-amber-500/10 text-amber-200'
      "
    >
      <div class="flex min-w-0 items-center gap-2">
        <span
          class="h-2 w-2 shrink-0 rounded-full"
          :class="store.activeSession ? 'bg-emerald-400' : 'bg-amber-400 animate-pulse'"
        />
        <span class="truncate font-medium">
          {{
            store.activeSession
              ? t("library.activeBannerConnected", { title: store.connectedGameTitle || "Game" })
              : t("library.activeBannerConnecting", { title: store.connectedGameTitle || "Game" })
          }}
        </span>
      </div>
      <div class="flex shrink-0 items-center gap-2">
        <button
          type="button"
          class="inline-flex items-center gap-1 rounded-lg bg-indigo-600 px-3 py-1 font-medium text-white hover:bg-indigo-500"
          @click="store.activeTab = 'session'"
        >
          <ArrowRight class="h-3.5 w-3.5" />
          {{ t("library.goToWorkspace") }}
        </button>
        <button
          type="button"
          class="inline-flex items-center gap-1 rounded-lg border border-rose-500/35 px-3 py-1 font-medium text-rose-200 hover:bg-rose-500/15"
          @click="store.closeAllSessions()"
        >
          <Unplug class="h-3.5 w-3.5" />
          {{ t("library.disconnectGame") }}
        </button>
      </div>
    </div>

    <!-- Library Cards -->
    <div v-if="store.library.length === 0" class="rounded-xl border border-slate-800/80 bg-slate-900/30 p-8 text-center text-sm text-slate-400">
      {{ t("library.empty") }}
    </div>

    <div v-else class="grid grid-cols-1 gap-3 md:grid-cols-2">
      <div
        v-for="game in store.library"
        :key="game.id"
        class="group relative flex flex-col justify-between overflow-hidden rounded-xl border bg-slate-900/60"
        :class="
          isConnectedGame(game)
            ? store.activeSession
              ? 'border-emerald-500/40 ring-1 ring-emerald-500/20'
              : 'border-amber-500/40 ring-1 ring-amber-500/20'
            : isMissingGame(game)
              ? 'border-rose-500/45 bg-rose-950/15 ring-1 ring-rose-500/20'
              : 'border-slate-800'
        "
      >
        <!-- Full-bleed cover backdrop when available (non-icon covers) -->
        <img
          v-if="hasFullBleedCover(game)"
          :src="store.coverDataMap[game.id]"
          :alt="game.title"
          class="pointer-events-none absolute inset-0 h-full w-full object-cover object-center transition duration-500 group-hover:scale-[1.03]"
        />

        <!-- Top Cover Showcase Window (144px) -->
        <div
          class="relative z-10 h-36 w-full shrink-0 overflow-hidden"
          :class="hasFullBleedCover(game) ? '' : 'cover-placeholder border-b border-slate-800/60'"
        >
          <img
            v-if="store.coverDataMap[game.id] && game.coverSource === 'exe_icon'"
            :src="store.coverDataMap[game.id]"
            :alt="game.title"
            class="h-full w-full object-contain p-7 drop-shadow-lg transition duration-300 group-hover:scale-[1.04]"
          />
          <div
            v-else-if="!hasFullBleedCover(game)"
            class="flex h-full w-full items-center justify-center"
          >
            <Loader2 v-if="store.fetchingCoverIds[game.id]" class="h-6 w-6 animate-spin text-indigo-400" />
            <Gamepad2 v-else class="h-10 w-10 text-indigo-400/45" />
          </div>

          <div
            v-if="hasFullBleedCover(game)"
            class="pointer-events-none absolute inset-x-0 top-0 h-14 bg-gradient-to-b from-black/55 via-black/15 to-transparent"
          />
          <div
            v-if="hasFullBleedCover(game)"
            class="cover-seam-fade pointer-events-none absolute inset-x-0 bottom-0 h-8"
          />

          <!-- Top-left arch & status badges -->
          <div class="absolute left-2.5 top-2.5 flex items-center gap-1.5">
            <span class="cover-on-image rounded-md bg-slate-950/70 px-2 py-0.5 font-mono text-[10px] font-medium text-white ring-1 ring-white/15 backdrop-blur-sm">
              {{ game.is64Bit ? "x64" : "x86" }}
            </span>
            <span
              v-if="isMissingGame(game)"
              class="cover-on-image inline-flex items-center gap-1 rounded-md bg-rose-600/85 px-2 py-0.5 text-[10px] font-medium text-white ring-1 ring-rose-300/40 backdrop-blur-sm"
            >
              <AlertTriangle class="h-3 w-3" />
              {{ t("library.missingBadge") }}
            </span>
            <span
              v-else-if="isConnectedGame(game)"
              class="cover-on-image rounded-md px-2 py-0.5 text-[10px] font-medium text-white ring-1 backdrop-blur-sm"
              :class="
                store.activeSession
                  ? 'bg-emerald-600/85 ring-emerald-300/40'
                  : 'bg-amber-600/85 ring-amber-300/40'
              "
            >
              {{ store.activeSession ? t("library.connectedBadge") : t("library.connectingBadge") }}
            </span>
          </div>

          <!-- Top-right change cover button -->
          <button
            type="button"
            :title="t('library.coverChangeBtn')"
            class="cover-on-image absolute right-2.5 top-2.5 inline-flex items-center gap-1 rounded-md bg-slate-950/70 px-2 py-1 text-[11px] font-medium text-white ring-1 ring-white/15 backdrop-blur-sm transition hover:bg-indigo-600/90"
            :class="store.coverDataMap[game.id] ? 'opacity-0 group-hover:opacity-100 focus:opacity-100' : 'opacity-90'"
            @click.stop="coverPickerGame = game"
          >
            <ImageIcon class="h-3 w-3" />
            <span>{{ t("library.coverChangeBtn") }}</span>
          </button>
        </div>

        <div
          class="relative z-10 flex flex-1 flex-col justify-between p-4"
          :class="hasFullBleedCover(game) ? 'cover-glass-panel' : ''"
        >
        <div>
          <div class="flex items-start justify-between gap-2">
            <div class="min-w-0 flex-1">
              <div v-if="renamingId === game.id" class="space-y-1">
                <div class="flex items-center gap-1">
                  <input
                    ref="renameInputEl"
                    v-model="renameDraft"
                    type="text"
                    maxlength="200"
                    :disabled="renameSaving"
                    :placeholder="t('library.gameTitlePlaceholder')"
                    class="min-w-0 flex-1 rounded-md border border-indigo-500/70 bg-slate-950/80 px-2 py-0.5 text-sm font-semibold text-white outline-none"
                    @keydown.enter.prevent="commitRename(game)"
                    @keydown.esc.prevent="cancelRename"
                  />
                  <button
                    type="button"
                    :disabled="renameSaving"
                    class="shrink-0 rounded-md bg-indigo-600 p-1 text-white hover:bg-indigo-500 disabled:opacity-50"
                    @click="commitRename(game)"
                  >
                    <Check class="h-3.5 w-3.5" />
                  </button>
                  <button
                    type="button"
                    :disabled="renameSaving"
                    class="shrink-0 rounded-md border border-slate-700 p-1 text-slate-300 hover:bg-slate-800 disabled:opacity-50"
                    @click="cancelRename"
                  >
                    <X class="h-3.5 w-3.5" />
                  </button>
                </div>
                <p v-if="renameError" class="text-[11px] text-rose-400">{{ renameError }}</p>
              </div>
              <div v-else class="flex items-center gap-1.5 min-w-0">
                <div
                  class="truncate text-sm font-semibold text-white cursor-text"
                  :class="hasFullBleedCover(game) ? 'cover-glass-title' : ''"
                  :title="game.title"
                  @dblclick="startRename(game)"
                >
                  {{ game.title }}
                </div>
                <button
                  type="button"
                  :title="t('library.rename')"
                  :aria-label="t('library.rename')"
                  class="shrink-0 rounded p-0.5 text-slate-400 transition-colors hover:bg-slate-800 hover:text-indigo-300"
                  @click="startRename(game)"
                >
                  <Pencil class="h-3 w-3" />
                </button>
              </div>
              <div
                class="mt-0.5 truncate font-mono text-[11px]"
                :class="
                  isMissingGame(game)
                    ? 'text-rose-300/80 line-through'
                    : hasFullBleedCover(game)
                      ? 'cover-glass-sub'
                      : 'text-slate-400'
                "
                :title="game.exePath"
              >
                {{ game.exePath }}
              </div>
            </div>
          </div>

          <div class="mt-3 flex flex-wrap gap-1.5 text-[11px]">
            <span class="rounded bg-indigo-500/15 px-2 py-0.5 font-medium text-indigo-300 ring-1 ring-indigo-500/30">
              {{ game.engineDetail || game.detectedEngine }}
            </span>
            <span class="rounded bg-slate-800 px-2 py-0.5 text-slate-300">
              {{ game.config.launchMode }}
            </span>
            <span
              v-if="game.packer !== 'none'"
              class="flex items-center gap-1 rounded bg-amber-500/15 px-2 py-0.5 text-amber-300 ring-1 ring-amber-500/30"
            >
              <AlertTriangle class="h-3 w-3" />
              {{ game.packer }}
            </span>
          </div>

          <div
            v-if="isMissingGame(game)"
            class="mt-3 flex items-start gap-2 rounded-lg border border-rose-500/35 bg-rose-500/10 px-2.5 py-2 text-[11px] text-rose-200"
          >
            <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-400" />
            <span>{{ t("library.missingHint") }}</span>
          </div>
          <div
            v-else-if="store.failedLaunchGameId === game.id && store.launchError"
            class="mt-3 flex items-start gap-2 rounded-lg border border-rose-500/30 bg-rose-500/10 px-2.5 py-1.5 font-mono text-[11px] text-rose-200"
          >
            <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-400" />
            <span class="break-all">{{ store.launchError }}</span>
          </div>

          <div
            v-if="isRuntimeTransSupported(game)"
            class="mt-3 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-slate-800/90 px-2.5 py-1.5"
            :class="hasFullBleedCover(game) ? 'cover-glass-chip border-white/10' : 'bg-slate-950/60'"
          >
            <span class="flex items-center gap-1 text-[11px] text-slate-400">
              <Languages class="h-3.5 w-3.5 text-indigo-400" />
              {{ t("library.translationLaunchLabel") }}
            </span>
            <div class="flex items-center gap-1">
              <button
                v-for="tmode in translationLaunchOptions"
                :key="tmode"
                type="button"
                class="rounded px-2 py-0.5 text-[11px] font-medium transition-colors"
                :class="
                  effectiveTranslationMode(game) === tmode
                    ? tmode === 'original'
                      ? 'bg-slate-700 text-white'
                      : tmode === 'local'
                        ? 'bg-emerald-600 text-white'
                        : 'bg-indigo-600 text-white'
                    : 'text-slate-400 hover:bg-slate-800 hover:text-slate-200'
                "
                @click="setGameTranslationMode(game, tmode)"
              >
                {{ t(`library.translationModes.${tmode}`) }}
              </button>
            </div>
          </div>
        </div>

        <div
          class="mt-4 flex flex-wrap items-center justify-end gap-2 border-t pt-3"
          :class="hasFullBleedCover(game) ? 'cover-glass-divider border-slate-800/60' : 'border-slate-800/80'"
        >
          <template v-if="isConnectedGame(game)">
            <button
              type="button"
              class="flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3 py-1 text-xs font-medium text-white hover:bg-indigo-500"
              @click="store.activeTab = 'session'"
            >
              <ArrowRight class="h-3.5 w-3.5" />
              {{ t("library.goToWorkspace") }}
            </button>
            <button
              type="button"
              class="flex items-center gap-1 rounded-lg border border-rose-500/35 px-2.5 py-1 text-xs font-medium text-rose-300 hover:bg-rose-500/15"
              @click="store.closeAllSessions()"
            >
              <Unplug class="h-3.5 w-3.5" />
              {{ t("library.disconnectGame") }}
            </button>
          </template>
          <button
            v-else-if="isMissingGame(game)"
            type="button"
            :disabled="relocatingId === game.id"
            class="flex items-center gap-1.5 rounded-lg bg-amber-600/90 px-3 py-1 text-xs font-medium text-white hover:bg-amber-500 disabled:opacity-50"
            @click="handleRelocate(game)"
          >
            <FolderOpen class="h-3.5 w-3.5" />
            {{ relocatingId === game.id ? t("library.relocating") : t("library.relocate") }}
          </button>
          <button
            v-else
            type="button"
            :disabled="store.launching || store.hasActiveSession"
            :title="store.hasActiveSession ? t('library.disconnectFirstHint') : ''"
            class="flex items-center gap-1.5 rounded-lg bg-emerald-600/85 px-3 py-1 text-xs font-medium text-white hover:bg-emerald-500 disabled:cursor-not-allowed disabled:opacity-45"
            @click="store.startGameFromLibrary(game.id)"
          >
            <Play class="h-3.5 w-3.5" />
            {{ store.launching ? t("library.launching") : t("library.launch") }}
          </button>
          <button
            type="button"
            class="flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-1 text-xs text-slate-200 hover:bg-slate-800"
            :class="hasFullBleedCover(game) ? 'cover-glass-chip border-white/15' : ''"
            @click="editingGame = game"
          >
            <SlidersHorizontal class="h-3.5 w-3.5" />
            {{ t("library.configure") }}
          </button>
          <button
            type="button"
            class="flex items-center gap-1 rounded-lg border border-rose-500/30 px-2.5 py-1 text-xs text-rose-300 hover:bg-rose-500/15"
            @click="store.deleteGame(game.id)"
          >
            <Trash2 class="h-3.5 w-3.5" />
            {{ t("library.remove") }}
          </button>
        </div>
        </div>
      </div>
    </div>

    <GameConfigDrawer
      v-if="editingGame"
      :game="editingGame"
      @close="editingGame = null"
    />

    <CoverPickerModal
      v-if="coverPickerGame"
      :game="coverPickerGame"
      @close="coverPickerGame = null"
    />
  </div>
</template>
