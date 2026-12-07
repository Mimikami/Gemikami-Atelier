<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Wifi, WifiOff, Unplug, Terminal, ChevronDown, ChevronRight, Gamepad2, FolderOpen, FileArchive } from "lucide-vue-next";
import { exportDebugLogs, isTranslationSupportedEngine, openLogsDir } from "../api/tauri";
import { useAppStore } from "../stores/app";
import OverviewBattleTab from "../components/session/OverviewBattleTab.vue";
import ActorsTab from "../components/session/ActorsTab.vue";
import InventoryTab from "../components/session/InventoryTab.vue";
import SwitchesVarsTab from "../components/session/SwitchesVarsTab.vue";
import MapEventsTab from "../components/session/MapEventsTab.vue";
import CommonEventsTab from "../components/session/CommonEventsTab.vue";
import DataInspectorTab from "../components/session/DataInspectorTab.vue";
import WolfDbTab from "../components/session/WolfDbTab.vue";
import RenpyTab from "../components/session/RenpyTab.vue";
import TyranoTab from "../components/session/TyranoTab.vue";
import KrkrTab from "../components/session/KrkrTab.vue";
import SrpgTab from "../components/session/SrpgTab.vue";
import LocksTab from "../components/session/LocksTab.vue";
import RealtimeTranslationBar from "../components/session/RealtimeTranslationBar.vue";

const { t } = useI18n();
const store = useAppStore();
const showLogs = ref(false);

const activeSubTab = ref<
  | "overview"
  | "inventory"
  | "switches"
  | "actors"
  | "map"
  | "commonEvents"
  | "dataInspector"
  | "wolfDb"
  | "renpy"
  | "tyrano"
  | "krkr"
  | "srpg"
  | "locks"
>("overview");

onMounted(() => {
  void store.refreshSessions();
  void store.refreshLanStatus();
  void store.refreshLaunchLogs();
});

const currentSession = computed(() =>
  store.readySessions.find((s) => s.sessionId === store.activeSessionId) ?? store.readySessions[0] ?? null
);

watch(
  () => [currentSession.value?.sessionId, currentSession.value?.ready?.engineId] as const,
  ([sid, engineId], oldVal) => {
    if (!sid || sid === oldVal?.[0]) return;
    if (engineId === "wolf-rpg") activeSubTab.value = "wolfDb";
    else if (engineId === "renpy") activeSubTab.value = "renpy";
    else if (engineId === "tyrano-webshell") activeSubTab.value = "tyrano";
    else if (engineId === "krkr") activeSubTab.value = "krkr";
    else if (engineId === "srpg-studio") activeSubTab.value = "srpg";
    else if (["wolfDb", "renpy", "tyrano", "krkr", "srpg"].includes(activeSubTab.value)) {
      activeSubTab.value = "overview";
    }
  },
  { immediate: true }
);

const nativeHookConnected = computed(() => !currentSession.value && store.sessions.length > 0);

const capabilities = computed(() => currentSession.value?.ready?.capabilities ?? []);

const visibleTabs = computed(() => {
  const caps = capabilities.value;
  const isSrpg = caps.includes("srpg.panel");
  const list: { id: typeof activeSubTab.value; key: string; show: boolean }[] = [
    { id: "renpy", key: "session.tabs.renpy", show: caps.includes("renpy.panel") },
    { id: "tyrano", key: "session.tabs.tyrano", show: caps.includes("tyrano.panel") },
    { id: "krkr", key: "session.tabs.krkr", show: caps.includes("krkr.panel") },
    { id: "srpg", key: "session.tabs.srpg", show: isSrpg },
    {
      id: "overview",
      key: "session.tabs.overview",
      show:
        !isSrpg &&
        (caps.includes("currency") ||
          caps.includes("battle.godMode") ||
          caps.includes("battle.control")),
    },
    {
      id: "inventory",
      key: "session.tabs.inventory",
      show: !isSrpg && (caps.includes("inventory.items") || caps.includes("inventory.weapons") || caps.includes("inventory.armors")),
    },
    { id: "switches", key: "session.tabs.switches", show: !isSrpg && (caps.includes("switches") || caps.includes("variables")) },
    { id: "actors", key: "session.tabs.actors", show: !isSrpg && caps.includes("actors.list") },
    { id: "map", key: "session.tabs.map", show: caps.includes("world.teleport") },
    { id: "commonEvents", key: "session.tabs.commonEvents", show: caps.includes("commonEvents") },
    { id: "dataInspector", key: "session.tabs.dataInspector", show: caps.includes("data.inspector") },
    { id: "wolfDb", key: "session.tabs.wolfDb", show: caps.includes("wolfDb") },
    { id: "locks", key: "session.tabs.locks", show: caps.includes("locks") },
  ];
  return list.filter((x) => x.show);
});

