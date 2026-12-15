<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import {
  Coins,
  Shield,
  EyeOff,
  Trophy,
  Flag,
  Skull,
  HeartPulse,
  Lock,
  FolderOpen,
  Save,
  Terminal,
  RefreshCw,
} from "lucide-vue-next";
import {
  backupGameSaves,
  openGameBackupsDir,
  rpcCall,
  type EnemyUnit,
  type LockRule,
  type OverviewState,
  type RmFlagsState,
  type RmGodSettings,
} from "../../api/tauri";
import { useAppStore } from "../../stores/app";

const props = defineProps<{ sessionId: string; capabilities: string[] }>();
const { t } = useI18n();
const store = useAppStore();

const overview = ref<OverviewState | null>(null);
const currencyInput = ref<number>(0);
const enemies = ref<EnemyUnit[]>([]);
const activeLockIds = ref<Set<string>>(new Set());
const actionError = ref<string | null>(null);
const backupStatus = ref<string | null>(null);
const autoBackupEnabled = ref(false);
const autoBackupMinutes = ref(3);
let autoBackupTimer: ReturnType<typeof setInterval> | null = null;

const flagsState = ref<RmFlagsState>({
  godMode: false,
  noEncounter: false,
  through: false,
  clickTeleport: false,
  menuEnabled: true,
  saveEnabled: true,
  formationEnabled: true,
  showFollowers: true,
  alwaysDash: false,
  unlockEquip: false,
  unlockChoices: false,
  touchMove: true,
  fixResourceError: true,
  globalSpeed: false,
});

const godState = ref<RmGodSettings>({
  hpLock: false,
  hpValue: 9999,
  hpMax: true,
  mpLock: false,
  mpValue: 9999,
  mpMax: true,
  tpLock: false,
  tpValue: 100,
  tpMax: true,
});

const speedRate = ref(1);
const moveSpeedBonus = ref(0);
const expRate = ref(1);
const fontSizeOffset = ref(0);

const currentEventInfo = ref<{ active: boolean; eventId: number; commands: { index: number; summary: string }[] } | null>(null);

const hasCap = (c: string) => props.capabilities.includes(c);

function resolveGameIdAndDir(): { gameId: string; gameDir: string | null } {
  const info = store.resolveSessionGame(props.sessionId);
  return {
    gameId: info.gameId,
    gameDir: info.gameDir,
  };
}

