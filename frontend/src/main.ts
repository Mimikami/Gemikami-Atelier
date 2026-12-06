import { createApp } from "vue";
import { createPinia } from "pinia";
import { i18n } from "./i18n";
import App from "./App.vue";
import "./style.css";
import { appendFrontendLog } from "./api/tauri";

const app = createApp(App);
app.config.errorHandler = (err, _instance, info) => {
  const msg = err instanceof Error ? `${err.message} (${info})` : `${String(err)} (${info})`;
  void appendFrontendLog("error", "vue", msg);
};

window.addEventListener("error", (ev) => {
  void appendFrontendLog("error", "window", `${ev.message} @ ${ev.filename}:${ev.lineno}`);
});

window.addEventListener("unhandledrejection", (ev) => {
  const reason = ev.reason instanceof Error ? ev.reason.message : String(ev.reason);
  void appendFrontendLog("error", "promise", reason);
});

app.use(createPinia());
app.use(i18n);
app.mount("#app");
