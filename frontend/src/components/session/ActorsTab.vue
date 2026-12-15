<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Lock } from "lucide-vue-next";
import { rpcCall, type ActorSummary, type LockRule } from "../../api/tauri";

const props = defineProps<{ sessionId: string; capabilities: string[] }>();
const { t, tm } = useI18n();

interface ActorsMeta {
  classes: { id: number; name: string }[];
  states: { id: number; name: string }[];
  skills: { id: number; name: string }[];
  weapons: { id: number; name: string }[];
  armors: { id: number; name: string }[];
}

const actors = ref<ActorSummary[]>([]);
const meta = ref<ActorsMeta>({ classes: [], states: [], skills: [], weapons: [], armors: [] });
const query = ref("");
const selectedId = ref<number | null>(null);
const subView = ref<"base" | "states" | "skills" | "equips">("base");
const draftName = ref("");
const draftNickname = ref("");
const draftProfile = ref("");
const draftClassId = ref(1);
const draftHp = ref(0);
const draftMp = ref(0);
const draftTp = ref(0);
const draftLv = ref(1);
const draftExp = ref(0);
const draftParamPlus = ref<number[]>([0, 0, 0, 0, 0, 0, 0, 0]);
const activeLockIds = ref<Set<string>>(new Set());
const actionError = ref<string | null>(null);

const statNames = computed(() => tm("workspace.actors.stats") as string[]);

const filteredActors = computed(() => {
  const q = query.value.toLowerCase();
  if (!q) return actors.value;
  return actors.value.filter((a) => a.name.toLowerCase().includes(q) || String(a.id).includes(q));
});

const selected = computed(() => actors.value.find((a) => a.id === selectedId.value) ?? null);

async function refreshLocks() {
  if (!props.capabilities.includes("locks")) return;
  const locks = await rpcCall<LockRule[]>(props.sessionId, "lock.list", {});
  activeLockIds.value = new Set(locks.filter((l) => l.enabled).map((l) => l.id));
}

