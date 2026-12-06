<script setup lang="ts">
import { ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Search, FileJson } from "lucide-vue-next";
import { useAppStore } from "../stores/app";
import type { GlossaryDisplayMode } from "../api/tauri";

const { t } = useI18n();
const store = useAppStore();

const filePath = ref("");
const rawJson = ref('{\n  "MTool_Meta_DO_NOT_REMOVE": "1",\n  "ポーション": "治疗药水",\n  "金の剣": "黄金之剑",\n  "魔王の鍵": "魔王钥匙"\n}');
const query = ref("");
const activeSource = ref<"file" | "text">("text");

const modes: GlossaryDisplayMode[] = ["original", "translated", "bilingual"];

async function runPreview() {
  if (activeSource.value === "file" && filePath.value.trim()) {
    await store.loadGlossaryFromFile(filePath.value.trim(), query.value);
  } else {
    await store.loadGlossaryFromText(rawJson.value, query.value);
  }
}

watch([() => store.glossaryMode, query], () => {
  if (store.glossaryPreview) {
    void runPreview();
  }
});
</script>

<template>
  <div class="space-y-5">
    <div>
      <h1 class="text-xl font-semibold text-white">{{ t("glossary.title") }}</h1>
      <p class="mt-1 text-sm text-slate-400">{{ t("glossary.subtitle") }}</p>
    </div>

    <!-- Display Mode Switcher -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="flex items-center gap-2">
        <button
          v-for="m in modes"
          :key="m"
          type="button"
          class="rounded-lg px-3.5 py-1.5 text-xs font-medium transition-colors"
          :class="
            store.glossaryMode === m
              ? 'bg-indigo-600 text-white'
              : 'border border-slate-800 bg-slate-900 text-slate-300 hover:bg-slate-800'
          "
          @click="store.glossaryMode = m"
        >
          {{ t(`glossary.modes.${m}`) }}
        </button>
      </div>

      <div class="relative w-full sm:w-64">
        <Search class="pointer-events-none absolute top-2 left-3 h-4 w-4 text-slate-500" />
        <input
          v-model="query"
          type="text"
          :placeholder="t('glossary.searchPlaceholder')"
          class="w-full rounded-lg border border-slate-800 bg-slate-900 py-1.5 pr-3 pl-9 text-xs text-slate-100 outline-none focus:border-indigo-500"
        />
      </div>
    </div>

    <!-- File loader -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/50 p-4 space-y-3">
      <div class="flex flex-col gap-2 sm:flex-row">
        <input
          v-model="filePath"
          type="text"
          :placeholder="t('glossary.filePlaceholder')"
          class="flex-1 rounded-lg border border-slate-800 bg-slate-950 px-3 py-1.5 font-mono text-xs text-slate-100 outline-none focus:border-indigo-500"
        />
        <button
          type="button"
          class="flex shrink-0 items-center justify-center gap-1.5 rounded-lg border border-slate-700 px-3.5 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
          @click="activeSource = 'file'; runPreview()"
        >
          <FileJson class="h-3.5 w-3.5" />
          {{ t("glossary.loadFile") }}
        </button>
      </div>

      <div class="text-xs text-slate-400">{{ t("glossary.pasteLabel") }}</div>
      <textarea
        v-model="rawJson"
        rows="4"
        class="w-full rounded-lg border border-slate-800 bg-slate-950 p-2.5 font-mono text-xs text-slate-200 outline-none focus:border-indigo-500"
      />
      <div class="flex items-center justify-between">
        <p v-if="store.glossaryError" class="font-mono text-xs text-rose-400">{{ store.glossaryError }}</p>
        <span v-else-if="store.glossaryPreview" class="text-xs text-slate-400">
          {{ t("glossary.stats", { total: store.glossaryPreview.totalEntries, matched: store.glossaryPreview.matchedEntries }) }}
        </span>
        <span v-else />
        <button
          type="button"
          class="rounded-lg bg-indigo-600 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-indigo-500"
          @click="activeSource = 'text'; runPreview()"
        >
          {{ t("glossary.previewBtn") }}
        </button>
      </div>
    </div>

    <!-- Preview Table -->
    <div v-if="store.glossaryPreview" class="overflow-hidden rounded-xl border border-slate-800 bg-slate-900/40">
      <table class="w-full text-left text-xs">
        <thead class="border-b border-slate-800 bg-slate-900/80 text-slate-400">
          <tr>
            <th class="px-4 py-2.5">{{ t("glossary.colOriginal") }}</th>
            <th class="px-4 py-2.5">{{ t("glossary.colFormatted") }}</th>
          </tr>
        </thead>
        <tbody class="divide-y divide-slate-800/70">
          <tr v-for="row in store.glossaryPreview.rows" :key="row.original" class="hover:bg-slate-800/30">
            <td class="px-4 py-2 font-mono text-slate-300">{{ row.original }}</td>
            <td class="px-4 py-2 text-indigo-200">{{ row.formatted }}</td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</template>
