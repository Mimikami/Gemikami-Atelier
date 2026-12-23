<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref } from "vue";
import { useI18n } from "vue-i18n";
import {
  CheckCircle2,
  ChevronDown,
  Plus,
  RefreshCw,
  Save,
  Trash2,
  Zap,
  XCircle,
  KeyRound,
} from "lucide-vue-next";
import { useAppStore } from "../../stores/app";
import {
  deleteAiProvider,
  fetchAiProviderModels,
  saveAiGlobalPrefs,
  saveAiProvider,
  setActiveAiProvider,
  testAiProvider,
  type AiProtocol,
  type AiProviderPreset,
  type AiProviderPublic,
  type LookaheadPreset,
  type ProviderTestResult,
} from "../../api/tauri";

const { t } = useI18n();
const store = useAppStore();

const selectedId = ref<string | null>(null);
const apiKeyDraft = ref("");
const clearKeyRequested = ref(false);
const headerRows = ref<{ key: string; value: string }[]>([]);
const fetchedModels = ref<string[]>([]);
const fetchingModels = ref(false);
const modelDropdownOpen = ref(false);
const modelFilterText = ref("");
const modelBoxRef = ref<HTMLElement | null>(null);
const testing = ref(false);
const testResult = ref<ProviderTestResult | null>(null);
const saving = ref(false);
const feedbackMsg = ref<string | null>(null);
const errorMsg = ref<string | null>(null);

const form = reactive({
  id: "" as string,
  name: "",
  presetId: "openai" as string | null,
  protocol: "openai-compatible" as AiProtocol,
  baseUrl: "https://api.openai.com/v1",
  model: "gpt-4o-mini",
  proxyUrl: "",
  temperature: 0.2,
  maxTokens: 4096 as number | null,
  timeoutSecs: 60,
  batchSize: 15,
  concurrency: 2,
  isCustom: false,
});

const globalPrefs = reactive({
  defaultSourceLang: "auto",
  defaultTargetLang: "zh-CN",
  promptPreset: "rpg",
  customSystemPrompt: "",
  preserveCharacterNames: true,
  lookaheadPreset: "balanced" as LookaheadPreset,
  preloadSceneEnabled: false,
});

const lookaheadPresets: LookaheadPreset[] = ["off", "light", "balanced", "aggressive"];

const editingProvider = computed<AiProviderPublic | null>(
  () => store.aiSettings?.providers.find((p) => p.id === selectedId.value) ?? null
);

function syncGlobalPrefsFromStore() {
  if (!store.aiSettings) return;
  globalPrefs.defaultSourceLang = store.aiSettings.defaultSourceLang;
  globalPrefs.defaultTargetLang = store.aiSettings.defaultTargetLang;
  globalPrefs.promptPreset = store.aiSettings.promptPreset;
  globalPrefs.customSystemPrompt = store.aiSettings.customSystemPrompt;
  globalPrefs.preserveCharacterNames = store.aiSettings.preserveCharacterNames ?? true;
  globalPrefs.lookaheadPreset = store.aiSettings.lookaheadPreset ?? "balanced";
  globalPrefs.preloadSceneEnabled = store.aiSettings.preloadSceneEnabled ?? false;
}

const filteredModels = computed(() => {
  const q = modelFilterText.value.trim().toLowerCase();
  if (!q) return fetchedModels.value;
  return fetchedModels.value.filter((m) => m.toLowerCase().includes(q));
});

function handleDocMouseDown(ev: MouseEvent) {
  if (modelBoxRef.value && !modelBoxRef.value.contains(ev.target as Node)) {
    modelDropdownOpen.value = false;
  }
}

function toggleModelDropdown() {
  if (!modelDropdownOpen.value) {
    modelFilterText.value = "";
    modelDropdownOpen.value = true;
  } else {
    modelDropdownOpen.value = false;
  }
}

