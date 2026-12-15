<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { RefreshCw, Check } from "lucide-vue-next";
import { rpcCall } from "../../api/tauri";
import JsonTreeNode from "./JsonTreeNode.vue";

const props = defineProps<{ sessionId: string }>();
const { t } = useI18n();

const snapshot = ref<Record<string, unknown> | null>(null);
const pendingPatches = ref<Record<string, unknown>>({});
const search = ref("");
const statusMsg = ref<string | null>(null);
const actionError = ref<string | null>(null);

async function refreshData() {
  actionError.value = null;
  statusMsg.value = null;
  try {
    snapshot.value = await rpcCall<Record<string, unknown>>(props.sessionId, "data.snapshot", {});
    pendingPatches.value = {};
    statusMsg.value = t("workspace.dataInspector.refreshed");
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

onMounted(() => {
  void refreshData();
});

function setNested(obj: Record<string, unknown>, path: string, val: unknown) {
  const parts = path.split(".");
  let cur: Record<string, unknown> = obj;
  for (let i = 0; i < parts.length - 1; i++) {
    const next = cur[parts[i]];
    if (!next || typeof next !== "object") return;
    cur = next as Record<string, unknown>;
  }
  cur[parts[parts.length - 1]] = val;
}

function handlePatch(path: string, val: unknown) {
  if (snapshot.value) {
    setNested(snapshot.value, path, val);
  }
  pendingPatches.value[path] = val;
  statusMsg.value = t("workspace.dataInspector.pendingPatches", { count: Object.keys(pendingPatches.value).length });
}

async function applyToGame() {
  actionError.value = null;
  const entries = Object.entries(pendingPatches.value);
  if (entries.length === 0) return;
  try {
    for (const [path, value] of entries) {
      await rpcCall(props.sessionId, "data.applyPatch", { path, value });
    }
    pendingPatches.value = {};
    statusMsg.value = t("workspace.dataInspector.appliedPatches", { count: entries.length });
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}
</script>

<template>
  <div class="space-y-3 text-xs">
    <div v-if="actionError" class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-rose-300">
      {{ actionError }}
    </div>

    <div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-900/60 p-3">
      <input
        v-model="search"
        type="text"
        :placeholder="t('workspace.dataInspector.searchPlaceholder')"
        class="w-64 rounded-lg border border-slate-800 bg-slate-950 px-3 py-1.5 text-white outline-none focus:border-indigo-500"
      />
      <div class="flex items-center gap-2">
        <span v-if="statusMsg" class="text-emerald-300">{{ statusMsg }}</span>
        <button type="button" class="inline-flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-800 px-3 py-1.5 text-slate-200 hover:bg-slate-700" @click="refreshData">
          <RefreshCw class="h-3.5 w-3.5" /> {{ t("workspace.dataInspector.refreshBtn") }}
        </button>
        <button
          type="button"
          :disabled="Object.keys(pendingPatches).length === 0"
          class="inline-flex items-center gap-1 rounded-lg bg-indigo-600 px-3 py-1.5 font-medium text-white hover:bg-indigo-500 disabled:opacity-40"
          @click="applyToGame"
        >
          <Check class="h-3.5 w-3.5" /> {{ t("workspace.dataInspector.applyBtn") }}
        </button>
      </div>
    </div>

    <div v-if="snapshot" class="max-h-[460px] overflow-auto rounded-xl border border-slate-800 bg-slate-950 p-3">
      <JsonTreeNode
        v-for="(v, k) in snapshot"
        :key="k"
        :label="String(k)"
        :value="v"
        :path="String(k)"
        :search-query="search"
        :depth="0"
        @patch="handlePatch"
      />
    </div>
  </div>
</template>
