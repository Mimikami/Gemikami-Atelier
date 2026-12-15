<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Lock, RefreshCw, RotateCcw, Search, Save, FolderDown } from "lucide-vue-next";
import { loadLockPreset, rpcCall, saveLockPreset, type LockRule } from "../../api/tauri";
import { useAppStore } from "../../stores/app";

const props = defineProps<{ sessionId: string; capabilities: string[]; formatName: (raw: string) => string }>();
const { t } = useI18n();
const store = useAppStore();

type RowEntry = { id: number; name: string; value: boolean | number | string };
type SelfSwitchEntry = { mapId: number; eventId: number; key: string; value: boolean };

const tab = ref<"switches" | "variables" | "selfSwitches">("switches");
const query = ref("");
const switchFilter = ref<"all" | "on" | "off">("all");
const valueQuery = ref("");
const scanCandidates = ref<number[] | null>(null);
const prevValues = ref<Record<number, number>>({});
const rows = ref<RowEntry[]>([]);
const selfRows = ref<SelfSwitchEntry[]>([]);
const totalMatched = ref(0);
const page = ref(1);
const pageSize = ref(200);
const totalPages = computed(() => Math.max(1, Math.ceil(totalMatched.value / pageSize.value)));
const activeLockIds = ref<Set<string>>(new Set());
const actionError = ref<string | null>(null);
const presetNotice = ref<string | null>(null);

function resolveGameId(): string {
  return store.resolveSessionGame(props.sessionId).gameId;
}

async function refreshLocks() {
  if (!props.capabilities.includes("locks")) return;
  const locks = await rpcCall<LockRule[]>(props.sessionId, "lock.list", {});
  activeLockIds.value = new Set(locks.filter((l) => l.enabled).map((l) => l.id));
}