function selectModelOption(m: string) {
  form.model = m;
  modelFilterText.value = "";
  modelDropdownOpen.value = false;
}

onMounted(async () => {
  document.addEventListener("mousedown", handleDocMouseDown);
  await store.refreshTranslationMeta();
  syncGlobalPrefsFromStore();
  if (store.aiSettings?.providers.length) {
    const first =
      store.aiSettings.providers.find((p) => p.id === store.aiSettings?.activeProviderId) ??
      store.aiSettings.providers[0];
    loadProviderIntoForm(first);
  }
});

onUnmounted(() => {
  document.removeEventListener("mousedown", handleDocMouseDown);
});

function loadProviderIntoForm(p: AiProviderPublic) {
  selectedId.value = p.id;
  form.id = p.id;
  form.name = p.name;
  form.presetId = p.presetId;
  form.protocol = p.protocol;
  form.baseUrl = p.baseUrl;
  form.model = p.model;
  form.proxyUrl = p.proxyUrl ?? "";
  form.temperature = p.temperature;
  form.maxTokens = p.maxTokens;
  form.timeoutSecs = p.timeoutSecs;
  form.batchSize = p.batchSize;
  form.concurrency = p.concurrency;
  form.isCustom = p.isCustom;
  headerRows.value = Object.entries(p.customHeaders || {}).map(([key, value]) => ({ key, value }));
  apiKeyDraft.value = "";
  clearKeyRequested.value = false;
  fetchedModels.value = [];
  modelDropdownOpen.value = false;
  modelFilterText.value = "";
  testResult.value = null;
  feedbackMsg.value = null;
  errorMsg.value = null;
}

function applyPreset(preset: AiProviderPreset) {
  selectedId.value = null;
  form.id = "";
  form.name = preset.name;
  form.presetId = preset.presetId;
  form.protocol = preset.protocol;
  form.baseUrl = preset.defaultBaseUrl;
  form.model = preset.defaultModel;
  form.proxyUrl = "";
  form.temperature = 0.2;
  form.maxTokens = 4096;
  form.timeoutSecs = 60;
  form.batchSize = preset.isLocal ? 8 : 15;
  form.concurrency = preset.isLocal ? 1 : 2;
  form.isCustom = preset.presetId === "custom";
  headerRows.value = [];
  apiKeyDraft.value = "";
  clearKeyRequested.value = false;
  fetchedModels.value = [];
  modelDropdownOpen.value = false;
  modelFilterText.value = "";
  testResult.value = null;
  feedbackMsg.value = null;
  errorMsg.value = null;
}

async function handleSaveProvider() {
  saving.value = true;
  errorMsg.value = null;
  feedbackMsg.value = null;
  try {
    const headers: Record<string, string> = {};
    for (const row of headerRows.value) {
      if (row.key.trim()) headers[row.key.trim()] = row.value.trim();
    }
    const apiKeyPayload = clearKeyRequested.value
      ? ""
      : apiKeyDraft.value.trim()
        ? apiKeyDraft.value.trim()
        : null;

    const updated = await saveAiProvider({
      id: form.id || null,
      name: form.name,
      presetId: form.presetId,
      protocol: form.protocol,
      baseUrl: form.baseUrl,
      apiKey: apiKeyPayload,
      model: form.model,
      customHeaders: headers,
      proxyUrl: form.proxyUrl.trim() || null,
      temperature: Number(form.temperature) || 0.2,
      maxTokens: form.maxTokens && Number(form.maxTokens) > 0 ? Number(form.maxTokens) : null,
      timeoutSecs: Number(form.timeoutSecs) || 60,
      batchSize: Number(form.batchSize) || 15,
      concurrency: Number(form.concurrency) || 2,
      isCustom: form.isCustom,
    });
    store.aiSettings = updated;
    const savedItem =
      updated.providers.find((p) => p.id === form.id) ??
      updated.providers[updated.providers.length - 1];
    if (savedItem) {
      loadProviderIntoForm(savedItem);
    }
    feedbackMsg.value = t("aiProviders.saved");
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    saving.value = false;
  }
}

