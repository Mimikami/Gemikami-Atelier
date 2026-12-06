<script setup lang="ts">
import { onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Heart, Lock, Play, Plus, RefreshCw, Save, Sparkles, Terminal, Wrench } from "lucide-vue-next";
import { rpcCall, type LockRule } from "../../api/tauri";

const props = defineProps<{ sessionId: string; capabilities: string[] }>();
const { t } = useI18n();

type SubSection = "units" | "items" | "switches" | "script";
type UnitGroup = "player" | "ally" | "enemy";
type ItemScope = "stock" | "weapons" | "items";

interface SrpgUnit {
  id: number;
  name: string;
  className: string;
  lv: number;
  exp: number;
  hp: number;
  maxHp: number;
  isWait: boolean;
  aliveState: number;
  stats: Record<string, number>;
}
interface SrpgItem {
  index?: number;
  id: number;
  name: string;
  isWeapon: boolean;
  limit: number;
  limitMax?: number;
}

const subTab = ref<SubSection>("units");
const unitGroup = ref<UnitGroup>("player");
const gold = ref(0);
const bonus = ref(0);
const mapName = ref("");
const units = ref<SrpgUnit[]>([]);
const selectedUnit = ref<SrpgUnit | null>(null);
const unitDraft = ref<Record<string, number>>({});

const itemScope = ref<ItemScope>("stock");
const itemQuery = ref("");
const items = ref<SrpgItem[]>([]);

const switchScope = ref<"global" | "local">("global");
const switches = ref<{ index: number; name: string; value: boolean }[]>([]);
const varTableIdx = ref(0);
const variables = ref<{ index: number; name: string; value: number }[]>([]);
const varDrafts = ref<Record<number, number>>({});

const activeLocks = ref<Set<string>>(new Set());
const scriptCode = ref("root.getMetaSession().getGold()");
const scriptOutput = ref<string | null>(null);
const actionError = ref<string | null>(null);

const statKeys = ["hp", "pow", "mag", "ski", "spd", "lck", "def", "mdf", "mov", "wlv", "bld"];

async function refreshLocks() {
  if (!props.capabilities.includes("locks")) return;
  const list = await rpcCall<LockRule[]>(props.sessionId, "lock.list", {});
  activeLocks.value = new Set(list.filter((l) => l.enabled).map((l) => l.id));
}

async function loadStatus() {
  try {
    const st = await rpcCall<{ gold: number; bonus: number; mapName: string }>(props.sessionId, "srpg.status", {});
    gold.value = st.gold;
    bonus.value = st.bonus;
    mapName.value = st.mapName;
  } catch (e) {
    actionError.value = e instanceof Error ? e.message : String(e);
  }
}

async function loadUnits() {
  try {
    const res = await rpcCall<{ units: SrpgUnit[] }>(props.sessionId, "srpg.units.list", { group: unitGroup.value });
    units.value = res.units;
    if (res.units.length > 0) {
      const keep = selectedUnit.value ? res.units.find((u) => u.id === selectedUnit.value!.id) : null;
      selectUnit(keep ?? res.units[0]);
    } else {
      selectedUnit.value = null;
    }
    await refreshLocks();
  } catch (e) {
    actionError.value = e instanceof Error ? e.message : String(e);
  }
}

function selectUnit(u: SrpgUnit) {
  selectedUnit.value = u;
  const d: Record<string, number> = { lv: u.lv, exp: u.exp, curHp: u.hp };
  for (const k of statKeys) d[k] = u.stats[k] ?? 0;
  unitDraft.value = d;
}

async function saveGold() {
  await rpcCall(props.sessionId, "currency.set", { value: Number(gold.value) || 0 });
  await loadStatus();
}

async function saveBonus() {
  await rpcCall(props.sessionId, "srpg.bonus.set", { value: Number(bonus.value) || 0 });
  await loadStatus();
}

async function toggleGoldLock() {
  const id = "srpg_gold";
  if (activeLocks.value.has(id)) {
    await rpcCall(props.sessionId, "lock.remove", { id });
  } else {
    await rpcCall(props.sessionId, "lock.set", {
      rule: { id, targetKind: "currency", targetPath: {}, mode: "min", value: Number(gold.value) || 0, enabled: true },
    });
  }
  await refreshLocks();
}

