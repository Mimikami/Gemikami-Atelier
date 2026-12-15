<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { ChevronRight, ChevronDown } from "lucide-vue-next";

defineOptions({ name: "JsonTreeNode" });
const { t } = useI18n();

const props = defineProps<{
  label: string;
  value: unknown;
  path: string;
  searchQuery?: string;
  depth?: number;
}>();

const emit = defineEmits<{
  patch: [path: string, value: unknown];
}>();

const depthVal = computed(() => props.depth ?? 0);
const expanded = ref(depthVal.value < 1);
const editing = ref(false);
const draft = ref("");

const isObject = computed(() => props.value !== null && typeof props.value === "object");
const isArray = computed(() => Array.isArray(props.value));
const isReadOnlyPlaceholder = computed(() => {
  if (props.label === "__truncated__") return true;
  if (typeof props.value !== "string") return false;
  const v = props.value;
  if (
    v === "[MaxDepth]" ||
    v === "[Circular]" ||
    v === "<Circular>" ||
    v === "[Truncated:SizeLimit]" ||
    v === "[Unreadable]"
  ) {
    return true;
  }
  if (/^\[(?:\.\.\. \+\d+ (?:items|keys)|(?:Binary|Buffer|DOM|Object|[A-Za-z0-9_]+Array)\b.*)\]$/.test(v)) {
    return true;
  }
  return /\.\.\. \[Truncated \d+ chars\]$/.test(v);
});
const summaryLabel = computed(() => {
  if (!isObject.value) return "";
  return isArray.value
    ? `[${(props.value as unknown[]).length}]`
    : `{${Object.keys(props.value as object).length}}`;
});
const entries = computed<[string, unknown][]>(() => {
  if (!isObject.value) return [];
  const list = Object.entries(props.value as Record<string, unknown>);
  const q = (props.searchQuery ?? "").trim().toLowerCase();
  if (!q || depthVal.value > 1) return list;
  return list.filter(([k, v]) => {
    if (k.toLowerCase().includes(q)) return true;
    try {
      return JSON.stringify(v).toLowerCase().includes(q);
    } catch {
      return false;
    }
  });
});

function startEdit() {
  if (isObject.value || isReadOnlyPlaceholder.value) return;
  draft.value = props.value === null ? "null" : String(props.value);
  editing.value = true;
}

function commitEdit() {
  editing.value = false;
  const raw = draft.value.trim();
  let parsed: unknown = raw;
  if (raw === "true") parsed = true;
  else if (raw === "false") parsed = false;
  else if (raw === "null") parsed = null;
  else if (raw !== "" && !Number.isNaN(Number(raw))) parsed = Number(raw);
  emit("patch", props.path, parsed);
}
</script>

<template>
  <div class="font-mono text-xs leading-6">
    <div class="flex items-center gap-1.5 rounded px-1 hover:bg-slate-800/50">
      <button v-if="isObject" type="button" class="text-slate-400 hover:text-white" @click="expanded = !expanded">
        <ChevronDown v-if="expanded" class="h-3.5 w-3.5" />
        <ChevronRight v-else class="h-3.5 w-3.5" />
      </button>
      <span v-else class="w-3.5" />

      <span class="text-slate-300">{{ label }}</span>
      <span class="text-slate-500">:</span>

      <template v-if="isObject">
        <span class="text-slate-400">{{ summaryLabel }}</span>
      </template>
      <template v-else>
        <input
          v-if="editing"
          v-model="draft"
          type="text"
          class="rounded border border-indigo-500 bg-slate-950 px-1.5 py-0 text-white outline-none"
          @keydown.enter="commitEdit"
          @blur="commitEdit"
        />
        <span
          v-else-if="isReadOnlyPlaceholder"
          class="cursor-default rounded px-1 italic text-slate-500"
          :title="t('workspace.dataInspector.readOnlySummaryTitle')"
        >
          {{ String(value) }}
        </span>
        <span
          v-else
          class="cursor-pointer rounded px-1 hover:bg-slate-800"
          :class="typeof value === 'number' ? 'text-rose-400' : typeof value === 'boolean' ? 'text-amber-300' : 'text-emerald-400'"
          :title="t('workspace.dataInspector.clickToEditTitle')"
          @click="startEdit"
        >
          {{ String(value) }}
        </span>
      </template>
    </div>

    <div v-if="isObject && expanded" class="ml-4 border-l border-slate-800 pl-2">
      <JsonTreeNode
        v-for="[k, v] in entries"
        :key="k"
        :label="k"
        :value="v"
        :path="`${path}.${k}`"
        :search-query="searchQuery"
        :depth="depthVal + 1"
        @patch="(p, val) => emit('patch', p, val)"
      />
    </div>
  </div>
</template>
