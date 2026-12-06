<script setup lang="ts">
import { onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { X, AlertTriangle, ShieldAlert, Trash2 } from "lucide-vue-next";
import {
  inspectProxyStatus,
  uninstallGameProxy,
  type GameConfig,
  type GameEntry,
  type LaunchMode,
  type ProxyStatus,
} from "../api/tauri";
import { useAppStore } from "../stores/app";

const props = defineProps<{ game: GameEntry }>();
const emit = defineEmits<{ close: [] }>();

const { t } = useI18n();
const store = useAppStore();

function normalizeWolfMode(v: string | null | undefined): string | null {
  return v === "isolated_save" ? "isolated_save" : null;
}

const draft = ref<GameConfig>({
  ...props.game.config,
  wolfRuntimeVersion: normalizeWolfMode(props.game.config.wolfRuntimeVersion),
  localeMode: props.game.config.localeMode ?? "auto",
  localeEmulatorPath: props.game.config.localeEmulatorPath ?? null,
});
const extraArgsText = ref(props.game.config.extraArgs.join(" "));
const proxyStatus = ref<ProxyStatus | null>(null);
const saving = ref(false);

const launchModes: LaunchMode[] = ["oep", "proxy", "pid", "wait_external"];

async function refreshProxy() {
  proxyStatus.value = await inspectProxyStatus(props.game.workDir);
}

watch(
  () => props.game,
  (g) => {
    draft.value = {
      ...g.config,
      wolfRuntimeVersion: normalizeWolfMode(g.config.wolfRuntimeVersion),
      localeMode: g.config.localeMode ?? "auto",
      localeEmulatorPath: g.config.localeEmulatorPath ?? null,
    };
    extraArgsText.value = g.config.extraArgs.join(" ");
    void refreshProxy();
  }
);

onMounted(() => {
  void refreshProxy();
});

async function handleUninstallProxy() {
  await uninstallGameProxy(props.game.workDir);
  await refreshProxy();
}

async function handleSave() {
  saving.value = true;
  try {
    const args = extraArgsText.value
      .split(/\s+/)
      .map((s) => s.trim())
      .filter(Boolean);
    await store.saveGameConfig(props.game.id, {
      ...draft.value,
      extraArgs: args,
    });
    emit("close");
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
            <option v-for="eng in store.engines" :key="eng.id" :value="eng.id">
              {{ eng.displayName }} ({{ eng.id }})
            </option>
          </select>
        </div>

        <!-- Japanese Locale Compatibility -->
        <div class="space-y-2">
          <label class="block text-xs font-semibold uppercase tracking-wider text-slate-400">
            日区语言 / Shift-JIS 兼容模式
          </label>
          <select
            v-model="draft.localeMode"
            class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-sm text-slate-100 outline-none focus:border-indigo-500"
          >
            <option value="auto">智能自动识别（检测到日文游戏自动启用 CP932 / ja-JP，推荐）</option>
            <option value="force_ja">强制日区兼容（内置 CP932 转区 + --lang=ja）</option>
            <option value="off">关闭日区兼容</option>
          </select>
          <div>
            <label class="mb-1 block text-[11px] text-slate-400">
              可选：外部 Locale Emulator (LEProc.exe) 路径（留空则使用零依赖内置转区）
            </label>
            <input
              v-model="draft.localeEmulatorPath"
              type="text"
              placeholder="C:\Tools\LocaleEmulator\LEProc.exe"
              class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-1.5 font-mono text-xs text-slate-100 outline-none focus:border-indigo-500"
            />
          </div>
        </div>

        <!-- Official WOLF Runtime Mode -->
        <div v-if="game.detectedEngine === 'wolf-rpg' || draft.engineOverride === 'wolf-rpg'">
          <label class="mb-1.5 block text-xs font-semibold uppercase tracking-wider text-slate-400">
            WOLF RPG 运行模式
          </label>
          <select
            v-model="draft.wolfRuntimeVersion"
            class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-sm text-slate-100 outline-none focus:border-indigo-500"
          >
            <option :value="null">默认：直连原版 exe（使用游戏原版 Save/ 存档，零兼容性问题，推荐）</option>
            <option value="isolated_save">可选：存档隔离至 Save_Gemikami（首次自动从 Save/ 复制初始存档）</option>
          </select>
        </div>

        <!-- Glossary Path -->
        <div>
          <label class="mb-1.5 block text-xs font-semibold uppercase tracking-wider text-slate-400">
            {{ t("library.glossaryPath") }}
          </label>
          <input
            v-model="draft.glossaryPath"
            type="text"
            placeholder="D:\Games\MyRPG\ManualTransFile.json"
            class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-indigo-500"
          />
        </div>

        <!-- Extra Args -->
        <div>
          <label class="mb-1.5 block text-xs font-semibold uppercase tracking-wider text-slate-400">
            {{ t("library.extraArgs") }}
          </label>
          <input
            v-model="extraArgsText"
            type="text"
            placeholder="--force-color-profile=srgb"
            class="w-full rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-indigo-500"
          />
        </div>

        <!-- Proxy Status -->
        <div class="rounded-lg border border-slate-800 bg-slate-900/60 p-3.5">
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

        <!-- Warnings -->
        <div v-if="game.warnings.length > 0" class="space-y-2">
          <div class="text-xs font-semibold uppercase tracking-wider text-slate-400">
            {{ t("library.warnings") }}
          </div>
          <div
            v-for="w in game.warnings"
            :key="w.code"
            class="flex items-start gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 p-3 text-xs text-amber-200"
          >
            <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
            <div>
              <div class="font-mono font-semibold">{{ w.code }}</div>
              <div class="mt-0.5 text-amber-100/90">{{ w.message }}</div>
            </div>
          </div>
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
