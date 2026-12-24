<script setup lang="ts">
import { onMounted, watch } from "vue";
import { useI18n } from "vue-i18n";
import {
  Gamepad2,
  Sliders,
  Languages,
  PackageOpen,
  Settings,
  Monitor,
  Sun,
  Moon,
  X,
} from "lucide-vue-next";
import appIcon from "./assets/app-icon.png";
import { useAppStore, type NavTab, type ThemeMode } from "./stores/app";
import type { SupportedLocale } from "./i18n";
import LibraryView from "./views/LibraryView.vue";
import SessionView from "./views/SessionView.vue";
import GlossaryView from "./views/GlossaryView.vue";
import UnpackerView from "./views/UnpackerView.vue";
import SettingsView from "./views/SettingsView.vue";

const store = useAppStore();
const { t, locale } = useI18n();

watch(
  () => store.locale,
  (next) => {
    locale.value = next;
    document.title = t("app.name");
  }
);

onMounted(() => {
  document.title = t("app.name");
  store.initTheme();
  void store
    .bootstrap()
    .then(() => store.confirmStartup())
    .catch(() => {
      // If initial bootstrap IPC fails, do not confirm update startup so backup stays intact.
    });
});

const navItems: { id: NavTab; labelKey: string; icon: unknown }[] = [
  { id: "library", labelKey: "nav.library", icon: Gamepad2 },
  { id: "session", labelKey: "nav.session", icon: Sliders },
  { id: "glossary", labelKey: "nav.glossary", icon: Languages },
  { id: "unpacker", labelKey: "nav.unpacker", icon: PackageOpen },
  { id: "settings", labelKey: "nav.settings", icon: Settings },
];

const locales: { code: SupportedLocale; label: string }[] = [
  { code: "zh-CN", label: "中文" },
  { code: "en", label: "EN" },
  { code: "ja", label: "日本語" },
];

const themeOptions: { id: ThemeMode; labelKey: string; icon: unknown }[] = [
  { id: "system", labelKey: "settings.themeSystem", icon: Monitor },
  { id: "light", labelKey: "settings.themeLight", icon: Sun },
  { id: "dark", labelKey: "settings.themeDark", icon: Moon },
];
</script>

