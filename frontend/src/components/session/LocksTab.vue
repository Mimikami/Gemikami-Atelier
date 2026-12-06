<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Trash2, Pause, Play, Save, FolderDown } from "lucide-vue-next";
import { loadLockPreset, rpcCall, saveLockPreset, type LockRule } from "../../api/tauri";
import { useAppStore } from "../../stores/app";

const props = defineProps<{ sessionId: string }>();
const { t } = useI18n();
const store = useAppStore();

const locks = ref<LockRule[]>([]);
const presetMsg = ref<string | null>(null);

function resolveGameId(): string {
  if (store.activeGameId) return store.activeGameId;
  const sess = store.readySessions.find((s) => s.sessionId === props.sessionId);
  const title = sess?.ready?.gameTitle?.toLowerCase() ?? "";
  return store.library.find((g) => g.title.toLowerCase() === title)?.id ?? store.library[0]?.id ?? "default";
}

async function load() {
  locks.value = await rpcCall<LockRule[]>(props.sessionId, "lock.list", {});
}

onMounted(() => {
  void load();
});

async function toggleLock(rule: LockRule) {
  await rpcCall(props.sessionId, "lock.set", {
    rule: { ...rule, enabled: !rule.enabled },
  });
  await load();
}

async function removeLock(id: string) {
  await rpcCall(props.sessionId, "lock.remove", { id });
  await load();
}

async function savePreset() {
  await saveLockPreset(resolveGameId(), locks.value);
  presetMsg.value = `已保存 ${locks.value.length} 条锁定规则`;
}

async function loadPreset() {
  const loaded = await loadLockPreset(resolveGameId());
  for (const r of loaded) {
    await rpcCall(props.sessionId, "lock.set", { rule: r });
  }
  await load();
  presetMsg.value = `已读取并应用 ${loaded.length} 条锁定规则`;
}
function formatLockTarget(l: LockRule): string {
  const tp = l.targetPath || {};
  if (l.targetKind === "storeKey") return `${tp.scope ?? "store"}.${tp.key ?? ""}`;
  if (l.targetKind === "srpgUnitStat") return `Unit #${tp.unitId ?? "?"} · ${tp.stat ?? ""}`;
  if (l.targetKind === "wolfCell") return `${tp.dbKind ?? ""}[${tp.typeIndex ?? 0}][${tp.dataIndex ?? 0}][${tp.fieldIndex ?? 0}]`;
  return l.targetKind;
}
</script>

<template>
  <div class="space-y-3 text-xs">
    <div class="flex items-center justify-between gap-2">
      <span v-if="presetMsg" class="text-emerald-300">{{ presetMsg }}</span>
      <span v-else class="text-slate-400">当前锁定 {{ locks.length }} 项</span>
      <div class="flex gap-2">
        <button type="button" class="inline-flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="savePreset">
          <Save class="h-3.5 w-3.5" /> 保存锁定状态
        </button>
        <button type="button" class="inline-flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-slate-200 hover:bg-slate-800" @click="loadPreset">
          <FolderDown class="h-3.5 w-3.5" /> 读取锁定状态
        </button>
      </div>
    </div>

    <div v-if="locks.length === 0" class="rounded-xl border border-slate-800 bg-slate-900/40 p-8 text-center text-slate-400">
      {{ t("workspace.noLocks") }}
    </div>
    <div v-else class="overflow-hidden rounded-xl border border-slate-800 bg-slate-900/50">
      <table class="w-full text-left">
        <thead class="border-b border-slate-800 bg-slate-900 text-slate-400">
          <tr>
            <th class="px-3 py-2">ID</th>
            <th class="px-3 py-2">{{ t("workspace.lockTarget") }}</th>
            <th class="px-3 py-2">{{ t("workspace.lockMode") }}</th>
            <th class="px-3 py-2">{{ t("workspace.value") }}</th>
            <th class="px-3 py-2 text-right">{{ t("workspace.actions") }}</th>
          </tr>
        </thead>
        <tbody class="divide-y divide-slate-800/60">
          <tr v-for="l in locks" :key="l.id">
            <td class="px-3 py-2 font-mono text-slate-300">{{ l.id }}</td>
            <td class="px-3 py-2 font-mono text-slate-400">{{ formatLockTarget(l) }}</td>
            <td class="px-3 py-2">
              <span class="rounded bg-amber-500/15 px-2 py-0.5 text-amber-300">{{ l.mode }}</span>
            </td>
            <td class="px-3 py-2 font-mono text-white">{{ l.value }}</td>
            <td class="px-3 py-2 text-right space-x-1.5">
              <button type="button" class="inline-flex items-center gap-1 rounded border border-slate-700 px-2 py-0.5 text-slate-200 hover:bg-slate-800" @click="toggleLock(l)">
                <Pause v-if="l.enabled" class="h-3 w-3" />
                <Play v-else class="h-3 w-3" />
                {{ l.enabled ? t("workspace.pause") : t("workspace.resume") }}
              </button>
              <button type="button" class="inline-flex items-center gap-1 rounded border border-rose-500/30 px-2 py-0.5 text-rose-300 hover:bg-rose-500/15" @click="removeLock(l.id)">
                <Trash2 class="h-3 w-3" />
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</template>