async function patchUnit(extra: Record<string, unknown> = {}) {
  if (!selectedUnit.value) return;
  const payload: Record<string, unknown> = {
    unitId: selectedUnit.value.id,
    lv: unitDraft.value.lv,
    exp: unitDraft.value.exp,
    hp: unitDraft.value.curHp,
    ...extra,
  };
  for (const k of statKeys) payload[k] = unitDraft.value[k];
  const updated = await rpcCall<SrpgUnit>(props.sessionId, "srpg.units.patch", payload);
  selectUnit(updated);
  await loadUnits();
}

async function toggleStatLock(stat: string) {
  if (!selectedUnit.value) return;
  const uid = selectedUnit.value.id;
  const id = `srpg_unit_${uid}_${stat}`;
  if (activeLocks.value.has(id)) {
    await rpcCall(props.sessionId, "lock.remove", { id });
  } else {
    await rpcCall(props.sessionId, "lock.set", {
      rule: {
        id,
        targetKind: "srpgUnitStat",
        targetPath: { unitId: uid, stat },
        mode: "min",
        value: Number(unitDraft.value[stat] ?? 0),
        enabled: true,
      },
    });
  }
  await refreshLocks();
}

async function loadItems() {
  const res = await rpcCall<{ entries: SrpgItem[] }>(props.sessionId, "srpg.items.list", {
    scope: itemScope.value,
    query: itemQuery.value,
  });
  items.value = res.entries;
}

async function giveItem(it: SrpgItem) {
  await rpcCall(props.sessionId, "srpg.items.give", { id: it.id, isWeapon: it.isWeapon, count: 1 });
  itemScope.value = "stock";
  await loadItems();
}

async function restoreDurability(idx: number) {
  await rpcCall(props.sessionId, "srpg.items.restoreDurability", { index: idx });
  await loadItems();
}

async function loadSwitchesAndVars() {
  const sw = await rpcCall<{ entries: { index: number; name: string; value: boolean }[] }>(props.sessionId, "srpg.switches.list", {
    scope: switchScope.value,
  });
  switches.value = sw.entries;
  const vr = await rpcCall<{ entries: { index: number; name: string; value: number }[] }>(props.sessionId, "srpg.variables.list", {
    tableIndex: varTableIdx.value,
  });
  variables.value = vr.entries;
  const vd: Record<number, number> = {};
  for (const v of vr.entries) vd[v.index] = v.value;
  varDrafts.value = vd;
}

async function toggleSwitch(idx: number, val: boolean) {
  await rpcCall(props.sessionId, "srpg.switches.set", { scope: switchScope.value, index: idx, value: !val });
  await loadSwitchesAndVars();
}

async function saveVar(idx: number) {
  await rpcCall(props.sessionId, "srpg.variables.set", { tableIndex: varTableIdx.value, index: idx, value: Number(varDrafts.value[idx] ?? 0) });
  await loadSwitchesAndVars();
}

async function runEval() {
  try {
    const res = await rpcCall<{ result: unknown; resultType: string }>(props.sessionId, "script.eval", { code: scriptCode.value });
    scriptOutput.value = `[${res.resultType}] ${String(res.result)}`;
  } catch (e) {
    scriptOutput.value = e instanceof Error ? e.message : String(e);
  }
}

onMounted(async () => {
  await loadStatus();
  await loadUnits();
  await refreshLocks();
});

watch(unitGroup, () => void loadUnits());
watch([itemScope, itemQuery], () => { if (subTab.value === "items") void loadItems(); });
watch([switchScope, varTableIdx], () => { if (subTab.value === "switches") void loadSwitchesAndVars(); });
watch(subTab, (v) => {
  if (v === "items") void loadItems();
  if (v === "switches") void loadSwitchesAndVars();
});
</script>