async function handleDeleteProvider(id: string) {
  errorMsg.value = null;
  try {
    const updated = await deleteAiProvider(id);
    store.aiSettings = updated;
    if (selectedId.value === id) {
      if (updated.providers.length) loadProviderIntoForm(updated.providers[0]);
      else selectedId.value = null;
    }
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleSetActive(id: string) {
  try {
    store.aiSettings = await setActiveAiProvider(id);
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleTestProvider() {
  if (!form.id) {
    await handleSaveProvider();
    if (!form.id) return;
  }
  testing.value = true;
  testResult.value = null;
  errorMsg.value = null;
  try {
    testResult.value = await testAiProvider(form.id);
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    testing.value = false;
  }
}

async function handleFetchModels() {
  if (!form.id) {
    await handleSaveProvider();
    if (!form.id) return;
  }
  fetchingModels.value = true;
  errorMsg.value = null;
  try {
    fetchedModels.value = await fetchAiProviderModels(form.id);
    modelFilterText.value = "";
    modelDropdownOpen.value = fetchedModels.value.length > 0;
    feedbackMsg.value = t("aiProviders.modelsLoaded", { count: fetchedModels.value.length });
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    fetchingModels.value = false;
  }
}

async function handleSaveGlobalPrefs() {
  try {
    store.aiSettings = await saveAiGlobalPrefs(
      globalPrefs.defaultSourceLang,
      globalPrefs.defaultTargetLang,
      globalPrefs.promptPreset,
      globalPrefs.customSystemPrompt,
      globalPrefs.preserveCharacterNames,
      globalPrefs.lookaheadPreset,
      globalPrefs.preloadSceneEnabled
    );
    feedbackMsg.value = t("aiProviders.prefsSaved");
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

const activePromptHint = computed(() => {
  const found = store.promptPresets.find((p) => p.id === globalPrefs.promptPreset);
  return found?.systemPrompt || "";
});
</script>

<template>
  <div class="space-y-6">
    <!-- Quick Add Presets -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/50 p-4 space-y-3">
      <div class="flex items-center justify-between">
        <div>
          <h2 class="text-sm font-semibold text-white">{{ t("aiProviders.quickAddTitle") }}</h2>
          <p class="text-xs text-slate-400">{{ t("aiProviders.quickAddDesc") }}</p>
        </div>
      </div>
      <div class="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-5">
        <button
          v-for="pre in store.aiPresets"
          :key="pre.presetId"
          type="button"
          class="flex flex-col items-start rounded-lg border border-slate-800 bg-slate-950/70 p-2.5 text-left transition hover:border-indigo-500/50 hover:bg-slate-800/60"
          @click="applyPreset(pre)"
        >
          <div class="flex w-full items-center justify-between gap-1">
            <span class="truncate text-xs font-medium text-slate-100">{{ pre.name }}</span>
            <Plus class="h-3.5 w-3.5 shrink-0 text-indigo-400" />
          </div>
          <span class="mt-1 text-[10px] text-slate-400">{{ pre.protocol }}</span>
        </button>
      </div>
    </div>

    <!-- Configured List + Editor -->
    <div class="grid grid-cols-1 gap-5 lg:grid-cols-12">
      <!-- Configured Providers -->
      <div class="lg:col-span-4 space-y-2">
        <h3 class="text-xs font-semibold uppercase tracking-wider text-slate-400">
          {{ t("aiProviders.configuredList") }} ({{ store.aiSettings?.providers.length ?? 0 }})
        </h3>
        <div
          v-if="!store.aiSettings?.providers.length"
          class="rounded-xl border border-dashed border-slate-800 p-5 text-center text-xs text-slate-500"
        >
          {{ t("aiProviders.emptyList") }}
        </div>

        <div
          v-for="p in store.aiSettings?.providers"
          :key="p.id"
          class="cursor-pointer rounded-xl border p-3 transition"
          :class="
            selectedId === p.id
              ? 'border-indigo-500/60 bg-indigo-500/10'
              : 'border-slate-800 bg-slate-900/50 hover:bg-slate-800/40'
          "
          @click="loadProviderIntoForm(p)"
        >
          <div class="flex items-center justify-between gap-2">
            <div class="flex items-center gap-2 min-w-0">
              <input
                type="radio"
                name="activeAiProvider"
                :checked="store.aiSettings?.activeProviderId === p.id"
                class="accent-indigo-500"
                @click.stop="handleSetActive(p.id)"
              />
              <span class="truncate text-sm font-medium text-white">{{ p.name }}</span>
            </div>
            <button
              type="button"
              class="rounded p-1 text-slate-500 hover:bg-rose-500/20 hover:text-rose-300"
              @click.stop="handleDeleteProvider(p.id)"
            >
              <Trash2 class="h-3.5 w-3.5" />
            </button>
          </div>
          <div class="mt-1.5 flex flex-wrap items-center gap-1.5 text-[10px]">
            <span class="rounded bg-slate-800 px-1.5 py-0.5 text-slate-300">{{ p.protocol }}</span>
            <span class="truncate rounded bg-slate-800 px-1.5 py-0.5 font-mono text-indigo-300">
              {{ p.model || "-" }}
            </span>
            <span
              v-if="p.hasApiKey"
              class="inline-flex items-center gap-0.5 rounded bg-emerald-500/15 px-1.5 py-0.5 text-emerald-300"
            >
              <KeyRound class="h-2.5 w-2.5" />
              {{ p.apiKeyMasked }}
            </span>
          </div>
        </div>
      </div>

      <!-- Provider Editor -->
      <div class="lg:col-span-8 rounded-xl border border-slate-800 bg-slate-900/60 p-5 space-y-4">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <h3 class="text-sm font-semibold text-white">
            {{ form.id ? t("aiProviders.editTitle") : t("aiProviders.createTitle") }}
          </h3>
          <div class="flex items-center gap-2">
            <button
              type="button"
              :disabled="testing || saving"
              class="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800 disabled:opacity-50"
              @click="handleTestProvider"
            >
              <Zap class="h-3.5 w-3.5 text-amber-400" />
              {{ testing ? t("aiProviders.testing") : t("aiProviders.testBtn") }}
            </button>
            <button
              type="button"
              :disabled="saving"
              class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-indigo-500 disabled:opacity-50"
              @click="handleSaveProvider"
            >
              <Save class="h-3.5 w-3.5" />
              {{ t("aiProviders.saveBtn") }}
            </button>
          </div>
        </div>

        <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div>
            <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.name") }}</label>
            <input
              v-model="form.name"
              type="text"
              class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-white outline-none focus:border-indigo-500"
            />
          </div>
          <div>
            <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.protocol") }}</label>
            <select
              v-model="form.protocol"
              class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-white outline-none focus:border-indigo-500"
            >
              <option value="openai-compatible">OpenAI Compatible (/chat/completions)</option>
              <option value="gemini-native">Google Gemini Native (generateContent)</option>
              <option value="anthropic-native">Anthropic Claude Native (/v1/messages)</option>
            </select>
          </div>
          <div class="sm:col-span-2">
            <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.baseUrl") }}</label>
            <input
              v-model="form.baseUrl"
              type="text"
              placeholder="https://api.openai.com/v1"
              class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 font-mono text-xs text-white outline-none focus:border-indigo-500"
            />
          </div>
          <div class="sm:col-span-2">
            <div class="flex items-center justify-between mb-1">
              <label class="text-xs text-slate-400">
                API Key
                <span v-if="editingProvider?.hasApiKey && !clearKeyRequested" class="ml-2 text-emerald-400">
                  ({{ t("aiProviders.keySaved") }}: {{ editingProvider.apiKeyMasked }})
                </span>
              </label>
              <button
                v-if="editingProvider?.hasApiKey"
                type="button"
                class="text-[11px] text-rose-400 hover:underline"
                @click="clearKeyRequested = !clearKeyRequested; apiKeyDraft = ''"
              >
                {{ clearKeyRequested ? t("aiProviders.undoClearKey") : t("aiProviders.clearKey") }}
              </button>
            </div>
            <input
              v-model="apiKeyDraft"
              type="password"
              :disabled="clearKeyRequested"
              :placeholder="editingProvider?.hasApiKey ? t('aiProviders.keyKeepPlaceholder') : 'sk-...'"
              class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 font-mono text-xs text-white outline-none focus:border-indigo-500 disabled:opacity-40"
            />
          </div>

          <div class="sm:col-span-2">
            <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.model") }}</label>
            <div ref="modelBoxRef" class="relative flex gap-2">
              <div class="relative flex-1">
                <input
                  v-model="form.model"
                  type="text"
                  placeholder="deepseek-chat / gpt-4o-mini / gemini-2.5-flash"
                  class="w-full rounded-lg border border-slate-700 bg-slate-950 py-1.5 pr-8 pl-3 font-mono text-xs text-white outline-none focus:border-indigo-500"
                  @input="modelFilterText = form.model; if (fetchedModels.length) modelDropdownOpen = true"
                  @focus="if (fetchedModels.length) { modelFilterText = ''; modelDropdownOpen = true; }"
                  @keydown.escape="modelDropdownOpen = false"
                />
                <button
                  type="button"
                  :title="t('aiProviders.showAllModels')"
                  class="absolute inset-y-0 right-0 flex items-center px-2 text-slate-400 hover:text-white"
                  @click="toggleModelDropdown"
                >
                  <ChevronDown class="h-3.5 w-3.5 transition-transform" :class="modelDropdownOpen ? 'rotate-180' : ''" />
                </button>

                <div
                  v-if="modelDropdownOpen"
                  class="absolute left-0 right-0 top-full z-30 mt-1 max-h-60 overflow-y-auto rounded-lg border border-slate-700 bg-slate-900 py-1 shadow-2xl"
                >
                  <div v-if="fetchedModels.length === 0" class="px-3 py-2 text-[11px] text-slate-400">
                    {{ t("aiProviders.modelEmptyHint") }}
                  </div>
                  <template v-else-if="filteredModels.length === 0">
                    <button
                      type="button"
                      class="w-full px-3 py-2 text-left text-[11px] text-indigo-300 hover:bg-slate-800"
                      @click="modelFilterText = ''"
                    >
                      {{ t("aiProviders.showAllModels") }} ({{ fetchedModels.length }})
                    </button>
                  </template>
                  <button
                    v-for="m in filteredModels"
                    :key="m"
                    type="button"
                    class="flex w-full items-center justify-between px-3 py-1.5 text-left font-mono text-xs transition-colors hover:bg-indigo-600/25"
                    :class="form.model === m ? 'bg-indigo-600/20 text-indigo-200' : 'text-slate-200'"
                    @click="selectModelOption(m)"
                  >
                    <span class="truncate">{{ m }}</span>
                  </button>
                </div>
              </div>
              <button
                type="button"
                :disabled="fetchingModels"
                class="inline-flex shrink-0 items-center gap-1 rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800 disabled:opacity-50"
                @click="handleFetchModels"
              >
                <RefreshCw class="h-3.5 w-3.5" :class="fetchingModels ? 'animate-spin' : ''" />
                {{ t("aiProviders.fetchModels") }}
              </button>
            </div>
          </div>

          <div>
            <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.proxyUrl") }}</label>
            <input
              v-model="form.proxyUrl"
              type="text"
              placeholder="http://127.0.0.1:7890"
              class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 font-mono text-xs text-white outline-none focus:border-indigo-500"
            />
          </div>
          <div class="grid grid-cols-3 gap-2">
            <div>
              <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.temperature") }}</label>
              <input
                v-model.number="form.temperature"
                type="number"
                step="0.1"
                min="0"
                max="2"
                class="w-full rounded-lg border border-slate-700 bg-slate-950 px-2 py-1.5 text-xs text-white outline-none focus:border-indigo-500"
              />
            </div>
            <div>
              <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.batchSize") }}</label>
              <input
                v-model.number="form.batchSize"
                type="number"
                min="1"
                max="50"
                class="w-full rounded-lg border border-slate-700 bg-slate-950 px-2 py-1.5 text-xs text-white outline-none focus:border-indigo-500"
              />
            </div>
            <div>
              <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.concurrency") }}</label>
              <input
                v-model.number="form.concurrency"
                type="number"
                min="1"
                max="8"
                class="w-full rounded-lg border border-slate-700 bg-slate-950 px-2 py-1.5 text-xs text-white outline-none focus:border-indigo-500"
              />
            </div>
          </div>
        </div>

        <!-- Custom Headers -->
        <div class="space-y-2 pt-1">
          <div class="flex items-center justify-between">
            <span class="text-xs text-slate-400">{{ t("aiProviders.customHeaders") }}</span>
            <button
              type="button"
              class="inline-flex items-center gap-1 text-xs text-indigo-400 hover:text-indigo-300"
              @click="headerRows.push({ key: '', value: '' })"
            >
              <Plus class="h-3.5 w-3.5" />
              {{ t("aiProviders.addHeader") }}
            </button>
          </div>
          <div v-for="(hr, idx) in headerRows" :key="idx" class="flex gap-2">
            <input
              v-model="hr.key"
              type="text"
              placeholder="Header-Name"
              class="w-1/3 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 font-mono text-xs text-white"
            />
            <input
              v-model="hr.value"
              type="text"
              placeholder="Value"
              class="flex-1 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 font-mono text-xs text-white"
            />
            <button
              type="button"
              class="rounded px-2 text-xs text-slate-400 hover:bg-rose-500/20 hover:text-rose-300"
              @click="headerRows.splice(idx, 1)"
            >
              ×
            </button>
          </div>
        </div>

        <!-- Feedback / Test Result -->
        <div
          v-if="testResult"
          class="rounded-lg border p-3 text-xs"
          :class="
            testResult.ok
              ? 'border-emerald-500/30 bg-emerald-500/10 text-emerald-200'
              : 'border-rose-500/30 bg-rose-500/10 text-rose-200'
          "
        >
          <div class="flex items-center gap-2 font-semibold">
            <CheckCircle2 v-if="testResult.ok" class="h-4 w-4 text-emerald-400" />
            <XCircle v-else class="h-4 w-4 text-rose-400" />
            <span>
              {{ testResult.ok ? t("aiProviders.testOk", { ms: testResult.latencyMs }) : t("aiProviders.testFail") }}
            </span>
          </div>
          <p v-if="testResult.sampleOutput" class="mt-1 font-mono text-[11px]">
            ポーション => {{ testResult.sampleOutput }}
          </p>
          <p v-if="testResult.error" class="mt-1 font-mono text-[11px]">
            {{ testResult.error }}
          </p>
        </div>

        <p v-if="feedbackMsg" class="text-xs text-emerald-400">{{ feedbackMsg }}</p>
        <p v-if="errorMsg" class="font-mono text-xs text-rose-400">{{ errorMsg }}</p>
      </div>
    </div>

    <!-- Global Translation & Prompt Defaults -->
    <div class="rounded-xl border border-slate-800 bg-slate-900/50 p-5 space-y-4">
      <div class="flex items-center justify-between">
        <div>
          <h3 class="text-sm font-semibold text-white">{{ t("aiProviders.globalPrefsTitle") }}</h3>
          <p class="text-xs text-slate-400">{{ t("aiProviders.globalPrefsDesc") }}</p>
        </div>
        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-indigo-500"
          @click="handleSaveGlobalPrefs"
        >
          <Save class="h-3.5 w-3.5" />
          {{ t("aiProviders.savePrefsBtn") }}
        </button>
      </div>

      <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <div>
          <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.sourceLang") }}</label>
          <input
            v-model="globalPrefs.defaultSourceLang"
            type="text"
            class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-white"
          />
        </div>
        <div>
          <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.targetLang") }}</label>
          <input
            v-model="globalPrefs.defaultTargetLang"
            type="text"
            class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-white"
          />
        </div>
        <div>
          <label class="block text-xs text-slate-400 mb-1">{{ t("aiProviders.promptPreset") }}</label>
          <select
            v-model="globalPrefs.promptPreset"
            class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-white"
          >
            <option v-for="pp in store.promptPresets" :key="pp.id" :value="pp.id">
              {{ pp.name }}
            </option>
          </select>
        </div>
      </div>

      <div v-if="globalPrefs.promptPreset !== 'custom'" class="rounded-lg border border-slate-800 bg-slate-950/60 p-3 text-xs text-slate-300">
        {{ activePromptHint }}
      </div>
      <div v-else>
        <textarea
          v-model="globalPrefs.customSystemPrompt"
          rows="3"
          :placeholder="t('aiProviders.customPromptPlaceholder')"
          class="w-full rounded-lg border border-slate-700 bg-slate-950 p-2.5 text-xs text-slate-200 outline-none focus:border-indigo-500"
        />
      </div>

      <label class="flex items-start gap-2.5 rounded-lg border border-slate-800 bg-slate-950/60 p-3 text-xs text-slate-200 cursor-pointer select-none">
        <input
          v-model="globalPrefs.preserveCharacterNames"
          type="checkbox"
          class="mt-0.5 h-3.5 w-3.5 rounded border-slate-600 bg-slate-900 text-indigo-500 focus:ring-indigo-500"
        />
        <span>
          <span class="font-medium text-white">{{ t("aiProviders.preserveCharacterNames") }}</span>
          <span class="block text-[11px] text-slate-400 mt-0.5">{{ t("aiProviders.preserveCharacterNamesHint") }}</span>
        </span>
      </label>

      <!-- Pre-Translation / Lookahead Defaults -->
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div class="rounded-lg border border-slate-800 bg-slate-950/60 p-3 space-y-1.5">
          <label class="block text-xs font-medium text-white">{{ t("aiProviders.lookaheadPresetLabel") }}</label>
          <select
            v-model="globalPrefs.lookaheadPreset"
            class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-white outline-none focus:border-indigo-500"
          >
            <option v-for="lp in lookaheadPresets" :key="lp" :value="lp">
              {{ t(`aiProviders.lookaheadPresets.${lp}`) }}
            </option>
          </select>
          <p class="text-[11px] text-slate-400">{{ t("aiProviders.lookaheadPresetHint") }}</p>
        </div>

        <label class="flex items-start gap-2.5 rounded-lg border border-slate-800 bg-slate-950/60 p-3 text-xs text-slate-200 cursor-pointer select-none">
          <input
            v-model="globalPrefs.preloadSceneEnabled"
            type="checkbox"
            class="mt-0.5 h-3.5 w-3.5 rounded border-slate-600 bg-slate-900 text-indigo-500 focus:ring-indigo-500"
          />
          <span>
            <span class="font-medium text-white">{{ t("aiProviders.preloadSceneLabel") }}</span>
            <span class="block text-[11px] text-slate-400 mt-0.5">{{ t("aiProviders.preloadSceneHint") }}</span>
          </span>
        </label>
      </div>
    </div>
  </div>
</template>
