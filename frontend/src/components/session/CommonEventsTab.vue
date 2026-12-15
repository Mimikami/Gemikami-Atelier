<script setup lang="ts">
import { onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Play, Code } from "lucide-vue-next";
import { rpcCall } from "../../api/tauri";

const props = defineProps<{ sessionId: string; formatName: (raw: string) => string }>();
const { t } = useI18n();

interface CommonEventSummary {
  id: number;
  name: string;
  trigger: number;
  switchId: number;
  commandCount: number;
}

const query = ref("");
const entries = ref<CommonEventSummary[]>([]);
const inspecting = ref<{ id: number; name: string; commands: { index: number; summary: string }[] } | null>(null);
const actionError = ref<string | null>(null);

async function load() {
  actionError.value = null;
  try {
    const res = await rpcCall<{ total: number; entries: CommonEventSummary[] }>(
      props.sessionId,
      "commonEvents.list",
      { query: query.value }
    );
    entries.value = res.entries;
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

onMounted(() => {
  void load();
});
watch(query, () => {
  void load();
});

async function inspectEvent(id: number) {
  inspecting.value = await rpcCall(props.sessionId, "commonEvents.detail", { id });
}

async function runEvent(id: number) {
  await rpcCall(props.sessionId, "commonEvents.run", { id });
}
</script>

<template>
  <div class="space-y-4 text-xs">
    <div v-if="actionError" class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-rose-300">
      {{ actionError }}
    </div>

    <div class="flex items-center justify-between gap-2">
      <input
        v-model="query"
        type="text"
        :placeholder="t('workspace.commonEvents.searchPlaceholder')"
        class="w-72 rounded-lg border border-slate-800 bg-slate-950 px-3 py-1.5 text-white outline-none focus:border-indigo-500"
      />
      <span class="text-slate-400">{{ t("workspace.commonEvents.totalCount", { count: entries.length }) }}</span>
    </div>

    <div v-if="inspecting" class="rounded-xl border border-indigo-500/30 bg-slate-900/70 p-3 space-y-2">
      <div class="flex items-center justify-between">
        <span class="font-semibold text-indigo-200">{{ t("workspace.commonEvents.interpreterTitle", { id: inspecting.id, name: inspecting.name }) }}</span>
        <button type="button" class="text-slate-400 hover:text-white" @click="inspecting = null">{{ t("workspace.close") }}</button>
      </div>
      <div class="max-h-52 overflow-auto rounded bg-slate-950 p-2.5 font-mono text-[11px] space-y-0.5 text-slate-300">
        <div v-for="c in inspecting.commands" :key="c.index">[{{ c.index }}] {{ c.summary }}</div>
      </div>
    </div>

    <div class="max-h-[440px] overflow-auto rounded-xl border border-slate-800 bg-slate-900/50 divide-y divide-slate-800/60">
      <div v-for="ce in entries" :key="ce.id" class="flex items-center justify-between px-3 py-2 hover:bg-slate-800/40">
        <div class="flex items-center gap-2 min-w-0">
          <button type="button" class="inline-flex items-center gap-1 rounded border border-slate-700 bg-slate-800 px-2 py-0.5 text-slate-200 hover:bg-slate-700" @click="inspectEvent(ce.id)">
            <Code class="h-3 w-3" /> {{ t("workspace.commonEvents.interpreterBtn") }}
          </button>
          <span class="truncate text-slate-100">{{ ce.id }}: {{ formatName(ce.name) || "-" }}</span>
        </div>
        <div class="flex items-center gap-3 shrink-0">
          <span class="font-mono text-slate-400">{{ t("workspace.commonEvents.lengthLabel", { len: String(ce.commandCount).padStart(4, "0") }) }}</span>
          <button type="button" class="inline-flex items-center gap-1 rounded bg-emerald-700/80 px-2 py-0.5 text-white hover:bg-emerald-600" @click="runEvent(ce.id)">
            <Play class="h-3 w-3" /> {{ t("workspace.commonEvents.executeBtn") }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
