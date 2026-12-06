import { createI18n } from "vue-i18n";
import zhCN from "./zh-CN";
import en from "./en";
import ja from "./ja";

export type SupportedLocale = "zh-CN" | "en" | "ja";

export const i18n = createI18n({
  legacy: false,
  locale: "zh-CN",
  fallbackLocale: "en",
  messages: {
    "zh-CN": zhCN,
    en,
    ja,
  },
});