<template>
  <div class="space-y-4 text-xs">
    <div v-if="actionError" class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-rose-200">{{ actionError }}</div>

    <!-- Top Currency / Bonus / Sub-navigation -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex flex-wrap items-center gap-3">
          <div class="flex items-center gap-1.5">
            <span class="text-slate-400">Gold:</span>
            <input v-model.number="gold" type="number" class="w-28 rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" />
            <button type="button" class="rounded bg-indigo-600 px-2.5 py-1 text-white hover:bg-indigo-500" @click="saveGold"><Save class="h-3 w-3" /></button>
            <button type="button" class="rounded border px-2 py-1" :class="activeLocks.has('srpg_gold') ? 'border-amber-500 bg-amber-500/20 text-amber-300' : 'border-slate-700 text-slate-400'" @click="toggleGoldLock"><Lock class="h-3 w-3" /></button>
          </div>
          <div class="flex items-center gap-1.5">
            <span class="text-slate-400">Bonus:</span>
            <input v-model.number="bonus" type="number" class="w-24 rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" />
            <button type="button" class="rounded border border-slate-700 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="saveBonus"><Save class="h-3 w-3" /></button>
          </div>
          <span v-if="mapName" class="rounded bg-slate-800 px-2 py-0.5 text-slate-300">{{ mapName }}</span>
        </div>
        <button type="button" class="inline-flex items-center gap-1 rounded border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800" @click="loadStatus(); loadUnits();">
          <RefreshCw class="h-3.5 w-3.5" /> {{ t("workspace.refresh") }}
        </button>
      </div>

      <div class="flex flex-wrap gap-1.5 border-t border-slate-800 pt-2">
        <button v-for="tb in (['units', 'items', 'switches', 'script'] as SubSection[])" :key="tb" type="button" class="rounded-lg px-3 py-1 font-medium" :class="subTab === tb ? 'bg-indigo-600 text-white' : 'border border-slate-700 text-slate-300 hover:bg-slate-800'" @click="subTab = tb">
          {{ t(`phase2.srpgSub.${tb}`) }}
        </button>
      </div>
    </div>

    <!-- Units -->
    <div v-if="subTab === 'units'" class="grid gap-4 lg:grid-cols-[260px_1fr]">
      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-3 space-y-2">
        <div class="flex gap-1">
          <button v-for="g in (['player', 'ally', 'enemy'] as UnitGroup[])" :key="g" type="button" class="flex-1 rounded py-1 text-center" :class="unitGroup === g ? 'bg-indigo-600 text-white' : 'border border-slate-700 text-slate-300'" @click="unitGroup = g">
            {{ t(`phase2.srpgGroup.${g}`) }}
          </button>
        </div>
        <div class="max-h-96 overflow-y-auto space-y-1">
          <button v-for="u in units" :key="u.id" type="button" class="w-full flex items-center justify-between rounded-lg px-2.5 py-2 text-left transition" :class="selectedUnit?.id === u.id ? 'bg-indigo-600/30 border border-indigo-500/50 text-white' : 'hover:bg-slate-800/80 text-slate-300'" @click="selectUnit(u)">
            <span>{{ u.name }} <span class="text-[10px] text-slate-400">Lv.{{ u.lv }}</span></span>
            <span class="font-mono text-[11px] text-emerald-300">{{ u.hp }}/{{ u.maxHp }}</span>
          </button>
        </div>
      </div>

      <div v-if="selectedUnit" class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h3 class="text-sm font-semibold text-white">{{ selectedUnit.name }}</h3>
            <p class="text-slate-400">{{ selectedUnit.className }} (ID {{ selectedUnit.id }})</p>
          </div>
          <div class="flex flex-wrap gap-1.5">
            <button type="button" class="inline-flex items-center gap-1 rounded border border-emerald-500/40 px-2.5 py-1 text-emerald-300 hover:bg-emerald-500/15" @click="patchUnit({ fullHeal: true })">
              <Heart class="h-3 w-3" /> {{ t("phase2.fullHeal") }}
            </button>
            <button type="button" class="inline-flex items-center gap-1 rounded border border-sky-500/40 px-2.5 py-1 text-sky-300 hover:bg-sky-500/15" @click="patchUnit({ wait: false })">
              <Sparkles class="h-3 w-3" /> {{ t("phase2.clearWait") }}
            </button>
            <button type="button" class="inline-flex items-center gap-1 rounded bg-indigo-600 px-3 py-1 font-medium text-white hover:bg-indigo-500" @click="patchUnit()">
              <Save class="h-3 w-3" /> {{ t("phase2.applyStats") }}
            </button>
          </div>
        </div>

        <div class="grid gap-2 sm:grid-cols-3">
          <label class="flex items-center justify-between rounded border border-slate-800 bg-slate-950/60 px-2.5 py-1.5">
            <span class="text-slate-400">LV</span>
            <input v-model.number="unitDraft.lv" type="number" class="w-20 rounded border border-slate-700 bg-slate-900 px-2 py-0.5 text-right font-mono text-white" />
          </label>
          <label class="flex items-center justify-between rounded border border-slate-800 bg-slate-950/60 px-2.5 py-1.5">
            <span class="text-slate-400">EXP</span>
            <input v-model.number="unitDraft.exp" type="number" class="w-20 rounded border border-slate-700 bg-slate-900 px-2 py-0.5 text-right font-mono text-white" />
          </label>
          <div class="flex items-center justify-between rounded border border-slate-800 bg-slate-950/60 px-2.5 py-1.5 gap-1">
            <span class="text-slate-400">HP</span>
            <div class="flex items-center gap-1">
              <input v-model.number="unitDraft.curHp" type="number" class="w-20 rounded border border-slate-700 bg-slate-900 px-2 py-0.5 text-right font-mono text-white" />
              <button type="button" class="rounded border p-1" :class="activeLocks.has(`srpg_unit_${selectedUnit.id}_curHp`) ? 'border-amber-500 text-amber-300' : 'border-slate-700 text-slate-400'" @click="toggleStatLock('curHp')"><Lock class="h-3 w-3" /></button>
            </div>
          </div>
        </div>

        <div class="grid gap-2 sm:grid-cols-3 lg:grid-cols-4">
          <div v-for="sk in statKeys" :key="sk" class="flex items-center justify-between rounded border border-slate-800 bg-slate-950/60 px-2.5 py-1.5 gap-1">
            <span class="uppercase text-slate-400">{{ sk }}</span>
            <div class="flex items-center gap-1">
              <input v-model.number="unitDraft[sk]" type="number" class="w-16 rounded border border-slate-700 bg-slate-900 px-1.5 py-0.5 text-right font-mono text-white" />
              <button type="button" class="rounded border p-1" :class="activeLocks.has(`srpg_unit_${selectedUnit.id}_${sk}`) ? 'border-amber-500 text-amber-300' : 'border-slate-700 text-slate-400'" @click="toggleStatLock(sk)"><Lock class="h-3 w-3" /></button>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Stock & Items -->
    <div v-else-if="subTab === 'items'" class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex gap-1.5">
          <button v-for="sc in (['stock', 'weapons', 'items'] as ItemScope[])" :key="sc" type="button" class="rounded-lg px-3 py-1 font-medium" :class="itemScope === sc ? 'bg-indigo-600 text-white' : 'border border-slate-700 text-slate-300'" @click="itemScope = sc">
            {{ sc }}
          </button>
        </div>
        <input v-model="itemQuery" type="text" :placeholder="t('phase2.searchKey')" class="w-56 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-200" />
      </div>

      <div class="max-h-80 overflow-y-auto rounded-lg border border-slate-800 bg-slate-950/60 divide-y divide-slate-800/60">
        <div v-for="(it, idx) in items" :key="`${it.id}-${idx}`" class="flex items-center justify-between px-3 py-2">
          <div>
            <span class="font-medium text-slate-200">{{ it.name }}</span>
            <span class="ml-2 font-mono text-slate-400">ID {{ it.id }} · {{ it.limit }}{{ it.limitMax ? `/${it.limitMax}` : '' }}</span>
          </div>
          <button v-if="itemScope === 'stock' && it.index !== undefined" type="button" class="inline-flex items-center gap-1 rounded border border-emerald-500/40 px-2.5 py-1 text-emerald-300 hover:bg-emerald-500/15" @click="restoreDurability(it.index!)">
            <Wrench class="h-3 w-3" /> {{ t("phase2.restoreDurability") }}
          </button>
          <button v-else type="button" class="inline-flex items-center gap-1 rounded bg-indigo-600 px-2.5 py-1 text-white hover:bg-indigo-500" @click="giveItem(it)">
            <Plus class="h-3 w-3" /> {{ t("phase2.giveOne") }}
          </button>
        </div>
      </div>
    </div>

    <!-- Switches & Variables -->
    <div v-else-if="subTab === 'switches'" class="grid gap-4 lg:grid-cols-2">
      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-2">
        <div class="flex items-center justify-between">
          <h3 class="font-semibold text-slate-200">{{ t("phase2.switchesTitle") }}</h3>
          <div class="flex gap-1">
            <button type="button" class="rounded px-2 py-0.5" :class="switchScope === 'global' ? 'bg-indigo-600 text-white' : 'border border-slate-700 text-slate-300'" @click="switchScope = 'global'">Global</button>
            <button type="button" class="rounded px-2 py-0.5" :class="switchScope === 'local' ? 'bg-indigo-600 text-white' : 'border border-slate-700 text-slate-300'" @click="switchScope = 'local'">Local</button>
          </div>
        </div>
        <div class="max-h-72 overflow-y-auto divide-y divide-slate-800/60 rounded border border-slate-800 bg-slate-950/60">
          <div v-for="sw in switches" :key="sw.index" class="flex items-center justify-between px-3 py-1.5">
            <span class="text-slate-200">#{{ sw.index }} {{ sw.name }}</span>
            <button type="button" class="rounded px-2.5 py-0.5 font-mono" :class="sw.value ? 'bg-emerald-500/20 text-emerald-300' : 'bg-slate-800 text-slate-400'" @click="toggleSwitch(sw.index, sw.value)">
              {{ sw.value ? "ON" : "OFF" }}
            </button>
          </div>
        </div>
      </div>

      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-2">
        <div class="flex items-center justify-between">
          <h3 class="font-semibold text-slate-200">{{ t("phase2.variablesTitle") }}</h3>
          <div class="flex gap-1">
            <button v-for="ti in [0,1,2,3,4,5]" :key="ti" type="button" class="rounded px-2 py-0.5" :class="varTableIdx === ti ? 'bg-indigo-600 text-white' : 'border border-slate-700 text-slate-300'" @click="varTableIdx = ti">T{{ ti + 1 }}</button>
          </div>
        </div>
        <div class="max-h-72 overflow-y-auto divide-y divide-slate-800/60 rounded border border-slate-800 bg-slate-950/60">
          <div v-for="vr in variables" :key="vr.index" class="flex items-center justify-between gap-2 px-3 py-1.5">
            <span class="truncate text-slate-200">#{{ vr.index }} {{ vr.name }}</span>
            <div class="flex items-center gap-1">
              <input v-model.number="varDrafts[vr.index]" type="number" class="w-24 rounded border border-slate-700 bg-slate-900 px-2 py-0.5 text-right font-mono text-white" />
              <button type="button" class="rounded border border-indigo-500/40 px-2 py-0.5 text-indigo-300" @click="saveVar(vr.index)"><Save class="h-3 w-3" /></button>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Script Console -->
    <div v-else class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-2">
      <h3 class="flex items-center gap-1.5 font-semibold text-slate-200"><Terminal class="h-3.5 w-3.5 text-indigo-400" /> {{ t("phase2.scriptConsole") }} (JScript)</h3>
      <textarea v-model="scriptCode" rows="4" class="w-full rounded-lg border border-slate-700 bg-slate-950 p-2 font-mono text-slate-100" />
      <div class="flex items-center justify-between gap-2">
        <button type="button" class="inline-flex items-center gap-1 rounded-lg bg-indigo-600 px-3 py-1.5 font-medium text-white hover:bg-indigo-500" @click="runEval"><Play class="h-3.5 w-3.5" /> {{ t("phase2.execute") }}</button>
        <span v-if="scriptOutput !== null" class="truncate font-mono text-emerald-300">{{ scriptOutput }}</span>
      </div>
    </div>
  </div>
</template>
