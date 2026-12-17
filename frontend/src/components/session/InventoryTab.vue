<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Lock } from "lucide-vue-next";
import { rpcCall, type InventoryEntry, type LockRule } from "../../api/tauri";

const props = defineProps<{ sessionId: string; capabilities?: string[]; formatName: (raw: string) => string }>();
const { t } = useI18n();

const kind = ref<"item" | "weapon" | "armor">("item");
const ownedOnly = ref(false);
const query = ref("");
const entries = ref<InventoryEntry[]>([]);
const selectedId = ref<number | null>(null);
const draftCount = ref(0);
const activeLockIds = ref<Set<string>>(new Set());
const notice = ref<string | null>(null);

const selected = computed(() => entries.value.find((e) => e.id === selectedId.value) ?? null);

async function refreshLocks() {
  if (props.capabilities && !props.capabilities.includes("locks")) return;
  try {
    const locks = await rpcCall<LockRule[]>(props.sessionId, "lock.list", {});
    activeLockIds.value = new Set(locks.filter((l) => l.enabled).map((l) => l.id));
  } catch {
    // ignore
  }
}

async function load() {
  const res = await rpcCall<{ total: number; entries: InventoryEntry[] }>(
    props.sessionId,
    "inventory.list",
    { kind: kind.value, offset: 0, limit: 1000, ownedOnly: ownedOnly.value, query: query.value }
  );
  entries.value = res.entries;
  if (selected.value) {
    draftCount.value = selected.value.count;
  } else if (entries.value.length > 0) {
    selectEntry(entries.value[0]);
  }
  await refreshLocks();
}

function selectEntry(it: InventoryEntry) {
  selectedId.value = it.id;
  draftCount.value = it.count;
  notice.value = null;
}

onMounted(() => {
  void load();
});
watch([kind, ownedOnly, query], () => {
  selectedId.value = null;
  notice.value = null;
  void load();
});

async function setCount(id: number, count: number) {
  const safe = Math.max(0, Math.round(Number(count) || 0));
  const res = await rpcCall<{ ok?: boolean; count?: number; requested?: number; clamped?: boolean }>(
    props.sessionId,
    "inventory.set",
    { kind: kind.value, id, count: safe }
  );
  await load();
  const actual = typeof res?.count === "number" ? res.count : selected.value?.count;
  if (res?.clamped || (typeof actual === "number" && actual !== safe)) {
    notice.value = t("workspace.inventory.clampedNotice", { requested: safe, actual: actual ?? 0 });
  } else {
    notice.value = null;
  }
}

async function unlockAll() {
  await rpcCall(props.sessionId, "inventory.unlockAll", { kind: kind.value, count: 99 });
  await load();
}

async function toggleLockItem(it: InventoryEntry) {
  const lockId = `lock-${kind.value}-${it.id}`;
  if (activeLockIds.value.has(lockId)) {
    await rpcCall(props.sessionId, "lock.remove", { id: lockId });
  } else {
    await rpcCall(props.sessionId, "lock.set", {
      rule: {
        id: lockId,
        targetKind: kind.value,
        targetPath: { id: it.id },
        mode: "exact",
        value: it.count,
        enabled: true,
      },
    });
  }
  await refreshLocks();
}
</script>

