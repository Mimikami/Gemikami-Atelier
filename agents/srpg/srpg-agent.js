/* Gemikami Atelier - SRPG Studio ES3/ES5 Agent (Clean-Room GPL-3.0) */
/* Strict ES3 & Windows jscript.dll COM IDispatch compatibility (no let/const/arrow/globalThis). */
(function (globalScope) {
  if (globalScope.__OKM_SRPG_INSTALLED__) {
    return;
  }
  globalScope.__OKM_SRPG_INSTALLED__ = true;

  var startedAt = new Date().getTime();
  var locks = [];
  var transState = {
    enabled: false,
    captureUntranslated: false,
    maxCaptured: 2000,
    dict: {},
    outputs: {},
    captured: [],
    capturedSet: {},
    hitCount: 0,
    missCount: 0,
    hooksInstalled: false,
    inHook: false
  };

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
    transState.missCount++;
    if (transState.captureUntranslated && transState.captured.length < transState.maxCaptured && !transState.capturedSet[raw]) {
      transState.capturedSet[raw] = true;
      transState.captured.push({ original: raw, context: ctx || "srpg" });
    }
    return raw;
  }

  function installTranslationHooks() {
    if (transState.hooksInstalled) return;
    transState.hooksInstalled = true;
    if (typeof globalScope.MessageAnalyzer !== "undefined" && globalScope.MessageAnalyzer && globalScope.MessageAnalyzer.setMessageAnalyzerText) {
      var origMsg = globalScope.MessageAnalyzer.setMessageAnalyzerText;
      globalScope.MessageAnalyzer.setMessageAnalyzerText = function (text) {
        if (transState.enabled && !transState.inHook && typeof text === "string") {
          transState.inHook = true;
          try { arguments[0] = translateStr(text, "srpg.message"); } finally { transState.inHook = false; }
        }
        return origMsg.apply(this, arguments);
      };
    }
    if (typeof globalScope.TextRenderer !== "undefined" && globalScope.TextRenderer) {
      if (globalScope.TextRenderer.drawText) {
        var origDraw = globalScope.TextRenderer.drawText;
        globalScope.TextRenderer.drawText = function (x, y, text) {
          if (transState.enabled && !transState.inHook && typeof text === "string") {
            transState.inHook = true;
            try { arguments[2] = translateStr(text, "srpg.drawText"); } finally { transState.inHook = false; }
          }
          return origDraw.apply(this, arguments);
        };
      }
      if (globalScope.TextRenderer.drawKeywordText) {
        var origKw = globalScope.TextRenderer.drawKeywordText;
        globalScope.TextRenderer.drawKeywordText = function (x, y, text) {
          if (transState.enabled && !transState.inHook && typeof text === "string") {
            transState.inHook = true;
            try { arguments[2] = translateStr(text, "srpg.keyword"); } finally { transState.inHook = false; }
          }
          return origKw.apply(this, arguments);
        };
      }
    }
  }

  function canCall(obj, prop) {
    if (!obj) return false;
    var t = typeof obj[prop];
    return t === "function" || t === "unknown";
  }

  function jsonEscape(str) {
    var s = String(str);
    var out = '"';
    for (var i = 0; i < s.length; i++) {
      var ch = s.charAt(i);
      if (ch === '"') out += '\\"';
      else if (ch === '\\') out += '\\\\';
      else if (ch === '\n') out += '\\n';
      else if (ch === '\r') out += '\\r';
      else if (ch === '\t') out += '\\t';
      else out += ch;
    }
    return out + '"';
  }

  function isArrayObj(v) {
    return Object.prototype.toString.call(v) === "[object Array]";
  }

  function jsonStringify(val, depth) {
    if (typeof JSON !== "undefined" && typeof JSON.stringify === "function") {
      return JSON.stringify(val);
    }
    depth = depth || 0;
    if (depth > 8) return "null";
    if (val === null || val === undefined) return "null";
    var t = typeof val;
    if (t === "number") return isFinite(val) ? String(val) : "null";
    if (t === "boolean") return val ? "true" : "false";
    if (t === "string") return jsonEscape(val);
    if (isArrayObj(val)) {
      var arrParts = [];
      for (var i = 0; i < val.length; i++) {
        arrParts.push(jsonStringify(val[i], depth + 1));
      }
      return "[" + arrParts.join(",") + "]";
    }
    if (t === "object") {
      var objParts = [];
      for (var k in val) {
        if (Object.prototype.hasOwnProperty.call(val, k) && val[k] !== undefined && typeof val[k] !== "function") {
          objParts.push(jsonEscape(k) + ":" + jsonStringify(val[k], depth + 1));
        }
      }
      return "{" + objParts.join(",") + "}";
    }
    return "null";
  }

  function jsonParse(text) {
    if (!text) return {};
    if (typeof JSON !== "undefined" && typeof JSON.parse === "function") {
      return JSON.parse(text);
    }
    return eval("(" + text + ")");
  }

  function getRoot() {
    return typeof globalScope.root !== "undefined" ? globalScope.root : null;
  }

  function getBaseScene() {
    var r = getRoot();
    if (!r || !canCall(r, "getBaseScene")) return -1;
    try { return Number(r.getBaseScene()); } catch (e) { return -1; }
  }

  function getMetaSession() {
    var r = getRoot();
    if (!canCall(r, "getMetaSession")) return null;
    try { return r.getMetaSession(); } catch (e) { return null; }
  }

  function getCurrentSession() {
    var r = getRoot();
    if (!canCall(r, "getCurrentSession")) return null;
    try { return r.getCurrentSession(); } catch (e) { return null; }
  }

  function isSessionActive() {
    var r = getRoot();
    if (!r) return false;
    var scene = getBaseScene();
    var titleScene = (typeof globalScope.SceneType !== "undefined" && typeof globalScope.SceneType.TITLE === "number")
      ? globalScope.SceneType.TITLE : 0;
    var overScene = (typeof globalScope.SceneType !== "undefined" && typeof globalScope.SceneType.GAMEOVER === "number")
      ? globalScope.SceneType.GAMEOVER : 6;
    if (scene < 0 || scene === titleScene || scene === overScene) return false;
    if (!getMetaSession()) return false;
    if (!getCurrentSession()) return false;
    return true;
  }

  function isBattleScene() {
    var scene = getBaseScene();
    var st = typeof globalScope.SceneType !== "undefined" ? globalScope.SceneType : { FREE: 1, BATTLESETUP: 2, BATTLERESULT: 3 };
    return scene === st.FREE || scene === st.BATTLESETUP || scene === st.BATTLERESULT;
  }

  function getUnitList(group) {
    if (!isSessionActive()) return null;
    try {
      if (group === "ally") {
        if (!isBattleScene()) return null;
        if (typeof globalScope.AllyList !== "undefined" && canCall(globalScope.AllyList, "getAliveList")) {
          return globalScope.AllyList.getAliveList();
        }
        return null;
      }
      if (group === "enemy") {
        if (!isBattleScene()) return null;
        if (typeof globalScope.EnemyList !== "undefined" && canCall(globalScope.EnemyList, "getAliveList")) {
          return globalScope.EnemyList.getAliveList();
        }
        return null;
      }
      if (typeof globalScope.PlayerList !== "undefined") {
        if (canCall(globalScope.PlayerList, "getMainList")) {
          var mainLst = globalScope.PlayerList.getMainList();
          if (mainLst && canCall(mainLst, "getCount")) return mainLst;
        }
        if (isBattleScene() && canCall(globalScope.PlayerList, "getSortieDefaultList")) {
          var lst = globalScope.PlayerList.getSortieDefaultList();
          if (lst && canCall(lst, "getCount")) return lst;
        }
        if (canCall(globalScope.PlayerList, "getAliveList")) {
          return globalScope.PlayerList.getAliveList();
        }
      }
      var ms = getMetaSession();
      if (ms && canCall(ms, "getTotalPlayerList") && group === "player") {
        return ms.getTotalPlayerList();
      }
    } catch (e) {}
    return null;
  }

  var STAT_KEYS = ["hp", "pow", "mag", "ski", "spd", "lck", "def", "mdf", "mov", "wlv", "bld"];

  function getParamTypeIndex(statName) {
    if (typeof globalScope.ParamType !== "undefined") {
      var upper = String(statName).toUpperCase();
      if (typeof globalScope.ParamType[upper] === "number") {
        return globalScope.ParamType[upper];
      }
    }
    var map = { hp: 0, pow: 1, mag: 2, ski: 3, spd: 4, lck: 5, def: 6, mdf: 7, mov: 8, wlv: 9, bld: 10 };
    return typeof map[statName] === "number" ? map[statName] : -1;
  }

  function findUnitById(unitId) {
    var groups = ["player", "ally", "enemy"];
    for (var g = 0; g < groups.length; g++) {
      var list = getUnitList(groups[g]);
      if (!list || !canCall(list, "getCount")) continue;
      var cnt = list.getCount();
      for (var i = 0; i < cnt; i++) {
        var u = list.getData(i);
        if (u && canCall(u, "getId") && u.getId() === unitId) {
          return u;
        }
      }
    }
    return null;
  }

  function serializeUnit(u) {
    var stats = {};
    for (var i = 0; i < STAT_KEYS.length; i++) {
      var sk = STAT_KEYS[i];
      var idx = getParamTypeIndex(sk);
      if (idx >= 0 && canCall(u, "getParamValue")) {
        stats[sk] = Number(u.getParamValue(idx));
      } else {
        stats[sk] = 0;
      }
    }
    var maxHp = stats.hp || 0;
    var curHp = canCall(u, "getHp") ? Number(u.getHp()) : maxHp;
    var clsName = "";
    if (canCall(u, "getClass")) {
      var cls = u.getClass();
      if (cls && canCall(cls, "getName")) clsName = String(cls.getName());
    }
    return {
      id: canCall(u, "getId") ? u.getId() : 0,
      name: canCall(u, "getName") ? String(u.getName()) : "",
      className: clsName,
      lv: canCall(u, "getLv") ? Number(u.getLv()) : 1,
      exp: canCall(u, "getExp") ? Number(u.getExp()) : 0,
      hp: curHp,
      maxHp: maxHp,
      isWait: canCall(u, "isWait") ? Boolean(u.isWait()) : false,
      aliveState: canCall(u, "getAliveState") ? Number(u.getAliveState()) : 0,
      stats: stats
    };
  }

  function applyLocks() {
    if (!isSessionActive()) return;
    var ms = getMetaSession();
    for (var i = 0; i < locks.length; i++) {
      var rule = locks[i];
      if (!rule || !rule.enabled) continue;
      var tp = rule.targetPath || {};
      var mode = rule.mode || "exact";
      var val = Number(rule.value);
      if (isNaN(val)) continue;

      if (rule.targetKind === "currency" && ms && canCall(ms, "getGold") && canCall(ms, "setGold")) {
        var g = Number(ms.getGold());
        if (mode === "min") { if (g < val) ms.setGold(val); }
        else if (mode === "max") { if (g > val) ms.setGold(val); }
        else { ms.setGold(val); }
      } else if (rule.targetKind === "srpgUnitStat") {
        var u = findUnitById(Number(tp.unitId));
        if (!u) continue;
        var stat = String(tp.stat || "curHp");
        if (stat === "curHp" && canCall(u, "getHp") && canCall(u, "setHp")) {
          var chp = Number(u.getHp());
          if (mode === "min") { if (chp < val) u.setHp(val); }
          else if (mode === "max") { if (chp > val) u.setHp(val); }
          else { u.setHp(val); }
        } else {
          var idx = getParamTypeIndex(stat);
          if (idx >= 0 && canCall(u, "getParamValue") && canCall(u, "setParamValue")) {
            var cur = Number(u.getParamValue(idx));
            if (mode === "min") { if (cur < val) u.setParamValue(idx, val); }
            else if (mode === "max") { if (cur > val) u.setParamValue(idx, val); }
            else { u.setParamValue(idx, val); }
          }
        }
      } else if (rule.targetKind === "variable" && ms && canCall(ms, "getVariableTable")) {
        var tbl = ms.getVariableTable(Number(tp.tableIndex || 0));
        var vIdx = Number(tp.index || 0);
        if (tbl && canCall(tbl, "getVariable") && canCall(tbl, "setVariable")) {
          var cv = Number(tbl.getVariable(vIdx));
          if (mode === "min") { if (cv < val) tbl.setVariable(vIdx, val); }
          else if (mode === "max") { if (cv > val) tbl.setVariable(vIdx, val); }
          else { tbl.setVariable(vIdx, val); }
        }
      } else if (rule.targetKind === "switch" && ms && canCall(ms, "getGlobalSwitchTable")) {
        var swTbl = ms.getGlobalSwitchTable();
        if (swTbl && canCall(swTbl, "setSwitch")) {
          swTbl.setSwitch(Number(tp.index || 0), Boolean(rule.value));
        }
      }
    }
  }

  function getReadyInfo() {
    var ms = getMetaSession();
    var title = "SRPG Studio";
    if (ms && canCall(ms, "getGameTitle")) {
      try { title = String(ms.getGameTitle()); } catch (e) {}
    }
    return jsonStringify({
      engineId: "srpg-studio",
      engineVersion: "SRPG Studio",
      gameTitle: title,
      capabilities: [
        "srpg.panel",
        "currency",
        "actors.list",
        "inventory.items",
        "switches",
        "variables",
        "scripts.custom",
        "locks",
        "translation.runtime"
      ]
    });
  }

  function dispatchRpc(method, paramsJson) {
    try {
      var params = jsonParse(paramsJson);
      var r = getRoot();
      var ms = getMetaSession();
      var active = isSessionActive();
      var res = null;

      if (method === "session.ping") {
        res = { uptimeMs: new Date().getTime() - startedAt, inBattle: active && isBattleScene() };
      } else if (method === "srpg.status") {
        if (!active) {
          res = {
            title: (ms && canCall(ms, "getGameTitle")) ? String(ms.getGameTitle()) : "SRPG Studio",
            gold: 0,
            bonus: 0,
            mapName: "Title Screen (Load a save to inspect)",
            inGame: false,
            activeLockCount: locks.length,
            uptimeMs: new Date().getTime() - startedAt
          };
        } else {
          var gold = (ms && canCall(ms, "getGold")) ? Number(ms.getGold()) : 0;
          var bonus = (ms && canCall(ms, "getBonus")) ? Number(ms.getBonus()) : 0;
          var mapName = "";
          var cs = getCurrentSession();
          if (cs && canCall(cs, "getCurrentMapInfo") && cs.getCurrentMapInfo()) {
            var mi = cs.getCurrentMapInfo();
            if (canCall(mi, "getName")) mapName = String(mi.getName());
          }
          res = {
            title: (ms && canCall(ms, "getGameTitle")) ? String(ms.getGameTitle()) : "SRPG Studio",
            gold: gold,
            bonus: bonus,
            mapName: mapName,
            inGame: true,
            activeLockCount: locks.length,
            uptimeMs: new Date().getTime() - startedAt
          };
        }
      } else if (method === "currency.get") {
        res = { value: (active && ms && canCall(ms, "getGold")) ? Number(ms.getGold()) : 0 };
      } else if (method === "currency.set") {
        if (!active || !ms || !canCall(ms, "setGold")) throw new Error("Please load a save or enter game first");
        ms.setGold(Number(params.value || 0));
        res = { value: Number(ms.getGold()) };
      } else if (method === "srpg.bonus.set") {
        if (!active || !ms || !canCall(ms, "setBonus")) throw new Error("Please load a save or enter game first");
        ms.setBonus(Number(params.value || 0));
        res = { bonus: Number(ms.getBonus()) };
      } else if (method === "srpg.units.list") {
        if (!active) {
          res = { group: params.group || "player", units: [], inGame: false };
        } else {
          var list = getUnitList(params.group || "player");
          var units = [];
          if (list && canCall(list, "getCount")) {
            var cnt = list.getCount();
            for (var i = 0; i < cnt; i++) {
              var u = list.getData(i);
              if (u) units.push(serializeUnit(u));
            }
          }
          res = { group: params.group || "player", units: units, inGame: true };
        }
      } else if (method === "srpg.units.patch") {
        if (!active) throw new Error("Please load a save or enter game first");
        var unit = findUnitById(Number(params.unitId));
        if (!unit) throw new Error("Unit not found: " + params.unitId);
        if (params.lv !== undefined && canCall(unit, "setLv")) unit.setLv(Number(params.lv));
        if (params.exp !== undefined && canCall(unit, "setExp")) unit.setExp(Number(params.exp));
        if (params.hp !== undefined && canCall(unit, "setHp")) unit.setHp(Number(params.hp));
        if (params.wait !== undefined && canCall(unit, "setWait")) unit.setWait(Boolean(params.wait));
        if (params.aliveState !== undefined && canCall(unit, "setAliveState")) {
          unit.setAliveState(Number(params.aliveState));
        }
        if (params.fullHeal && canCall(unit, "setHp")) {
          var mhpIdx = getParamTypeIndex("hp");
          var mhp = (mhpIdx >= 0 && canCall(unit, "getParamValue")) ? Number(unit.getParamValue(mhpIdx)) : 999;
          unit.setHp(mhp);
        }
        for (var si = 0; si < STAT_KEYS.length; si++) {
          var sk = STAT_KEYS[si];
          if (params[sk] !== undefined && canCall(unit, "setParamValue")) {
            var pidx = getParamTypeIndex(sk);
            if (pidx >= 0) unit.setParamValue(pidx, Number(params[sk]));
          }
        }
        res = serializeUnit(unit);
      } else if (method === "srpg.items.list") {
        var scope = params.scope || "stock";
        var q = String(params.query || "").toLowerCase();
        var items = [];
        if (!active && scope === "stock") {
          res = { scope: scope, total: 0, entries: [], inGame: false };
        } else {
          if (scope === "stock" && typeof globalScope.StockItemControl !== "undefined" && canCall(globalScope.StockItemControl, "getStockItemArray")) {
            var arr = globalScope.StockItemControl.getStockItemArray();
            for (var i = 0; i < arr.length; i++) {
              var it = arr[i];
              if (!it) continue;
              var nm = canCall(it, "getName") ? String(it.getName()) : "";
              if (q && nm.toLowerCase().indexOf(q) === -1) continue;
              items.push({
                index: i,
                id: canCall(it, "getId") ? it.getId() : i,
                name: nm,
                isWeapon: canCall(it, "isWeapon") ? Boolean(it.isWeapon()) : false,
                limit: canCall(it, "getLimit") ? Number(it.getLimit()) : 0,
                limitMax: canCall(it, "getLimitMax") ? Number(it.getLimitMax()) : 0
              });
            }
          } else if (active && r && canCall(r, "getBaseData")) {
            var bd = r.getBaseData();
            var listObj = scope === "weapons"
              ? (bd && canCall(bd, "getWeaponList") ? bd.getWeaponList() : null)
              : (bd && canCall(bd, "getItemList") ? bd.getItemList() : null);
            if (listObj && canCall(listObj, "getCount")) {
              var total = listObj.getCount();
              for (var j = 0; j < total && items.length < 300; j++) {
                var entry = listObj.getData(j);
                if (!entry) continue;
                var ename = canCall(entry, "getName") ? String(entry.getName()) : "";
                if (!ename || (q && ename.toLowerCase().indexOf(q) === -1)) continue;
                items.push({
                  id: canCall(entry, "getId") ? entry.getId() : j,
                  name: ename,
                  isWeapon: scope === "weapons",
                  limit: canCall(entry, "getLimit") ? Number(entry.getLimit()) : 0
                });
              }
            }
          }
          res = { scope: scope, total: items.length, entries: items };
        }
      } else if (method === "srpg.items.give") {
        if (!active || !r || !canCall(r, "getBaseData") || !canCall(r, "duplicateItem") || typeof globalScope.StockItemControl === "undefined") {
          throw new Error("Please load a save or enter game first");
        }
        var bd2 = r.getBaseData();
        var isWeapon = Boolean(params.isWeapon);
        var srcList = isWeapon ? bd2.getWeaponList() : bd2.getItemList();
        var itemData = srcList.getDataFromId(Number(params.id));
        if (!itemData) throw new Error("Item ID not found: " + params.id);
        var count = Math.max(1, Math.min(99, Number(params.count || 1)));
        for (var c = 0; c < count; c++) {
          var copy = r.duplicateItem(itemData);
          globalScope.StockItemControl.pushStockItem(copy);
        }
        res = { ok: true, id: Number(params.id), count: count };
      } else if (method === "srpg.items.restoreDurability") {
        if (!active) throw new Error("Please load a save or enter game first");
        if (typeof globalScope.StockItemControl !== "undefined") {
          var stockArr = globalScope.StockItemControl.getStockItemArray();
          var idx = Number(params.index);
          var targetItem = stockArr[idx];
          if (targetItem && canCall(targetItem, "setLimit") && canCall(targetItem, "getLimitMax")) {
            targetItem.setLimit(targetItem.getLimitMax());
          }
        }
        res = { ok: true };
      } else if (method === "srpg.switches.list") {
        if (!active) {
          res = { scope: params.scope || "global", total: 0, entries: [], inGame: false };
        } else {
          var swScope = params.scope || "global";
          var swTbl = null;
          if (swScope === "local") {
            var cs2 = getCurrentSession();
            if (cs2 && canCall(cs2, "getCurrentMapInfo") && cs2.getCurrentMapInfo()) {
              swTbl = cs2.getCurrentMapInfo().getLocalSwitchTable();
            }
          } else if (ms && canCall(ms, "getGlobalSwitchTable")) {
            swTbl = ms.getGlobalSwitchTable();
          }
          var swEntries = [];
          if (swTbl && canCall(swTbl, "getSwitchCount")) {
            var swCount = swTbl.getSwitchCount();
            var swQuery = String(params.query || "").toLowerCase();
            for (var s = 0; s < swCount && swEntries.length < 300; s++) {
              var sname = canCall(swTbl, "getSwitchName") ? String(swTbl.getSwitchName(s)) : ("Switch " + s);
              if (swQuery && sname.toLowerCase().indexOf(swQuery) === -1 && String(s).indexOf(swQuery) === -1) continue;
              swEntries.push({ index: s, name: sname, value: Boolean(swTbl.isSwitchOn(s)) });
            }
          }
          res = { scope: swScope, total: swEntries.length, entries: swEntries };
        }
      } else if (method === "srpg.switches.set") {
        if (!active) throw new Error("Please load a save or enter game first");
        var swScope2 = params.scope || "global";
        var swTbl2 = (swScope2 === "local" && getCurrentSession())
          ? getCurrentSession().getCurrentMapInfo().getLocalSwitchTable()
          : (ms ? ms.getGlobalSwitchTable() : null);
        if (!swTbl2) throw new Error("Switch table unavailable");
        swTbl2.setSwitch(Number(params.index), Boolean(params.value));
        res = { ok: true, index: Number(params.index), value: Boolean(params.value) };
      } else if (method === "srpg.variables.list") {
        if (!active) {
          res = { tableIndex: Number(params.tableIndex || 0), total: 0, entries: [], inGame: false };
        } else {
          var tblIdx = Number(params.tableIndex || 0);
          var vTbl = ms && canCall(ms, "getVariableTable") ? ms.getVariableTable(tblIdx) : null;
          var vEntries = [];
          if (vTbl && canCall(vTbl, "getVariableCount")) {
            var vc = vTbl.getVariableCount();
            var vq = String(params.query || "").toLowerCase();
            for (var vi = 0; vi < vc && vEntries.length < 300; vi++) {
              var vname = canCall(vTbl, "getVariableName") ? String(vTbl.getVariableName(vi)) : ("Var " + vi);
              if (vq && vname.toLowerCase().indexOf(vq) === -1 && String(vi).indexOf(vq) === -1) continue;
              vEntries.push({ index: vi, name: vname, value: Number(vTbl.getVariable(vi)) });
            }
          }
          res = { tableIndex: tblIdx, total: vEntries.length, entries: vEntries };
        }
      } else if (method === "srpg.variables.set") {
        if (!active) throw new Error("Please load a save or enter game first");
        var tblIdx2 = Number(params.tableIndex || 0);
        var vTbl2 = ms && canCall(ms, "getVariableTable") ? ms.getVariableTable(tblIdx2) : null;
        if (!vTbl2) throw new Error("Variable table unavailable");
        vTbl2.setVariable(Number(params.index), Number(params.value));
        res = { ok: true, tableIndex: tblIdx2, index: Number(params.index), value: Number(params.value) };
      } else if (method === "script.eval") {
        var evalVal = eval(String(params.code || ""));
        res = { ok: true, result: evalVal === undefined ? "undefined" : jsonStringify(evalVal), resultType: typeof evalVal };
      } else if (method === "lock.list") {
        res = locks;
      } else if (method === "lock.set") {
        var rule = params.rule;
        if (!rule || !rule.id) throw new Error("missing rule.id");
        var replaced = false;
        for (var li = 0; li < locks.length; li++) {
          if (locks[li].id === rule.id) { locks[li] = rule; replaced = true; break; }
        }
        if (!replaced) locks.push(rule);
        applyLocks();
        res = rule;
      } else if (method === "lock.remove") {
        var nextLocks = [];
        for (var ri = 0; ri < locks.length; ri++) {
          if (locks[ri].id !== params.id) nextLocks.push(locks[ri]);
        }
        locks = nextLocks;
        res = { removed: true };
      } else if (method === "translation.configure") {
        if (params.enabled !== undefined) transState.enabled = Boolean(params.enabled);
        if (params.captureUntranslated !== undefined) transState.captureUntranslated = Boolean(params.captureUntranslated);
        if (params.maxCaptured !== undefined) transState.maxCaptured = Math.max(100, Number(params.maxCaptured) || 2000);
        if (transState.enabled) installTranslationHooks();
        var dCount = 0;
        for (var dk in transState.dict) { if (Object.prototype.hasOwnProperty.call(transState.dict, dk)) dCount++; }
        res = {
          enabled: transState.enabled,
          captureUntranslated: transState.captureUntranslated,
          dictSize: dCount,
          hitCount: transState.hitCount,
          missCount: transState.missCount,
          capturedCount: transState.captured.length,
          hooksInstalled: transState.hooksInstalled
        };
      } else if (method === "translation.setEntries") {
        if (params.replace) {
          transState.dict = {};
          transState.outputs = {};
        }
        var incoming = params.entries || {};
        var tAdded = 0;
        for (var tk in incoming) {
          if (!Object.prototype.hasOwnProperty.call(incoming, tk)) continue;
          var tv = incoming[tk];
          if (typeof tk === "string" && typeof tv === "string" && tv !== "") {
            transState.dict[tk] = tv;
            transState.outputs[tv] = true;
            tAdded++;
          }
        }
        var dSize = 0;
        for (var dk2 in transState.dict) { if (Object.prototype.hasOwnProperty.call(transState.dict, dk2)) dSize++; }
        res = { ok: true, added: tAdded, dictSize: dSize };
      } else if (method === "translation.pollCaptured") {
        var lim = Math.max(1, Math.min(500, Number(params.limit || 100)));
        var batch = transState.captured.splice(0, lim);
        for (var ci = 0; ci < batch.length; ci++) {
          delete transState.capturedSet[batch[ci].original];
        }
        var dSize2 = 0;
        for (var dk3 in transState.dict) { if (Object.prototype.hasOwnProperty.call(transState.dict, dk3)) dSize2++; }
        res = {
          items: batch,
          remaining: transState.captured.length,
          hitCount: transState.hitCount,
          missCount: transState.missCount,
          dictSize: dSize2
        };
      } else if (method === "translation.extractRuntime") {
        var extItems = [];
        var extSeen = {};
        function pushSrpg(s, ctx) {
          if (typeof s !== "string") return;
          var tr = s.replace(/^\s+|\s+$/g, "");
          if (!tr || /^\d+$/.test(tr)) return;
          if (!extSeen[s]) {
            extSeen[s] = true;
            extItems.push({ original: s, context: ctx });
          }
        }
        if (active && r && canCall(r, "getBaseData")) {
          var bd = r.getBaseData();
          var listNames = [
            ["Weapon", "getWeaponList"],
            ["Item", "getItemList"],
            ["Skill", "getSkillList"],
            ["Class", "getClassList"],
            ["Unit", "getPlayerList"],
            ["State", "getStateList"],
            ["Terrain", "getTerrainList"],
            ["Npc", "getNpcList"],
            ["Difficulty", "getDifficultyList"],
            ["Map", "getMapList"],
            ["Quest", "getQuestList"],
            ["RestArea", "getRestAreaList"],
            ["WeaponType", "getWeaponTypeList"],
            ["Recollection", "getRecollectionEventList"]
          ];
          for (var lni = 0; lni < listNames.length; lni++) {
            var lbl = listNames[lni][0];
            var getter = listNames[lni][1];
            if (!bd || !canCall(bd, getter)) continue;
            try {
              var dl = bd[getter]();
              if (!dl || !canCall(dl, "getCount")) continue;
              var cnt = dl.getCount();
              for (var di = 0; di < cnt; di++) {
                var obj = dl.getData(di);
                if (!obj) continue;
                if (canCall(obj, "getName")) {
                  pushSrpg(String(obj.getName()), "SRPG." + lbl + ".name");
                }
                if (canCall(obj, "getDescription")) {
                  pushSrpg(String(obj.getDescription()), "SRPG." + lbl + ".desc");
                }
              }
            } catch (e) {}
          }
        }
        try {
          if (typeof StringTable === "object" && StringTable !== null) {
            for (var stk in StringTable) {
              if (Object.prototype.hasOwnProperty.call(StringTable, stk) && typeof StringTable[stk] === "string") {
                pushSrpg(StringTable[stk], "SRPG.StringTable." + stk);
              }
            }
          }
        } catch (e) {}
        for (var ci2 = 0; ci2 < transState.captured.length; ci2++) {
          if (transState.captured[ci2] && transState.captured[ci2].original) {
            pushSrpg(transState.captured[ci2].original, transState.captured[ci2].context || "captured");
          }
        }
        res = { items: extItems };
      } else {
        return jsonStringify({ ok: false, code: -32601, message: "Method not found: " + method });
      }

      return jsonStringify({ ok: true, result: res });
    } catch (err) {
      return jsonStringify({ ok: false, code: -32000, message: err && err.message ? String(err.message) : String(err) });
    }
  }

  globalScope.__okmSrpgReadyInfo = getReadyInfo;
  globalScope.__okmSrpgDispatch = dispatchRpc;
  globalScope.__okmSrpgTickLocks = function () {
    applyLocks();
    return locks.length;
  };
})(typeof window !== "undefined" ? window : (typeof globalThis !== "undefined" ? globalThis : this));
