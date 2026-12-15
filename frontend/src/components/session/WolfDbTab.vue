<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import {
  Lock,
  Search,
  RotateCcw,
  RefreshCw,
  Crosshair,
  ChevronDown,
  ChevronRight,
  ArrowUpRight,
} from "lucide-vue-next";
import { rpcCall, type LockRule } from "../../api/tauri";

const props = defineProps<{
  sessionId: string;
  capabilities: string[];
  formatName?: (raw: string) => string;
}>();
const { t } = useI18n();

type WolfDbKind = "user" | "changeable" | "system" | "variables";

interface WolfTableMeta {
  dbKind: string;
  typeIndex: number;
  name: string;
  rowCount: number;
  fieldCount?: number;
}

interface WolfCell {
  fieldIndex: number;
  name: string;
  kind?: "int" | "string";
  value: number | string;
  maxBytes?: number;
}

interface WolfRow {
  rowIndex: number;
  name: string;
  cells: WolfCell[];
}

interface WolfSearchHit {
  dbKind: string;
  typeIndex: number;
  typeName: string;
  dataIndex: number;
  dataName: string;
  fieldIndex: number;
  fieldName: string;
  kind: "int" | "string";
  value: number | string;
}

interface WolfMemStatus {
  peTimestamp: string;
  matchedSignature: string | null;
  commonVarsAddr: string | null;
  dbManagerAddr: string | null;
  userDbAddr?: string | null;
  cDataBaseAddr?: string | null;
  sysDbAddr?: string | null;
  varMgrAddr?: string | null;
  saveRedirectDir?: string | null;
  goldVarIndex: number;
  candidateCount: number;
}

interface WolfMemEntry {
  address: string;
  value: number;
  prevValue: number;
  neighbors?: number[];
}

const activeDbKind = ref<WolfDbKind>("user");
const showTranslated = ref<boolean>(true);
const allTables = ref<WolfTableMeta[]>([]);
const activeTypeIndex = ref<number>(0);
const rows = ref<WolfRow[]>([]);
const activeRowIndex = ref<number>(0);
const activeLockIds = ref<Set<string>>(new Set());
const actionError = ref<string | null>(null);
const loadingData = ref<boolean>(false);

const typeSearch = ref<string>("");
const rowSearch = ref<string>("");
const fieldSearch = ref<string>("");
const highlightedFieldIndex = ref<number | null>(null);
const draftValues = ref<Record<number, string>>({});
const savedFieldIndex = ref<number | null>(null);
let retryTimer: number | null = null;
let retryCount = 0;

// Cross-DB search drawer
const showCrossSearch = ref<boolean>(false);
const crossSearchScope = ref<"all" | WolfDbKind>("all");
const crossSearchMode = ref<"number" | "text">("number");
const crossSearchInput = ref<string>("");
const crossSearchLoading = ref<boolean>(false);
const crossSearchTotal = ref<number>(0);
const crossSearchHits = ref<WolfSearchHit[]>([]);

// Last updated timer
const lastUpdatedMs = ref<number>(Date.now());
const nowMs = ref<number>(Date.now());
let timerHandle: number | null = null;

// Live memory scanner fallback
const memStatus = ref<WolfMemStatus | null>(null);
const showMemScanner = ref<boolean>(false);
const scanVal = ref<string>("");
const scanEntries = ref<WolfMemEntry[]>([]);
const scanTotal = ref<number>(0);

const dbTabs: { id: WolfDbKind; labelKey: string }[] = [
  { id: "user", labelKey: "workspace.wolfDbUser" },
  { id: "changeable", labelKey: "workspace.wolfDbChangeable" },
  { id: "system", labelKey: "workspace.wolfDbSystem" },
  { id: "variables", labelKey: "workspace.wolfDbVariables" },
];

function displayLabel(raw: string): string {
  if (!raw) return "";
  if (showTranslated.value && props.formatName) {
    return props.formatName(raw);
  }
  return raw;
}

const lastUpdatedText = computed(() => {
  const sec = Math.max(0, (nowMs.value - lastUpdatedMs.value) / 1000);
  return t("workspace.lastUpdatedSec", { sec: sec.toFixed(1) });
});

const tablesForActiveDb = computed(() => {
  const matching = allTables.value.filter((tb) => tb.dbKind === activeDbKind.value);
  if (matching.length > 0) return matching;
  // Fallback for memScan / commonVars when no static 4-DB matched
  if (activeDbKind.value === "variables") {
    return allTables.value.filter(
      (tb) => tb.dbKind === "commonVars" || tb.dbKind === "memScan"
    );
  }
  return [];
});

