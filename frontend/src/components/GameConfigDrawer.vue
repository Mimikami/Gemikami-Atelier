<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { X, ShieldAlert, Trash2 } from "lucide-vue-next";
import {
  inspectProxyStatus,
  isTranslationSupportedEngine,
  uninstallGameProxy,
  type GameConfig,
  type GameEntry,
  type LaunchMode,
  type LookaheadPreset,
  type ProxyStatus,
  type TranslationLaunchMode,
} from "../api/tauri";
import { useAppStore } from "../stores/app";

const props = defineProps<{ game: GameEntry }>();
const emit = defineEmits<{ close: [] }>();

const { t } = useI18n();
const store = useAppStore();

function normalizeWolfMode(v: string | null | undefined): string | null {
  return v === "isolated_save" ? "isolated_save" : null;
}

function normalizeLaunchMode(m: LaunchMode): LaunchMode {
  return m === "pid" ? "oep" : m;
}

const titleDraft = ref(props.game.title);
const titleError = ref<string | null>(null);
const draft = ref<GameConfig>({
  ...props.game.config,
  launchMode: normalizeLaunchMode(props.game.config.launchMode),
  wolfRuntimeVersion: normalizeWolfMode(props.game.config.wolfRuntimeVersion),
  localeMode: props.game.config.localeMode ?? "auto",
  localeEmulatorPath: props.game.config.localeEmulatorPath ?? null,
  translationLaunchMode: props.game.config.translationLaunchMode ?? "original",
  lookaheadPresetOverride: props.game.config.lookaheadPresetOverride ?? null,
  preloadSceneOverride: props.game.config.preloadSceneOverride ?? null,
});
const proxyStatus = ref<ProxyStatus | null>(null);
const saving = ref(false);

const launchModes: LaunchMode[] = ["oep", "proxy", "wait_external"];
const lookaheadPresets: LookaheadPreset[] = ["off", "light", "balanced", "aggressive"];
const supportedEngines = computed(() => store.engines.filter((e) => e.phase <= 2));
const globalLookaheadPreset = computed<LookaheadPreset>(() => store.aiSettings?.lookaheadPreset ?? "balanced");
const globalPreloadScene = computed<boolean>(() => store.aiSettings?.preloadSceneEnabled ?? false);

async function refreshProxy() {
  proxyStatus.value = await inspectProxyStatus(props.game.workDir);
}

watch(
  () => props.game,
  (g) => {
    titleDraft.value = g.title;
    titleError.value = null;
    draft.value = {
      ...g.config,
      launchMode: normalizeLaunchMode(g.config.launchMode),
      wolfRuntimeVersion: normalizeWolfMode(g.config.wolfRuntimeVersion),
      localeMode: g.config.localeMode ?? "auto",
      localeEmulatorPath: g.config.localeEmulatorPath ?? null,
      translationLaunchMode: g.config.translationLaunchMode ?? "original",
      lookaheadPresetOverride: g.config.lookaheadPresetOverride ?? null,
      preloadSceneOverride: g.config.preloadSceneOverride ?? null,
    };
    void refreshProxy();
  }
);

onMounted(() => {
  void refreshProxy();
  if (!store.aiSettings) {
    void store.refreshTranslationMeta();
  }
});

async function handleUninstallProxy() {
  await uninstallGameProxy(props.game.workDir);
  await refreshProxy();
}