async function load() {
  actionError.value = null;
  try {
    const [list, m] = await Promise.all([
      rpcCall<ActorSummary[]>(props.sessionId, "actors.list", {}),
      rpcCall<ActorsMeta>(props.sessionId, "actors.meta", {}).catch(() => ({
        classes: [],
        states: [],
        skills: [],
        weapons: [],
        armors: [],
      })),
    ]);
    actors.value = list;
    meta.value = m;
    if (actors.value.length > 0 && selectedId.value === null) {
      selectActor(actors.value[0]);
    } else if (selected.value) {
      selectActor(selected.value);
    }
    await refreshLocks();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

function selectActor(a: ActorSummary) {
  selectedId.value = a.id;
  draftName.value = a.name;
  draftNickname.value = a.nickname;
  draftProfile.value = a.profile ?? "";
  draftClassId.value = a.classId ?? 1;
  draftHp.value = a.hp;
  draftMp.value = a.mp;
  draftTp.value = a.tp;
  draftLv.value = a.level;
  draftExp.value = a.exp;
  draftParamPlus.value = [...(a.paramPlus ?? [0, 0, 0, 0, 0, 0, 0, 0])];
}

onMounted(() => {
  void load();
});

async function saveActor() {
  if (!selected.value) return;
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "actors.patch", {
      actorId: selected.value.id,
      name: draftName.value,
      nickname: draftNickname.value,
      profile: draftProfile.value,
      classId: draftClassId.value,
      hp: draftHp.value,
      mp: draftMp.value,
      tp: draftTp.value,
      level: draftLv.value,
      exp: draftExp.value,
      paramPlus: draftParamPlus.value,
    });
    await load();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function toggleInParty(a: ActorSummary) {
  await rpcCall(props.sessionId, "actors.patch", { actorId: a.id, inParty: !a.inParty });
  await load();
}

async function adjustParamPlus(idx: number, delta: number) {
  if (!selected.value) return;
  await rpcCall(props.sessionId, "actors.patch", {
    actorId: selected.value.id,
    paramOffsets: { [idx]: delta },
  });
  await load();
}

async function toggleState(stateId: number, active: boolean) {
  if (!selected.value) return;
  await rpcCall(props.sessionId, "actors.setState", { actorId: selected.value.id, stateId, active });
  await load();
}

async function toggleSkill(skillId: number, learned: boolean) {
  if (!selected.value) return;
  await rpcCall(props.sessionId, "actors.setSkill", { actorId: selected.value.id, skillId, learned });
  await load();
}

async function setEquip(slotId: number, itemId: number) {
  if (!selected.value) return;
  await rpcCall(props.sessionId, "actors.patch", {
    actorId: selected.value.id,
    equipSlot: slotId,
    equipItemId: itemId,
  });
  await load();
}

async function toggleLockStat(stat: "hp" | "mp" | "tp", val: number) {
  if (!selected.value) return;
  actionError.value = null;
  const lockId = `lock-actor-${selected.value.id}-${stat}`;
  try {
    if (activeLockIds.value.has(lockId)) {
      await rpcCall(props.sessionId, "lock.remove", { id: lockId });
    } else {
      await rpcCall(props.sessionId, "lock.set", {
        rule: {
          id: lockId,
          targetKind: "actorStat",
          targetPath: { actorId: selected.value.id, stat },
          mode: "min",
          value: val,
          enabled: true,
        },
      });
    }
    await refreshLocks();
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
    <div class="grid grid-cols-1 gap-4 md:grid-cols-3">
      <!-- Left Actor List -->
      <div class="space-y-2 rounded-xl border border-slate-800 bg-slate-900/50 p-3">
        <input v-model="query" type="text" :placeholder="t('workspace.actors.searchPlaceholder')" class="w-full rounded-lg border border-slate-800 bg-slate-950 px-2.5 py-1 text-white outline-none focus:border-indigo-500" />
        <div class="max-h-[440px] space-y-1 overflow-auto">
          <div
            v-for="a in filteredActors"
            :key="a.id"
            class="flex cursor-pointer items-center justify-between rounded-lg px-2.5 py-2 transition"
            :class="selectedId === a.id ? 'bg-indigo-600/25 text-white ring-1 ring-indigo-500/40' : 'text-slate-300 hover:bg-slate-800/60'"
            @click="selectActor(a)"
          >
            <div class="flex items-center gap-2 min-w-0">
              <input type="checkbox" :checked="a.inParty" :title="t('workspace.actors.inPartyTitle')" class="accent-indigo-500" @click.stop="toggleInParty(a)" />
              <span class="truncate font-medium">{{ a.id }}: {{ a.name }}</span>
            </div>
            <span class="font-mono text-slate-400">Lv.{{ a.level }}</span>
          </div>
        </div>
      </div>

      <!-- Right Actor Editor -->
      <div v-if="selected" class="space-y-4 rounded-xl border border-slate-800 bg-slate-900/50 p-4 md:col-span-2">
        <div class="flex flex-wrap items-center justify-between gap-2 border-b border-slate-800 pb-3">
          <div class="flex gap-1.5">
            <button type="button" class="rounded-lg px-2.5 py-1 font-medium" :class="subView === 'base' ? 'bg-indigo-600 text-white' : 'bg-slate-800 text-slate-300'" @click="subView = 'base'">{{ t("workspace.actors.tabBase") }}</button>
            <button v-if="capabilities.includes('actors.states')" type="button" class="rounded-lg px-2.5 py-1 font-medium" :class="subView === 'states' ? 'bg-indigo-600 text-white' : 'bg-slate-800 text-slate-300'" @click="subView = 'states'">{{ t("workspace.actors.tabStates") }}</button>
            <button v-if="capabilities.includes('actors.skills')" type="button" class="rounded-lg px-2.5 py-1 font-medium" :class="subView === 'skills' ? 'bg-indigo-600 text-white' : 'bg-slate-800 text-slate-300'" @click="subView = 'skills'">{{ t("workspace.actors.tabSkills") }}</button>
            <button v-if="capabilities.includes('actors.equip')" type="button" class="rounded-lg px-2.5 py-1 font-medium" :class="subView === 'equips' ? 'bg-indigo-600 text-white' : 'bg-slate-800 text-slate-300'" @click="subView = 'equips'">{{ t("workspace.actors.tabEquips") }}</button>
          </div>
          <button type="button" class="rounded-lg bg-indigo-600 px-3.5 py-1.5 font-medium text-white hover:bg-indigo-500" @click="saveActor">
            {{ t("workspace.apply") }}
          </button>
        </div>

        <!-- Base Stats -->
        <div v-if="subView === 'base'" class="space-y-4">
          <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
            <label class="space-y-1"><span class="text-slate-400">{{ t("workspace.name") }}</span><input v-model="draftName" type="text" class="w-full rounded border border-slate-800 bg-slate-950 px-2.5 py-1 text-white" /></label>
            <label class="space-y-1"><span class="text-slate-400">{{ t("workspace.actors.nickname") }}</span><input v-model="draftNickname" type="text" class="w-full rounded border border-slate-800 bg-slate-950 px-2.5 py-1 text-white" /></label>
            <label class="space-y-1 sm:col-span-2"><span class="text-slate-400">{{ t("workspace.actors.description") }}</span><input v-model="draftProfile" type="text" class="w-full rounded border border-slate-800 bg-slate-950 px-2.5 py-1 text-white" /></label>
            <label v-if="meta.classes.length > 0" class="space-y-1">
              <span class="text-slate-400">{{ t("workspace.actors.classLabel") }}</span>
              <select v-model.number="draftClassId" class="w-full rounded border border-slate-800 bg-slate-950 px-2.5 py-1 text-white">
                <option v-for="c in meta.classes" :key="c.id" :value="c.id">{{ c.id }}: {{ c.name }}</option>
              </select>
            </label>
            <div class="grid grid-cols-2 gap-2">
              <label class="space-y-1"><span class="text-slate-400">{{ t("workspace.actors.levelWithMax", { max: selected.maxLevel ?? 99 }) }}</span><input v-model.number="draftLv" type="number" class="w-full rounded border border-slate-800 bg-slate-950 px-2 py-1 font-mono text-white" /></label>
              <label class="space-y-1"><span class="text-slate-400">{{ t("workspace.actors.exp") }}</span><input v-model.number="draftExp" type="number" class="w-full rounded border border-slate-800 bg-slate-950 px-2 py-1 font-mono text-white" /></label>
            </div>
          </div>

          <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
            <div class="space-y-1">
              <label class="text-slate-400">HP / {{ selected.maxHp }}</label>
              <div class="flex gap-1">
                <input v-model.number="draftHp" type="number" class="w-full rounded border border-slate-800 bg-slate-950 px-2 py-1 font-mono text-white" />
                <button v-if="capabilities.includes('locks')" type="button" class="rounded border px-2" :class="activeLockIds.has(`lock-actor-${selected.id}-hp`) ? 'border-amber-400 bg-amber-500/20 text-amber-200' : 'border-amber-500/40 text-amber-300'" @click="toggleLockStat('hp', draftHp)"><Lock class="h-3 w-3" /></button>
              </div>
            </div>
            <div class="space-y-1">
              <label class="text-slate-400">MP / {{ selected.maxMp }}</label>
              <div class="flex gap-1">
                <input v-model.number="draftMp" type="number" class="w-full rounded border border-slate-800 bg-slate-950 px-2 py-1 font-mono text-white" />
                <button v-if="capabilities.includes('locks')" type="button" class="rounded border px-2" :class="activeLockIds.has(`lock-actor-${selected.id}-mp`) ? 'border-amber-400 bg-amber-500/20 text-amber-200' : 'border-amber-500/40 text-amber-300'" @click="toggleLockStat('mp', draftMp)"><Lock class="h-3 w-3" /></button>
              </div>
            </div>
            <div class="space-y-1">
              <label class="text-slate-400">TP / {{ selected.maxTp }}</label>
              <div class="flex gap-1">
                <input v-model.number="draftTp" type="number" class="w-full rounded border border-slate-800 bg-slate-950 px-2 py-1 font-mono text-white" />
                <button v-if="capabilities.includes('locks')" type="button" class="rounded border px-2" :class="activeLockIds.has(`lock-actor-${selected.id}-tp`) ? 'border-amber-400 bg-amber-500/20 text-amber-200' : 'border-amber-500/40 text-amber-300'" @click="toggleLockStat('tp', draftTp)"><Lock class="h-3 w-3" /></button>
              </div>
            </div>
          </div>

          <!-- 8 Params + paramPlus -->
          <div class="space-y-1.5 border-t border-slate-800 pt-3">
            <div class="grid grid-cols-12 text-slate-400 px-1">
              <span class="col-span-3">{{ t("workspace.name") }}</span>
              <span class="col-span-2">{{ t("workspace.value") }}</span>
              <span class="col-span-2">{{ t("workspace.actors.bonus") }}</span>
              <span class="col-span-5 text-right">{{ t("workspace.actors.quickAdjust") }}</span>
            </div>
            <div v-for="(sname, idx) in statNames" :key="sname" class="grid grid-cols-12 items-center gap-1 rounded bg-slate-950/60 px-2 py-1">
              <span class="col-span-3 text-slate-200">{{ sname }}</span>
              <span class="col-span-2 font-mono text-indigo-300">{{ selected.params[idx] ?? 0 }}</span>
              <input v-model.number="draftParamPlus[idx]" type="number" class="col-span-2 rounded border border-slate-800 bg-slate-900 px-1.5 py-0.5 font-mono text-white" />
              <div class="col-span-5 flex justify-end gap-1">
                <button type="button" class="rounded bg-slate-800 px-1.5 py-0.5 text-slate-200 hover:bg-slate-700" @click="adjustParamPlus(idx, -100)">-100</button>
                <button type="button" class="rounded bg-slate-800 px-1.5 py-0.5 text-slate-200 hover:bg-slate-700" @click="adjustParamPlus(idx, -1)">-1</button>
                <button type="button" class="rounded bg-slate-800 px-1.5 py-0.5 text-slate-200 hover:bg-slate-700" @click="adjustParamPlus(idx, 1)">+1</button>
                <button type="button" class="rounded bg-slate-800 px-1.5 py-0.5 text-slate-200 hover:bg-slate-700" @click="adjustParamPlus(idx, 100)">+100</button>
              </div>
            </div>
          </div>
        </div>

        <!-- States -->
        <div v-else-if="subView === 'states'" class="max-h-80 overflow-auto space-y-1">
          <div v-for="st in meta.states" :key="st.id" class="flex items-center justify-between rounded bg-slate-950/60 px-3 py-1.5">
            <span>{{ st.id }}: {{ st.name }}</span>
            <button
              type="button"
              class="rounded px-2.5 py-0.5"
              :class="selected.states?.some((s) => s.id === st.id) ? 'bg-emerald-600/30 text-emerald-300' : 'bg-slate-800 text-slate-400'"
              @click="toggleState(st.id, !selected.states?.some((s) => s.id === st.id))"
            >
              {{ selected.states?.some((s) => s.id === st.id) ? t("workspace.actors.stateAttached") : t("workspace.actors.stateAttach") }}
            </button>
          </div>
        </div>

        <!-- Skills -->
        <div v-else-if="subView === 'skills'" class="max-h-80 overflow-auto space-y-1">
          <div v-for="sk in meta.skills" :key="sk.id" class="flex items-center justify-between rounded bg-slate-950/60 px-3 py-1.5">
            <span>{{ sk.id }}: {{ sk.name }}</span>
            <button
              type="button"
              class="rounded px-2.5 py-0.5"
              :class="selected.skills?.some((s) => s.id === sk.id) ? 'bg-indigo-600/30 text-indigo-300' : 'bg-slate-800 text-slate-400'"
              @click="toggleSkill(sk.id, !selected.skills?.some((s) => s.id === sk.id))"
            >
              {{ selected.skills?.some((s) => s.id === sk.id) ? t("workspace.actors.skillLearned") : t("workspace.actors.skillLearn") }}
            </button>
          </div>
        </div>

        <!-- Equips -->
        <div v-else class="space-y-2">
          <div v-for="eq in (selected.equips ?? [])" :key="eq.slotId" class="flex items-center justify-between gap-2 rounded bg-slate-950/60 px-3 py-2">
            <span class="text-slate-300">{{ t("workspace.actors.slotLabel", { id: eq.slotId, kind: eq.kind === "weapon" ? t("workspace.invKinds.weapon") : t("workspace.invKinds.armor") }) }}</span>
            <select
              :value="eq.id"
              class="w-64 rounded border border-slate-800 bg-slate-900 px-2 py-1 text-white"
              @change="setEquip(eq.slotId, Number(($event.target as HTMLSelectElement).value))"
            >
              <option :value="0">{{ t("workspace.actors.emptyOption") }}</option>
              <option v-for="opt in (eq.kind === 'weapon' ? meta.weapons : meta.armors)" :key="opt.id" :value="opt.id">
                {{ opt.id }}: {{ opt.name }}
              </option>
            </select>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