const filteredTypes = computed(() => {
  const q = typeSearch.value.trim().toLowerCase();
  const list = tablesForActiveDb.value;
  if (!q) return list;
  return list.filter(
    (tb) =>
      String(tb.typeIndex).includes(q) ||
      tb.name.toLowerCase().includes(q) ||
      displayLabel(tb.name).toLowerCase().includes(q)
  );
});

const activeTable = computed(() => {
  const list = tablesForActiveDb.value;
  return list.find((tb) => tb.typeIndex === activeTypeIndex.value) ?? list[0] ?? null;
});

const filteredRows = computed(() => {
  const q = rowSearch.value.trim().toLowerCase();
  if (!q) return rows.value;
  return rows.value.filter(
    (r) =>
      String(r.rowIndex).includes(q) ||
      r.name.toLowerCase().includes(q) ||
      displayLabel(r.name).toLowerCase().includes(q)
  );
});

const activeRow = computed(() => {
  return rows.value.find((r) => r.rowIndex === activeRowIndex.value) ?? rows.value[0] ?? null;
});

const filteredCells = computed(() => {
  const cells = activeRow.value?.cells ?? [];
  const q = fieldSearch.value.trim().toLowerCase();
  if (!q) return cells;
  return cells.filter(
    (c) =>
      String(c.fieldIndex).includes(q) ||
      c.name.toLowerCase().includes(q) ||
      displayLabel(c.name).toLowerCase().includes(q) ||
      String(c.value).toLowerCase().includes(q)
  );
});

function lockIdForCell(dbKind: string, typeIndex: number, dataIndex: number, fieldIndex: number): string {
  return `lock-wolf-${dbKind}-${typeIndex}-${dataIndex}-${fieldIndex}`;
}

async function refreshLocks() {
  if (!props.capabilities.includes("locks")) return;
  const locks = await rpcCall<LockRule[]>(props.sessionId, "lock.list", {});
  activeLockIds.value = new Set(locks.filter((l) => l.enabled).map((l) => l.id));
}

async function loadMemStatus() {
  if (!props.capabilities.includes("wolfMem") && !props.capabilities.includes("wolfDb")) return;
  try {
    memStatus.value = await rpcCall<WolfMemStatus>(props.sessionId, "wolfMem.status", {});
    if (props.capabilities.includes("wolfMem") && !memStatus.value.matchedSignature && allTables.value.length === 0) {
      showMemScanner.value = true;
    }
  } catch {
    // ignore optional status error
  }
}

async function loadAllTables(preserveSelection = true) {
  actionError.value = null;
  loadingData.value = true;
  try {
    allTables.value = await rpcCall<WolfTableMeta[]>(props.sessionId, "wolfDb.listTables", {});
    if (allTables.value.length > 0 && !preserveSelection) {
      const preferred =
        dbTabs.find((d) => allTables.value.some((tb) => tb.dbKind === d.id))?.id ?? "variables";
      activeDbKind.value = preferred;
    }
    const list = tablesForActiveDb.value;
    if (list.length > 0) {
      const target =
        (preserveSelection && list.find((tb) => tb.typeIndex === activeTypeIndex.value)) || list[0];
      await selectType(target.typeIndex, preserveSelection);
      retryCount = 0;
    } else {
      rows.value = [];
      if (retryCount < 3) {
        retryCount += 1;
        if (retryTimer !== null) clearTimeout(retryTimer);
        retryTimer = window.setTimeout(() => {
          void loadAllTables(false);
        }, 1500);
      }
    }
    await Promise.all([refreshLocks(), loadMemStatus()]);
    lastUpdatedMs.value = Date.now();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  } finally {
    loadingData.value = false;
  }
}

async function selectDbKind(kind: WolfDbKind) {
  activeDbKind.value = kind;
  typeSearch.value = "";
  rowSearch.value = "";
  fieldSearch.value = "";
  highlightedFieldIndex.value = null;
  const list = tablesForActiveDb.value;
  if (list.length > 0) {
    await selectType(list[0].typeIndex, false);
  } else {
    rows.value = [];
  }
}

function syncDrafts(cells: WolfCell[]) {
  const next: Record<number, string> = {};
  for (const c of cells) {
    next[c.fieldIndex] = String(c.value);
  }
  draftValues.value = next;
}

