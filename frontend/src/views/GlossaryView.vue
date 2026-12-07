<script setup lang="ts">
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import { Languages, Cpu, FileJson } from "lucide-vue-next";
import TranslationWorkbenchTab from "../components/translation/TranslationWorkbenchTab.vue";
import AiProvidersTab from "../components/translation/AiProvidersTab.vue";
import GlossaryPreviewTab from "../components/translation/GlossaryPreviewTab.vue";

const { t } = useI18n();
const subTab = ref<"workbench" | "providers" | "glossary">("workbench");
</script>

<template>
  <div class="space-y-5">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div>
        <h1 class="text-xl font-semibold text-white">{{ t("translation.hubTitle") }}</h1>
        <p class="mt-1 text-sm text-slate-400">{{ t("translation.hubSubtitle") }}</p>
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
          <Languages class="h-3.5 w-3.5" />
          {{ t("translation.tabs.workbench") }}
        </button>
        <button
          type="button"
          class="inline-flex shrink-0 whitespace-nowrap items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors"
          :class="
            subTab === 'providers'
              ? 'bg-indigo-600 text-white'
              : 'text-slate-300 hover:bg-slate-800'
          "
          @click="subTab = 'providers'"
        >
          <Cpu class="h-3.5 w-3.5" />
          {{ t("translation.tabs.providers") }}
        </button>
        <button
          type="button"
          class="inline-flex shrink-0 whitespace-nowrap items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors"
          :class="
            subTab === 'glossary'
              ? 'bg-indigo-600 text-white'
              : 'text-slate-300 hover:bg-slate-800'
          "
          @click="subTab = 'glossary'"
        >
          <FileJson class="h-3.5 w-3.5" />
          {{ t("translation.tabs.glossary") }}
        </button>
      </div>
    </div>

    <TranslationWorkbenchTab v-if="subTab === 'workbench'" />
    <AiProvidersTab v-else-if="subTab === 'providers'" />
    <GlossaryPreviewTab v-else />
  </div>
</template>