async function handleSave() {
  const nextTitle = titleDraft.value.trim();
  if (!nextTitle) {
    titleError.value = t("library.renameEmptyError");
    return;
  }
  titleError.value = null;
  saving.value = true;
  try {
    if (nextTitle !== props.game.title) {
      await store.renameGame(props.game.id, nextTitle);
    }
    await store.saveGameConfig(props.game.id, {
      ...draft.value,
    });
    emit("close");
  } catch (err) {
    titleError.value = err instanceof Error ? err.message : String(err);
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <div class="fixed inset-0 z-40 flex justify-end bg-black/50 backdrop-blur-xs">
    <div class="flex h-full w-full max-w-lg flex-col border-l border-slate-800 bg-slate-950 shadow-2xl">
      <div class="flex items-center justify-between border-b border-slate-800 px-5 py-4">
        <div class="min-w-0">
          <h2 class="truncate text-base font-semibold text-white">
            {{ t("library.drawerTitle") }} · {{ game.title }}
          </h2>
          <p class="truncate font-mono text-xs text-slate-400">{{ game.exePath }}</p>
        </div>
        <button
          type="button"
          class="rounded-lg p-1.5 text-slate-400 hover:bg-slate-800 hover:text-white"
          @click="emit('close')"
        >
          <X class="h-4 w-4" />
        </button>
      </div>

      <div class="flex-1 space-y-5 overflow-y-auto p-5 text-sm">
        <!-- Game Display Title -->
        <div>
          <label class="mb-1.5 block text-xs font-semibold uppercase tracking-wider text-slate-400">
            {{ t("library.gameTitleLabel") }}
          </label>
          <input
            v-model="titleDraft"
            type="text"
            maxlength="200"
            :placeholder="t('library.gameTitlePlaceholder')"
            class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-sm text-slate-100 outline-none focus:border-indigo-500"
          />
          <p v-if="titleError" class="mt-1 text-xs text-rose-400">{{ titleError }}</p>
        </div>

        <!-- Launch Mode -->
        <div>
          <label class="mb-2 block text-xs font-semibold uppercase tracking-wider text-slate-400">
            {{ t("library.launchMode") }}
          </label>
          <div class="space-y-2">
            <label
              v-for="mode in launchModes"
              :key="mode"
              class="flex cursor-pointer items-center justify-between rounded-lg border px-3.5 py-2.5 transition"
              :class="
                draft.launchMode === mode
                  ? 'border-indigo-500/60 bg-indigo-500/10 text-white'
                  : 'border-slate-800 bg-slate-900/60 text-slate-300 hover:border-slate-700'
              "
            >
              <div class="flex items-center gap-2.5">
                <input
                  v-model="draft.launchMode"
                  type="radio"
                  :value="mode"
                  class="accent-indigo-500"
                />
                <span>{{ t(`library.modes.${mode}`) }}</span>
              </div>
              <span
                v-if="game.packer === 'enigma-virtual-box' && mode === 'proxy'"
                class="rounded bg-amber-500/20 px-2 py-0.5 text-[11px] font-medium text-amber-300"
              >
                {{ t("library.recommended") }}
              </span>
            </label>
          </div>
        </div>

        <!-- Engine Override -->
        <div>
          <label class="mb-1.5 block text-xs font-semibold uppercase tracking-wider text-slate-400">
            {{ t("library.engineOverride") }}
          </label>
          <select
            v-model="draft.engineOverride"
            class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-sm text-slate-100 outline-none focus:border-indigo-500"
          >
            <option :value="null">
              {{ t("library.autoDetected") }} ({{ game.detectedEngine }})
            </option>
            <option v-for="eng in supportedEngines" :key="eng.id" :value="eng.id">
              {{ eng.displayName }} ({{ eng.id }})
            </option>
          </select>
        </div>

        <!-- Pre-Launch Translation Mode & Pre-Translation Overrides -->
        <div
          v-if="isTranslationSupportedEngine(draft.engineOverride || game.detectedEngine)"
          class="space-y-4"
        >
          <div>
            <label class="mb-1.5 block text-xs font-semibold uppercase tracking-wider text-slate-400">
              {{ t("library.translationLaunchLabel") }}
            </label>
            <select
              v-model="draft.translationLaunchMode"
              class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-sm text-slate-100 outline-none focus:border-indigo-500"
            >
              <option
                v-for="tmode in (['original', 'local', 'local-plus-ai'] as TranslationLaunchMode[])"
                :key="tmode"
                :value="tmode"
              >
                {{ t(`library.translationModes.${tmode}`) }} — {{ t(`library.translationLaunchDesc.${tmode}`) }}
              </option>
            </select>
          </div>

          <div>
            <label class="mb-1.5 block text-xs font-semibold uppercase tracking-wider text-slate-400">
              {{ t("library.lookaheadOverrideLabel") }}
            </label>
            <select
              v-model="draft.lookaheadPresetOverride"
              class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-sm text-slate-100 outline-none focus:border-indigo-500"
            >
              <option :value="null">
                {{ t("library.followGlobalDefault", { value: t(`aiProviders.lookaheadPresets.${globalLookaheadPreset}`) }) }}
              </option>
              <option v-for="lp in lookaheadPresets" :key="lp" :value="lp">
                {{ t(`aiProviders.lookaheadPresets.${lp}`) }}
              </option>
            </select>
          </div>

          <div>
            <label class="mb-1.5 block text-xs font-semibold uppercase tracking-wider text-slate-400">
              {{ t("library.preloadSceneOverrideLabel") }}
            </label>
            <select
              v-model="draft.preloadSceneOverride"
              class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-sm text-slate-100 outline-none focus:border-indigo-500"
            >
              <option :value="null">
                {{
                  t("library.followGlobalDefault", {
                    value: globalPreloadScene ? t("library.preloadOptionOn") : t("library.preloadOptionOff"),
                  })
                }}
              </option>
              <option :value="true">{{ t("library.preloadOptionOn") }}</option>
              <option :value="false">{{ t("library.preloadOptionOff") }}</option>
            </select>
          </div>
        </div>

        <!-- Japanese Locale Compatibility -->
        <div>
          <label class="mb-1.5 block text-xs font-semibold uppercase tracking-wider text-slate-400">
            {{ t("library.localeModeLabel") }}
          </label>
          <select
            v-model="draft.localeMode"
            class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-sm text-slate-100 outline-none focus:border-indigo-500"
          >
            <option value="auto">{{ t("library.localeModeAuto") }}</option>
            <option value="force_ja">{{ t("library.localeModeForceJa") }}</option>
            <option value="off">{{ t("library.localeModeOff") }}</option>
          </select>
        </div>

        <!-- WOLF RPG Launch Mode -->
        <div v-if="game.detectedEngine === 'wolf-rpg' || draft.engineOverride === 'wolf-rpg'">
          <label class="mb-1.5 block text-xs font-semibold uppercase tracking-wider text-slate-400">
            {{ t("library.wolfModeLabel") }}
          </label>
          <select
            v-model="draft.wolfRuntimeVersion"
            class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-sm text-slate-100 outline-none focus:border-indigo-500"
          >
            <option :value="null">{{ t("library.wolfModeDefault") }}</option>
            <option value="isolated_save">{{ t("library.wolfModeIsolatedSave") }}</option>
          </select>
        </div>

        <!-- Proxy Status (only shown when relevant) -->
        <div
          v-if="draft.launchMode === 'proxy' || proxyStatus?.deployed || proxyStatus?.foreignConflict"
          class="rounded-lg border border-slate-800 bg-slate-900/60 p-3.5"
        >
          <div class="flex items-center justify-between">
            <span class="text-xs font-semibold uppercase tracking-wider text-slate-400">
              {{ t("library.proxyStatus") }}
            </span>
            <button
              v-if="proxyStatus?.deployed"
              type="button"
              class="flex items-center gap-1 rounded bg-rose-500/20 px-2.5 py-1 text-xs text-rose-300 hover:bg-rose-500/30"
              @click="handleUninstallProxy"
            >
              <Trash2 class="h-3.5 w-3.5" />
              {{ t("library.uninstallProxy") }}
            </button>
          </div>
          <p v-if="proxyStatus?.foreignConflict" class="mt-2 flex items-center gap-2 text-xs text-amber-300">
            <ShieldAlert class="h-4 w-4 shrink-0" />
            {{ t("library.proxyConflict", { name: proxyStatus.foreignConflict }) }}
          </p>
          <p v-else-if="proxyStatus?.deployed" class="mt-2 text-xs text-emerald-300">
            {{ t("library.proxyDeployed") }} ({{ proxyStatus.proxyKind }})
          </p>
          <p v-else class="mt-2 text-xs text-slate-400">
            {{ t("library.proxyClean") }}
          </p>
        </div>
      </div>

      <div class="flex items-center justify-end gap-2.5 border-t border-slate-800 px-5 py-3.5">
        <button
          type="button"
          class="rounded-lg border border-slate-700 px-4 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
          @click="emit('close')"
        >
          {{ t("library.close") }}
        </button>
        <button
          type="button"
          :disabled="saving"
          class="rounded-lg bg-indigo-600 px-4 py-1.5 text-xs font-medium text-white hover:bg-indigo-500 disabled:opacity-50"
          @click="handleSave"
        >
          {{ t("library.saveConfig") }}
        </button>
      </div>
    </div>
  </div>
</template>
