<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Plus, Pin, Trash2, Upload, Download, Search } from "lucide-vue-next";
import { useAppStore } from "../../stores/app";
import {
  pickOpenPasswordDict,
  pickSavePasswordDict,
  unpackDeletePassword,
  unpackExportPasswordsFile,
  unpackImportPasswordsFile,
  unpackListPasswords,
  unpackTogglePinPassword,
  unpackUpsertPassword,
  type UnpackPasswordEntry,
  type UnpackSettings,
} from "../../api/tauri";

const props = defineProps<{
  settings: UnpackSettings;
}>();

const emit = defineEmits<{
  (e: "save-settings", next: UnpackSettings): void;
}>();

const { t } = useI18n();
const store = useAppStore();
const entries = ref<UnpackPasswordEntry[]>([]);
const searchQuery = ref("");
const newPassword = ref("");
const newLabel = ref("");
const newPinned = ref(false);
const notice = ref("");
const errorMsg = ref("");

async function load() {
  try {
    entries.value = await unpackListPasswords();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

const filtered = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q) return entries.value;
  return entries.value.filter(
    (e) => e.password.toLowerCase().includes(q) || e.label.toLowerCase().includes(q)
  );
});

async function handleAdd() {
  if (!newPassword.value) return;
  errorMsg.value = "";
  notice.value = "";
  try {
    await unpackUpsertPassword(null, newPassword.value, newLabel.value.trim(), "", newPinned.value);
    newPassword.value = "";
    newLabel.value = "";
    newPinned.value = false;
    await load();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleTogglePin(id: string) {
  await unpackTogglePinPassword(id);
  await load();
}

async function handleDelete(id: string) {
  await unpackDeletePassword(id);
  await load();
}

async function handleImport() {
  errorMsg.value = "";
  notice.value = "";
  const file = await pickOpenPasswordDict();
  if (!file) return;
  try {
    const rep = await unpackImportPasswordsFile(file);
    notice.value = t("unpacker.dict.importDone", {
      added: rep.added,
      skipped: rep.skipped,
      total: rep.total,
    });
    await load();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleExport(format: "json" | "txt") {
  errorMsg.value = "";
  notice.value = "";
  const file = await pickSavePasswordDict(`unpack_passwords.${format}`, format);
  if (!file) return;
  try {
    await unpackExportPasswordsFile(file, format);
    notice.value = t("unpacker.dict.exportDone", { path: file });
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

function toggleAutoSave(checked: boolean) {
  emit("save-settings", {
    ...props.settings,
    autoSavePassword: checked,
  });
}

onMounted(() => {
  void load();
});

watch(
  () => store.unpackPasswordsRevision,
  () => {
    errorMsg.value = "";
    void load();
  }
);
</script>

<template>
  <div class="space-y-4">
    <!-- Add & Import Bar -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/50 p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <label class="inline-flex cursor-pointer items-center gap-2 text-xs text-slate-300">
          <input
            type="checkbox"
            class="accent-indigo-500"
            :checked="settings.autoSavePassword"
            @change="toggleAutoSave(($event.target as HTMLInputElement).checked)"
          />
          {{ t("unpacker.dict.autoSave") }}
        </label>
        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
            @click="handleImport"
          >
            <Upload class="h-3.5 w-3.5" />
            {{ t("unpacker.dict.importBtn") }}
          </button>
          <button
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
            @click="handleExport('json')"
          >
            <Download class="h-3.5 w-3.5" />
            JSON
          </button>
          <button
            type="button"
            class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
            @click="handleExport('txt')"
          >
            <Download class="h-3.5 w-3.5" />
            TXT
          </button>
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <input
          v-model="newPassword"
          type="text"
          :placeholder="t('unpacker.dict.passwordPlaceholder')"
          class="min-w-48 flex-1 rounded-lg border border-slate-700 bg-slate-950/70 px-3 py-1.5 text-xs text-slate-100 outline-none"
          @keydown.enter="handleAdd"
        />
        <input
          v-model="newLabel"
          type="text"
          :placeholder="t('unpacker.dict.labelPlaceholder')"
          class="w-40 rounded-lg border border-slate-700 bg-slate-950/70 px-3 py-1.5 text-xs text-slate-100 outline-none"
          @keydown.enter="handleAdd"
        />
        <label class="inline-flex cursor-pointer items-center gap-1 text-xs text-slate-300">
          <input v-model="newPinned" type="checkbox" class="accent-amber-500" />
          {{ t("unpacker.dict.pin") }}
        </label>
        <button
          type="button"
          :disabled="!newPassword"
          class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-indigo-500 disabled:opacity-50"
          @click="handleAdd"
        >
          <Plus class="h-3.5 w-3.5" />
          {{ t("unpacker.dict.addBtn") }}
        </button>
      </div>

      <p v-if="notice" class="text-xs text-emerald-300">{{ notice }}</p>
      <p v-if="errorMsg" class="text-xs text-rose-400">{{ errorMsg }}</p>
      <p class="text-[11px] text-slate-400">{{ t("unpacker.dict.privacyNote") }}</p>
    </div>

    <!-- Search -->
    <div class="flex items-center gap-2 rounded-lg border border-slate-800 bg-slate-900/40 px-3 py-2">
      <Search class="h-3.5 w-3.5 text-slate-400" />
      <input
        v-model="searchQuery"
        type="text"
        :placeholder="t('unpacker.dict.searchPlaceholder')"
        class="w-full bg-transparent text-xs text-slate-100 outline-none"
      />
      <span class="shrink-0 font-mono text-[11px] text-slate-400">{{ filtered.length }}/{{ entries.length }}</span>
    </div>

    <!-- List -->
    <div
      v-if="filtered.length === 0"
      class="rounded-xl border border-slate-800 bg-slate-900/30 p-8 text-center text-xs text-slate-400"
    >
      {{ t("unpacker.dict.empty") }}
    </div>
    <div v-else class="grid grid-cols-1 gap-2 md:grid-cols-2">
      <div
        v-for="e in filtered"
        :key="e.id"
        class="flex items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-900/60 px-3.5 py-2.5"
      >
        <div class="min-w-0">
          <div class="flex items-center gap-2">
            <span class="truncate font-mono text-xs font-semibold text-white">{{ e.password }}</span>
            <span
              v-if="e.pinned"
              class="rounded bg-amber-500/20 px-1.5 py-0.5 text-[10px] text-amber-300"
            >
              {{ t("unpacker.dict.pinnedBadge") }}
            </span>
          </div>
          <div class="mt-0.5 truncate text-[11px] text-slate-400">
            <span v-if="e.label">{{ e.label }} · </span>
            {{ t("unpacker.dict.hitCount", { n: e.hit_count }) }}
          </div>
        </div>
        <div class="flex shrink-0 items-center gap-1">
          <button
            type="button"
            class="rounded p-1.5 transition-colors"
            :class="
              e.pinned
                ? 'bg-amber-500/20 text-amber-300'
                : 'text-slate-400 hover:bg-slate-800 hover:text-slate-200'
            "
            @click="handleTogglePin(e.id)"
          >
            <Pin class="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            class="rounded p-1.5 text-slate-400 hover:bg-slate-800 hover:text-rose-300"
            @click="handleDelete(e.id)"
          >
            <Trash2 class="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
