(function (globalScope) {
  "use strict";

  if (globalScope.__OKM_TYRANO_INSTALLED__) {
    return;
  }
  globalScope.__OKM_TYRANO_INSTALLED__ = true;

  var startedAt = Date.now();
  var locks = [];
  var transState = {
    enabled: false,
    captureUntranslated: false,
    maxCaptured: 2000,
    dict: Object.create(null),
    numTemplates: Object.create(null),
    outputs: Object.create(null),
    captured: [],
    capturedSet: Object.create(null),
    hitCount: 0,
    missCount: 0,
    hooksInstalled: false,
    inHook: false,
  };

  function registerNumTemplate(orig, tr) {
    if (!/\d/.test(orig) || /^\s*\d+\s*$/.test(orig)) return;
    var oNums = orig.match(/\d+/g);
    var tNums = tr.match(/\d+/g);
    if (!oNums || !tNums || oNums.length !== tNums.length) return;
    transState.numTemplates[orig.replace(/\d+/g, "\u0000N\u0000")] = tr.replace(/\d+/g, "\u0000N\u0000");
  }

  function tryNumTemplate(raw) {
    if (!/\d/.test(raw)) return null;
    var tpl = transState.numTemplates[raw.replace(/\d+/g, "\u0000N\u0000")];
    if (typeof tpl !== "string" || !tpl) return null;
    var nums = raw.match(/\d+/g) || [];
    var idx = 0;
    var out = tpl.replace(/\u0000N\u0000/g, function () {
      return idx < nums.length ? nums[idx++] : "";
    });
    transState.outputs[out] = true;
    return out;
  }

  function translateStr(raw, ctx) {
    if (!transState.enabled || typeof raw !== "string") return raw;
    var trimmed = raw.replace(/^\s+|\s+$/g, "");
    if (!trimmed || /^\d+$/.test(trimmed) || transState.outputs[raw]) return raw;
    if (trimmed.length === 1 && /^[\x21-\x7e]$/.test(trimmed)) return raw;
    var direct = transState.dict[raw];
    if (typeof direct === "string" && direct !== "") {
      transState.hitCount++;
      return direct;
    }
    var tplHit = tryNumTemplate(raw);
    if (tplHit !== null) {
      transState.hitCount++;
      return tplHit;
    }
    transState.missCount++;
    if (transState.captureUntranslated && transState.captured.length < transState.maxCaptured && !transState.capturedSet[raw]) {
      transState.capturedSet[raw] = true;
      transState.captured.push({ original: raw, context: ctx || "tyrano" });
    }
    return raw;
  }

  function syncTransFontStyle(enabled) {
    try {
      if (typeof document === "undefined" || !document.head) return;
      var id = "okm-trans-font-style";
      var existing = document.getElementById(id);
      if (!enabled) {
        if (existing && existing.parentNode) existing.parentNode.removeChild(existing);
        return;
      }
      if (!existing) {
        existing = document.createElement("style");
        existing.id = id;
        existing.textContent =
          '.message_inner, .chara_name_area, .glink_button, .menu_item, .log_body { font-family: "Microsoft YaHei", "PingFang SC", "Noto Sans SC", "SimHei", sans-serif !important; }';
        document.head.appendChild(existing);
      }
    } catch (_) {}
  }

  function refreshTyranoDom(newlyAddedMap) {
    try {
      var docs = [];
      if (typeof document !== "undefined" && document.querySelectorAll) docs.push(document);
      if (typeof document !== "undefined" && document.querySelectorAll) {
        var frames = document.querySelectorAll("iframe");
        for (var fi = 0; fi < frames.length; fi++) {
          try {
            if (frames[fi].contentDocument && frames[fi].contentDocument.querySelectorAll) {
              docs.push(frames[fi].contentDocument);
            }
          } catch (_) {}
        }
      }
      var sel = ".message_inner, .chara_name_area, .glink_button, .menu_item, .current_span";
      for (var di = 0; di < docs.length; di++) {
        var els = docs[di].querySelectorAll(sel);
        for (var ei = 0; ei < els.length; ei++) {
          var el = els[ei];
          if (!el) continue;
          var txt = (el.textContent || "").replace(/^\s+|\s+$/g, "");
          if (!txt) continue;
          var tr = (newlyAddedMap && newlyAddedMap[txt]) || transState.dict[txt] || tryNumTemplate(txt);
          if (typeof tr === "string" && tr !== "" && tr !== txt) {
            el.textContent = tr;
            transState.outputs[tr] = true;
          }
        }
      }
    } catch (_) {}
  }

  function installTranslationHooks() {
    if (transState.hooksInstalled) return;
    var tyrano = getTyranoRoot();
    if (!tyrano || !tyrano.kag || !tyrano.kag.tag) return;
    transState.hooksInstalled = true;
    var tags = tyrano.kag.tag;
    if (tags.text && typeof tags.text.start === "function") {
      var origTextStart = tags.text.start;
      tags.text.start = function (pm) {
        if (transState.enabled && !transState.inHook && pm && typeof pm.val === "string") {
          transState.inHook = true;
          try { pm.val = translateStr(pm.val, "tyrano.text"); } finally { transState.inHook = false; }
        }
        return origTextStart.apply(this, arguments);
      };
    }
    if (tags.glink && typeof tags.glink.start === "function") {
      var origGlinkStart = tags.glink.start;
      tags.glink.start = function (pm) {
        if (transState.enabled && !transState.inHook && pm && typeof pm.text === "string") {
          transState.inHook = true;
          try { pm.text = translateStr(pm.text, "tyrano.glink"); } finally { transState.inHook = false; }
        }
        return origGlinkStart.apply(this, arguments);
      };
    }
    if (tags.chara_ptext && typeof tags.chara_ptext.start === "function") {
      var origPtextStart = tags.chara_ptext.start;
      tags.chara_ptext.start = function (pm) {
        if (transState.enabled && !transState.inHook && pm && typeof pm.name === "string") {
          transState.inHook = true;
          try { pm.name = translateStr(pm.name, "tyrano.speaker"); } finally { transState.inHook = false; }
        }
        return origPtextStart.apply(this, arguments);
      };
    }
    if (tags.ptext && typeof tags.ptext.start === "function") {
      var origPtextTag = tags.ptext.start;
      tags.ptext.start = function (pm) {
        if (transState.enabled && !transState.inHook && pm && typeof pm.text === "string") {
          transState.inHook = true;
          try { pm.text = translateStr(pm.text, "tyrano.ptext"); } finally { transState.inHook = false; }
        }
        return origPtextTag.apply(this, arguments);
      };
    }
  }

  function bufAlloc(n) {
    return typeof Buffer !== "undefined" && typeof Buffer.alloc === "function"
      ? Buffer.alloc(n)
      : new Buffer(n);
  }

  function bufFromUtf8(s) {
    return typeof Buffer !== "undefined" && typeof Buffer.from === "function"
      ? Buffer.from(s, "utf8")
      : new Buffer(s, "utf8");
  }

  function applyJpBrowserLocale() {
    try {
      if (typeof navigator !== "undefined" && Object.defineProperty) {
        try {
          Object.defineProperty(navigator, "language", {
            get: function () { return "ja-JP"; },
            configurable: true,
          });
        } catch (_) {}
        try {
          Object.defineProperty(navigator, "languages", {
            get: function () { return ["ja-JP", "ja"]; },
            configurable: true,
          });
        } catch (_) {}
      }
    } catch (_) {}
  }

  function getTyranoRoot() {
    if (globalScope.TYRANO && globalScope.TYRANO.kag) {
      return globalScope.TYRANO;
    }
    try {
      if (typeof document !== "undefined" && typeof document.querySelectorAll === "function") {
        var frames = document.querySelectorAll("iframe");
        for (var i = 0; i < frames.length; i++) {
          try {
            var cw = frames[i].contentWindow;
            if (cw && cw.TYRANO && cw.TYRANO.kag) return cw.TYRANO;
          } catch (_) {}
        }
      }
    } catch (_) {}
    return null;
  }

  function detectFlavor() {
    if (getTyranoRoot()) {
      return "tyrano";
    }
    if (globalScope.GameManager || globalScope.RecordManager) {
      return "vnmaker";
    }
    return "webshell";
  }

  function getScopeContainer(scope) {
    var tyrano = getTyranoRoot();
    var kag = tyrano && tyrano.kag ? tyrano.kag : null;
    if (scope === "f") {
      if (kag && kag.stat && kag.stat.f) return kag.stat.f;
      if (kag && kag.variable && kag.variable.f) return kag.variable.f;
      return null;
    }
    if (scope === "sf") {
      if (kag && kag.variable && kag.variable.sf) return kag.variable.sf;
      if (kag && kag.stat && kag.stat.sf) return kag.stat.sf;
      return null;
    }
    if (scope === "tf") {
      if (kag && kag.variable && kag.variable.tf) return kag.variable.tf;
      if (kag && kag.stat && kag.stat.tf) return kag.stat.tf;
      return null;
    }
    if (scope === "localStorage") {
      return typeof globalScope.localStorage !== "undefined" ? globalScope.localStorage : null;
    }
    if (scope === "window") {
      return globalScope;
    }
    return null;
  }

  function inferValueType(v) {
    if (v === null) return "null";
    if (Array.isArray(v)) return "array";
    return typeof v;
  }

  function serializePreview(v) {
    if (v === undefined) return "undefined";
    if (v === null || typeof v === "number" || typeof v === "boolean" || typeof v === "string") {
      return v;
    }
    try {
      return JSON.stringify(v);
    } catch (_) {
      return String(v);
    }
  }

  function parseInputValue(raw, hintType) {
    if (typeof raw !== "string") return raw;
    var trimmed = raw.trim();
    if (hintType === "string") return raw;
    if (trimmed === "true") return true;
    if (trimmed === "false") return false;
    if (trimmed === "null") return null;
    if (trimmed !== "" && !isNaN(Number(trimmed))) return Number(trimmed);
    if ((trimmed.charAt(0) === "{" || trimmed.charAt(0) === "[") && trimmed.length >= 2) {
      try {
        return JSON.parse(trimmed);
      } catch (_) {}
    }
    return raw;
  }

  function listScopeEntries(params) {
    var scope = (params && params.scope) || "f";
    var query = ((params && params.query) || "").toLowerCase();
    var valueFilter = params && params.valueFilter !== undefined ? String(params.valueFilter).trim() : "";
    var keysFilter = params && Array.isArray(params.keys) ? params.keys : null;
    var offset = Math.max(0, Number(params && params.offset) || 0);
    var limit = Math.max(1, Math.min(500, Number(params && params.limit) || 200));

    var box = getScopeContainer(scope);
    if (!box) {
      return { scope: scope, total: 0, entries: [] };
    }

    var allKeys = [];
    if (scope === "localStorage" && typeof box.length === "number" && typeof box.key === "function") {
      for (var i = 0; i < box.length; i++) {
        allKeys.push(String(box.key(i)));
      }
    } else {
      allKeys = Object.keys(box);
    }
    allKeys.sort();

    var entries = [];
    for (var k = 0; k < allKeys.length; k++) {
      var key = allKeys[k];
      if (scope === "window" && (key.indexOf("__OKM_") === 0 || key === "window" || key === "globalThis")) {
        continue;
      }
      if (keysFilter && keysFilter.indexOf(key) === -1) continue;
      if (query && key.toLowerCase().indexOf(query) === -1) continue;

      var val;
      try {
        val = scope === "localStorage" && typeof box.getItem === "function" ? box.getItem(key) : box[key];
      } catch (_) {
        continue;
      }
      if (typeof val === "function") continue;

      if (valueFilter !== "") {
        var strVal = String(val);
        if (strVal.toLowerCase().indexOf(valueFilter.toLowerCase()) === -1) continue;
      }

      entries.push({
        key: key,
        value: serializePreview(val),
        rawValue: typeof val === "object" ? undefined : val,
        type: inferValueType(val),
      });
    }

    return {
      scope: scope,
      total: entries.length,
      entries: entries.slice(offset, offset + limit),
    };
  }

  function setScopeKey(scope, key, value, valueType) {
    if (!key) throw new Error("missing key");
    var box = getScopeContainer(scope);
    if (!box) throw new Error("scope unavailable: " + scope);
    var parsed = parseInputValue(value, valueType);
    if (scope === "localStorage" && typeof box.setItem === "function") {
      box.setItem(key, typeof parsed === "string" ? parsed : JSON.stringify(parsed));
    } else {
      box[key] = parsed;
      if (scope === "sf" && globalScope.TYRANO && globalScope.TYRANO.kag && typeof globalScope.TYRANO.kag.saveSystemVariable === "function") {
        try {
          globalScope.TYRANO.kag.saveSystemVariable();
        } catch (_) {}
      }
    }
    return { ok: true, scope: scope, key: key, value: parsed };
  }

  function deleteScopeKey(scope, key) {
    if (!key) throw new Error("missing key");
    var box = getScopeContainer(scope);
    if (!box) throw new Error("scope unavailable: " + scope);
    if (scope === "localStorage" && typeof box.removeItem === "function") {
      box.removeItem(key);
    } else {
      delete box[key];
      if (scope === "sf" && globalScope.TYRANO && globalScope.TYRANO.kag && typeof globalScope.TYRANO.kag.saveSystemVariable === "function") {
        try {
          globalScope.TYRANO.kag.saveSystemVariable();
        } catch (_) {}
      }
    }
    return { ok: true, scope: scope, key: key };
  }

  function getStatus() {
    var flavor = detectFlavor();
    var kag = globalScope.TYRANO && globalScope.TYRANO.kag ? globalScope.TYRANO.kag : null;
    var stat = kag && kag.stat ? kag.stat : {};
    var config = kag && kag.config ? kag.config : {};
    return {
      flavor: flavor,
      title: (typeof document !== "undefined" && document.title) || (config.projectID || "Tyrano / WebShell"),
      currentScenario: stat.current_scenario || "",
      currentLabel: stat.current_label || "",
      isSkip: Boolean(stat.is_skip),
      isAuto: Boolean(stat.is_auto),
      textSpeed: Number(config.chSpeed || 30),
      activeLockCount: locks.filter(function (l) { return l.enabled; }).length,
      uptimeMs: Date.now() - startedAt,
    };
  }

  function listScenarios(query) {
    var kag = globalScope.TYRANO && globalScope.TYRANO.kag ? globalScope.TYRANO.kag : null;
    var map = kag && kag.cache_scenario ? kag.cache_scenario : {};
    var q = (query || "").toLowerCase();
    var items = [];
    var files = Object.keys(map);
    for (var i = 0; i < files.length; i++) {
      var scenario = files[i];
      var entry = map[scenario];
      var labels = entry && entry.map_label ? Object.keys(entry.map_label) : [];
      if (labels.length === 0) {
        if (!q || scenario.toLowerCase().indexOf(q) !== -1) {
          items.push({ scenario: scenario, label: "" });
        }
      } else {
        for (var j = 0; j < labels.length; j++) {
          var lb = labels[j];
          if (!q || scenario.toLowerCase().indexOf(q) !== -1 || lb.toLowerCase().indexOf(q) !== -1) {
            items.push({ scenario: scenario, label: lb });
          }
        }
      }
    }
    return { total: items.length, entries: items.slice(0, 300) };
  }

  function runAdvControl(params) {
    var action = (params && params.action) || "";
    var kag = globalScope.TYRANO && globalScope.TYRANO.kag ? globalScope.TYRANO.kag : null;
    if (!kag) {
      throw new Error("TYRANO.kag is not active in this WebShell");
    }
    if (action === "jump") {
      var storage = params.storage || (kag.stat && kag.stat.current_scenario) || "";
      var target = params.target || "";
      if (kag.ftag && typeof kag.ftag.startTag === "function") {
        kag.ftag.startTag("jump", { storage: storage, target: target });
      } else if (typeof kag.loadScenario === "function") {
        kag.loadScenario(storage, target);
      }
      return { ok: true, action: action, storage: storage, target: target };
    }
    if (action === "skip") {
      if (kag.stat) kag.stat.is_skip = Boolean(params.value !== undefined ? params.value : !kag.stat.is_skip);
      return { ok: true, isSkip: Boolean(kag.stat && kag.stat.is_skip) };
    }
    if (action === "auto") {
      if (kag.stat) kag.stat.is_auto = Boolean(params.value !== undefined ? params.value : !kag.stat.is_auto);
      return { ok: true, isAuto: Boolean(kag.stat && kag.stat.is_auto) };
    }
    if (action === "quicksave") {
      if (kag.menu && typeof kag.menu.snapSave === "function") {
        kag.menu.snapSave(params.title || "OKM QuickSave");
      } else if (kag.menu && typeof kag.menu.doSave === "function") {
        kag.menu.doSave(0);
      }
      return { ok: true, action: action };
    }
    if (action === "quickload") {
      if (kag.menu && typeof kag.menu.loadGame === "function") {
        kag.menu.loadGame(0);
      }
      return { ok: true, action: action };
    }
    if (action === "setTextSpeed") {
      if (kag.config) kag.config.chSpeed = Number(params.value || 10);
      return { ok: true, textSpeed: kag.config ? kag.config.chSpeed : 10 };
    }
    if (action === "clearMessage") {
      if (kag.ftag && typeof kag.ftag.startTag === "function") {
        kag.ftag.startTag("cm", {});
      }
      return { ok: true, action: action };
    }
    throw new Error("Unsupported adv.control action: " + action);
  }

  function resolvePath(path) {
    if (!path || path === "root") return globalScope;
    var parts = String(path).split(".");
    var cur = globalScope;
    for (var i = 0; i < parts.length; i++) {
      if (cur == null) return undefined;
      cur = cur[parts[i]];
    }
    return cur;
  }

  function inspectData(path) {
    var val = resolvePath(path);
    if (val === undefined) return { path: path, type: "undefined", entries: [] };
    if (val === null || typeof val !== "object") {
      return { path: path, type: typeof val, value: val, entries: [] };
    }
    var keys = Object.keys(val).slice(0, 200);
    var entries = keys.map(function (k) {
      var v = val[k];
      var t = inferValueType(v);
      return {
        key: k,
        type: t,
        expandable: v !== null && typeof v === "object",
        preview: typeof v === "object" && v !== null ? (Array.isArray(v) ? "[Array(" + v.length + ")]" : "{Object}") : String(v),
      };
    });
    return { path: path, type: Array.isArray(val) ? "array" : "object", entries: entries };
  }

  function serializeTree(val, depth, seen) {
    depth = depth || 0;
    if (val === null || val === undefined || typeof val === "boolean" || typeof val === "number" || typeof val === "string") {
      return val === undefined ? null : val;
    }
    if (typeof val !== "object") return String(val);
    if (depth >= 4) return Array.isArray(val) ? "[Array(" + val.length + ")]" : "{Object}";
    seen = seen || [];
    if (seen.indexOf(val) !== -1) return "<Circular>";
    seen.push(val);
    try {
      if (Array.isArray(val)) {
        var arr = [];
        for (var i = 0; i < val.length && i < 150; i++) {
          if (typeof val[i] !== "function") arr.push(serializeTree(val[i], depth + 1, seen));
        }
        return arr;
      }
      var obj = {};
      var keys = Object.keys(val);
      var cnt = 0;
      for (var k = 0; k < keys.length; k++) {
        var key = keys[k];
        if (key.indexOf("__OKM_") === 0 || typeof val[key] === "function") continue;
        obj[key] = serializeTree(val[key], depth + 1, seen);
        cnt++;
        if (cnt >= 150) break;
      }
      return obj;
    } finally {
      seen.pop();
    }
  }

  function getSnapshot() {
    var snap = {};
    var fBox = getScopeContainer("f");
    if (fBox) snap.f = serializeTree(fBox, 0, []);
    var sfBox = getScopeContainer("sf");
    if (sfBox) snap.sf = serializeTree(sfBox, 0, []);
    var tfBox = getScopeContainer("tf");
    if (tfBox) snap.tf = serializeTree(tfBox, 0, []);
    var lsBox = getScopeContainer("localStorage");
    if (lsBox && typeof lsBox.length === "number" && typeof lsBox.key === "function") {
      var lsObj = {};
      for (var i = 0; i < lsBox.length && i < 150; i++) {
        var k = String(lsBox.key(i));
        lsObj[k] = lsBox.getItem(k);
      }
      snap.localStorage = lsObj;
    }
    return snap;
  }

  function applySnapshotPatch(path, value) {
    var s = String(path || "");
    var dot = s.indexOf(".");
    if (dot <= 0) throw new Error("invalid patch path: " + s);
    var scope = s.slice(0, dot);
    var rest = s.slice(dot + 1);
    if (scope === "localStorage") return setScopeKey("localStorage", rest, value);
    var parts = rest.split(".");
    var leaf = parts.pop();
    var cur = getScopeContainer(scope);
    for (var i = 0; i < parts.length; i++) {
      if (!cur || typeof cur !== "object") throw new Error("invalid patch path: " + s);
      cur = cur[parts[i]];
    }
    if (!cur || typeof cur !== "object") throw new Error("invalid patch target: " + s);
    cur[leaf] = parseInputValue(value);
    if (scope === "sf" && globalScope.TYRANO && globalScope.TYRANO.kag && typeof globalScope.TYRANO.kag.saveSystemVariable === "function") {
      try { globalScope.TYRANO.kag.saveSystemVariable(); } catch (_) {}
    }
    return { ok: true, path: s, value: cur[leaf] };
  }

  function setDataPath(path, value, valueType) {
    var parts = String(path).split(".");
    var key = parts.pop();
    var parent = resolvePath(parts.join("."));
    if (!parent || typeof parent !== "object") throw new Error("invalid path: " + path);
    parent[key] = parseInputValue(value, valueType);
    return { ok: true, path: path, value: parent[key] };
  }

  function applyLocks() {
    for (var i = 0; i < locks.length; i++) {
      var rule = locks[i];
      if (!rule.enabled) continue;
      if (rule.targetKind !== "storeKey") continue;
      var tp = rule.targetPath || {};
      var box = getScopeContainer(tp.scope || "f");
      var key = tp.key;
      if (!box || !key) continue;
      var cur = box[key];
      var targetNum = Number(rule.value);
      if (typeof cur === "number" && !isNaN(targetNum)) {
        if (rule.mode === "min") {
          if (cur < targetNum) box[key] = targetNum;
        } else if (rule.mode === "max") {
          if (cur > targetNum) box[key] = targetNum;
        } else {
          box[key] = targetNum;
        }
      } else if (rule.mode === "exact") {
        box[key] = rule.value;
      }
    }
  }

  function handleRpc(method, params) {
    params = params || {};
    if (method === "session.ping") {
      return { uptimeMs: Date.now() - startedAt, inBattle: false };
    }
    if (method === "tyrano.status") return getStatus();
    if (method === "store.list") return listScopeEntries(params);
    if (method === "store.set") return setScopeKey(params.scope || "f", params.key, params.value, params.valueType);
    if (method === "store.delete") return deleteScopeKey(params.scope || "f", params.key);
    if (method === "adv.scenarios") return listScenarios(params.query);
    if (method === "adv.control") return runAdvControl(params);
    if (method === "script.eval") {
      var code = String(params.code || "");
      var res = (0, eval)(code);
      return { ok: true, result: serializePreview(res), resultType: inferValueType(res) };
    }
    if (method === "data.snapshot") return getSnapshot();
    if (method === "data.applyPatch") return applySnapshotPatch(params.path, params.value);
    if (method === "data.inspect") return inspectData(params.path || "TYRANO.kag.stat");
    if (method === "data.set") return setDataPath(params.path, params.value, params.valueType);
    if (method === "lock.list") return locks;
    if (method === "lock.set") {
      var rule = params.rule;
      if (!rule || !rule.id) throw new Error("missing rule.id");
      var idx = -1;
      for (var i = 0; i < locks.length; i++) {
        if (locks[i].id === rule.id) { idx = i; break; }
      }
      if (idx >= 0) locks[idx] = rule;
      else locks.push(rule);
      applyLocks();
      return rule;
    }
    if (method === "lock.remove") {
      locks = locks.filter(function (l) { return l.id !== params.id; });
      return { removed: true };
    }
    if (method === "translation.configure") {
      if (params.enabled !== undefined) transState.enabled = Boolean(params.enabled);
      if (params.captureUntranslated !== undefined) transState.captureUntranslated = Boolean(params.captureUntranslated);
      if (params.maxCaptured !== undefined) transState.maxCaptured = Math.max(100, Number(params.maxCaptured) || 2000);
      if (transState.enabled) installTranslationHooks();
      syncTransFontStyle(transState.enabled);
      return {
        enabled: transState.enabled,
        captureUntranslated: transState.captureUntranslated,
        dictSize: Object.keys(transState.dict).length,
        hitCount: transState.hitCount,
        missCount: transState.missCount,
        capturedCount: transState.captured.length,
        hooksInstalled: transState.hooksInstalled,
      };
    }
    if (method === "translation.setEntries") {
      if (params.replace) {
        transState.dict = Object.create(null);
        transState.numTemplates = Object.create(null);
        transState.outputs = Object.create(null);
      }
      var incoming = params.entries || {};
      var tKeys = Object.keys(incoming);
      var tAdded = 0;
      for (var ti = 0; ti < tKeys.length; ti++) {
        var tk = tKeys[ti];
        var tv = incoming[tk];
        if (typeof tk === "string" && typeof tv === "string" && tv !== "") {
          transState.dict[tk] = tv;
          registerNumTemplate(tk, tv);
          transState.outputs[tv] = true;
          tAdded++;
        }
      }
      if (tAdded > 0 && transState.enabled) {
        refreshTyranoDom(incoming);
      }
      return { ok: true, added: tAdded, dictSize: Object.keys(transState.dict).length };
    }
    if (method === "translation.pollCaptured") {
      var lim = Math.max(1, Math.min(500, Number(params.limit || 100)));
      var batch = transState.captured.splice(0, lim);
      for (var ci = 0; ci < batch.length; ci++) {
        delete transState.capturedSet[batch[ci].original];
      }
      return {
        items: batch,
        remaining: transState.captured.length,
        hitCount: transState.hitCount,
        missCount: transState.missCount,
        dictSize: Object.keys(transState.dict).length,
      };
    }
    if (method === "translation.extractRuntime") {
      var extItems = [];
      var extSeen = Object.create(null);
      function pushTyrano(s, ctx) {
        if (typeof s !== "string") return;
        var tr = s.replace(/^\s+|\s+$/g, "");
        if (!tr || /^\d+$/.test(tr)) return;
        if (!extSeen[s]) {
          extSeen[s] = true;
          extItems.push({ original: s, context: ctx });
        }
      }
      var rootT = getTyranoRoot();
      if (rootT && rootT.kag && rootT.kag.cache_scenario) {
        var cs = rootT.kag.cache_scenario;
        var scKeys = Object.keys(cs);
        for (var sci = 0; sci < scKeys.length; sci++) {
          var scName = scKeys[sci];
          var arrS = cs[scName] && cs[scName].array_s;
          if (!Array.isArray(arrS)) continue;
          for (var ai = 0; ai < arrS.length; ai++) {
            var tag = arrS[ai];
            if (!tag) continue;
            var pm = tag.pm || {};
            if (tag.name === "text" && typeof pm.val === "string") pushTyrano(pm.val, scName);
            else if ((tag.name === "glink" || tag.name === "button" || tag.name === "ptext") && typeof pm.text === "string") pushTyrano(pm.text, scName + " " + tag.name);
            else if (tag.name === "chara_ptext" && typeof pm.name === "string") pushTyrano(pm.name, scName + " speaker");
            else if (tag.name === "chara_new" && typeof pm.jname === "string") pushTyrano(pm.jname, scName + " chara");
          }
        }
      }
      try {
        var tReq = typeof require === "function" ? require : null;
        if (tReq) {
          var fsMod = tReq("fs");
          var pathMod = tReq("path");
          var baseDir = typeof process !== "undefined" && typeof process.cwd === "function" ? process.cwd() : "";
          var scanKsDir = function (dir) {
            if (!dir || !fsMod.existsSync(dir)) return;
            var list = fsMod.readdirSync(dir);
            for (var li = 0; li < list.length && extItems.length < 15000; li++) {
              var fp = pathMod.join(dir, list[li]);
              var st = fsMod.statSync(fp);
              if (st.isDirectory()) scanKsDir(fp);
              else if (/\.ks$/i.test(list[li])) {
                var rawKs = fsMod.readFileSync(fp, "utf8");
                var linesKs = rawKs.split(/\r?\n/);
                for (var lki = 0; lki < linesKs.length; lki++) {
                  var lt = linesKs[lki].replace(/^\s+|\s+$/g, "");
                  if (!lt || lt.charAt(0) === ";" || lt.charAt(0) === "*" || lt.charAt(0) === "@") continue;
                  var tm = lt.match(/\btext="([^"]+)"/);
                  if (tm) pushTyrano(tm[1], list[li]);
                  if (lt.charAt(0) !== "[" && /[\u3040-\u30FF\u4E00-\u9FFF]/.test(lt)) pushTyrano(lt, list[li]);
                }
              }
            }
          };
          if (baseDir) {
            scanKsDir(pathMod.join(baseDir, "data", "scenario"));
            scanKsDir(pathMod.join(baseDir, "resources", "app", "data", "scenario"));
          }
        }
      } catch (_) {}
      for (var ci2 = 0; ci2 < transState.captured.length; ci2++) {
        if (transState.captured[ci2] && transState.captured[ci2].original) {
          pushTyrano(transState.captured[ci2].original, transState.captured[ci2].context || "captured");
        }
      }
      return { items: extItems };
    }
    throw new Error("Method not found: " + method);
  }

  function createWebSocketTransport(cfg, onMessage, onOpen) {
    if (!cfg.wsUrl || typeof WebSocket === "undefined") return null;
    var ws = new WebSocket(cfg.wsUrl);
    var authed = false;
    ws.addEventListener("open", function () {
      ws.send(JSON.stringify({
        jsonrpc: "2.0",
        id: 0,
        method: "auth.hello",
        params: { token: cfg.authNonce || "" },
      }));
    });
    ws.addEventListener("message", function (ev) {
      try {
        var msg = JSON.parse(String(ev.data));
        if (!authed && msg.id === 0 && msg.result && msg.result.authenticated) {
          authed = true;
          onOpen("ws");
          return;
        }
        onMessage(msg);
      } catch (_) {}
    });
    return {
      send: function (obj) {
        if (ws.readyState === 1) ws.send(JSON.stringify(obj));
      },
    };
  }

  function createPipeTransport(cfg, onMessage, onOpen, onErrorFallback) {
    if (!cfg.pipeName || typeof require !== "function") return null;
    try {
      var net = require("net");
      var sock = net.createConnection(cfg.pipeName);
      var connected = false;
      var rxBuf = bufAlloc(0);
      sock.on("connect", function () {
        connected = true;
        onOpen("pipe");
      });
      sock.on("error", function () {
        if (!connected && typeof onErrorFallback === "function") {
          onErrorFallback();
        }
      });
      sock.on("data", function (chunk) {
        rxBuf = Buffer.concat([rxBuf, chunk]);
        while (rxBuf.length >= 4) {
          var len = rxBuf.readUInt32LE(0);
          if (rxBuf.length < 4 + len) break;
          var body = rxBuf.slice(4, 4 + len).toString("utf8");
          rxBuf = rxBuf.slice(4 + len);
          try { onMessage(JSON.parse(body)); } catch (_) {}
        }
      });
      return {
        send: function (obj) {
          var jsonBuf = bufFromUtf8(JSON.stringify(obj));
          var hdr = bufAlloc(4);
          hdr.writeUInt32LE(jsonBuf.length, 0);
          sock.write(Buffer.concat([hdr, jsonBuf]));
        },
      };
    } catch (_) {
      return null;
    }
  }

  function startTyranoAgent(cfg) {
    cfg = cfg || globalScope.__OKM_BOOT_CONFIG__ || {};
    if (cfg.jpLocale) applyJpBrowserLocale();

    var transport = null;
    var readySent = false;

    function sendReadyNow() {
      if (!transport || readySent) return;
      readySent = true;
      var flavor = detectFlavor();
      var title = (typeof document !== "undefined" && document.title) || "Tyrano / WebShell";
      transport.send({
        jsonrpc: "2.0",
        method: "session.ready",
        params: {
          engineId: "tyrano-webshell",
          engineVersion: flavor,
          gameTitle: title,
          capabilities: [
            "tyrano.panel",
            "store.kv",
            "adv.control",
            "scripts.custom",
            "data.inspector",
            "locks",
            "translation.runtime",
          ],
        },
      });
    }

    function sendReady() {
      if (readySent) return;
      var attempts = 0;
      function checkAndSend() {
        if (readySent) return;
        attempts += 1;
        var hasTyrano = Boolean(getTyranoRoot());
        var docReady = typeof document === "undefined" || document.readyState === "complete";
        if (hasTyrano || (docReady && attempts >= 10) || attempts >= 10) {
          sendReadyNow();
          return;
        }
        if (typeof setTimeout === "function") setTimeout(checkAndSend, 150);
        else sendReadyNow();
      }
      checkAndSend();
    }

    function onMessage(msg) {
      if (!msg || !msg.method) return;
      var reqId = msg.id !== undefined ? msg.id : null;
      try {
        var result = handleRpc(msg.method, msg.params || {});
        if (reqId !== null) {
          transport.send({ jsonrpc: "2.0", id: reqId, result: result });
        }
      } catch (err) {
        if (reqId !== null) {
          transport.send({
            jsonrpc: "2.0",
            id: reqId,
            error: { code: -32000, message: err && err.message ? err.message : String(err) },
          });
        }
      }
    }

    function fallbackWs() {
      transport = createWebSocketTransport(cfg, onMessage, sendReady);
    }

    transport = createPipeTransport(cfg, onMessage, sendReady, fallbackWs) || createWebSocketTransport(cfg, onMessage, sendReady);
    if (typeof setInterval === "function") {
      setInterval(applyLocks, 100);
    }
  }

  globalScope.__OKM_START_TYRANO__ = startTyranoAgent;
  globalScope.__OKM_TYRANO_TEST__ = {
    handleRpc: handleRpc,
    applyLocks: applyLocks,
    detectFlavor: detectFlavor,
  };
  if (typeof module !== "undefined" && module.exports) {
    module.exports = {
      startTyranoAgent: startTyranoAgent,
      handleRpc: handleRpc,
      applyLocks: applyLocks,
      detectFlavor: detectFlavor,
    };
  }
})(typeof window !== "undefined" ? window : globalThis);