<template>
  <div class="space-y-4 text-xs">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex gap-1.5">
        <button
          v-for="k in (['item', 'armor', 'weapon'] as const)"
          :key="k"
          type="button"
          class="rounded-lg px-3 py-1.5 font-medium transition"
          :class="kind === k ? 'bg-indigo-600 text-white' : 'border border-slate-800 bg-slate-900 text-slate-300'"
          @click="kind = k"
        >
          {{ t(`workspace.invKinds.${k}`) }}
        </button>
      </div>

      <div class="flex items-center gap-2">
        <label class="flex items-center gap-1.5 text-slate-300">
          <input v-model="ownedOnly" type="checkbox" class="accent-indigo-500" />
          {{ t("workspace.ownedOnly") }}
        </label>
        <input
          v-model="query"
          type="text"
          :placeholder="t('workspace.search')"
          class="rounded-lg border border-slate-800 bg-slate-950 px-3 py-1 text-white outline-none focus:border-indigo-500"
        />
        <button type="button" class="rounded-lg bg-amber-600/80 px-3 py-1 text-white hover:bg-amber-500" @click="unlockAll">
          {{ t("workspace.unlockAll99") }}
        </button>
      </div>
    </div>

    <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
      <!-- Left List -->
      <div class="max-h-[460px] overflow-auto rounded-xl border border-slate-800 bg-slate-900/50 divide-y divide-slate-800/60">
        <div
          v-for="it in entries"
          :key="it.id"
          class="flex cursor-pointer items-center justify-between px-3 py-2 transition"
          :class="selectedId === it.id ? 'bg-indigo-600/20 text-white' : 'text-slate-300 hover:bg-slate-800/40'"
          @click="selectEntry(it)"
        >
          <div class="flex items-center gap-2 min-w-0">
            <input
              type="checkbox"
              :checked="activeLockIds.has(`lock-${kind}-${it.id}`)"
              class="accent-amber-500"
              :title="t('workspace.inventory.lockCountTitle')"
              @click.stop="toggleLockItem(it)"
            />
            <span class="font-mono text-slate-400">{{ it.id }}:</span>
            <span class="truncate">{{ formatName(it.name) || "-" }}</span>
          </div>
          <span class="ml-2 shrink-0 font-mono text-indigo-300">* {{ it.count }}</span>
        </div>
      </div>

      <!-- Right Detail Pane -->
      <div v-if="selected" class="rounded-xl border border-slate-800 bg-slate-900/50 p-4 space-y-4">
        <div>
          <div class="text-slate-400">{{ t("workspace.name") }}</div>
          <div class="mt-0.5 text-sm font-semibold text-white">{{ selected.id }}: {{ formatName(selected.name) }}</div>
        </div>
        <div>
          <div class="text-slate-400">{{ t("workspace.inventory.description") }}</div>
          <div class="mt-0.5 whitespace-pre-wrap rounded-lg border border-slate-800 bg-slate-950/60 p-2.5 text-slate-300">
            {{ selected.description || t("workspace.inventory.noDescription") }}
          </div>
        </div>
        <div class="space-y-2">
          <div class="text-slate-400">{{ t("workspace.count") }}</div>
          <div class="flex flex-wrap items-center gap-1.5">
            <input
              v-model.number="draftCount"
              type="number"
              class="w-28 rounded-lg border border-slate-800 bg-slate-950 px-2.5 py-1.5 font-mono text-white outline-none focus:border-indigo-500"
              @keydown.enter="setCount(selected.id, draftCount)"
            />
            <button type="button" class="rounded bg-indigo-600 px-3 py-1.5 font-medium text-white hover:bg-indigo-500" @click="setCount(selected.id, draftCount)">
              {{ t("workspace.apply") }}
            </button>
            <button type="button" class="rounded bg-slate-800 px-2 py-1.5 text-slate-200 hover:bg-slate-700" @click="setCount(selected.id, selected.count - 100)">-100</button>
            <button type="button" class="rounded bg-slate-800 px-2 py-1.5 text-slate-200 hover:bg-slate-700" @click="setCount(selected.id, selected.count - 10)">-10</button>
            <button type="button" class="rounded bg-slate-800 px-2 py-1.5 text-slate-200 hover:bg-slate-700" @click="setCount(selected.id, selected.count - 1)">-1</button>
            <button type="button" class="rounded bg-slate-800 px-2 py-1.5 text-slate-200 hover:bg-slate-700" @click="setCount(selected.id, selected.count + 1)">+1</button>
            <button type="button" class="rounded bg-slate-800 px-2 py-1.5 text-slate-200 hover:bg-slate-700" @click="setCount(selected.id, selected.count + 10)">+10</button>
            <button type="button" class="rounded bg-slate-800 px-2 py-1.5 text-slate-200 hover:bg-slate-700" @click="setCount(selected.id, selected.count + 100)">+100</button>
            <button
              type="button"
              class="inline-flex items-center gap-1 rounded border px-2.5 py-1.5"
              :class="activeLockIds.has(`lock-${kind}-${selected.id}`) ? 'border-amber-400 bg-amber-500/20 text-amber-200' : 'border-amber-500/40 text-amber-300'"
              @click="toggleLockItem(selected)"
            >
              <Lock class="h-3.5 w-3.5" />
              {{ activeLockIds.has(`lock-${kind}-${selected.id}`) ? t("workspace.locked") : t("workspace.lock") }}
            </button>
          </div>
          <div v-if="notice" class="rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-amber-200">
            {{ notice }}
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
