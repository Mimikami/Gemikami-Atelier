<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { RefreshCw, Navigation, Play } from "lucide-vue-next";
import { rpcCall } from "../../api/tauri";

const props = defineProps<{ sessionId: string; formatName: (raw: string) => string }>();
const { t } = useI18n();

interface MapEventSummary {
  id: number;
  name: string;
  note: string;
  x: number;
  y: number;
  pageCount: number;
}

interface MapInfoResp {
  mapId: number;
  mapName: string;
  width: number;
  height: number;
  playerX: number;
  playerY: number;
  through: boolean;
  maps: { id: number; name: string }[];
  events: MapEventSummary[];
}

interface EventDetailResp {
  id: number;
  mapId: number;
  name: string;
  note: string;
  x: number;
  y: number;
  selfSwitches: Record<string, boolean>;
  pages: { pageIndex: number; conditions: Record<string, unknown>; commands: { index: number; summary: string }[] }[];
}

const mapInfo = ref<MapInfoResp | null>(null);
const targetMapId = ref(1);
const teleportX = ref(0);
const teleportY = ref(0);
const through = ref(false);
const query = ref("");
const selectedEventId = ref<number | null>(null);
const eventDetail = ref<EventDetailResp | null>(null);
const openPageIdx = ref<number | null>(null);
const actionError = ref<string | null>(null);

const filteredEvents = computed(() => {
  const evs = mapInfo.value?.events ?? [];
  const q = query.value.toLowerCase();
  if (!q) return evs;
  return evs.filter((e) => e.name.toLowerCase().includes(q) || String(e.id).includes(q));
});