async function refresh() {
  actionError.value = null;
  try {
    const ov = await rpcCall<OverviewState>(props.sessionId, "state.overview", {});
    overview.value = ov;
    currencyInput.value = ov.currency;
    if (ov.flags) Object.assign(flagsState.value, ov.flags);
    else {
      flagsState.value.godMode = Boolean(ov.godMode);
      flagsState.value.noEncounter = Boolean(ov.noEncounter);
    }
    if (ov.godSettings) Object.assign(godState.value, ov.godSettings);
    if (ov.speedRate !== undefined) speedRate.value = ov.speedRate;
    if (ov.moveSpeedBonus !== undefined) moveSpeedBonus.value = ov.moveSpeedBonus;
    if (ov.expRate !== undefined) expRate.value = ov.expRate;
    if (ov.fontSizeOffset !== undefined) fontSizeOffset.value = ov.fontSizeOffset;

    if (hasCap("battle.enemies") && ov.inBattle) {
      enemies.value = await rpcCall<EnemyUnit[]>(props.sessionId, "battle.enemies.list", {});
    } else {
      enemies.value = [];
    }
    if (hasCap("locks")) {
      const locks = await rpcCall<LockRule[]>(props.sessionId, "lock.list", {});
      activeLockIds.value = new Set(locks.filter((l) => l.enabled).map((l) => l.id));
    }
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

onMounted(() => {
  void refresh();
});

onUnmounted(() => {
  if (autoBackupTimer !== null) {
    clearInterval(autoBackupTimer);
    autoBackupTimer = null;
  }
});

async function applyCurrency() {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "currency.set", { value: Number(currencyInput.value) || 0 });
    await refresh();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function toggleLockCurrency() {
  actionError.value = null;
  try {
    if (activeLockIds.value.has("lock-currency")) {
      await rpcCall(props.sessionId, "lock.remove", { id: "lock-currency" });
    } else {
      await rpcCall(props.sessionId, "lock.set", {
        rule: {
          id: "lock-currency",
          targetKind: "currency",
          targetPath: {},
          mode: "min",
          value: Number(currencyInput.value) || 0,
          enabled: true,
        },
      });
    }
    await refresh();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function toggleRmFlag(key: keyof RmFlagsState) {
  actionError.value = null;
  try {
    const next = !flagsState.value[key];
    flagsState.value[key] = next;
    await rpcCall(props.sessionId, "rm.setFlags", { flags: { [key]: next } });
    if (key === "godMode" || key === "noEncounter") {
      await rpcCall(props.sessionId, "battle.setFlags", { [key]: next });
    }
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function syncGodSettings() {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "rm.setFlags", { godSettings: { ...godState.value } });
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function syncMultipliers() {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "rm.setFlags", {
      speedRate: speedRate.value,
      moveSpeedBonus: moveSpeedBonus.value,
      expRate: expRate.value,
      fontSizeOffset: fontSizeOffset.value,
    });
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function pushScene(scene: string) {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "rm.scenePush", { scene });
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function runRecovery(action: string) {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "rm.recovery", { action });
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function loadCurrentEvent() {
  actionError.value = null;
  try {
    currentEventInfo.value = await rpcCall(props.sessionId, "rm.currentEvent", {});
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function doBattleAction(
  action: "win" | "escape" | "lose" | "recoverParty" | "enemiesHp1" | "enemiesHpMax" | "partyHp1" | "partyHp0"
) {
  actionError.value = null;
  try {
    await rpcCall(props.sessionId, "battle.action", { action });
    await refresh();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function patchEnemyHp(index: number, hp: number) {
  await rpcCall(props.sessionId, "battle.enemies.patch", { index, hp });
  await refresh();
}

async function triggerBackupNow() {
  actionError.value = null;
  const { gameId, gameDir } = resolveGameIdAndDir();
  if (!gameDir) {
    backupStatus.value = t("workspace.backupNeedLibrary");
    return;
  }
  try {
    const rep = await backupGameSaves(gameId, gameDir);
    backupStatus.value = t("workspace.backupDone", { count: rep.fileCount, dir: rep.backupDir });
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function openBackupFolder() {
  const { gameId } = resolveGameIdAndDir();
  await openGameBackupsDir(gameId);
}

function toggleAutoBackup() {
  if (autoBackupTimer !== null) {
    clearInterval(autoBackupTimer);
    autoBackupTimer = null;
  }
  if (autoBackupEnabled.value) {
    const ms = Math.max(1, Number(autoBackupMinutes.value) || 3) * 60_000;
    autoBackupTimer = setInterval(() => {
      void triggerBackupNow();
    }, ms);
  }
}

const toggleDefs: { key: keyof RmFlagsState; labelKey: string }[] = [
  { key: "through", labelKey: "workspace.flags.through" },
  { key: "clickTeleport", labelKey: "workspace.flags.clickTeleport" },
  { key: "noEncounter", labelKey: "workspace.flags.noEncounter" },
  { key: "menuEnabled", labelKey: "workspace.flags.menuEnabled" },
  { key: "saveEnabled", labelKey: "workspace.flags.saveEnabled" },
  { key: "formationEnabled", labelKey: "workspace.flags.formationEnabled" },
  { key: "showFollowers", labelKey: "workspace.flags.showFollowers" },
  { key: "alwaysDash", labelKey: "workspace.flags.alwaysDash" },
  { key: "unlockEquip", labelKey: "workspace.flags.unlockEquip" },
  { key: "unlockChoices", labelKey: "workspace.flags.unlockChoices" },
  { key: "touchMove", labelKey: "workspace.flags.touchMove" },
  { key: "fixResourceError", labelKey: "workspace.flags.fixResourceError" },
];

const sceneButtons = [
  { id: "status", labelKey: "workspace.scenes.status" },
  { id: "equip", labelKey: "workspace.scenes.equip" },
  { id: "skill", labelKey: "workspace.scenes.skill" },
  { id: "item", labelKey: "workspace.scenes.item" },
  { id: "menu", labelKey: "workspace.scenes.menu" },
  { id: "load", labelKey: "workspace.scenes.load" },
  { id: "save", labelKey: "workspace.scenes.save" },
  { id: "options", labelKey: "workspace.scenes.options" },
  { id: "debug", labelKey: "workspace.scenes.debug" },
  { id: "pop", labelKey: "workspace.scenes.pop" },
];

const recoveryButtons = [
  { id: "clearPictures", labelKey: "workspace.recovery.clearPictures" },
  { id: "clearEvent", labelKey: "workspace.recovery.clearEvent" },
  { id: "clearMoveRoute", labelKey: "workspace.recovery.clearMoveRoute" },
  { id: "closeWindows", labelKey: "workspace.recovery.closeWindows" },
  { id: "gotoTitle", labelKey: "workspace.recovery.gotoTitle" },
  { id: "gotoMap", labelKey: "workspace.recovery.gotoMap" },
  { id: "fadeIn", labelKey: "workspace.recovery.fadeIn" },
  { id: "fixFreeze", labelKey: "workspace.recovery.fixFreeze" },
];
</script>

<template>
  <div class="space-y-4 text-xs">
    <div v-if="actionError" class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-rose-300">
      {{ actionError }}
    </div>

    <div v-if="overview" class="grid grid-cols-1 gap-4 lg:grid-cols-2">
      <!-- Gold + Current Event + Backup -->
      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
        <div class="flex items-center justify-between">
          <span class="flex items-center gap-2 text-sm font-semibold text-white">
            <Coins class="h-4 w-4 text-amber-400" />
            {{ t("workspace.currency") }}
          </span>
          <div class="flex items-center gap-2">
            <span class="text-slate-400">{{ overview.mapName || "-" }}</span>
            <button type="button" class="rounded border border-slate-700 p-1 text-slate-300 hover:bg-slate-800" @click="refresh">
              <RefreshCw class="h-3 w-3" />
            </button>
          </div>
        </div>
        <div class="flex flex-wrap items-center gap-2">
          <input
            v-model.number="currencyInput"
            type="number"
            class="w-36 flex-1 rounded-lg border border-slate-800 bg-slate-950 px-3 py-1.5 font-mono text-sm text-white outline-none focus:border-indigo-500"
          />
          <button type="button" class="rounded-lg bg-indigo-600 px-3 py-1.5 font-medium text-white hover:bg-indigo-500" @click="applyCurrency">
            {{ t("workspace.apply") }}
          </button>
          <button
            v-if="hasCap('locks')"
            type="button"
            class="flex items-center gap-1 rounded-lg border px-2.5 py-1.5 transition"
            :class="activeLockIds.has('lock-currency') ? 'border-amber-400 bg-amber-500/25 text-amber-200' : 'border-amber-500/40 bg-amber-500/10 text-amber-300'"
            @click="toggleLockCurrency"
          >
            <Lock class="h-3.5 w-3.5" />
            {{ activeLockIds.has("lock-currency") ? t("workspace.locked") : t("workspace.lockMin") }}
          </button>
          <button
            v-if="hasCap('debug.events')"
            type="button"
            class="rounded-lg border border-slate-700 bg-slate-800/80 px-2.5 py-1.5 text-slate-200 hover:bg-slate-700"
            @click="loadCurrentEvent"
          >
            {{ t("workspace.viewCurrentEvent") }}
          </button>
        </div>

        <!-- Portable Auto-Backup Bar -->
        <div v-if="hasCap('save.backup')" class="flex flex-wrap items-center gap-2 border-t border-slate-800/80 pt-3">
          <label class="flex items-center gap-1.5 text-slate-300">
            <input v-model="autoBackupEnabled" type="checkbox" class="accent-indigo-500" @change="toggleAutoBackup" />
            {{ t("workspace.autoBackupEvery") }}
          </label>
          <input v-model.number="autoBackupMinutes" type="number" min="1" max="60" class="w-12 rounded border border-slate-700 bg-slate-950 px-1.5 py-0.5 text-center font-mono text-white" @change="toggleAutoBackup" />
          <span class="text-slate-400">{{ t("workspace.minutesUnit") }}</span>
          <button type="button" class="inline-flex items-center gap-1 rounded border border-slate-700 px-2 py-1 text-slate-200 hover:bg-slate-800" @click="openBackupFolder">
            <FolderOpen class="h-3.5 w-3.5" /> {{ t("workspace.openBackupDir") }}
          </button>
          <button type="button" class="inline-flex items-center gap-1 rounded bg-emerald-700/80 px-2.5 py-1 text-white hover:bg-emerald-600" @click="triggerBackupNow">
            <Save class="h-3.5 w-3.5" /> {{ t("workspace.backupNow") }}
          </button>
        </div>
        <p v-if="backupStatus" class="text-[11px] text-emerald-300">{{ backupStatus }}</p>
      </div>

      <!-- Behavior Flags & SceneManager.push -->
      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
        <div class="flex items-center justify-between">
          <span class="text-sm font-semibold text-white">{{ t("workspace.featuresAndScenes") }}</span>
          <span class="rounded px-2 py-0.5 text-[11px] font-medium" :class="overview.inBattle ? 'bg-rose-500/20 text-rose-300' : 'bg-slate-800 text-slate-400'">
            {{ overview.inBattle ? t("workspace.inBattle") : t("workspace.exploring") }}
          </span>
        </div>
        <div class="flex flex-wrap gap-1.5">
          <label
            v-for="tg in toggleDefs"
            :key="tg.key"
            class="flex cursor-pointer items-center gap-1.5 rounded-lg border px-2.5 py-1 transition"
            :class="flagsState[tg.key] ? 'border-indigo-500/50 bg-indigo-500/15 text-indigo-200' : 'border-slate-800 bg-slate-950/60 text-slate-400'"
          >
            <input type="checkbox" :checked="flagsState[tg.key]" class="accent-indigo-500" @change="toggleRmFlag(tg.key)" />
            {{ t(tg.labelKey) }}
          </label>
        </div>

        <div v-if="hasCap('scene.control')" class="space-y-1.5 border-t border-slate-800/80 pt-2.5">
          <div class="text-[11px] text-slate-400">{{ t("workspace.sceneManagerTitle") }}</div>
          <div class="flex flex-wrap gap-1.5">
            <button
              v-for="sc in sceneButtons"
              :key="sc.id"
              type="button"
              class="rounded border border-slate-700 bg-slate-800/70 px-2 py-1 text-slate-200 hover:bg-slate-700"
              @click="pushScene(sc.id)"
            >
              {{ t(sc.labelKey) }}
            </button>
          </div>
        </div>
      </div>
    </div>

    <!-- Current Event Viewer -->
    <div v-if="currentEventInfo" class="rounded-xl border border-indigo-500/30 bg-slate-900/80 p-3 space-y-2">
      <div class="flex items-center justify-between">
        <span class="font-semibold text-indigo-200">
          {{ t("workspace.currentEventTitle", { id: currentEventInfo.eventId, active: currentEventInfo.active }) }}
        </span>
        <button type="button" class="text-slate-400 hover:text-white" @click="currentEventInfo = null">{{ t("workspace.close") }}</button>
      </div>
      <div v-if="currentEventInfo.commands.length === 0" class="text-slate-400">{{ t("workspace.noActiveEventCommands") }}</div>
      <div v-else class="max-h-40 overflow-auto rounded bg-slate-950 p-2 font-mono text-[11px] space-y-0.5 text-slate-300">
        <div v-for="c in currentEventInfo.commands" :key="c.index">[{{ c.index }}] {{ c.summary }}</div>
      </div>
    </div>

    <!-- Recovery + Granular God Mode -->
    <div v-if="overview" class="grid grid-cols-1 gap-4 lg:grid-cols-2">
      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
        <div class="text-sm font-semibold text-white">{{ t("workspace.recoveryTitle") }}</div>
        <div class="flex flex-wrap gap-1.5">
          <button
            v-for="rb in recoveryButtons"
            :key="rb.id"
            type="button"
            class="rounded-lg border border-slate-700 bg-slate-800/80 px-2.5 py-1 text-slate-200 hover:bg-slate-700"
            @click="runRecovery(rb.id)"
          >
            {{ t(rb.labelKey) }}
          </button>
        </div>

        <div class="flex flex-wrap gap-2 border-t border-slate-800/80 pt-3">
          <button type="button" class="rounded border border-slate-700 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="runRecovery('resetBgm')">
            {{ t("workspace.resetBgm") }}
          </button>
          <button type="button" class="rounded border border-slate-700 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="runRecovery('fixGlobalInfo')">
            {{ t("workspace.fixGlobalInfo") }}
          </button>
          <button
            v-if="hasCap('debug.devtools')"
            type="button"
            class="inline-flex items-center gap-1 rounded border border-indigo-500/40 bg-indigo-500/10 px-2.5 py-1 text-indigo-200 hover:bg-indigo-500/20"
            @click="runRecovery('openDevTools')"
          >
            <Terminal class="h-3.5 w-3.5" /> {{ t("workspace.openDevTools") }}
          </button>
        </div>
      </div>

      <!-- God Mode Settings -->
      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
        <div class="flex items-center justify-between">
          <span class="flex items-center gap-1.5 text-sm font-semibold text-white">
            <Shield class="h-4 w-4 text-emerald-400" /> {{ t("workspace.godModeSettings") }}
          </span>
          <button
            type="button"
            class="rounded-lg border px-2.5 py-1 transition"
            :class="flagsState.godMode ? 'border-emerald-500/50 bg-emerald-500/15 text-emerald-300' : 'border-slate-700 text-slate-300'"
            @click="toggleRmFlag('godMode')"
          >
            {{ flagsState.godMode ? t("workspace.globalGodOn") : t("workspace.globalGodOff") }}
          </button>
        </div>

        <div class="space-y-2">
          <div class="flex flex-wrap items-center gap-2">
            <span class="w-16 font-semibold text-slate-300">HP / HP</span>
            <label class="flex items-center gap-1 text-slate-300">
              <input v-model="godState.hpLock" type="checkbox" class="accent-indigo-500" @change="syncGodSettings" /> {{ t("workspace.lock") }}
            </label>
            <input v-model.number="godState.hpValue" type="number" class="w-24 rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" @change="syncGodSettings" />
            <label class="flex items-center gap-1 text-slate-300">
              <input v-model="godState.hpMax" type="checkbox" class="accent-indigo-500" @change="syncGodSettings" /> {{ t("workspace.maxFlag") }}
            </label>
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <span class="w-16 font-semibold text-slate-300">MP / MP</span>
            <label class="flex items-center gap-1 text-slate-300">
              <input v-model="godState.mpLock" type="checkbox" class="accent-indigo-500" @change="syncGodSettings" /> {{ t("workspace.lock") }}
            </label>
            <input v-model.number="godState.mpValue" type="number" class="w-24 rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" @change="syncGodSettings" />
            <label class="flex items-center gap-1 text-slate-300">
              <input v-model="godState.mpMax" type="checkbox" class="accent-indigo-500" @change="syncGodSettings" /> {{ t("workspace.maxFlag") }}
            </label>
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <span class="w-16 font-semibold text-slate-300">TP / TP</span>
            <label class="flex items-center gap-1 text-slate-300">
              <input v-model="godState.tpLock" type="checkbox" class="accent-indigo-500" @change="syncGodSettings" /> {{ t("workspace.lock") }}
            </label>
            <input v-model.number="godState.tpValue" type="number" class="w-24 rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" @change="syncGodSettings" />
            <label class="flex items-center gap-1 text-slate-300">
              <input v-model="godState.tpMax" type="checkbox" class="accent-indigo-500" @change="syncGodSettings" /> {{ t("workspace.maxFlag") }}
            </label>
          </div>
        </div>
      </div>
    </div>

    <!-- Battle Quick Actions + Multipliers -->
    <div v-if="overview" class="grid grid-cols-1 gap-4 lg:grid-cols-2">
      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
        <div class="text-sm font-semibold text-white">{{ t("workspace.battleControl") }}</div>
        <div class="flex flex-wrap gap-1.5">
          <button type="button" class="inline-flex items-center gap-1 rounded bg-emerald-600/80 px-2.5 py-1 text-white hover:bg-emerald-500" @click="doBattleAction('win')">
            <Trophy class="h-3.5 w-3.5" /> {{ t("workspace.instantWin") }}
          </button>
          <button type="button" class="inline-flex items-center gap-1 rounded bg-slate-700 px-2.5 py-1 text-white hover:bg-slate-600" @click="doBattleAction('escape')">
            <Flag class="h-3.5 w-3.5" /> {{ t("workspace.escape") }}
          </button>
          <button type="button" class="rounded bg-amber-600/80 px-2.5 py-1 text-white hover:bg-amber-500" @click="doBattleAction('enemiesHp1')">{{ t("workspace.enemiesHp1") }}</button>
          <button type="button" class="rounded bg-amber-700/80 px-2.5 py-1 text-white hover:bg-amber-600" @click="doBattleAction('enemiesHpMax')">{{ t("workspace.enemiesHpMax") }}</button>
          <button type="button" class="inline-flex items-center gap-1 rounded bg-indigo-600/80 px-2.5 py-1 text-white hover:bg-indigo-500" @click="doBattleAction('recoverParty')">
            <HeartPulse class="h-3.5 w-3.5" /> {{ t("workspace.recoverParty") }}
          </button>
          <button type="button" class="rounded bg-slate-700 px-2.5 py-1 text-white hover:bg-slate-600" @click="doBattleAction('partyHp1')">{{ t("workspace.partyHp1") }}</button>
          <button type="button" class="inline-flex items-center gap-1 rounded bg-rose-700/80 px-2.5 py-1 text-white hover:bg-rose-600" @click="doBattleAction('lose')">
            <Skull class="h-3.5 w-3.5" /> {{ t("workspace.lose") }}
          </button>
          <button type="button" class="rounded bg-rose-800/80 px-2.5 py-1 text-white hover:bg-rose-700" @click="doBattleAction('partyHp0')">{{ t("workspace.partyHp0") }}</button>
          <button
            v-if="hasCap('battle.noEncounter')"
            type="button"
            class="inline-flex items-center gap-1 rounded border px-2.5 py-1"
            :class="flagsState.noEncounter ? 'border-indigo-500/50 bg-indigo-500/15 text-indigo-300' : 'border-slate-700 text-slate-300'"
            @click="toggleRmFlag('noEncounter')"
          >
            <EyeOff class="h-3.5 w-3.5" /> {{ t("workspace.noEncounter") }}
          </button>
        </div>
      </div>

      <!-- Speed / Move Speed / EXP / Font Size -->
      <div class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
        <div class="text-sm font-semibold text-white">{{ t("workspace.multipliersAndFont") }}</div>
        <div class="grid grid-cols-2 gap-3 sm:grid-cols-4">
          <label class="space-y-1">
            <span class="block text-slate-400">{{ t("workspace.speedRateLabel") }}</span>
            <input v-model.number="speedRate" type="number" min="1" max="10" class="w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" @change="syncMultipliers" />
          </label>
          <label class="space-y-1">
            <span class="block text-slate-400">{{ t("workspace.moveSpeedBonusLabel") }}</span>
            <input v-model.number="moveSpeedBonus" type="number" min="-3" max="5" class="w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" @change="syncMultipliers" />
          </label>
          <label class="space-y-1">
            <span class="block text-slate-400">{{ t("workspace.expRateLabel") }}</span>
            <input v-model.number="expRate" type="number" min="0.1" max="100" step="0.5" class="w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" @change="syncMultipliers" />
          </label>
          <label class="space-y-1">
            <span class="block text-slate-400">{{ t("workspace.fontSizeOffsetLabel") }}</span>
            <input v-model.number="fontSizeOffset" type="number" min="-12" max="12" class="w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 font-mono text-white" @change="syncMultipliers" />
          </label>
        </div>
      </div>
    </div>

    <!-- Enemy List -->
    <div v-if="enemies.length > 0" class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 space-y-3">
      <h3 class="text-sm font-semibold text-white">{{ t("workspace.enemies") }}</h3>
      <div class="space-y-2">
        <div v-for="en in enemies" :key="en.index" class="flex items-center justify-between rounded-lg border border-slate-800 bg-slate-950/60 px-3 py-2">
          <div>
            <span class="font-medium text-slate-100">{{ en.name }}</span>
            <span class="ml-2 font-mono text-slate-400">HP {{ en.hp }} / {{ en.maxHp }}</span>
          </div>
          <div class="flex items-center gap-2">
            <button type="button" class="rounded bg-amber-600/80 px-2.5 py-1 text-white hover:bg-amber-500" @click="patchEnemyHp(en.index, 1)">HP → 1</button>
            <button type="button" class="rounded bg-rose-600/80 px-2.5 py-1 text-white hover:bg-rose-500" @click="patchEnemyHp(en.index, 0)">HP → 0</button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
