<script setup lang="ts">
import { onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { ChevronRight, Lock, Play, Plus, RefreshCw, RotateCcw, Save, Search, Terminal, Trash2 } from "lucide-vue-next";
import { rpcCall, type LockRule } from "../../api/tauri";

const props = defineProps<{ sessionId: string; capabilities: string[] }>();
const { t } = useI18n();

type RenpyScope = "store" | "persistent" | "config";
interface StoreEntry {
  key: string;
  path?: string;
  value: unknown;
  type: string;
  expandable?: boolean;
  childCount?: number;
}
interface RenpyStatus {
  version: string;
  title: string;
  currentLabel: string;
  developer: boolean;
  console: boolean;
  skipping: boolean;
  autoForward: boolean;
  activeLockCount: number;
}

const status = ref<RenpyStatus | null>(null);
const scope = ref<RenpyScope>("store");
const currentPath = ref("");
const showEngineObjects = ref(false);
const query = ref("");
const valueFilter = ref("");
const scanKeys = ref<string[] | null>(null);
const entries = ref<StoreEntry[]>([]);
const total = ref(0);
const drafts = ref<Record<string, string>>({});
const activeLocks = ref<Set<string>>(new Set());

const newKey = ref("");
const newVal = ref("");

const labelQuery = ref("");
const labels = ref<{ label: string }[]>([]);
const scriptCode = ref("gold + 100");
const scriptOutput = ref<string | null>(null);
const actionError = ref<string | null>(null);

async function refreshStatus() {
  try {
    status.value = await rpcCall<RenpyStatus>(props.sessionId, "renpy.status", {});
  } catch (e) {
    actionError.value = e instanceof Error ? e.message : String(e);
  }
}

async function refreshLocks() {
  if (!props.capabilities.includes("locks")) return;
  const list = await rpcCall<LockRule[]>(props.sessionId, "lock.list", {});
  activeLocks.value = new Set(list.filter((l) => l.enabled).map((l) => l.id));
}

async function loadScope() {
  actionError.value = null;
  try {
    const params: Record<string, unknown> = {
      scope: scope.value,
      path: currentPath.value,
      showEngineObjects: showEngineObjects.value,
      query: query.value,
      limit: 200,
    };
    if (scanKeys.value !== null) params.keys = scanKeys.value;
    const res = await rpcCall<{ scope: string; path?: string; total: number; entries: StoreEntry[] }>(props.sessionId, "store.list", params);
    entries.value = res.entries;
    total.value = res.total;
    const nextDrafts: Record<string, string> = {};
    for (const item of res.entries) {
      const k = item.path || item.key;
      nextDrafts[k] = item.value === null ? "null" : String(item.value);
    }
    drafts.value = nextDrafts;
    await refreshLocks();
  } catch (e) {
    actionError.value = e instanceof Error ? e.message : String(e);
  }
}

async function loadLabels() {
  try {
    const res = await rpcCall<{ total: number; entries: { label: string }[] }>(props.sessionId, "adv.labels", {
      query: labelQuery.value,
    });
    labels.value = res.entries;
  } catch (_) {}
}

onMounted(async () => {
  await refreshStatus();
  await loadScope();
  await loadLabels();
});

watch(scope, () => {
  currentPath.value = "";
  scanKeys.value = null;
  void loadScope();
});

watch([query, showEngineObjects, currentPath], () => {
  scanKeys.value = null;
  void loadScope();
});

async function scanValues(isNext: boolean) {
  const vf = valueFilter.value.trim();
  if (!vf) return;
  const params: Record<string, unknown> = { scope: scope.value, valueFilter: vf, limit: 500 };
  if (isNext && scanKeys.value !== null) params.keys = scanKeys.value;
  const res = await rpcCall<{ total: number; entries: StoreEntry[] }>(props.sessionId, "store.list", params);
  scanKeys.value = res.entries.map((x) => x.key);
  entries.value = res.entries.slice(0, 200);
  total.value = res.total;
  const nextDrafts: Record<string, string> = {};
  for (const item of entries.value) {
    nextDrafts[item.key] = item.value === null ? "null" : String(item.value);
  }
  drafts.value = nextDrafts;
}

function resetScan() {
  valueFilter.value = "";
  scanKeys.value = null;
  void loadScope();
}

async function saveKey(item: StoreEntry) {
  const fullKey = item.path || (currentPath.value ? `${currentPath.value}.${item.key}` : item.key);
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "store.set", {
      scope: scope.value,
      key: fullKey,
      value: drafts.value[fullKey] ?? "",
    });
    await loadScope();
  } catch (e) {
    actionError.value = e instanceof Error ? e.message : String(e);
  }
}