async function load() {
  actionError.value = null;
  try {
    const res = await rpcCall<MapInfoResp>(props.sessionId, "map.info", {});
    mapInfo.value = res;
    targetMapId.value = res.mapId;
    teleportX.value = res.playerX;
    teleportY.value = res.playerY;
    through.value = res.through;
    if (res.events.length > 0 && selectedEventId.value === null) {
      await selectEvent(res.events[0].id);
    } else if (selectedEventId.value !== null) {
      await selectEvent(selectedEventId.value);
    }
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function selectEvent(id: number) {
  selectedEventId.value = id;
  openPageIdx.value = null;
  try {
    eventDetail.value = await rpcCall<EventDetailResp>(props.sessionId, "map.eventDetail", { eventId: id });
  } catch {
    eventDetail.value = null;
  }
}

onMounted(() => {
  void load();
});

async function teleport(x = teleportX.value, y = teleportY.value, mapId = targetMapId.value) {
  await rpcCall(props.sessionId, "map.teleport", { mapId, x, y });
  await load();
}

async function toggleThrough() {
  through.value = !through.value;
  await rpcCall(props.sessionId, "rm.setFlags", { flags: { through: through.value } });
}

async function toggleAllSelf(val: boolean) {
  await rpcCall(props.sessionId, "map.toggleAllSelfSwitches", { value: val });
  if (selectedEventId.value !== null) await selectEvent(selectedEventId.value);
}

async function toggleSelfSwitch(key: string) {
  if (!eventDetail.value) return;
  const cur = Boolean(eventDetail.value.selfSwitches[key]);
  await rpcCall(props.sessionId, "selfSwitches.set", {
    mapId: eventDetail.value.mapId,
    eventId: eventDetail.value.id,
    key,
    value: !cur,
  });
  await selectEvent(eventDetail.value.id);
}

async function runEvent(id: number) {
  await rpcCall(props.sessionId, "map.runEvent", { eventId: id });
}
</script>

<template>
  <div class="space-y-4 text-xs">
    <div v-if="actionError" class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-rose-300">
      {{ actionError }}
    </div>

    <!-- Top Map & Teleport Toolbar -->
    <div v-if="mapInfo" class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-900/60 p-3">
      <div class="flex flex-wrap items-center gap-2">
        <span class="font-semibold text-white">{{ t("workspace.mapEvents.mapHeader", { id: mapInfo.mapId, name: mapInfo.mapName || "-" }) }}</span>
        <select v-if="mapInfo.maps.length > 0" v-model.number="targetMapId" class="rounded border border-slate-700 bg-slate-950 px-2 py-1 text-white">
          <option v-for="m in mapInfo.maps" :key="m.id" :value="m.id">{{ m.id }}: {{ m.name }}</option>
        </select>
        <span class="text-slate-400">X</span>
        <input v-model.number="teleportX" type="number" class="w-16 rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" />
        <span class="text-slate-400">Y</span>
        <input v-model.number="teleportY" type="number" class="w-16 rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" />
        <button type="button" class="inline-flex items-center gap-1 rounded bg-indigo-600 px-2.5 py-1 text-white hover:bg-indigo-500" @click="teleport()">
          <Navigation class="h-3 w-3" /> {{ t("workspace.mapEvents.teleportCoords") }}
        </button>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <label class="flex items-center gap-1.5 text-slate-300">
          <input :checked="through" type="checkbox" class="accent-indigo-500" @change="toggleThrough" /> {{ t("workspace.mapEvents.through") }}
        </label>
        <button type="button" class="rounded border border-slate-700 px-2 py-1 text-slate-200 hover:bg-slate-800" @click="toggleAllSelf(true)">{{ t("workspace.mapEvents.allSelfOn") }}</button>
        <button type="button" class="rounded border border-slate-700 px-2 py-1 text-slate-200 hover:bg-slate-800" @click="toggleAllSelf(false)">{{ t("workspace.mapEvents.allSelfOff") }}</button>
        <button type="button" class="inline-flex items-center gap-1 rounded border border-slate-700 px-2 py-1 text-slate-300 hover:bg-slate-800" @click="load">
          <RefreshCw class="h-3 w-3" /> {{ t("workspace.refresh") }}
        </button>
      </div>
    </div>

    <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
      <!-- Left Events List -->
      <div class="space-y-2 rounded-xl border border-slate-800 bg-slate-900/50 p-3">
        <input v-model="query" type="text" :placeholder="t('workspace.mapEvents.searchPlaceholder')" class="w-full rounded-lg border border-slate-800 bg-slate-950 px-2.5 py-1 text-white outline-none focus:border-indigo-500" />
        <div class="max-h-[420px] overflow-auto divide-y divide-slate-800/60">
          <div
            v-for="ev in filteredEvents"
            :key="ev.id"
            class="flex cursor-pointer items-center justify-between px-2.5 py-2 transition"
            :class="selectedEventId === ev.id ? 'bg-indigo-600/20 text-white' : 'text-slate-300 hover:bg-slate-800/40'"
            @click="selectEvent(ev.id)"
          >
            <span class="truncate">{{ ev.id }}: {{ formatName(ev.name) || t("workspace.mapEvents.unnamedEvent") }}</span>
            <span class="font-mono text-slate-400">({{ ev.x }}, {{ ev.y }})</span>
          </div>
        </div>
      </div>

      <!-- Right Event Detail -->
      <div v-if="eventDetail" class="rounded-xl border border-slate-800 bg-slate-900/50 p-4 space-y-3">
        <div class="flex flex-wrap items-center justify-between gap-2 border-b border-slate-800 pb-2.5">
          <div>
            <div class="text-sm font-semibold text-white">{{ eventDetail.id }}: {{ formatName(eventDetail.name) || t("workspace.mapEvents.unnamed") }}</div>
            <div class="font-mono text-slate-400">Pos: {{ eventDetail.x }}, {{ eventDetail.y }}</div>
          </div>
          <div class="flex gap-1.5">
            <button type="button" class="inline-flex items-center gap-1 rounded bg-indigo-600 px-2.5 py-1 text-white hover:bg-indigo-500" @click="teleport(eventDetail.x, eventDetail.y, eventDetail.mapId)">
              <Navigation class="h-3 w-3" /> {{ t("workspace.mapEvents.teleportToEvent") }}
            </button>
            <button type="button" class="inline-flex items-center gap-1 rounded bg-emerald-700/80 px-2.5 py-1 text-white hover:bg-emerald-600" @click="runEvent(eventDetail.id)">
              <Play class="h-3 w-3" /> {{ t("workspace.mapEvents.triggerEvent") }}
            </button>
          </div>
        </div>

        <div v-if="eventDetail.note" class="rounded bg-slate-950/60 p-2 text-slate-300">
          {{ t("workspace.mapEvents.descriptionPrefix") }} {{ eventDetail.note }}
        </div>

        <!-- Self Switches A/B/C/D -->
        <div class="flex items-center gap-2">
          <span class="text-slate-400">{{ t("workspace.mapEvents.selfSwitchesLabel") }}</span>
          <button
            v-for="k in ['A', 'B', 'C', 'D']"
            :key="k"
            type="button"
            class="rounded border px-2.5 py-0.5 font-mono"
            :class="eventDetail.selfSwitches[k] ? 'border-emerald-500/50 bg-emerald-500/20 text-emerald-300' : 'border-slate-700 text-slate-400'"
            @click="toggleSelfSwitch(k)"
          >
            {{ k }}: {{ eventDetail.selfSwitches[k] ? "ON" : "OFF" }}
          </button>
        </div>

        <!-- Pages & Interpreter -->
        <div class="max-h-72 overflow-auto space-y-2">
          <div v-for="pg in eventDetail.pages" :key="pg.pageIndex" class="rounded-lg border border-slate-800 bg-slate-950/60 p-2.5 space-y-2">
            <div class="flex items-center justify-between">
              <span class="font-medium text-slate-200">{{ t("workspace.mapEvents.pageLength", { page: pg.pageIndex, len: pg.commands.length }) }}</span>
              <button type="button" class="rounded border border-slate-700 px-2 py-0.5 text-indigo-300 hover:bg-slate-800" @click="openPageIdx = openPageIdx === pg.pageIndex ? null : pg.pageIndex">
                {{ openPageIdx === pg.pageIndex ? t("workspace.mapEvents.collapseCommands") : t("workspace.mapEvents.eventInterpreter") }}
              </button>
            </div>
            <div v-if="openPageIdx === pg.pageIndex" class="max-h-40 overflow-auto rounded bg-slate-900 p-2 font-mono text-[11px] space-y-0.5 text-slate-300">
              <div v-for="cmd in pg.commands" :key="cmd.index">[{{ cmd.index }}] {{ cmd.summary }}</div>
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