<template>
  <div class="flex h-screen w-screen overflow-hidden bg-slate-950 text-slate-100">
    <!-- Sidebar -->
    <aside class="flex w-56 shrink-0 flex-col border-r border-slate-800/80 bg-slate-900/60">
      <div class="flex items-center gap-2.5 border-b border-slate-800/80 px-4 py-4">
        <img
          :src="appIcon"
          alt="Gemikami Atelier"
          class="h-9 w-9 shrink-0 rounded-lg object-cover shadow-md ring-1 ring-indigo-400/30"
        />
        <div class="min-w-0">
          <div class="truncate text-sm font-semibold tracking-wide text-white">
            {{ t("app.name") }}
          </div>
          <div class="flex items-center gap-1.5 text-[11px] text-slate-400">
            <span>v{{ store.appInfo?.version ?? "0.3.4" }} · GPL-3.0</span>
            <button
              v-if="store.updateCheck?.hasUpdate"
              type="button"
              class="rounded-full bg-amber-500/20 px-1.5 py-0.5 text-[9px] font-semibold uppercase tracking-wide text-amber-300 ring-1 ring-amber-400/40 transition hover:bg-amber-500/30"
              :title="t('nav.updateAvailableTitle', { version: store.updateCheck.latestVersion })"
              @click="store.activeTab = 'settings'"
            >
              {{ t("nav.updateBadge") }}
            </button>
          </div>
        </div>
      </div>

      <nav class="flex-1 space-y-1 p-2.5">
        <button
          v-for="item in navItems"
          :key="item.id"
          type="button"
          class="flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm transition-colors"
          :class="
            store.activeTab === item.id
              ? 'bg-indigo-600/20 text-indigo-300 ring-1 ring-indigo-500/30'
              : 'text-slate-400 hover:bg-slate-800/60 hover:text-slate-200'
          "
          @click="store.activeTab = item.id"
        >
          <component :is="item.icon" class="h-4 w-4 shrink-0" />
          <span class="truncate flex-1">{{ t(item.labelKey) }}</span>
          <span
            v-if="item.id === 'settings' && store.updateCheck?.hasUpdate"
            class="h-2 w-2 shrink-0 rounded-full bg-amber-400 ring-2 ring-amber-400/30"
            :title="t('nav.updateAvailableTitle', { version: store.updateCheck.latestVersion })"
          />
        </button>
      </nav>

      <div class="border-t border-slate-800/80 p-3 space-y-2.5 text-xs text-slate-400">
        <div class="flex items-center justify-between gap-2">
          <span class="truncate text-[11px] font-medium text-slate-400">{{ t("settings.themeShort") }}</span>
          <div class="flex items-center gap-0.5 rounded-lg bg-slate-950/80 p-0.5 ring-1 ring-slate-800">
            <button
              v-for="opt in themeOptions"
              :key="opt.id"
              type="button"
              :title="t(opt.labelKey)"
              :aria-label="t(opt.labelKey)"
              class="rounded-md p-1.5 transition-colors"
              :class="
                store.themeMode === opt.id
                  ? 'bg-indigo-600 text-white shadow-sm'
                  : 'text-slate-400 hover:bg-slate-800/70 hover:text-slate-200'
              "
              @click="store.setThemeMode(opt.id)"
            >
              <component :is="opt.icon" class="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
        <button
          v-if="store.activeSession"
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-1.5 py-1 text-left transition-colors hover:bg-slate-800/70 hover:text-slate-200"
          :title="t('app.gameConnectedTooltip', { title: store.connectedGameTitle || 'Game' })"
          @click="store.activeTab = 'session'"
        >
          <span class="h-2 w-2 shrink-0 rounded-full bg-emerald-400" />
          <span class="min-w-0 truncate">
            {{ t("app.gameConnected", { title: store.connectedGameTitle || "Game" }) }}
          </span>
        </button>
        <button
          v-else-if="store.hasActiveSession"
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-1.5 py-1 text-left transition-colors hover:bg-slate-800/70 hover:text-slate-200"
          @click="store.activeTab = 'session'"
        >
          <span class="h-2 w-2 shrink-0 rounded-full bg-amber-400 animate-pulse" />
          <span class="min-w-0 truncate">{{ t("app.gameConnecting") }}</span>
        </button>
        <div v-else class="flex items-center gap-2 px-1.5 py-1">
          <span class="h-2 w-2 shrink-0 rounded-full bg-slate-500" />
          <span class="min-w-0 truncate">{{ t("app.gameIdle") }}</span>
        </div>
      </div>
    </aside>

    <!-- Main area -->
    <div class="flex min-w-0 flex-1 flex-col">
      <header class="flex h-12 shrink-0 items-center justify-between border-b border-slate-800/80 bg-slate-900/30 px-5">
        <span class="truncate text-xs text-slate-400">{{ t("app.tagline") }}</span>
        <div class="flex items-center gap-1 rounded-lg bg-slate-900 p-0.5 ring-1 ring-slate-800">
          <button
            v-for="loc in locales"
            :key="loc.code"
            type="button"
            class="rounded-md px-2 py-0.5 text-xs transition-colors"
            :class="
              store.locale === loc.code
                ? 'bg-indigo-600 text-white'
                : 'text-slate-400 hover:text-slate-200'
            "
            @click="store.locale = loc.code"
          >
            {{ loc.label }}
          </button>
        </div>
      </header>

      <div
        v-if="store.configCorruptions.length > 0 || store.configRecoveryNotice || store.configRecoveryError"
        class="border-b border-amber-500/30 bg-amber-950/50 px-5 py-2.5 text-xs space-y-2"
      >
        <div
          v-for="item in store.configCorruptions"
          :key="item.kind"
          class="flex flex-wrap items-center justify-between gap-3"
        >
          <div class="min-w-0 space-y-0.5">
            <div class="font-semibold text-amber-200">
              {{ t("configRecovery.title") }}：
              {{
                item.kind === "library"
                  ? t("configRecovery.libraryName")
                  : item.kind === "unpack-passwords"
                  ? t("configRecovery.unpackPasswordsName")
                  : t("configRecovery.aiProvidersName")
              }}
            </div>
            <div class="break-all font-mono text-[11px] text-amber-300/90">
              {{ item.path }} — {{ item.error }}
            </div>
            <div class="text-[11px] text-amber-200/80">{{ t("configRecovery.desc") }}</div>
          </div>
          <div class="flex shrink-0 items-center gap-2">
            <button
              type="button"
              class="rounded-lg border border-amber-400/40 px-2.5 py-1 text-amber-100 hover:bg-amber-500/20"
              @click="store.reloadConfig(item.kind)"
            >
              {{ t("configRecovery.reloadBtn") }}
            </button>
            <button
              type="button"
              class="rounded-lg bg-amber-600 px-2.5 py-1 font-medium text-white hover:bg-amber-500"
              @click="store.resetCorruptedConfig(item.kind)"
            >
              {{ t("configRecovery.backupResetBtn") }}
            </button>
          </div>
        </div>
        <p v-if="store.configRecoveryNotice" class="text-[11px] text-emerald-300">
          {{ t("configRecovery.backupDone", { path: store.configRecoveryNotice }) }}
        </p>
        <p v-if="store.configRecoveryError" class="text-[11px] text-rose-300">
          {{ store.configRecoveryError }}
        </p>
      </div>

      <main class="flex-1 overflow-y-auto p-6">
        <LibraryView v-if="store.activeTab === 'library'" />
        <SessionView v-else-if="store.activeTab === 'session'" />
        <GlossaryView v-else-if="store.activeTab === 'glossary'" />
        <UnpackerView v-else-if="store.activeTab === 'unpacker'" />
        <SettingsView v-else />
      </main>
    </div>

    <!-- Floating Toast -->
    <div
      v-if="store.toast"
      class="fixed bottom-5 right-5 z-50 flex items-center gap-3 rounded-xl border px-4 py-2.5 text-xs shadow-2xl backdrop-blur-sm"
      :class="
        store.toast.tone === 'warn'
          ? 'border-amber-500/40 bg-slate-900/95 text-amber-200'
          : 'border-indigo-500/40 bg-slate-900/95 text-slate-100'
      "
    >
      <span>{{ t(store.toast.key) }}</span>
      <button
        type="button"
        class="rounded p-0.5 text-slate-400 hover:bg-slate-800 hover:text-white"
        @click="store.dismissToast()"
      >
        <X class="h-3.5 w-3.5" />
      </button>
    </div>
  </div>
</template>
