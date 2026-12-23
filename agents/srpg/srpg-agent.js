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
    numTemplates: {},
    outputs: {},
    captured: [],
    capturedSet: {},
    hitCount: 0,
    missCount: 0,
    hooksInstalled: false,
    hookedNames: [],
    hookScanCount: 0,
    origWindowTitle: "",
    inHook: false,
    staged: null,
    lookaheadPreset: "balanced",
    lookaheadDepth: 12,
    lookaheadBranchPeek: 2,
    preloadScene: false,
    lookaheadQueue: [],
    lookaheadDirty: false,
    preloadQueue: [],
    preloadResetPending: false,
    lastPreloadedSceneKey: "",
    lastCmdList: null,
    lastCmdIdx: -1,
    recentShown: []
  };

  function isSingleJunkChar(trimmed) {
    if (!trimmed || trimmed.length !== 1) return false;
    var cp = trimmed.charCodeAt(0);
    if (cp < 0x30 || (cp >= 0x3a && cp <= 0x40) || (cp >= 0x5b && cp <= 0x60) || (cp >= 0x7b && cp <= 0x7f)) return true;
    if ((cp >= 0x2000 && cp <= 0x206f) || (cp >= 0x2500 && cp <= 0x25ff)) return true;
    if ((cp >= 0x3000 && cp <= 0x30ff) || (cp >= 0x31f0 && cp <= 0x31ff)) return true;
    if ((cp >= 0xff00 && cp <= 0xff20) || (cp >= 0xff3b && cp <= 0xff40) || (cp >= 0xff5b && cp <= 0xff9f)) return true;
    return false;
  }

  function normalizeLines(s) {
    return String(s).replace(/\r\n/g, "\n").replace(/\r/g, "\n");
  }

  function registerNumTemplate(orig, tr, targetMap) {
    if (!/\d/.test(orig) || /^\s*\d+\s*$/.test(orig)) return;
    var oNums = orig.match(/\d+/g);
    var tNums = tr.match(/\d+/g);
    if (!oNums || !tNums || oNums.length !== tNums.length) return;
    (targetMap || transState.numTemplates)[orig.replace(/\d+/g, "\u0000N\u0000")] = tr.replace(/\d+/g, "\u0000N\u0000");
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

  function getGlobalObj(name, allowEval) {
    if (globalScope && typeof globalScope[name] !== "undefined" && globalScope[name]) {
      return globalScope[name];
    }
    if (!allowEval) return null;
    try {
      return eval("typeof " + name + " !== 'undefined' ? " + name + " : null");
    } catch (e) {
      return null;
    }
  }

  function syncWindowTitle() {
    var orig = transState.origWindowTitle;
    if (!orig) {
      var seeded = getGlobalObj("__okmOrigWindowTitle", true);
      if (typeof seeded === "string" && seeded !== "") {
        orig = normalizeLines(seeded).replace(/^\s+|\s+$/g, "");
        transState.origWindowTitle = orig;
      }
    }
    if (!orig) return "";
    if (transState.enabled) {
      return translateStr(orig, "srpg.windowTitle", false);
    }
    return orig;
  }

  function translateStr(raw, ctx, noCapture) {
    if (!transState.enabled || typeof raw !== "string") return raw;
    var norm = normalizeLines(raw);
    var trimmed = norm.replace(/^\s+|\s+$/g, "");
    if (!trimmed || /^\d+$/.test(trimmed) || transState.outputs[norm]) return raw;
    if (isSingleJunkChar(trimmed)) return raw;
    var direct = transState.dict[norm];
    if (typeof direct === "string" && direct !== "") {
      transState.hitCount++;
      if (ctx === "srpg.message") recordRecentShown(norm, direct);
      return direct;
    }
    var tplHit = tryNumTemplate(norm);
    if (tplHit !== null) {
      transState.hitCount++;
      if (ctx === "srpg.message") recordRecentShown(norm, tplHit);
      return tplHit;
    }
    if (noCapture) return raw;
    transState.missCount++;
    if (transState.captureUntranslated && transState.captured.length < transState.maxCaptured && !transState.capturedSet[norm]) {
      transState.capturedSet[norm] = true;
      transState.captured.push({ original: norm, context: ctx || "srpg" });
    }
    return raw;
  }

  function recordRecentShown(orig, translated) {
    if (typeof orig !== "string" || typeof translated !== "string") return;
    var ot = orig.replace(/^\s+|\s+$/g, "");
    var tt = translated.replace(/^\s+|\s+$/g, "");
    if (!ot || !tt || ot === tt) return;
    if (transState.recentShown.length > 0 && transState.recentShown[transState.recentShown.length - 1].original === orig) {
      transState.recentShown[transState.recentShown.length - 1].translated = translated;
      return;
    }
    transState.recentShown.push({ original: orig, translated: translated });
    if (transState.recentShown.length > 3) transState.recentShown.shift();
  }

  function isUntranslatedSrpgCandidate(raw) {
    if (typeof raw !== "string") return false;
    var norm = normalizeLines(raw);
    var trimmed = norm.replace(/^\s+|\s+$/g, "");
    if (!trimmed || /^\d+$/.test(trimmed) || isSingleJunkChar(trimmed)) return false;
    if (transState.outputs[norm]) return false;
    if (typeof transState.dict[norm] === "string" && transState.dict[norm] !== "") return false;
    if (tryNumTemplate(norm) !== null) return false;
    return true;
  }

  function applyLookaheadConfig(params, prevEnabled, prevCapture) {
    var wasLookaheadActive = Boolean(prevEnabled) && Boolean(prevCapture) && transState.lookaheadDepth > 0;
    var wasPreloadActive = Boolean(prevEnabled) && Boolean(prevCapture) && transState.preloadScene;
    if (typeof params.lookaheadPreset === "string") {
      var p = params.lookaheadPreset;
      if (p === "off" || p === "light" || p === "balanced" || p === "aggressive") {
        transState.lookaheadPreset = p;
        transState.lookaheadDepth = p === "off" ? 0 : (p === "light" ? 5 : (p === "aggressive" ? 25 : 12));
        transState.lookaheadBranchPeek = p === "balanced" ? 2 : (p === "aggressive" ? 3 : 0);
      }
    }
    if (params.lookaheadDepth !== undefined) {
      var d = Number(params.lookaheadDepth);
      transState.lookaheadDepth = (isNaN(d) || d < 0) ? 0 : (d > 50 ? 50 : d);
    }
    if (params.lookaheadBranchPeek !== undefined) {
      var bp = Number(params.lookaheadBranchPeek);
      transState.lookaheadBranchPeek = (isNaN(bp) || bp < 0) ? 0 : (bp > 10 ? 10 : bp);
    }
    var prevPreload = transState.preloadScene;
    if (params.preloadScene !== undefined) {
      transState.preloadScene = Boolean(params.preloadScene);
    }
    if (!transState.enabled || !transState.captureUntranslated || transState.lookaheadDepth <= 0) {
      if (wasLookaheadActive || transState.lookaheadQueue.length > 0) {
        transState.lookaheadQueue = [];
        transState.lookaheadDirty = true;
      }
    }
    if (!transState.enabled || !transState.captureUntranslated || !transState.preloadScene) {
      if (wasPreloadActive || transState.preloadQueue.length > 0) {
        transState.preloadQueue = [];
        transState.preloadResetPending = true;
      }
      transState.lastPreloadedSceneKey = "";
    } else if (!prevPreload && transState.preloadScene) {
      maybePreloadCurrentScene(true);
    }
  }

  function getCurrentSceneContainer() {
    if (!isSessionActive()) return null;
    var s = getCurrentSession();
    if (!s) return null;
    try {
      if (canCall(s, "getCurrentMapInfo")) {
        var mi = s.getCurrentMapInfo();
        if (mi) return mi;
      }
    } catch (e1) {}
    try {
      if (canCall(s, "getCurrentRestArea")) {
        var ra = s.getCurrentRestArea();
        if (ra) return ra;
      }
    } catch (e2) {}
    return null;
  }

  function extractSrpgCmdInfo(cmd) {
    var info = { texts: [], isBranch: false, hasDialogue: false };
    if (!cmd) return info;
    try {
      if (canCall(cmd, "getUnit")) {
        var u = cmd.getUnit();
        if (u && canCall(u, "getName")) {
          var uname = normalizeLines(String(u.getName()));
          if (uname.replace(/^\s+|\s+$/g, "")) {
            info.texts.push({ text: uname, ctx: "srpg.speaker", isLine: false });
          }
        }
      }
    } catch (eU) {}
    try {
      if (canCall(cmd, "getText")) {
        var t = normalizeLines(String(cmd.getText()));
        if (t.replace(/^\s+|\s+$/g, "")) {
          info.texts.push({ text: t, ctx: "srpg.message", isLine: true });
          info.hasDialogue = true;
        }
      }
    } catch (eT) {}
    try {
      if (canCall(cmd, "getMessage")) {
        var m = normalizeLines(String(cmd.getMessage()));
        if (m.replace(/^\s+|\s+$/g, "")) {
          info.texts.push({ text: m, ctx: "srpg.message", isLine: true });
          info.hasDialogue = true;
        }
      }
    } catch (eM) {}
    try {
      if (canCall(cmd, "getTitle")) {
        var ti = normalizeLines(String(cmd.getTitle()));
        if (ti.replace(/^\s+|\s+$/g, "")) {
          info.texts.push({ text: ti, ctx: "srpg.title", isLine: true });
          info.hasDialogue = true;
        }
      }
    } catch (eTi) {}
    try {
      if (canCall(cmd, "getChoiceCount") && canCall(cmd, "getChoiceText")) {
        var cCnt = Number(cmd.getChoiceCount()) || 0;
        if (cCnt > 0) {
          info.isBranch = true;
          for (var ci = 0; ci < cCnt && ci < 20; ci++) {
            var ct = normalizeLines(String(cmd.getChoiceText(ci)));
            if (ct.replace(/^\s+|\s+$/g, "")) {
              info.texts.push({ text: ct, ctx: "srpg.choice", isLine: false });
            }
          }
        }
      }
    } catch (eCh) {}
    try {
      if (!info.isBranch && canCall(cmd, "getEventCommandType") && typeof globalScope.EventCommandType !== "undefined" && globalScope.EventCommandType) {
        var ctype = cmd.getEventCommandType();
        if (typeof globalScope.EventCommandType.CHOICESHOW !== "undefined" && ctype === globalScope.EventCommandType.CHOICESHOW) {
          info.isBranch = true;
        }
      }
    } catch (eCt) {}
    return info;
  }

  function cmdMatchesRaw(cmd, normRaw) {
    if (!cmd) return false;
    try {
      if (canCall(cmd, "getText") && normalizeLines(String(cmd.getText())) === normRaw) return true;
    } catch (e1) {}
    try {
      if (canCall(cmd, "getMessage") && normalizeLines(String(cmd.getMessage())) === normRaw) return true;
    } catch (e2) {}
    return false;
  }

  function findSrpgCommandCursor(normRaw) {
    // Fast path: check cached command list right after last matched index
    if (transState.lastCmdList && canCall(transState.lastCmdList, "getCount")) {
      try {
        var cachedCnt = Number(transState.lastCmdList.getCount()) || 0;
        var fastStart = transState.lastCmdIdx >= 0 ? transState.lastCmdIdx : 0;
        var fastEnd = fastStart + 12 < cachedCnt ? fastStart + 12 : cachedCnt;
        for (var fi = fastStart; fi < fastEnd; fi++) {
          if (cmdMatchesRaw(transState.lastCmdList.getData(fi), normRaw)) {
            transState.lastCmdIdx = fi;
            return { cmdList: transState.lastCmdList, idx: fi };
          }
        }
      } catch (eF) {}
    }

    var container = getCurrentSceneContainer();
    var evGetters = [
      "getOpeningEventList", "getAutoEventList", "getTalkEventList",
      "getPlaceEventList", "getCommunicationEventList", "getEndingEventList"
    ];
    if (container) {
      for (var gi = 0; gi < evGetters.length; gi++) {
        var gName = evGetters[gi];
        if (!canCall(container, gName)) continue;
        try {
          var evList = container[gName]();
          if (!evList || !canCall(evList, "getCount")) continue;
          var evCnt = Number(evList.getCount()) || 0;
          for (var ei = 0; ei < evCnt; ei++) {
            var ev = evList.getData(ei);
            if (!ev || !canCall(ev, "getEventCommandList")) continue;
            var cl = ev.getEventCommandList();
            if (!cl || !canCall(cl, "getCount")) continue;
            var clCnt = Number(cl.getCount()) || 0;
            for (var ci = 0; ci < clCnt; ci++) {
              if (cmdMatchesRaw(cl.getData(ci), normRaw)) {
                transState.lastCmdList = cl;
                transState.lastCmdIdx = ci;
                return { cmdList: cl, idx: ci };
              }
            }
          }
        } catch (eEv) {}
      }
    }

    // Fallback: recollection events (gallery/recollection scene)
    var r = getRoot();
    if (r && canCall(r, "getBaseData")) {
      try {
        var bd = r.getBaseData();
        if (bd && canCall(bd, "getRecollectionEventList")) {
          var recList = bd.getRecollectionEventList();
          if (recList && canCall(recList, "getCount")) {
            var rCnt = Number(recList.getCount()) || 0;
            for (var ri = 0; ri < rCnt; ri++) {
              var rev = recList.getData(ri);
              if (!rev || !canCall(rev, "getEventCommandList")) continue;
              var rcl = rev.getEventCommandList();
              if (!rcl || !canCall(rcl, "getCount")) continue;
              var rclCnt = Number(rcl.getCount()) || 0;
              for (var rci = 0; rci < rclCnt; rci++) {
                if (cmdMatchesRaw(rcl.getData(rci), normRaw)) {
                  transState.lastCmdList = rcl;
                  transState.lastCmdIdx = rci;
                  return { cmdList: rcl, idx: rci };
                }
              }
            }
          }
        }
      } catch (eRec) {}
    }
    return null;
  }

  function captureSrpgLookahead(rawMessage) {
    try {
      if (!transState.enabled || !transState.captureUntranslated || transState.lookaheadDepth <= 0) return;
      if (typeof rawMessage !== "string") return;
      var normRaw = normalizeLines(rawMessage);
      if (!normRaw.replace(/^\s+|\s+$/g, "")) return;
      var cursor = findSrpgCommandCursor(normRaw);
      if (!cursor || !cursor.cmdList) return;
      var cl = cursor.cmdList;
      var total = Number(cl.getCount()) || 0;
      var out = [];
      var seen = {};
      var linesCollected = 0;
      var maxLines = transState.lookaheadDepth;
      var branchPeek = transState.lookaheadBranchPeek;
      var inBranchPeek = false;
      var peekRemaining = 0;

      function pushLa(text, ctx, dist) {
        if (!isUntranslatedSrpgCandidate(text) || seen[text]) return;
        seen[text] = true;
        out.push({ original: text, context: ctx, distance: dist });
      }

      for (var i = cursor.idx + 1; i < total && linesCollected < maxLines; i++) {
        var cmd = cl.getData(i);
        if (!cmd) continue;
        var info = extractSrpgCmdInfo(cmd);
        if (info.isBranch) {
          var chDist = linesCollected + 1;
          for (var ti = 0; ti < info.texts.length; ti++) {
            pushLa(info.texts[ti].text, info.texts[ti].ctx, chDist);
          }
          linesCollected++;
          if (branchPeek <= 0) {
            break;
          }
          if (!inBranchPeek) {
            inBranchPeek = true;
            peekRemaining = branchPeek;
          }
          continue;
        }
        var cmdLineAdded = false;
        for (var k = 0; k < info.texts.length; k++) {
          var item = info.texts[k];
          if (item.isLine && !cmdLineAdded) {
            linesCollected++;
            cmdLineAdded = true;
            if (inBranchPeek) peekRemaining--;
          }
          pushLa(item.text, item.ctx, linesCollected > 0 ? linesCollected : 1);
        }
        if (inBranchPeek && peekRemaining <= 0) {
          break;
        }
      }
      transState.lookaheadQueue = out;
      transState.lookaheadDirty = true;
    } catch (e) {}
  }

  function maybePreloadCurrentScene(force) {
    try {
      if (!transState.enabled || !transState.captureUntranslated || !transState.preloadScene) return;
      var container = getCurrentSceneContainer();
      if (!container) return;
      var sceneId = getBaseScene();
      var cid = canCall(container, "getId") ? String(container.getId()) : "";
      var cname = canCall(container, "getName") ? normalizeLines(String(container.getName())) : "";
      var sceneKey = String(sceneId) + ":" + cid + ":" + cname;
      var prevKey = transState.lastPreloadedSceneKey;
      if (!force && sceneKey === prevKey) return;
      transState.lastPreloadedSceneKey = sceneKey;
      transState.lastCmdList = null;
      transState.lastCmdIdx = -1;
      if (!force && prevKey && prevKey !== sceneKey) {
        transState.recentShown = [];
      }

      var items = [];
      var seen = {};
      var MAX_PRELOAD = 300;
      function pushPre(raw, ctx) {
        if (items.length >= MAX_PRELOAD || typeof raw !== "string") return;
        var norm = normalizeLines(raw);
        if (!isUntranslatedSrpgCandidate(norm) || seen[norm]) return;
        seen[norm] = true;
        items.push({ original: norm, context: ctx });
      }

      if (cname) pushPre(cname, "srpg.scene.name");
      if (canCall(container, "getDescription")) {
        try { pushPre(String(container.getDescription()), "srpg.scene.desc"); } catch (eD) {}
      }

      var evGetters = [
        "getOpeningEventList", "getAutoEventList", "getTalkEventList",
        "getPlaceEventList", "getCommunicationEventList", "getEndingEventList"
      ];
      for (var gi = 0; gi < evGetters.length && items.length < MAX_PRELOAD; gi++) {
        var gName = evGetters[gi];
        if (!canCall(container, gName)) continue;
        try {
          var evList = container[gName]();
          if (!evList || !canCall(evList, "getCount")) continue;
          var evCnt = Number(evList.getCount()) || 0;
          for (var ei = 0; ei < evCnt && items.length < MAX_PRELOAD; ei++) {
            var ev = evList.getData(ei);
            if (!ev) continue;
            if (canCall(ev, "getName")) pushPre(String(ev.getName()), "srpg.event.name");
            if (canCall(ev, "getDescription")) pushPre(String(ev.getDescription()), "srpg.event.desc");
            if (canCall(ev, "getEventCommandList")) {
              var cl = ev.getEventCommandList();
              if (cl && canCall(cl, "getCount")) {
                var clCnt = Number(cl.getCount()) || 0;
                for (var ci = 0; ci < clCnt && items.length < MAX_PRELOAD; ci++) {
                  var info = extractSrpgCmdInfo(cl.getData(ci));
                  for (var ti = 0; ti < info.texts.length && items.length < MAX_PRELOAD; ti++) {
                    pushPre(info.texts[ti].text, info.texts[ti].ctx);
                  }
                }
              }
            }
          }
        } catch (eSub) {}
      }

      var unitGetters = ["getEnemyList", "getAllyList"];
      for (var ui = 0; ui < unitGetters.length && items.length < MAX_PRELOAD; ui++) {
        var ug = unitGetters[ui];
        if (!canCall(container, ug)) continue;
        try {
          var uList = container[ug]();
          if (!uList || !canCall(uList, "getCount")) continue;
          var uCnt = Number(uList.getCount()) || 0;
          for (var uj = 0; uj < uCnt && items.length < MAX_PRELOAD; uj++) {
            var uo = uList.getData(uj);
            if (!uo) continue;
            if (canCall(uo, "getName")) pushPre(String(uo.getName()), "srpg.unit.name");
            if (canCall(uo, "getDescription")) pushPre(String(uo.getDescription()), "srpg.unit.desc");
          }
        } catch (eU) {}
      }

      transState.preloadQueue = items;
      transState.preloadResetPending = true;
    } catch (e) {}
  }

  function wrapObjMethod(obj, methodName, argIdx, ctxName, noCapture, label) {
    if (!obj || typeof obj[methodName] !== "function" || obj[methodName].__okmWrapped) return false;
    var orig = obj[methodName];
    var wrapped = function () {
      var args = [];
      for (var i = 0; i < arguments.length; i++) args.push(arguments[i]);
      if (transState.enabled && !transState.inHook && args.length > argIdx && typeof args[argIdx] === "string") {
        transState.inHook = true;
        try { args[argIdx] = translateStr(args[argIdx], ctxName, noCapture); } finally { transState.inHook = false; }
      }
      return orig.apply(this, args);
    };
    wrapped.__okmWrapped = true;
    obj[methodName] = wrapped;
    transState.hookedNames.push(label);
    return true;
  }

  function installTranslationHooks() {
    var allowEval = !transState.hooksInstalled;
    var ma = getGlobalObj("MessageAnalyzer", allowEval);
    if (ma && typeof ma.setMessageAnalyzerText === "function" && !ma.setMessageAnalyzerText.__okmWrapped) {
      var origMsg = ma.setMessageAnalyzerText;
      var wrappedMsg = function () {
        var args = [];
        for (var i = 0; i < arguments.length; i++) args.push(arguments[i]);
        var rawBefore = args.length > 0 && typeof args[0] === "string" ? args[0] : null;
        if (transState.enabled && !transState.inHook && rawBefore !== null) {
          transState.inHook = true;
          try { args[0] = translateStr(args[0], "srpg.message", false); } finally { transState.inHook = false; }
          captureSrpgLookahead(rawBefore);
        }
        return origMsg.apply(this, args);
      };
      wrappedMsg.__okmWrapped = true;
      ma.setMessageAnalyzerText = wrappedMsg;
      transState.hookedNames.push("MessageAnalyzer.setMessageAnalyzerText");
    }

    var trObj = getGlobalObj("TextRenderer", allowEval);
    if (trObj) {
      wrapObjMethod(trObj, "drawText", 2, "srpg.drawText", false, "TextRenderer.drawText");
      wrapObjMethod(trObj, "drawKeywordText", 2, "srpg.keyword", false, "TextRenderer.drawKeywordText");
      wrapObjMethod(trObj, "drawRangeText", 2, "srpg.rangeText", false, "TextRenderer.drawRangeText");
      wrapObjMethod(trObj, "drawRangeAlphaText", 2, "srpg.rangeText", false, "TextRenderer.drawRangeAlphaText");
      wrapObjMethod(trObj, "drawAlphaText", 2, "srpg.drawText", false, "TextRenderer.drawAlphaText");
      wrapObjMethod(trObj, "drawCharText", 2, "srpg.drawText", false, "TextRenderer.drawCharText");
      wrapObjMethod(trObj, "drawTitleText", 2, "srpg.title", false, "TextRenderer.drawTitleText");
      wrapObjMethod(trObj, "drawFixedTitleText", 2, "srpg.title", false, "TextRenderer.drawFixedTitleText");
      wrapObjMethod(trObj, "drawSignText", 2, "srpg.sign", false, "TextRenderer.drawSignText");
      wrapObjMethod(trObj, "drawScreenTopText", 0, "srpg.screenTop", false, "TextRenderer.drawScreenTopText");
      wrapObjMethod(trObj, "drawScreenTopTextCenter", 0, "srpg.screenTop", false, "TextRenderer.drawScreenTopTextCenter");
      wrapObjMethod(trObj, "drawScreenBottomText", 0, "srpg.screenBottom", false, "TextRenderer.drawScreenBottomText");
      wrapObjMethod(trObj, "getTextWidth", 0, "srpg.measure", true, "TextRenderer.getTextWidth");
      wrapObjMethod(trObj, "getTextHeight", 0, "srpg.measure", true, "TextRenderer.getTextHeight");
    }

    transState.hooksInstalled = transState.hookedNames.length > 0;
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
        var prevEnabled = transState.enabled;
        var prevCapture = transState.captureUntranslated;
        if (params.enabled !== undefined) transState.enabled = Boolean(params.enabled);
        if (params.captureUntranslated !== undefined) transState.captureUntranslated = Boolean(params.captureUntranslated);
        if (params.maxCaptured !== undefined) transState.maxCaptured = Math.max(100, Number(params.maxCaptured) || 2000);
        applyLookaheadConfig(params, prevEnabled, prevCapture);
        if (transState.enabled) {
          installTranslationHooks();
          maybePreloadCurrentScene(false);
        }
        syncWindowTitle();
        var dCount = 0;
        for (var dk in transState.dict) { if (Object.prototype.hasOwnProperty.call(transState.dict, dk)) dCount++; }
        res = {
          enabled: transState.enabled,
          captureUntranslated: transState.captureUntranslated,
          lookaheadPreset: transState.lookaheadPreset,
          lookaheadDepth: transState.lookaheadDepth,
          lookaheadBranchPeek: transState.lookaheadBranchPeek,
          preloadScene: transState.preloadScene,
          dictSize: dCount,
          hitCount: transState.hitCount,
          missCount: transState.missCount,
          capturedCount: transState.captured.length,
          hooksInstalled: transState.hooksInstalled,
          hookedTargets: transState.hookedNames
        };
      } else if (method === "translation.setEntries") {
        var txId = typeof params.txId === "string" ? params.txId : "";
        var silent = Boolean(params.silent);
        if (params.abort) {
          if (transState.staged && (!txId || !transState.staged.txId || transState.staged.txId === txId)) {
            transState.staged = null;
          }
          var dAbort = 0;
          for (var dka in transState.dict) { if (Object.prototype.hasOwnProperty.call(transState.dict, dka)) dAbort++; }
          res = { ok: true, aborted: true, dictSize: dAbort };
        } else if (params.staged || params.commit) {
          if (params.replace) {
            transState.staged = { txId: txId, dict: {}, numTemplates: {}, outputs: {} };
          } else if (!transState.staged) {
            throw new Error("translation.setEntries staged transaction not initialized");
          } else if (transState.staged.txId !== txId) {
            throw new Error("translation.setEntries staged txId mismatch");
          }
          var stIncoming = params.entries || {};
          var stAdded = 0;
          for (var sk in stIncoming) {
            if (!Object.prototype.hasOwnProperty.call(stIncoming, sk)) continue;
            var sv = stIncoming[sk];
            if (typeof sk === "string" && typeof sv === "string" && sv !== "") {
              var suk = normalizeLines(sk);
              var suv = normalizeLines(sv);
              if (isSingleJunkChar(suk.replace(/^\s+|\s+$/g, ""))) continue;
              transState.staged.dict[suk] = suv;
              registerNumTemplate(suk, suv, transState.staged.numTemplates);
              transState.staged.outputs[suv] = true;
              stAdded++;
            }
          }
          if (params.commit) {
            var nextStaged = transState.staged;
            transState.dict = nextStaged.dict;
            transState.numTemplates = nextStaged.numTemplates;
            transState.outputs = nextStaged.outputs;
            transState.staged = null;
            if (transState.enabled && !silent) {
              installTranslationHooks();
              syncWindowTitle();
            }
            var dCommit = 0;
            for (var dkc in transState.dict) { if (Object.prototype.hasOwnProperty.call(transState.dict, dkc)) dCommit++; }
            res = { ok: true, added: stAdded, committed: true, dictSize: dCommit };
          } else {
            var dStaged = 0;
            for (var dks in transState.staged.dict) { if (Object.prototype.hasOwnProperty.call(transState.staged.dict, dks)) dStaged++; }
            var dCur = 0;
            for (var dka2 in transState.dict) { if (Object.prototype.hasOwnProperty.call(transState.dict, dka2)) dCur++; }
            res = { ok: true, added: stAdded, staged: true, stagedSize: dStaged, dictSize: dCur };
          }
        } else {
          if (params.replace) {
            transState.staged = null;
            transState.dict = {};
            transState.numTemplates = {};
            transState.outputs = {};
          }
          if (transState.enabled && !silent) installTranslationHooks();
          var incoming = params.entries || {};
          var tAdded = 0;
          for (var tk in incoming) {
            if (!Object.prototype.hasOwnProperty.call(incoming, tk)) continue;
            var tv = incoming[tk];
            if (typeof tk === "string" && typeof tv === "string" && tv !== "") {
              var uk = normalizeLines(tk);
              var uv = normalizeLines(tv);
              if (isSingleJunkChar(uk.replace(/^\s+|\s+$/g, ""))) continue;
              transState.dict[uk] = uv;
              registerNumTemplate(uk, uv);
              transState.outputs[uv] = true;
              tAdded++;
            }
          }
          if (tAdded > 0 && transState.enabled && !silent) {
            syncWindowTitle();
          }
          var dSize = 0;
          for (var dk2 in transState.dict) { if (Object.prototype.hasOwnProperty.call(transState.dict, dk2)) dSize++; }
          res = { ok: true, added: tAdded, dictSize: dSize };
        }
      } else if (method === "translation.pollCaptured") {
        if (transState.enabled) {
          transState.hookScanCount++;
          if (!transState.hooksInstalled || (transState.hookScanCount < 10 && transState.hookScanCount % 5 === 0)) {
            installTranslationHooks();
          }
          if (transState.captureUntranslated && transState.preloadScene) {
            maybePreloadCurrentScene(false);
          }
        }
        var lim = Math.max(1, Math.min(500, Number(params.limit || 100)));
        var batch = transState.captured.splice(0, lim);
        for (var ci = 0; ci < batch.length; ci++) {
          delete transState.capturedSet[batch[ci].original];
        }
        var laItems = [];
        var laReplace = false;
        if (transState.lookaheadDirty) {
          laItems = transState.lookaheadQueue;
          transState.lookaheadQueue = [];
          transState.lookaheadDirty = false;
          laReplace = true;
        }
        var preBatch = [];
        var preReset = false;
        if (transState.preloadResetPending) {
          preReset = true;
          transState.preloadResetPending = false;
        }
        if (transState.preloadQueue.length > 0) {
          preBatch = transState.preloadQueue.splice(0, 100);
        }
        var recentCopy = [];
        for (var rci = 0; rci < transState.recentShown.length; rci++) {
          recentCopy.push(transState.recentShown[rci]);
        }
        var dSize2 = 0;
        for (var dk3 in transState.dict) { if (Object.prototype.hasOwnProperty.call(transState.dict, dk3)) dSize2++; }
        res = {
          items: batch,
          remaining: transState.captured.length,
          hitCount: transState.hitCount,
          missCount: transState.missCount,
          dictSize: dSize2,
          lookaheadItems: laItems,
          lookaheadReplace: laReplace,
          preloadItems: preBatch,
          preloadReset: preReset,
          recentContext: recentCopy
        };
      } else if (method === "translation.extractRuntime") {
        var extItems = [];
        var extSeen = {};
        function pushSrpg(s, ctx) {
          if (typeof s !== "string" || extItems.length >= 15000) return;
          var norm = normalizeLines(s);
          var tr = norm.replace(/^\s+|\s+$/g, "");
          if (!tr || /^\d+$/.test(tr) || isSingleJunkChar(tr)) return;
          if (!extSeen[norm]) {
            extSeen[norm] = true;
            extItems.push({ original: norm, context: ctx });
          }
        }
        function extractEventCommands(ev, ctxPrefix) {
          if (!ev || !canCall(ev, "getEventCommandList") || extItems.length >= 15000) return;
          try {
            var cmdList = ev.getEventCommandList();
            if (!cmdList || !canCall(cmdList, "getCount")) return;
            var cCnt = cmdList.getCount();
            for (var ci = 0; ci < cCnt && extItems.length < 15000; ci++) {
              var cmd = cmdList.getData(ci);
              if (!cmd) continue;
              if (canCall(cmd, "getText")) pushSrpg(String(cmd.getText()), ctxPrefix + ".cmd");
              if (canCall(cmd, "getMessage")) pushSrpg(String(cmd.getMessage()), ctxPrefix + ".msg");
              if (canCall(cmd, "getTitle")) pushSrpg(String(cmd.getTitle()), ctxPrefix + ".title");
            }
          } catch (e) {}
        }
        if (r && canCall(r, "getBaseData")) {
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
            ["Recollection", "getRecollectionEventList"],
            ["Race", "getRaceList"],
            ["Fusion", "getFusionList"],
            ["Metamorphoze", "getMetamorphozeList"],
            ["Story", "getStoryList"],
            ["Bookmark", "getBookmarkList"]
          ];
          for (var lni = 0; lni < listNames.length && extItems.length < 15000; lni++) {
            var lbl = listNames[lni][0];
            var getter = listNames[lni][1];
            if (!bd || !canCall(bd, getter)) continue;
            try {
              var dl = bd[getter]();
              if (!dl || !canCall(dl, "getCount")) continue;
              var cnt = dl.getCount();
              for (var di = 0; di < cnt && extItems.length < 15000; di++) {
                var obj = dl.getData(di);
                if (!obj) continue;
                if (canCall(obj, "getName")) {
                  pushSrpg(String(obj.getName()), "SRPG." + lbl + ".name");
                }
                if (canCall(obj, "getDescription")) {
                  pushSrpg(String(obj.getDescription()), "SRPG." + lbl + ".desc");
                }
                if (canCall(obj, "getTitle")) {
                  pushSrpg(String(obj.getTitle()), "SRPG." + lbl + ".title");
                }
                if (canCall(obj, "getBody")) {
                  pushSrpg(String(obj.getBody()), "SRPG." + lbl + ".body");
                }
                if (lbl === "Recollection") {
                  extractEventCommands(obj, "SRPG.Recollection");
                }
                if (lbl === "Map" || lbl === "RestArea") {
                  var subGetters = [
                    "getOpeningEventList", "getEndingEventList", "getAutoEventList",
                    "getPlaceEventList", "getTalkEventList", "getCommunicationEventList",
                    "getEnemyList", "getAllyList"
                  ];
                  for (var sgi = 0; sgi < subGetters.length && extItems.length < 15000; sgi++) {
                    var sg = subGetters[sgi];
                    if (!canCall(obj, sg)) continue;
                    try {
                      var subList = obj[sg]();
                      if (!subList || !canCall(subList, "getCount")) continue;
                      var scnt = subList.getCount();
                      for (var si = 0; si < scnt && extItems.length < 15000; si++) {
                        var subObj = subList.getData(si);
                        if (!subObj) continue;
                        if (canCall(subObj, "getName")) pushSrpg(String(subObj.getName()), "SRPG." + lbl + "." + sg);
                        if (canCall(subObj, "getDescription")) pushSrpg(String(subObj.getDescription()), "SRPG." + lbl + "." + sg);
                        extractEventCommands(subObj, "SRPG." + lbl + "." + sg);
                      }
                    } catch (eSub) {}
                  }
                }
              }
            } catch (e) {}
          }
          if (bd && canCall(bd, "getOriginalDataList")) {
            for (var odi = 0; odi < 10 && extItems.length < 15000; odi++) {
              try {
                var odList = bd.getOriginalDataList(odi);
                if (!odList || !canCall(odList, "getCount")) continue;
                var odCnt = odList.getCount();
                for (var odj = 0; odj < odCnt && extItems.length < 15000; odj++) {
                  var odObj = odList.getData(odj);
                  if (!odObj) continue;
                  if (canCall(odObj, "getName")) pushSrpg(String(odObj.getName()), "SRPG.OriginalData." + odi);
                  if (canCall(odObj, "getDescription")) pushSrpg(String(odObj.getDescription()), "SRPG.OriginalData." + odi);
                }
              } catch (eOd) {}
            }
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
  globalScope.__okmSrpgDesiredTitle = syncWindowTitle;
  globalScope.__okmSrpgTickLocks = function () {
    applyLocks();
    return locks.length;
  };
})(typeof window !== "undefined" ? window : (typeof globalThis !== "undefined" ? globalThis : this));