async function addNewKey() {
  if (!newKey.value.trim()) return;
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "store.set", {
      scope: scope.value,
      path: currentPath.value,
      key: newKey.value.trim(),
      value: newVal.value,
    });
    newKey.value = "";
    newVal.value = "";
    await loadScope();
  } catch (e) {
    actionError.value = e instanceof Error ? e.message : String(e);
  }
}

async function removeKey(item: StoreEntry) {
  const fullKey = item.path || (currentPath.value ? `${currentPath.value}.${item.key}` : item.key);
  await rpcCall(props.sessionId, "store.delete", { scope: scope.value, key: fullKey });
  await loadScope();
}

async function toggleLock(entry: StoreEntry) {
  const fullKey = entry.path || (currentPath.value ? `${currentPath.value}.${entry.key}` : entry.key);
  const id = `renpy_${scope.value}_${fullKey}`;
  if (activeLocks.value.has(id)) {
    await rpcCall(props.sessionId, "lock.remove", { id });
  } else {
    const raw = drafts.value[fullKey] ?? String(entry.value ?? 0);
    const num = Number(raw);
    await rpcCall(props.sessionId, "lock.set", {
      rule: {
        id,
        targetKind: "storeKey",
        targetPath: { scope: scope.value, key: fullKey },
        mode: "exact",
        value: !isNaN(num) && raw.trim() !== "" ? num : raw,
        enabled: true,
      },
    });
  }
  await refreshLocks();
}

function drillInto(entry: StoreEntry) {
  currentPath.value = entry.path || (currentPath.value ? `${currentPath.value}.${entry.key}` : entry.key);
  query.value = "";
}

function navigateToBreadcrumb(idx: number) {
  if (idx < 0) {
    currentPath.value = "";
  } else {
    const parts = currentPath.value.split(".").filter(Boolean);
    currentPath.value = parts.slice(0, idx + 1).join(".");
  }
}

async function advAction(action: string, extra: Record<string, unknown> = {}) {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "adv.control", { action, ...extra });
    await refreshStatus();
  } catch (e) {
    actionError.value = e instanceof Error ? e.message : String(e);
  }
}

async function runEval() {
  actionError.value = null;
  try {
    const res = await rpcCall<{ result: unknown; resultType: string }>(props.sessionId, "script.eval", {
      code: scriptCode.value,
    });
    scriptOutput.value = `[${res.resultType}] ${String(res.result)}`;
    await loadScope();
  } catch (e) {
    scriptOutput.value = e instanceof Error ? e.message : String(e);
  }
}
</script>

