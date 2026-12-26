<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { PackageOpen, KeyRound, History } from "lucide-vue-next";
import {
  unpackGetSettings,
  unpackListEngines,
  unpackSaveSettings,
  type UnpackEngineInfo,
  type UnpackSettings,
} from "../api/tauri";
import UnpackWorkbenchTab from "../components/unpacker/UnpackWorkbenchTab.vue";
import UnpackDictionaryTab from "../components/unpacker/UnpackDictionaryTab.vue";
import UnpackHistoryEnginesTab from "../components/unpacker/UnpackHistoryEnginesTab.vue";

const { t } = useI18n();
const subTab = ref<"workbench" | "dictionary" | "history">("workbench");

const defaultSettings: UnpackSettings = {
  autoSavePassword: true,
  autoSubfolder: true,
  folderNamingMode: "same",
  conflictPolicy: "overwrite",
  recursiveExtract: true,
  maxDepth: 5,
  useCustomOutputDir: false,
  customOutputDir: "",
  allowPackageUnpack: false,
  custom7zPath: "",
  customUnrarPath: "",
  customWinrarPath: "",
  customMkvextractPath: "",
};

const settings = ref<UnpackSettings>({ ...defaultSettings });
const engines = ref<UnpackEngineInfo[]>([]);

async function refreshMeta() {
  try {
    settings.value = await unpackGetSettings();
  } catch {
    // non-tauri preview fallback
  }
  try {
    engines.value = await unpackListEngines();
  } catch {
    engines.value = [];
  }
}

async function handleSaveSettings(next: UnpackSettings) {
  settings.value = await unpackSaveSettings(next);
  engines.value = await unpackListEngines();
}

async function handleSettingsSaved(saved: UnpackSettings) {
  settings.value = saved;
  try {
    engines.value = await unpackListEngines();
  } catch {
    // ignore transient engine refresh errors
  }
}

onMounted(() => {
  void refreshMeta();
});
</script>

<template>
  <div class="space-y-5">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div>
        <h1 class="text-xl font-semibold text-white">{{ t("unpacker.hubTitle") }}</h1>
        <p class="mt-1 text-sm text-slate-400">{{ t("unpacker.hubSubtitle") }}</p>
      </div>

      <div class="flex shrink-0 items-center gap-1 rounded-xl border border-slate-800 bg-slate-900/70 p-1">
        <button
          type="button"
          class="inline-flex shrink-0 whitespace-nowrap items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors"
          :class="
            subTab === 'workbench'
              ? 'bg-indigo-600 text-white'
              : 'text-slate-300 hover:bg-slate-800'
          "
          @click="subTab = 'workbench'"
        >
          <PackageOpen class="h-3.5 w-3.5" />
          {{ t("unpacker.tabs.workbench") }}
        </button>
        <button
          type="button"
          class="inline-flex shrink-0 whitespace-nowrap items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors"
          :class="
            subTab === 'dictionary'
              ? 'bg-indigo-600 text-white'
              : 'text-slate-300 hover:bg-slate-800'
          "
          @click="subTab = 'dictionary'"
        >
          <KeyRound class="h-3.5 w-3.5" />
          {{ t("unpacker.tabs.dictionary") }}
        </button>
        <button
          type="button"
          class="inline-flex shrink-0 whitespace-nowrap items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors"
          :class="
            subTab === 'history'
              ? 'bg-indigo-600 text-white'
              : 'text-slate-300 hover:bg-slate-800'
          "
          @click="subTab = 'history'"
        >
          <History class="h-3.5 w-3.5" />
          {{ t("unpacker.tabs.history") }}
        </button>
      </div>
    </div>

    <UnpackWorkbenchTab
      v-if="subTab === 'workbench'"
      :settings="settings"
      @save-settings="handleSaveSettings"
      @settings-saved="handleSettingsSaved"
    />
    <UnpackDictionaryTab
      v-else-if="subTab === 'dictionary'"
      :settings="settings"
      @save-settings="handleSaveSettings"
    />
    <UnpackHistoryEnginesTab
      v-else
      :settings="settings"
      :engines="engines"
      @save-settings="handleSaveSettings"
      @refresh-engines="refreshMeta"
    />
  </div>
</template>