watch(
  visibleTabs,
  (tabs) => {
    if (tabs.length > 0 && !tabs.some((tb) => tb.id === activeSubTab.value)) {
      activeSubTab.value = tabs[0].id;
    }
  },
  { immediate: true }
);

const formatName = (raw: string) => store.formatWithGlossary(raw);
</script>

<template>
  <div class="space-y-6">
    <!-- Header + LAN WebUI -->
    <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div>
        <h1 class="text-xl font-semibold text-white">{{ t("session.title") }}</h1>
        <p class="mt-1 text-xs text-slate-400">
          {{ currentSession?.ready ? `${currentSession.ready.gameTitle} · ${currentSession.ready.engineVersion} (${currentSession.transport})` : t("session.noSession") }}
        </p>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <button
          type="button"
          class="flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs transition"
          :class="store.lanStatus?.running ? 'border-emerald-500/40 bg-emerald-500/15 text-emerald-300' : 'border-slate-700 text-slate-300 hover:bg-slate-800'"
          @click="store.toggleLanWebUi()"
        >
          <Wifi v-if="store.lanStatus?.running" class="h-3.5 w-3.5" />
          <WifiOff v-else class="h-3.5 w-3.5" />
          {{ store.lanStatus?.running ? t("workspace.lanOn") : t("workspace.lanOff") }}
        </button>
      </div>
    </div>

    <!-- LAN WebUI Info Banner -->
    <div v-if="store.lanStatus?.running" class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-2.5 text-xs text-emerald-200">
      <div>
        <span class="font-semibold">LAN WebUI:</span>
        <span class="ml-2 font-mono">{{ store.lanStatus.url }}</span>
      </div>
      <div>
        <span class="font-semibold">PIN:</span>
        <span class="ml-1.5 rounded bg-emerald-950/80 px-2 py-0.5 font-mono text-sm font-bold text-emerald-300">{{ store.lanStatus.pin }}</span>
      </div>
    </div>

    <!-- Native Hook Connected, Waiting for JS Agent -->
    <div
      v-if="nativeHookConnected"
      class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-xs text-amber-200"
    >
      <span>Native Hook 已连接，正在等待游戏 JS/引擎代理就绪...</span>
      <button
        type="button"
        class="flex items-center gap-1 rounded-lg border border-rose-500/30 px-2.5 py-1 text-xs text-rose-300 hover:bg-rose-500/15"
        @click="store.closeAllSessions()"
      >
        <Unplug class="h-3.5 w-3.5" />
        {{ t("workspace.disconnect") }}
      </button>
    </div>

    <!-- Active Session Workspace -->
    <div v-if="currentSession" class="space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-2 border-b border-slate-800 pb-3">
        <div class="flex flex-wrap gap-1.5">
          <button
            v-for="tab in visibleTabs"
            :key="tab.id"
            type="button"
            class="rounded-lg px-3 py-1.5 text-xs font-medium transition"
            :class="activeSubTab === tab.id ? 'bg-indigo-600 text-white' : 'border border-slate-800 bg-slate-900 text-slate-300 hover:bg-slate-800'"
            @click="activeSubTab = tab.id"
          >
            {{ t(tab.key) }}
          </button>
        </div>

        <button
          type="button"
          class="flex items-center gap-1 rounded-lg border border-rose-500/30 px-2.5 py-1 text-xs text-rose-300 hover:bg-rose-500/15"
          @click="store.closeSession(currentSession.sessionId)"
        >
          <Unplug class="h-3.5 w-3.5" />
          {{ t("workspace.disconnect") }}
        </button>
      </div>

      <RealtimeTranslationBar
        v-if="capabilities.includes('translation.runtime') && isTranslationSupportedEngine(currentSession.ready?.engineId)"
        :session-id="currentSession.sessionId"
        :game-title="currentSession.ready?.gameTitle || 'Game'"
      />

      <OverviewBattleTab v-if="activeSubTab === 'overview'" :session-id="currentSession.sessionId" :capabilities="capabilities" />
      <InventoryTab v-else-if="activeSubTab === 'inventory'" :session-id="currentSession.sessionId" :capabilities="capabilities" :format-name="formatName" />
      <SwitchesVarsTab v-else-if="activeSubTab === 'switches'" :session-id="currentSession.sessionId" :capabilities="capabilities" :format-name="formatName" />
      <ActorsTab v-else-if="activeSubTab === 'actors'" :session-id="currentSession.sessionId" :capabilities="capabilities" />
      <MapEventsTab v-else-if="activeSubTab === 'map'" :session-id="currentSession.sessionId" :format-name="formatName" />
      <CommonEventsTab v-else-if="activeSubTab === 'commonEvents'" :session-id="currentSession.sessionId" :format-name="formatName" />
      <DataInspectorTab v-else-if="activeSubTab === 'dataInspector'" :session-id="currentSession.sessionId" />
      <WolfDbTab v-else-if="activeSubTab === 'wolfDb'" :session-id="currentSession.sessionId" :capabilities="capabilities" :format-name="formatName" />
      <RenpyTab v-else-if="activeSubTab === 'renpy'" :session-id="currentSession.sessionId" :capabilities="capabilities" />
      <TyranoTab v-else-if="activeSubTab === 'tyrano'" :session-id="currentSession.sessionId" :capabilities="capabilities" />
      <KrkrTab v-else-if="activeSubTab === 'krkr'" :session-id="currentSession.sessionId" :capabilities="capabilities" />
      <SrpgTab v-else-if="activeSubTab === 'srpg'" :session-id="currentSession.sessionId" :capabilities="capabilities" />
      <LocksTab v-else-if="activeSubTab === 'locks'" :session-id="currentSession.sessionId" />
    </div>

    <!-- Empty State when no game connected -->
    <div
      v-if="!currentSession && !nativeHookConnected"
      class="flex flex-col items-center justify-center gap-3 rounded-xl border border-slate-800 bg-slate-900/40 p-10 text-center"
    >
      <Gamepad2 class="h-8 w-8 text-slate-500" />
      <p class="text-sm text-slate-300">{{ t("session.noSession") }}</p>
      <button
        type="button"
        class="rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white hover:bg-indigo-500"
        @click="store.activeTab = 'library'"
      >
        {{ t("session.goToLibrary") }}
      </button>
    </div>

    <!-- Collapsible Launch & CDP Diagnostics Logs -->
    <div v-if="store.launchLogs.length > 0" class="rounded-xl border border-slate-800 bg-slate-900/40 text-xs">
      <div class="flex items-center justify-between px-4 py-2.5">
        <button
          type="button"
          class="flex items-center gap-1.5 font-medium text-slate-300 hover:text-white"
          @click="showLogs = !showLogs"
        >
          <ChevronDown v-if="showLogs" class="h-3.5 w-3.5" />
          <ChevronRight v-else class="h-3.5 w-3.5" />
          <Terminal class="h-3.5 w-3.5 text-indigo-400" />
          {{ t("session.diagnosticsToggle") }} ({{ store.launchLogs.length }})
        </button>
        <div class="flex items-center gap-2.5">
          <button type="button" class="inline-flex items-center gap-1 text-slate-400 hover:text-white" @click="openLogsDir()">
            <FolderOpen class="h-3.5 w-3.5" />
            {{ t("settings.openLogsDir") }}
          </button>
          <button type="button" class="inline-flex items-center gap-1 text-indigo-300 hover:text-indigo-200" @click="exportDebugLogs()">
            <FileArchive class="h-3.5 w-3.5" />
            {{ t("settings.exportDebugZip") }}
          </button>
          <template v-if="showLogs">
            <button type="button" class="text-slate-400 hover:text-white" @click="store.refreshLaunchLogs()">
              Refresh
            </button>
            <button type="button" class="text-slate-400 hover:text-rose-300" @click="store.clearLogs()">
              Clear
            </button>
          </template>
        </div>
      </div>
      <div v-if="showLogs" class="border-t border-slate-800 p-3">
        <div class="max-h-36 overflow-auto rounded-lg bg-slate-950 p-2.5 font-mono text-[11px] space-y-1">
          <div v-for="(entry, i) in store.launchLogs" :key="i" :class="entry.level === 'warn' ? 'text-amber-300' : 'text-slate-300'">
            [{{ entry.level.toUpperCase() }}] {{ entry.message }}
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