<template>
  <div class="space-y-4 text-xs">
    <div v-if="actionError" class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-rose-200">
      {{ actionError }}
    </div>

    <!-- Top Status & Quick Controls -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex flex-wrap items-center gap-2">
          <span class="rounded bg-indigo-500/20 px-2 py-0.5 font-semibold text-indigo-300">{{ status?.version || "Ren'Py" }}</span>
          <span class="text-slate-400">{{ t("phase2.currentLabel") }}: <strong class="font-mono text-white">{{ status?.currentLabel || "-" }}</strong></span>
        </div>
        <button type="button" class="inline-flex items-center gap-1 rounded border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800" @click="refreshStatus(); loadScope();">
          <RefreshCw class="h-3.5 w-3.5" /> {{ t("workspace.refresh") }}
        </button>
      </div>

      <div class="flex flex-wrap gap-2">
        <button type="button" class="rounded-lg border px-2.5 py-1 transition" :class="status?.developer ? 'border-emerald-500/50 bg-emerald-500/15 text-emerald-300' : 'border-slate-700 text-slate-300 hover:bg-slate-800'" @click="advAction('toggleDeveloper')">
          {{ t("phase2.developerMode") }}: {{ status?.developer ? "ON" : "OFF" }}
        </button>
        <button type="button" class="rounded-lg border px-2.5 py-1 transition" :class="status?.console ? 'border-emerald-500/50 bg-emerald-500/15 text-emerald-300' : 'border-slate-700 text-slate-300 hover:bg-slate-800'" @click="advAction('toggleConsole')">
          {{ t("phase2.pyConsole") }}: {{ status?.console ? "ON" : "OFF" }}
        </button>
        <button type="button" class="rounded-lg border px-2.5 py-1 transition" :class="status?.skipping ? 'border-amber-500/50 bg-amber-500/15 text-amber-300' : 'border-slate-700 text-slate-300 hover:bg-slate-800'" @click="advAction('toggleSkip')">
          {{ t("phase2.skipMode") }}
        </button>
        <button type="button" class="rounded-lg border px-2.5 py-1 transition" :class="status?.autoForward ? 'border-amber-500/50 bg-amber-500/15 text-amber-300' : 'border-slate-700 text-slate-300 hover:bg-slate-800'" @click="advAction('toggleAuto')">
          {{ t("phase2.autoMode") }}
        </button>
        <button type="button" class="rounded-lg border border-slate-700 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="advAction('rollback')">
          {{ t("phase2.rollback") }}
        </button>
        <button type="button" class="rounded-lg border border-slate-700 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="advAction('quicksave')">
          {{ t("phase2.quickSave") }}
        </button>
        <button type="button" class="rounded-lg border border-slate-700 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="advAction('quickload')">
          {{ t("phase2.quickLoad") }}
        </button>
      </div>
    </div>

    <!-- Scope KV Store -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex gap-1.5">
          <button v-for="sc in (['store', 'persistent', 'config'] as RenpyScope[])" :key="sc" type="button" class="rounded-lg px-3 py-1 font-medium transition" :class="scope === sc ? 'bg-indigo-600 text-white' : 'border border-slate-700 text-slate-300 hover:bg-slate-800'" @click="scope = sc">
            {{ sc }}
          </button>
        </div>
        <div class="flex items-center gap-3">
          <label class="inline-flex items-center gap-1.5 text-slate-300 cursor-pointer">
            <input v-model="showEngineObjects" type="checkbox" class="rounded border-slate-600 bg-slate-900" />
            {{ t("phase2.showEngineObjects") }}
          </label>
          <span class="text-slate-400">{{ total }} {{ t("phase2.entriesCount") }}</span>
        </div>
      </div>

      <!-- Breadcrumb Bar -->
      <div class="flex flex-wrap items-center gap-1 rounded-lg border border-slate-800 bg-slate-950/70 px-2.5 py-1.5 font-mono text-[11px]">
        <button type="button" class="text-indigo-300 hover:underline" @click="navigateToBreadcrumb(-1)">{{ scope }}</button>
        <template v-for="(seg, idx) in currentPath.split('.').filter(Boolean)" :key="idx">
          <span class="text-slate-500">/</span>
          <button type="button" class="text-indigo-300 hover:underline" @click="navigateToBreadcrumb(idx)">{{ seg }}</button>
        </template>
      </div>

      <div class="flex flex-wrap gap-2">
        <div class="relative flex-1 min-w-[180px]">
          <Search class="pointer-events-none absolute left-2.5 top-2 h-3.5 w-3.5 text-slate-500" />
          <input v-model="query" type="text" :placeholder="t('phase2.searchKey')" class="w-full rounded-lg border border-slate-700 bg-slate-950 pl-8 pr-3 py-1.5 text-slate-200" />
        </div>
        <input v-model="valueFilter" type="text" :placeholder="t('phase2.scanValue')" class="w-36 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-200" />
        <button type="button" class="rounded-lg border border-slate-700 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="scanValues(false)">{{ t("phase2.firstScan") }}</button>
        <button type="button" class="rounded-lg border border-slate-700 px-2.5 py-1 text-slate-200 hover:bg-slate-800" :disabled="scanKeys === null" @click="scanValues(true)">{{ t("phase2.nextScan") }}</button>
        <button type="button" class="rounded-lg border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800" @click="resetScan"><RotateCcw class="h-3.5 w-3.5" /></button>
      </div>

      <div class="flex flex-wrap gap-2 items-center border-t border-slate-800 pt-2">
        <input v-model="newKey" type="text" :placeholder="t('phase2.newKey')" class="w-44 rounded border border-slate-700 bg-slate-950 px-2.5 py-1 font-mono text-slate-200" />
        <input v-model="newVal" type="text" :placeholder="t('phase2.newValue')" class="flex-1 min-w-[160px] rounded border border-slate-700 bg-slate-950 px-2.5 py-1 font-mono text-slate-200" />
        <button type="button" class="inline-flex items-center gap-1 rounded bg-indigo-600 px-3 py-1 font-medium text-white hover:bg-indigo-500" @click="addNewKey">
          <Plus class="h-3.5 w-3.5" /> {{ t("phase2.addOrSet") }}
        </button>
      </div>

      <div class="max-h-80 overflow-y-auto rounded-lg border border-slate-800 bg-slate-950/60">
        <table class="w-full text-left">
          <thead class="sticky top-0 bg-slate-900 text-slate-400 border-b border-slate-800">
            <tr>
              <th class="px-3 py-2">{{ t("phase2.key") }}</th>
              <th class="px-3 py-2">{{ t("phase2.type") }}</th>
              <th class="px-3 py-2">{{ t("workspace.value") }}</th>
              <th class="px-3 py-2 text-right">{{ t("workspace.actions") }}</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-slate-800/60">
            <tr v-for="item in entries" :key="item.path || item.key">
              <td class="px-3 py-1.5 font-mono text-slate-200">{{ item.key }}</td>
              <td class="px-3 py-1.5 text-slate-400">{{ item.type }}</td>
              <td class="px-3 py-1.5">
                <button
                  v-if="item.expandable"
                  type="button"
                  class="inline-flex items-center gap-1 rounded border border-indigo-500/40 bg-indigo-500/10 px-2.5 py-1 font-mono text-indigo-300 hover:bg-indigo-500/20"
                  @click="drillInto(item)"
                >
                  <span>{{ item.value }}</span>
                  <span class="text-slate-400">({{ item.childCount ?? 0 }})</span>
                  <ChevronRight class="h-3.5 w-3.5" />
                </button>
                <input
                  v-else
                  v-model="drafts[item.path || item.key]"
                  type="text"
                  class="w-full rounded border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-white"
                  @keydown.enter="saveKey(item)"
                />
              </td>
              <td class="px-3 py-1.5 text-right whitespace-nowrap space-x-1">
                <button v-if="!item.expandable" type="button" class="inline-flex items-center rounded border border-indigo-500/40 px-2 py-1 text-indigo-300 hover:bg-indigo-500/20" @click="saveKey(item)">
                  <Save class="h-3 w-3" />
                </button>
                <button v-if="!item.expandable" type="button" class="inline-flex items-center rounded border px-2 py-1" :class="activeLocks.has(`renpy_${scope}_${item.path || item.key}`) ? 'border-amber-500 bg-amber-500/20 text-amber-300' : 'border-slate-700 text-slate-400 hover:bg-slate-800'" @click="toggleLock(item)">
                  <Lock class="h-3 w-3" />
                </button>
                <button type="button" class="inline-flex items-center rounded border border-rose-500/30 px-2 py-1 text-rose-300 hover:bg-rose-500/15" @click="removeKey(item)">
                  <Trash2 class="h-3 w-3" />
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <!-- Label Jumper + Python Eval -->
    <div class="grid gap-4 lg:grid-cols-2">
      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-2">
        <div class="flex items-center justify-between">
          <h3 class="font-semibold text-slate-200">{{ t("phase2.labelJumper") }}</h3>
          <input v-model="labelQuery" type="text" :placeholder="t('phase2.searchLabel')" class="w-40 rounded border border-slate-700 bg-slate-950 px-2 py-1 text-slate-200" @input="loadLabels" />
        </div>
        <div class="max-h-48 overflow-y-auto divide-y divide-slate-800/60 rounded border border-slate-800 bg-slate-950/60">
          <div v-for="lb in labels" :key="lb.label" class="flex items-center justify-between px-3 py-1.5">
            <span class="font-mono text-slate-200">{{ lb.label }}</span>
            <div class="flex gap-1">
              <button type="button" class="rounded border border-indigo-500/40 px-2 py-0.5 text-indigo-300 hover:bg-indigo-500/20" @click="advAction('jump', { label: lb.label })">Jump</button>
              <button type="button" class="rounded border border-slate-700 px-2 py-0.5 text-slate-300 hover:bg-slate-800" @click="advAction('call', { label: lb.label })">Call</button>
            </div>
          </div>
        </div>
      </div>

      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-2">
        <h3 class="flex items-center gap-1.5 font-semibold text-slate-200"><Terminal class="h-3.5 w-3.5 text-indigo-400" /> {{ t("phase2.scriptConsole") }} (Python)</h3>
        <textarea v-model="scriptCode" rows="3" class="w-full rounded-lg border border-slate-700 bg-slate-950 p-2 font-mono text-slate-100" />
        <div class="flex items-center justify-between gap-2">
          <button type="button" class="inline-flex items-center gap-1 rounded-lg bg-indigo-600 px-3 py-1.5 font-medium text-white hover:bg-indigo-500" @click="runEval">
            <Play class="h-3.5 w-3.5" /> {{ t("phase2.execute") }}
          </button>
          <span v-if="scriptOutput !== null" class="truncate font-mono text-emerald-300">{{ scriptOutput }}</span>
        </div>
      </div>
    </div>
  </div>
</template>