async function load() {
  actionError.value = null;
  try {
    const offset = (page.value - 1) * pageSize.value + 1;
    if (tab.value === "switches") {
      const params: Record<string, unknown> = { offset, limit: pageSize.value, query: query.value };
      if (switchFilter.value === "on") params.valueFilter = true;
      else if (switchFilter.value === "off") params.valueFilter = false;
      const res = await rpcCall<{ total: number; entries: RowEntry[] }>(props.sessionId, "switches.list", params);
      totalMatched.value = res.total;
      const maxPage = Math.max(1, Math.ceil(res.total / pageSize.value));
      if (page.value > maxPage) {
        page.value = maxPage;
        return await load();
      }
      rows.value = res.entries;
    } else if (tab.value === "variables") {
      const params: Record<string, unknown> = { offset, limit: pageSize.value, query: query.value };
      if (scanCandidates.value !== null) params.ids = scanCandidates.value;
      const res = await rpcCall<{ total: number; entries: RowEntry[] }>(props.sessionId, "variables.list", params);
      totalMatched.value = res.total;
      const maxPage = Math.max(1, Math.ceil(res.total / pageSize.value));
      if (page.value > maxPage) {
        page.value = maxPage;
        return await load();
      }
      rows.value = res.entries;
    } else {
      const res = await rpcCall<{ mapId: number; entries: SelfSwitchEntry[] }>(props.sessionId, "selfSwitches.list", { mapId: 0 });
      const q = query.value.toLowerCase();
      selfRows.value = q
        ? res.entries.filter((e) => `${e.mapId},${e.eventId},${e.key}`.toLowerCase().includes(q))
        : res.entries;
      totalMatched.value = selfRows.value.length;
    }
    await refreshLocks();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

onMounted(() => {
  void load();
});
watch([tab, query, switchFilter, pageSize], () => {
  page.value = 1;
  void load();
});

function changePage(next: number) {
  const clamped = Math.min(totalPages.value, Math.max(1, next));
  if (clamped === page.value) return;
  page.value = clamped;
  void load();
}

async function firstScan() {
  const vq = valueQuery.value.trim();
  if (!vq) return;
  actionError.value = null;
  try {
    const res = await rpcCall<{ total: number; entries: RowEntry[] }>(props.sessionId, "variables.list", {
      offset: 1,
      limit: 2000,
      valueFilter: vq,
    });
    scanCandidates.value = res.entries.map((e) => e.id);
    const snap: Record<number, number> = {};
    for (const e of res.entries) snap[e.id] = Number(e.value) || 0;
    prevValues.value = snap;
    rows.value = res.entries.slice(0, 200);
    totalMatched.value = res.total;
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function nextScan() {
  const vq = valueQuery.value.trim();
  if (!vq || scanCandidates.value === null) return;
  actionError.value = null;
  try {
    const res = await rpcCall<{ total: number; entries: RowEntry[] }>(props.sessionId, "variables.list", {
      offset: 1,
      limit: 2000,
      ids: scanCandidates.value,
      valueFilter: vq,
    });
    scanCandidates.value = res.entries.map((e) => e.id);
    const snap: Record<number, number> = {};
    for (const e of res.entries) snap[e.id] = Number(e.value) || 0;
    prevValues.value = snap;
    rows.value = res.entries.slice(0, 200);
    totalMatched.value = res.total;
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function filterDelta(kind: "changed" | "increased" | "decreased") {
  actionError.value = null;
  try {
    const params: Record<string, unknown> = { offset: 1, limit: 2000 };
    if (scanCandidates.value !== null) params.ids = scanCandidates.value;
    const res = await rpcCall<{ total: number; entries: RowEntry[] }>(props.sessionId, "variables.list", params);
    if (Object.keys(prevValues.value).length === 0) {
      const snap: Record<number, number> = {};
      for (const e of res.entries) snap[e.id] = Number(e.value) || 0;
      prevValues.value = snap;
      scanCandidates.value = res.entries.map((e) => e.id);
      rows.value = res.entries.slice(0, 200);
      totalMatched.value = res.total;
      return;
    }
    const matched = res.entries.filter((e) => {
      const cur = Number(e.value) || 0;
      const prev = prevValues.value[e.id];
      if (prev === undefined) return false;
      if (kind === "changed") return cur !== prev;
      if (kind === "increased") return cur > prev;
      return cur < prev;
    });
    scanCandidates.value = matched.map((e) => e.id);
    const snap: Record<number, number> = {};
    for (const e of matched) snap[e.id] = Number(e.value) || 0;
    prevValues.value = snap;
    rows.value = matched.slice(0, 200);
    totalMatched.value = matched.length;
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function resetScan() {
  scanCandidates.value = null;
  prevValues.value = {};
  valueQuery.value = "";
  await load();
}

async function toggleSwitch(id: number, current: boolean) {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "switches.set", { id, value: !current });
    await load();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function toggleSelfSwitch(e: SelfSwitchEntry) {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "selfSwitches.set", {
      mapId: e.mapId,
      eventId: e.eventId,
      key: e.key,
      value: !e.value,
    });
    await load();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function setVariable(id: number, raw: string | number | boolean) {
  actionError.value = null;
  try {
    const s = String(raw);
    const val = s.trim() !== "" && !Number.isNaN(Number(s)) ? Number(s) : s;
    await rpcCall(props.sessionId, "variables.set", { id, value: val });
    await load();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function toggleLockRow(id: number, value: boolean | number | string) {
  actionError.value = null;
  const lockId = `lock-${tab.value}-${id}`;
  try {
    if (activeLockIds.value.has(lockId)) {
      await rpcCall(props.sessionId, "lock.remove", { id: lockId });
    } else {
      await rpcCall(props.sessionId, "lock.set", {
        rule: {
          id: lockId,
          targetKind: tab.value === "switches" ? "switch" : "variable",
          targetPath: { id },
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

async function saveLocksToPreset() {
  presetNotice.value = null;
  const locks = await rpcCall<LockRule[]>(props.sessionId, "lock.list", {});
  await saveLockPreset(resolveGameId(), locks);
  presetNotice.value = t("workspace.locksSavedPortableMsg", { count: locks.length });
}

async function loadLocksFromPreset() {
  presetNotice.value = null;
  const loaded = await loadLockPreset(resolveGameId());
  for (const rule of loaded) {
    await rpcCall(props.sessionId, "lock.set", { rule });
  }
  await refreshLocks();
  presetNotice.value = t("workspace.locksLoadedMsg", { count: loaded.length });
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex gap-1.5">
        <button type="button" class="rounded-lg px-3 py-1.5 text-xs font-medium" :class="tab === 'switches' ? 'bg-indigo-600 text-white' : 'border border-slate-800 bg-slate-900 text-slate-300'" @click="tab = 'switches'">
          {{ t("workspace.switches") }}
        </button>
        <button type="button" class="rounded-lg px-3 py-1.5 text-xs font-medium" :class="tab === 'variables' ? 'bg-indigo-600 text-white' : 'border border-slate-800 bg-slate-900 text-slate-300'" @click="tab = 'variables'">
          {{ t("workspace.variables") }}
        </button>
        <button v-if="capabilities.includes('selfSwitches')" type="button" class="rounded-lg px-3 py-1.5 text-xs font-medium" :class="tab === 'selfSwitches' ? 'bg-indigo-600 text-white' : 'border border-slate-800 bg-slate-900 text-slate-300'" @click="tab = 'selfSwitches'">
          {{ t("workspace.selfSwitches") }}
        </button>
      </div>
      <div class="flex flex-wrap items-center gap-2 text-xs">
        <button type="button" class="inline-flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="saveLocksToPreset">
          <Save class="h-3 w-3" /> {{ t("workspace.saveLockPreset") }}
        </button>
        <button type="button" class="inline-flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="loadLocksFromPreset">
          <FolderDown class="h-3 w-3" /> {{ t("workspace.loadLockPreset") }}
        </button>
        <input v-model="query" type="text" :placeholder="t('workspace.searchVarPlaceholder')" class="w-48 rounded-lg border border-slate-800 bg-slate-950 px-3 py-1 text-white outline-none focus:border-indigo-500" />
        <button type="button" class="inline-flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-slate-300 hover:bg-slate-800" @click="load">
          <RefreshCw class="h-3 w-3" /> {{ t("workspace.refresh") }}
        </button>
      </div>
    </div>

    <div v-if="presetNotice" class="rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-3 py-1.5 text-xs text-emerald-300">
      {{ presetNotice }}
    </div>
    <div v-if="actionError" class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
      {{ actionError }}
    </div>

    <div v-if="tab === 'switches'" class="flex flex-wrap items-center justify-between gap-2 text-xs">
      <div class="flex gap-1.5">
        <button type="button" class="rounded-lg border px-2.5 py-1" :class="switchFilter === 'all' ? 'border-indigo-500 bg-indigo-600/20 text-indigo-200' : 'border-slate-800 text-slate-400'" @click="switchFilter = 'all'">{{ t("workspace.all") }}</button>
        <button type="button" class="rounded-lg border px-2.5 py-1" :class="switchFilter === 'on' ? 'border-emerald-500 bg-emerald-600/20 text-emerald-200' : 'border-slate-800 text-slate-400'" @click="switchFilter = 'on'">{{ t("workspace.onlyOn") }}</button>
        <button type="button" class="rounded-lg border px-2.5 py-1" :class="switchFilter === 'off' ? 'border-slate-500 bg-slate-700/40 text-slate-200' : 'border-slate-800 text-slate-400'" @click="switchFilter = 'off'">{{ t("workspace.onlyOff") }}</button>
      </div>
      <span class="text-slate-400">{{ t("workspace.matchedTotal", { total: totalMatched }) }}</span>
    </div>

    <div v-else-if="tab === 'variables'" class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-900/50 p-2.5 text-xs">
      <div class="flex flex-wrap items-center gap-1.5">
        <input v-model="valueQuery" type="text" :placeholder="t('workspace.exactValuePlaceholder')" class="w-36 rounded-lg border border-slate-800 bg-slate-950 px-2.5 py-1 font-mono text-white outline-none focus:border-indigo-500" @keydown.enter="scanCandidates === null ? firstScan() : nextScan()" />
        <button type="button" class="inline-flex items-center gap-1 rounded-lg bg-indigo-600 px-2.5 py-1 font-medium text-white hover:bg-indigo-500" @click="firstScan"><Search class="h-3 w-3" /> {{ t("workspace.firstScan") }}</button>
        <button type="button" :disabled="scanCandidates === null" class="rounded-lg border border-indigo-500/40 px-2.5 py-1 text-indigo-300 disabled:opacity-40" @click="nextScan">{{ t("workspace.nextScan") }}</button>
        <button type="button" class="rounded-lg border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800" @click="filterDelta('changed')">{{ t("workspace.changed") }}</button>
        <button type="button" class="rounded-lg border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800" @click="filterDelta('increased')">{{ t("workspace.increased") }}</button>
        <button type="button" class="rounded-lg border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800" @click="filterDelta('decreased')">{{ t("workspace.decreased") }}</button>
        <button type="button" class="inline-flex items-center gap-1 rounded-lg border border-slate-700 px-2 py-1 text-slate-400 hover:text-white" @click="resetScan"><RotateCcw class="h-3 w-3" /> {{ t("workspace.resetScan") }}</button>
      </div>
      <span class="text-slate-400">{{ scanCandidates !== null ? t("workspace.candidatesLeft", { count: scanCandidates.length }) : t("workspace.matchedTotal", { total: totalMatched }) }}</span>
    </div>

    <!-- Self Switches Table -->
    <div v-if="tab === 'selfSwitches'" class="max-h-96 overflow-auto rounded-xl border border-slate-800">
      <table class="w-full text-left text-xs">
        <thead class="sticky top-0 border-b border-slate-800 bg-slate-900 text-slate-400">
          <tr>
            <th class="px-3 py-2">Map</th>
            <th class="px-3 py-2">Event</th>
            <th class="px-3 py-2">Key</th>
            <th class="px-3 py-2 text-right">{{ t("workspace.value") }}</th>
          </tr>
        </thead>
        <tbody class="divide-y divide-slate-800/60">
          <tr v-for="ss in selfRows" :key="`${ss.mapId}-${ss.eventId}-${ss.key}`" class="hover:bg-slate-800/30">
            <td class="px-3 py-2 font-mono text-slate-400">{{ ss.mapId }}</td>
            <td class="px-3 py-2 font-mono text-slate-300">{{ ss.eventId }}</td>
            <td class="px-3 py-2 font-mono text-white">{{ ss.key }}</td>
            <td class="px-3 py-2 text-right">
              <button type="button" class="rounded px-2.5 py-0.5 font-mono" :class="ss.value ? 'bg-emerald-500/20 text-emerald-300' : 'bg-slate-800 text-slate-400'" @click="toggleSelfSwitch(ss)">
                {{ ss.value ? "ON" : "OFF" }}
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <!-- Switches / Variables Table -->
    <div v-else class="max-h-96 overflow-auto rounded-xl border border-slate-800">
      <table class="w-full text-left text-xs">
        <thead class="sticky top-0 border-b border-slate-800 bg-slate-900 text-slate-400">
          <tr>
            <th class="px-3 py-2">ID</th>
            <th class="px-3 py-2">{{ t("workspace.name") }}</th>
            <th class="px-3 py-2">{{ t("workspace.value") }}</th>
            <th v-if="capabilities.includes('locks')" class="px-3 py-2 text-right">{{ t("workspace.lock") }}</th>
          </tr>
        </thead>
        <tbody class="divide-y divide-slate-800/60">
          <tr v-for="r in rows" :key="r.id" class="hover:bg-slate-800/30">
            <td class="px-3 py-2 font-mono text-slate-400">{{ r.id }}</td>
            <td class="px-3 py-2 text-slate-100">{{ formatName(r.name) || "-" }}</td>
            <td class="px-3 py-2">
              <button v-if="tab === 'switches'" type="button" class="rounded px-2.5 py-0.5 font-mono" :class="r.value ? 'bg-emerald-500/20 text-emerald-300' : 'bg-slate-800 text-slate-400'" @click="toggleSwitch(r.id, Boolean(r.value))">
                {{ r.value ? "ON" : "OFF" }}
              </button>
              <input v-else :value="r.value" type="text" class="w-36 rounded border border-slate-800 bg-slate-950 px-2 py-0.5 font-mono text-white" @change="setVariable(r.id, ($event.target as HTMLInputElement).value)" />
            </td>
            <td v-if="capabilities.includes('locks')" class="px-3 py-2 text-right">
              <button type="button" class="inline-flex items-center gap-1 rounded border px-2 py-0.5" :class="activeLockIds.has(`lock-${tab}-${r.id}`) ? 'border-amber-400 bg-amber-500/25 text-amber-200' : 'border-amber-500/40 text-amber-300'" @click="toggleLockRow(r.id, r.value)">
                <Lock class="h-3 w-3" /> {{ activeLockIds.has(`lock-${tab}-${r.id}`) ? t("workspace.locked") : t("workspace.lock") }}
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <div
      v-if="tab !== 'selfSwitches' && totalMatched > 0"
      class="flex flex-wrap items-center justify-between gap-2 text-xs text-slate-400"
    >
      <div class="flex items-center gap-2">
        <span>{{ t("workspace.pageInfo", { page, totalPages, total: totalMatched }) }}</span>
        <select
          v-model.number="pageSize"
          class="rounded border border-slate-800 bg-slate-950 px-2 py-0.5 text-slate-200 outline-none focus:border-indigo-500"
        >
          <option :value="100">100 / {{ t("workspace.perPage") }}</option>
          <option :value="200">200 / {{ t("workspace.perPage") }}</option>
          <option :value="500">500 / {{ t("workspace.perPage") }}</option>
        </select>
      </div>
      <div class="flex items-center gap-1.5">
        <button
          type="button"
          :disabled="page <= 1"
          class="rounded border border-slate-800 bg-slate-900 px-2.5 py-1 text-slate-200 hover:bg-slate-800 disabled:opacity-40"
          @click="changePage(page - 1)"
        >
          {{ t("workspace.prevPage") }}
        </button>
        <button
          type="button"
          :disabled="page >= totalPages"
          class="rounded border border-slate-800 bg-slate-900 px-2.5 py-1 text-slate-200 hover:bg-slate-800 disabled:opacity-40"
          @click="changePage(page + 1)"
        >
          {{ t("workspace.nextPage") }}
        </button>
      </div>
    </div>
  </div>
</template>