async function selectType(typeIndex: number, preserveRow = false) {
  activeTypeIndex.value = typeIndex;
  highlightedFieldIndex.value = null;
  const tbl = tablesForActiveDb.value.find((tb) => tb.typeIndex === typeIndex);
  if (!tbl) {
    rows.value = [];
    return;
  }
  try {
    const res = await rpcCall<{ total?: number; rows: WolfRow[] }>(props.sessionId, "wolfDb.queryRows", {
      dbKind: tbl.dbKind,
      typeIndex: tbl.typeIndex,
      offset: 0,
      limit: 2000,
      includeCells: false,
    });
    rows.value = res.rows;
    if (rows.value.length > 0) {
      const keep = preserveRow && rows.value.some((r) => r.rowIndex === activeRowIndex.value);
      const targetRowIdx = keep ? activeRowIndex.value : rows.value[0].rowIndex;
      await selectRow(targetRowIdx);
    } else {
      activeRowIndex.value = 0;
      draftValues.value = {};
    }
    lastUpdatedMs.value = Date.now();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function selectRow(rowIndex: number) {
  activeRowIndex.value = rowIndex;
  highlightedFieldIndex.value = null;
  const tbl = activeTable.value;
  if (!tbl) return;
  try {
    const fullRow = await rpcCall<WolfRow>(props.sessionId, "wolfDb.getRow", {
      dbKind: tbl.dbKind,
      typeIndex: tbl.typeIndex,
      rowIndex,
    });
    const idx = rows.value.findIndex((r) => r.rowIndex === rowIndex);
    if (idx >= 0) {
      rows.value[idx] = fullRow;
    }
    syncDrafts(fullRow.cells ?? []);
  } catch (err) {
    const fallback = rows.value.find((r) => r.rowIndex === rowIndex);
    if (fallback?.cells?.length) {
      syncDrafts(fallback.cells);
    } else {
      actionError.value = err instanceof Error ? err.message : String(err);
    }
  }
}

async function commitCell(cell: WolfCell, rawInput?: string) {
  if (!activeTable.value || !activeRow.value) return;
  actionError.value = null;
  const inputStr = rawInput ?? draftValues.value[cell.fieldIndex] ?? String(cell.value);
  const isStr = cell.kind === "string" || typeof cell.value === "string";
  const nextVal: number | string = isStr ? inputStr : Math.trunc(Number(inputStr) || 0);
  try {
    const res = await rpcCall<{ ok?: boolean; value?: number | string }>(props.sessionId, "wolfDb.setCell", {
      dbKind: activeTable.value.dbKind,
      typeIndex: activeTable.value.typeIndex,
      dataIndex: activeRow.value.rowIndex,
      fieldIndex: cell.fieldIndex,
      value: nextVal,
    });
    const confirmed = res.value !== undefined ? res.value : nextVal;
    cell.value = confirmed;
    draftValues.value[cell.fieldIndex] = String(confirmed);
    savedFieldIndex.value = cell.fieldIndex;
    window.setTimeout(() => {
      if (savedFieldIndex.value === cell.fieldIndex) {
        savedFieldIndex.value = null;
      }
    }, 1200);
    lastUpdatedMs.value = Date.now();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function toggleLockCell(cell: WolfCell) {
  if (!activeTable.value || !activeRow.value) return;
  actionError.value = null;
  const dbKind = activeTable.value.dbKind;
  const typeIndex = activeTable.value.typeIndex;
  const dataIndex = activeRow.value.rowIndex;
  const fieldIndex = cell.fieldIndex;
  const lockId = lockIdForCell(dbKind, typeIndex, dataIndex, fieldIndex);
  try {
    if (activeLockIds.value.has(lockId)) {
      await rpcCall(props.sessionId, "lock.remove", { id: lockId });
    } else {
      await rpcCall(props.sessionId, "lock.set", {
        rule: {
          id: lockId,
          targetKind: "wolfCell",
          targetPath: {
            dbKind,
            typeIndex,
            dataIndex,
            fieldIndex,
          },
          mode: "exact",
          value: Number(cell.value) || 0,
          enabled: true,
        },
      });
    }
    await refreshLocks();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function runCrossSearch() {
  const raw = crossSearchInput.value.trim();
  if (!raw) return;
  actionError.value = null;
  crossSearchLoading.value = true;
  try {
    const params: Record<string, unknown> = {
      dbKind: crossSearchScope.value,
      limit: 200,
    };
    if (crossSearchMode.value === "number") {
      const n = Number(raw);
      if (!Number.isFinite(n)) {
        actionError.value = t("workspace.wolf.invalidInteger");
        return;
      }
      params.valueFilter = Math.trunc(n);
    } else {
      params.query = raw;
    }
    const res = await rpcCall<{ total: number; hits: WolfSearchHit[] }>(
      props.sessionId,
      "wolfDb.search",
      params
    );
    crossSearchTotal.value = res.total;
    crossSearchHits.value = res.hits;
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  } finally {
    crossSearchLoading.value = false;
  }
}

async function jumpToHit(hit: WolfSearchHit) {
  if (
    hit.dbKind === "user" ||
    hit.dbKind === "changeable" ||
    hit.dbKind === "system" ||
    hit.dbKind === "variables"
  ) {
    activeDbKind.value = hit.dbKind;
  }
  await selectType(hit.typeIndex, false);
  await selectRow(hit.dataIndex);
  fieldSearch.value = "";
  highlightedFieldIndex.value = hit.fieldIndex;
}

// Live memory scanner fallback handlers
async function runMemScan(params: Record<string, unknown>) {
  actionError.value = null;
  try {
    const res = await rpcCall<{ total: number; entries: WolfMemEntry[] }>(
      props.sessionId,
      "wolfMem.scan",
      params
    );
    scanTotal.value = res.total;
    scanEntries.value = res.entries;
    await loadMemStatus();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

function scanByValue(firstScan: boolean) {
  const n = Number(scanVal.value.trim());
  if (!Number.isFinite(n)) return;
  void runMemScan({ value: Math.trunc(n), firstScan, limit: 100 });
}

async function writeMemAddr(address: string, value: number) {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "wolfMem.write", { address, value: Math.trunc(value) || 0 });
    await runMemScan({ limit: 100 });
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function toggleLockMemAddr(address: string, value: number) {
  actionError.value = null;
  const lockId = `lock-mem-${address}`;
  try {
    if (activeLockIds.value.has(lockId)) {
      await rpcCall(props.sessionId, "lock.remove", { id: lockId });
    } else {
      await rpcCall(props.sessionId, "lock.set", {
        rule: {
          id: lockId,
          targetKind: "memAddr",
          targetPath: { address },
          mode: "exact",
          value,
          enabled: true,
        },
      });
    }
    await refreshLocks();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function bindAsBase(address: string) {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "wolfMem.bindBase", { address, goldVarIndex: 0 });
    await loadAllTables(false);
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

onMounted(() => {
  void loadAllTables(false);
  timerHandle = window.setInterval(() => {
    nowMs.value = Date.now();
  }, 500);
});

onUnmounted(() => {
  if (timerHandle !== null) {
    clearInterval(timerHandle);
    timerHandle = null;
  }
  if (retryTimer !== null) {
    clearTimeout(retryTimer);
    retryTimer = null;
  }
});
</script>

<template>
  <div class="space-y-4">
    <div v-if="actionError" class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
      {{ actionError }}
    </div>

    <!-- Top Toolbar: 4-DB Switcher + Glossary Toggle + Cross Search + Refresh -->
    <div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-900/60 px-3 py-2.5 text-xs">
      <div class="flex flex-wrap items-center gap-2">
        <label class="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-slate-700 bg-slate-950/60 px-2.5 py-1 text-slate-200 hover:border-slate-600">
          <input v-model="showTranslated" type="checkbox" class="accent-indigo-500" />
          <span>{{ t("workspace.showTranslated") }}</span>
        </label>

        <div class="inline-flex items-center rounded-lg border border-slate-800 bg-slate-950 p-0.5">
          <button
            v-for="tab in dbTabs"
            :key="tab.id"
            type="button"
            class="rounded-md px-2.5 py-1 font-medium transition"
            :class="
              activeDbKind === tab.id
                ? 'bg-indigo-600 text-white shadow-sm'
                : 'text-slate-300 hover:bg-slate-800/70'
            "
            @click="selectDbKind(tab.id)"
          >
            {{ t(tab.labelKey) }}
          </button>
        </div>

        <button
          type="button"
          class="inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 font-medium transition"
          :class="
            showCrossSearch
              ? 'border-indigo-400 bg-indigo-500/20 text-indigo-200'
              : 'border-slate-700 bg-slate-950/60 text-slate-200 hover:bg-slate-800'
          "
          @click="showCrossSearch = !showCrossSearch"
        >
          <Search class="h-3.5 w-3.5" />
          {{ showCrossSearch ? t("workspace.closeCrossSearch") : t("workspace.openCrossSearch") }}
        </button>

        <span
          v-if="memStatus?.matchedSignature"
          class="rounded-md border border-emerald-500/30 bg-emerald-500/10 px-2 py-0.5 font-mono text-[11px] text-emerald-300"
        >
          WOLF {{ memStatus.matchedSignature }}
        </span>
        <span
          v-if="memStatus?.saveRedirectDir"
          class="rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-0.5 text-[11px] text-amber-200"
          :title="memStatus.saveRedirectDir"
        >
          {{ t("workspace.saveRedirectActive") }}
        </span>
      </div>

      <div class="flex items-center gap-2.5">
        <button
          type="button"
          :disabled="loadingData"
          class="inline-flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-950/80 px-2.5 py-1 text-slate-200 hover:bg-slate-800 disabled:opacity-50"
          @click="loadAllTables(true)"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': loadingData }" />
          {{ t("workspace.refreshData") }}
        </button>
        <span class="font-mono text-[11px] text-slate-400">{{ lastUpdatedText }}</span>
      </div>
    </div>

    <!-- Cross-DB Search Drawer -->
    <div v-if="showCrossSearch" class="rounded-xl border border-indigo-500/30 bg-slate-900/70 p-3 space-y-2.5 text-xs">
      <div class="flex flex-wrap items-center gap-2">
        <select
          v-model="crossSearchScope"
          class="rounded-lg border border-slate-700 bg-slate-950 px-2 py-1 text-slate-200 outline-none focus:border-indigo-500"
        >
          <option value="all">{{ t("workspace.all") }}</option>
          <option value="user">{{ t("workspace.wolfDbUser") }}</option>
          <option value="changeable">{{ t("workspace.wolfDbChangeable") }}</option>
          <option value="system">{{ t("workspace.wolfDbSystem") }}</option>
          <option value="variables">{{ t("workspace.wolfDbVariables") }}</option>
        </select>

        <select
          v-model="crossSearchMode"
          class="rounded-lg border border-slate-700 bg-slate-950 px-2 py-1 text-slate-200 outline-none focus:border-indigo-500"
        >
          <option value="number">{{ t("workspace.crossSearchExactNum") }}</option>
          <option value="text">{{ t("workspace.crossSearchText") }}</option>
        </select>

        <input
          v-model="crossSearchInput"
          type="text"
          :placeholder="t('workspace.crossSearchPlaceholder')"
          class="min-w-[220px] flex-1 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 text-white outline-none focus:border-indigo-500"
          @keydown.enter="runCrossSearch()"
        />

        <button
          type="button"
          :disabled="crossSearchLoading"
          class="inline-flex items-center gap-1 rounded-lg bg-indigo-600 px-3 py-1 font-medium text-white hover:bg-indigo-500 disabled:opacity-50"
          @click="runCrossSearch()"
        >
          <Search class="h-3.5 w-3.5" />
          {{ t("workspace.search") }}
        </button>

        <span class="font-mono text-slate-400">
          {{ t("workspace.matchedTotal", { total: crossSearchTotal }) }}
        </span>
      </div>

      <div v-if="crossSearchHits.length > 0" class="max-h-56 overflow-auto rounded-lg border border-slate-800">
        <table class="w-full text-left text-xs">
          <thead class="sticky top-0 border-b border-slate-800 bg-slate-950 text-slate-400">
            <tr>
              <th class="px-2.5 py-1.5">DB</th>
              <th class="px-2.5 py-1.5">Type</th>
              <th class="px-2.5 py-1.5">Data</th>
              <th class="px-2.5 py-1.5">Field</th>
              <th class="px-2.5 py-1.5">{{ t("workspace.value") }}</th>
              <th class="px-2.5 py-1.5 text-right">{{ t("workspace.actions") }}</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-slate-800/60">
            <tr v-for="(h, idx) in crossSearchHits" :key="idx" class="hover:bg-slate-800/40">
              <td class="px-2.5 py-1 font-mono text-indigo-300">{{ h.dbKind }}</td>
              <td class="px-2.5 py-1 text-slate-200">{{ h.typeIndex }}: {{ displayLabel(h.typeName) }}</td>
              <td class="px-2.5 py-1 text-slate-300">{{ h.dataIndex }}: {{ displayLabel(h.dataName) }}</td>
              <td class="px-2.5 py-1 text-slate-200">{{ h.fieldIndex }}: {{ displayLabel(h.fieldName) }}</td>
              <td class="px-2.5 py-1 font-mono text-emerald-300">{{ h.value }}</td>
              <td class="px-2.5 py-1 text-right">
                <button
                  type="button"
                  class="inline-flex items-center gap-0.5 rounded border border-indigo-500/40 px-2 py-0.5 text-[11px] text-indigo-300 hover:bg-indigo-500/20"
                  @click="jumpToHit(h)"
                >
                  <ArrowUpRight class="h-3 w-3" />
                  {{ t("workspace.jumpToCell") }}
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <!-- Empty State -->
    <div v-if="tablesForActiveDb.length === 0" class="rounded-xl border border-slate-800 bg-slate-900/40 p-4 text-xs text-slate-400">
      {{ t("workspace.noWolfTables") }}
    </div>

    <!-- 3-Column WOLF Database Editor -->
    <div v-else class="grid grid-cols-1 gap-3 lg:grid-cols-12">
      <!-- Column 1: Types -->
      <div class="flex h-[540px] flex-col rounded-xl border border-slate-800 bg-slate-900/50 lg:col-span-3">
        <div class="border-b border-slate-800 p-2">
          <div class="relative">
            <Search class="pointer-events-none absolute top-2 left-2.5 h-3.5 w-3.5 text-slate-500" />
            <input
              v-model="typeSearch"
              type="text"
              :placeholder="t('workspace.searchTypes')"
              class="w-full rounded-lg border border-slate-800 bg-slate-950 py-1 pr-2.5 pl-8 text-xs text-slate-100 outline-none focus:border-indigo-500"
            />
          </div>
        </div>
        <div class="flex-1 overflow-auto p-1.5 space-y-0.5">
          <button
            v-for="tb in filteredTypes"
            :key="`${tb.dbKind}-${tb.typeIndex}`"
            type="button"
            class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs transition"
            :class="
              activeTable?.typeIndex === tb.typeIndex
                ? 'bg-indigo-600/30 text-white ring-1 ring-indigo-500/50'
                : 'text-slate-300 hover:bg-slate-800/60'
            "
            @click="selectType(tb.typeIndex, false)"
          >
            <span class="truncate">{{ tb.typeIndex }}: {{ displayLabel(tb.name) }}</span>
            <span class="shrink-0 font-mono text-[11px] text-slate-400">{{ tb.rowCount }}</span>
          </button>
        </div>
      </div>

      <!-- Column 2: Data Rows -->
      <div class="flex h-[540px] flex-col rounded-xl border border-slate-800 bg-slate-900/50 lg:col-span-3">
        <div class="border-b border-slate-800 p-2">
          <div class="relative">
            <Search class="pointer-events-none absolute top-2 left-2.5 h-3.5 w-3.5 text-slate-500" />
            <input
              v-model="rowSearch"
              type="text"
              :placeholder="t('workspace.searchRows')"
              class="w-full rounded-lg border border-slate-800 bg-slate-950 py-1 pr-2.5 pl-8 text-xs text-slate-100 outline-none focus:border-indigo-500"
            />
          </div>
        </div>
        <div class="flex-1 overflow-auto p-1.5 space-y-0.5">
          <button
            v-for="r in filteredRows"
            :key="r.rowIndex"
            type="button"
            class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs transition"
            :class="
              activeRow?.rowIndex === r.rowIndex
                ? 'bg-indigo-600/30 text-white ring-1 ring-indigo-500/50'
                : 'text-slate-300 hover:bg-slate-800/60'
            "
            @click="selectRow(r.rowIndex)"
          >
            <span class="truncate">{{ r.rowIndex }}: {{ displayLabel(r.name) }}</span>
          </button>
        </div>
      </div>

      <!-- Column 3: Fields & Values -->
      <div class="flex h-[540px] flex-col rounded-xl border border-slate-800 bg-slate-900/50 lg:col-span-6">
        <div class="border-b border-slate-800 p-2">
          <div class="relative">
            <Search class="pointer-events-none absolute top-2 left-2.5 h-3.5 w-3.5 text-slate-500" />
            <input
              v-model="fieldSearch"
              type="text"
              :placeholder="t('workspace.searchFields')"
              class="w-full rounded-lg border border-slate-800 bg-slate-950 py-1 pr-2.5 pl-8 text-xs text-slate-100 outline-none focus:border-indigo-500"
            />
          </div>
        </div>
        <div class="flex-1 overflow-auto p-2 space-y-2">
          <div
            v-for="cell in filteredCells"
            :key="cell.fieldIndex"
            class="rounded-lg border p-2 transition"
            :class="
              highlightedFieldIndex === cell.fieldIndex
                ? 'border-amber-400/70 bg-amber-500/10'
                : 'border-slate-800 bg-slate-950/60'
            "
          >
            <div class="mb-1.5 flex items-center justify-between gap-2 text-xs">
              <span class="truncate font-medium text-slate-200">
                {{ cell.fieldIndex }}: {{ displayLabel(cell.name) }}
              </span>
              <div class="flex items-center gap-2 shrink-0">
                <span
                  v-if="cell.kind === 'string' && cell.maxBytes !== undefined"
                  class="font-mono text-[10px] text-slate-500"
                >
                  max {{ cell.maxBytes }}B
                </span>
                <button
                  v-if="
                    cell.kind !== 'string' &&
                    typeof cell.value !== 'string' &&
                    capabilities.includes('locks') &&
                    activeTable &&
                    activeRow
                  "
                  type="button"
                  class="inline-flex items-center gap-1 rounded border px-2 py-0.5 text-[11px] transition"
                  :class="
                    activeLockIds.has(
                      lockIdForCell(
                        activeTable.dbKind,
                        activeTable.typeIndex,
                        activeRow.rowIndex,
                        cell.fieldIndex
                      )
                    )
                      ? 'border-amber-400 bg-amber-500/25 text-amber-200 ring-1 ring-amber-400/40'
                      : 'border-amber-500/40 text-amber-300 hover:bg-amber-500/15'
                  "
                  @click="toggleLockCell(cell)"
                >
                  <Lock class="h-3 w-3" />
                  {{
                    activeLockIds.has(
                      lockIdForCell(
                        activeTable.dbKind,
                        activeTable.typeIndex,
                        activeRow.rowIndex,
                        cell.fieldIndex
                      )
                    )
                      ? t("workspace.locked")
                      : t("workspace.lock")
                  }}
                </button>
              </div>
            </div>
            <div class="flex items-center gap-1.5">
              <input
                v-model="draftValues[cell.fieldIndex]"
                :type="cell.kind === 'string' || typeof cell.value === 'string' ? 'text' : 'number'"
                class="flex-1 rounded border border-slate-800 bg-slate-900 px-2.5 py-1 font-mono text-xs text-white outline-none focus:border-indigo-500"
                @change="commitCell(cell)"
                @keydown.enter="commitCell(cell)"
              />
              <button
                type="button"
                class="shrink-0 rounded border px-2.5 py-1 text-[11px] font-medium transition"
                :class="
                  savedFieldIndex === cell.fieldIndex
                    ? 'border-emerald-500/50 bg-emerald-500/20 text-emerald-300'
                    : 'border-indigo-500/40 bg-indigo-600/20 text-indigo-200 hover:bg-indigo-600/40'
                "
                @click="commitCell(cell)"
              >
                {{ savedFieldIndex === cell.fieldIndex ? "✓" : t("workspace.wolf.saveCell") }}
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Collapsible WOLF Live Memory Scanner & Base Calibration (Fallback) -->
    <div v-if="capabilities.includes('wolfMem')" class="rounded-xl border border-slate-800 bg-slate-900/40 text-xs">
      <button
        type="button"
        class="flex w-full items-center justify-between px-4 py-2.5 text-left font-medium text-slate-300 hover:bg-slate-800/40"
        @click="showMemScanner = !showMemScanner"
      >
        <span class="inline-flex items-center gap-1.5">
          <ChevronDown v-if="showMemScanner" class="h-3.5 w-3.5" />
          <ChevronRight v-else class="h-3.5 w-3.5" />
          {{ t("workspace.memScannerToggle") }}
        </span>
        <div v-if="memStatus" class="flex flex-wrap items-center gap-3 font-mono text-[11px] text-slate-400">
          <span>PE: {{ memStatus.peTimestamp }}</span>
          <span>Sig: {{ memStatus.matchedSignature ?? "none" }}</span>
          <span class="text-emerald-300">{{ t("workspace.boundBase") }}: {{ memStatus.commonVarsAddr ?? "unbound" }}</span>
        </div>
      </button>

      <div v-if="showMemScanner" class="border-t border-slate-800 p-4 space-y-3">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div class="flex flex-wrap items-center gap-1.5">
            <input
              v-model="scanVal"
              type="text"
              :placeholder="t('workspace.exactValuePlaceholder')"
              class="w-36 rounded-lg border border-slate-800 bg-slate-950 px-2.5 py-1 font-mono text-white outline-none focus:border-indigo-500"
              @keydown.enter="scanByValue(scanTotal === 0)"
            />
            <button
              type="button"
              class="inline-flex items-center gap-1 rounded-lg bg-indigo-600 px-2.5 py-1 font-medium text-white hover:bg-indigo-500"
              @click="scanByValue(true)"
            >
              <Search class="h-3 w-3" />
              {{ t("workspace.firstScan") }}
            </button>
            <button
              type="button"
              :disabled="scanTotal === 0"
              class="rounded-lg border border-indigo-500/40 px-2.5 py-1 text-indigo-300 hover:bg-indigo-500/15 disabled:opacity-40"
              @click="scanByValue(false)"
            >
              {{ t("workspace.nextScan") }}
            </button>
            <button type="button" class="rounded-lg border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800" @click="runMemScan({ delta: 'changed', limit: 100 })">
              {{ t("workspace.changed") }}
            </button>
            <button type="button" class="rounded-lg border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800" @click="runMemScan({ delta: 'increased', limit: 100 })">
              {{ t("workspace.increased") }}
            </button>
            <button type="button" class="rounded-lg border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800" @click="runMemScan({ delta: 'decreased', limit: 100 })">
              {{ t("workspace.decreased") }}
            </button>
            <button
              type="button"
              class="inline-flex items-center gap-1 rounded-lg border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800"
              @click="runMemScan({ reset: true })"
            >
              <RotateCcw class="h-3 w-3" />
              {{ t("workspace.resetScan") }}
            </button>
          </div>
          <span class="text-slate-400">{{ t("workspace.candidates") }}: {{ scanTotal }}</span>
        </div>

        <div v-if="scanEntries.length > 0" class="max-h-72 overflow-auto rounded-lg border border-slate-800">
          <table class="w-full text-left text-xs">
            <thead class="sticky top-0 border-b border-slate-800 bg-slate-900 text-slate-400">
              <tr>
                <th class="px-3 py-1.5">{{ t("workspace.memAddress") }}</th>
                <th class="px-3 py-1.5">{{ t("workspace.value") }}</th>
                <th class="px-3 py-1.5 text-right">{{ t("workspace.actions") }}</th>
              </tr>
            </thead>
            <tbody class="divide-y divide-slate-800/60">
              <tr v-for="item in scanEntries" :key="item.address" class="hover:bg-slate-800/30">
                <td class="px-3 py-1.5 font-mono text-slate-300">
                  <div>{{ item.address }}</div>
                  <div v-if="item.neighbors" class="text-[10px] text-slate-500">
                    [{{ item.neighbors.join(", ") }}]
                  </div>
                </td>
                <td class="px-3 py-1.5">
                  <input
                    :value="item.value"
                    type="number"
                    class="w-28 rounded border border-slate-800 bg-slate-950 px-2 py-0.5 font-mono text-white"
                    @change="writeMemAddr(item.address, Number(($event.target as HTMLInputElement).value))"
                  />
                </td>
                <td class="px-3 py-1.5 text-right space-x-1.5">
                  <button
                    type="button"
                    class="inline-flex items-center gap-1 rounded border border-emerald-500/40 px-2 py-0.5 text-emerald-300 hover:bg-emerald-500/15"
                    @click="bindAsBase(item.address)"
                  >
                    <Crosshair class="h-3 w-3" />
                    {{ t("workspace.bindAsBase") }}
                  </button>
                  <button
                    v-if="capabilities.includes('locks')"
                    type="button"
                    class="inline-flex items-center gap-1 rounded border px-2 py-0.5 transition"
                    :class="activeLockIds.has(`lock-mem-${item.address}`)
                      ? 'border-amber-400 bg-amber-500/25 text-amber-200 ring-1 ring-amber-400/40'
                      : 'border-amber-500/40 text-amber-300 hover:bg-amber-500/15'"
                    @click="toggleLockMemAddr(item.address, item.value)"
                  >
                    <Lock class="h-3 w-3" />
                    {{ activeLockIds.has(`lock-mem-${item.address}`) ? t("workspace.locked") : t("workspace.lock") }}
                  </button>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </div>
  </div>
</template>
