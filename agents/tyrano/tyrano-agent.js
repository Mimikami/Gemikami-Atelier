(function (globalScope) {
  "use strict";

  if (globalScope.__OKM_TYRANO_INSTALLED__) {
    return;
  }
  globalScope.__OKM_TYRANO_INSTALLED__ = true;

  var MAX_SAFE_FRAME_BYTES = 12 * 1024 * 1024;
  var SNAPSHOT_MAX_STRING = 512;

  function utf8ByteLen(str) {
    if (typeof Buffer !== "undefined" && typeof Buffer.byteLength === "function") {
      return Buffer.byteLength(str, "utf8");
    }
    if (typeof TextEncoder !== "undefined") {
      return new TextEncoder().encode(str).length;
    }
    try {
      return unescape(encodeURIComponent(str)).length;
    } catch (_) {
      return str.length * 3;
    }
  }

  function encodeSafeFrame(obj) {
    var jsonStr = JSON.stringify(obj);
    if (typeof jsonStr !== "string") jsonStr = "null";
    var byteLen = utf8ByteLen(jsonStr);
    if (byteLen > MAX_SAFE_FRAME_BYTES) {
      if (obj && typeof obj.id !== "undefined") {
        jsonStr = JSON.stringify({
          jsonrpc: "2.0",
          id: obj.id,
          error: {
            code: -32010,
            message: "RPC response too large (" + byteLen + " bytes > " + MAX_SAFE_FRAME_BYTES + " bytes)",
          },
        });
        byteLen = utf8ByteLen(jsonStr);
      } else {
        return null;
      }
    }
    return { jsonStr: jsonStr, byteLen: byteLen };
  }

  function isSnapshotPlaceholder(val) {
    if (typeof val !== "string") return false;
    if (
      val === "[MaxDepth]" ||
      val === "[Circular]" ||
      val === "<Circular>" ||
      val === "[Truncated:SizeLimit]" ||
      val === "[Unreadable]"
    ) {
      return true;
    }
    if (/^\[(?:\.\.\. \+\d+ (?:items|keys)|(?:Binary|Buffer|DOM|Object|[A-Za-z0-9_]+Array)\b.*)\]$/.test(val)) {
      return true;
    }
    return /\.\.\. \[Truncated \d+ chars\]$/.test(val);
  }

  function summarizeSpecialObject(val) {
    try {
      if (typeof Buffer !== "undefined" && typeof Buffer.isBuffer === "function" && Buffer.isBuffer(val)) {
        return "[Buffer(" + val.length + ")]";
      }
      if (typeof ArrayBuffer !== "undefined") {
        if (val instanceof ArrayBuffer) {
          return "[ArrayBuffer(" + val.byteLength + ")]";
        }
        if (typeof ArrayBuffer.isView === "function" && ArrayBuffer.isView(val)) {
          var viewName = (val.constructor && val.constructor.name) || "TypedArray";
          var viewLen = typeof val.length === "number" ? val.length : (val.byteLength || 0);
          return "[" + viewName + "(" + viewLen + ")]";
        }
      }
      if (val && typeof val.nodeType === "number" && typeof val.nodeName === "string") {
        return "[DOM:" + val.nodeName + "]";
      }
    } catch (_) {}
    return null;
  }

  var startedAt = Date.now();
  var locks = [];
  var transState = {
    enabled: false,
    captureUntranslated: false,
    maxCaptured: 2000,
    dict: Object.create(null),
    numTemplates: Object.create(null),
    outputs: Object.create(null),
    staged: null,
    captured: [],
    capturedSet: Object.create(null),
    origWindowTitle: "",
    hitCount: 0,
    missCount: 0,
    hooksInstalled: false,
    inHook: false,
    pendingDomRefreshTimer: null,
    pendingDomRefreshRetries: 0,
    lookaheadPreset: "balanced",
    lookaheadDepth: 12,
    lookaheadBranchPeek: 2,
    preloadScene: false,
    lookaheadQueue: [],
    lookaheadDirty: false,
    preloadQueue: [],
    preloadResetPending: false,
    lastPreloadedScenarioKey: "",
    recentShown: [],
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

  function translateStr(raw, ctx) {
    if (!transState.enabled || typeof raw !== "string") return raw;
    var trimmed = raw.replace(/^\s+|\s+$/g, "");
    if (!trimmed || /^\d+$/.test(trimmed) || transState.outputs[raw]) return raw;
    if (isSingleJunkChar(trimmed)) return raw;
    var direct = transState.dict[raw];
    if (typeof direct === "string" && direct !== "") {
      transState.hitCount++;
      if (ctx === "tyrano.text") recordRecentShown(raw, direct);
      return direct;
    }
    var tplHit = tryNumTemplate(raw);
    if (tplHit !== null) {
      transState.hitCount++;
      if (ctx === "tyrano.text") recordRecentShown(raw, tplHit);
      return tplHit;
    }
    transState.missCount++;
    if (transState.captureUntranslated && transState.captured.length < transState.maxCaptured && !transState.capturedSet[raw]) {
      transState.capturedSet[raw] = true;
      transState.captured.push({ original: raw, context: ctx || "tyrano" });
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

  function isUntranslatedTyranoCandidate(raw) {
    if (typeof raw !== "string") return false;
    var trimmed = raw.replace(/^\s+|\s+$/g, "");
    if (!trimmed || trimmed.charAt(0) === "&" || /^\d+$/.test(trimmed) || isSingleJunkChar(trimmed)) return false;
    if (transState.outputs[raw]) return false;
    if (typeof transState.dict[raw] === "string" && transState.dict[raw] !== "") return false;
    if (tryNumTemplate(raw) !== null) return false;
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
      transState.lookaheadDepth = Math.max(0, Math.min(50, Number(params.lookaheadDepth) || 0));
    }
    if (params.lookaheadBranchPeek !== undefined) {
      transState.lookaheadBranchPeek = Math.max(0, Math.min(10, Number(params.lookaheadBranchPeek) || 0));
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
      transState.lastPreloadedScenarioKey = "";
    } else if (!prevPreload && transState.preloadScene) {
      maybePreloadCurrentScenario(getTyranoRoot(), true);
    }
  }

  function copyVisitedMap(src) {
    var out = Object.create(null);
    if (!src) return out;
    var ks = Object.keys(src);
    for (var i = 0; i < ks.length; i++) out[ks[i]] = true;
    return out;
  }

  function resolveTyranoScenario(tyrano, storage, currentArr, currentScName) {
    var st = typeof storage === "string" ? storage.replace(/^\s+|\s+$/g, "") : "";
    if (!st || st === currentScName) {
      return { name: currentScName || "__cur__", arr: currentArr, mapLabel: null };
    }
    if (st.charAt(0) === "&") return null;
    var cs = tyrano && tyrano.kag && tyrano.kag.cache_scenario;
    if (!cs) return null;
    var cands = [st, "./data/scenario/" + st, "data/scenario/" + st];
    var slashIdx = st.lastIndexOf("/");
    if (slashIdx >= 0) cands.push(st.slice(slashIdx + 1));
    for (var i = 0; i < cands.length; i++) {
      var entry = cs[cands[i]];
      if (entry && Array.isArray(entry.array_s)) {
        return { name: cands[i], arr: entry.array_s, mapLabel: entry.map_label || null };
      }
    }
    var allKeys = Object.keys(cs);
    for (var k = 0; k < allKeys.length; k++) {
      if (allKeys[k].slice(-st.length) === st && cs[allKeys[k]] && Array.isArray(cs[allKeys[k]].array_s)) {
        return { name: allKeys[k], arr: cs[allKeys[k]].array_s, mapLabel: cs[allKeys[k]].map_label || null };
      }
    }
    return null;
  }

  function findTyranoLabelIndex(arr, mapLabel, target, tyrano, scName) {
    if (!target || typeof target !== "string") return 0;
    var lbl = target.replace(/^\s+|\s+$/g, "");
    if (!lbl) return 0;
    if (lbl.charAt(0) === "&") return -1;
    if (lbl.charAt(0) === "*") lbl = lbl.slice(1);
    if (mapLabel && mapLabel[lbl] && typeof mapLabel[lbl].index === "number") {
      return mapLabel[lbl].index;
    }
    var cs = tyrano && tyrano.kag && tyrano.kag.cache_scenario;
    if (!mapLabel && cs && scName && cs[scName] && cs[scName].map_label && cs[scName].map_label[lbl] && typeof cs[scName].map_label[lbl].index === "number") {
      return cs[scName].map_label[lbl].index;
    }
    for (var i = 0; i < arr.length; i++) {
      var t = arr[i];
      if (!t || t.name !== "label") continue;
      var pm = t.pm || {};
      var ln = typeof pm.label_name === "string" ? pm.label_name : (typeof pm.name === "string" ? pm.name : "");
      if (ln.charAt(0) === "*") ln = ln.slice(1);
      if (ln === lbl) return i;
    }
    return -1;
  }

  function tyranoRangeHasContent(arr, fromIdx, toIdx) {
    var inBlk = false;
    for (var i = fromIdx; i < toIdx && i < arr.length; i++) {
      var t = arr[i];
      if (!t) continue;
      var tn = t.name;
      if (tn === "iscript" || tn === "html") { inBlk = true; continue; }
      if (tn === "endscript" || tn === "endhtml") { inBlk = false; continue; }
      if (inBlk) continue;
      if (tn === "text" || tn === "glink" || tn === "link" || tn === "ptext" || tn === "jump" || tn === "call" || tn === "return" || tn === "s") {
        return true;
      }
    }
    return false;
  }

  function walkTyranoTags(tyrano, arr, scName, startIdx, maxLines, baseDist, branchPeek, hopsLeft, visited, callStack, steps, out, outSeen, stopAtEndifDepth) {
    if (!Array.isArray(arr) || maxLines <= 0) return 0;
    function pushItem(raw, ctx, dist) {
      if (!isUntranslatedTyranoCandidate(raw) || outSeen[raw]) return;
      outSeen[raw] = true;
      out.push({ original: raw, context: ctx, distance: dist });
    }
    var linesCollected = 0;
    var inScriptBlock = false;
    var pendingChoices = [];
    var choiceBlockCounted = false;
    var activeLinkTarget = null;
    var ifNest = 0;
    var i = startIdx;
    while (i >= 0 && i < arr.length && linesCollected < maxLines) {
      if (++steps.count > 600) break;
      var vKey = scName + ":" + i;
      if (visited[vKey]) break;
      visited[vKey] = true;
      var tag = arr[i];
      if (!tag) { i++; continue; }
      var tname = tag.name;
      var pm = tag.pm || {};
      if (tname === "iscript" || tname === "html") { inScriptBlock = true; i++; continue; }
      if (tname === "endscript" || tname === "endhtml") { inScriptBlock = false; i++; continue; }
      if (inScriptBlock) { i++; continue; }

      if (stopAtEndifDepth && ifNest === 0 && (tname === "elsif" || tname === "else" || tname === "endif")) {
        break;
      }
      // Walking forward out of an already-taken [if]/[elsif] branch: skip untaken [elsif]/[else] to matching [endif].
      if (tname === "elsif" || tname === "else") {
        var skipEndif = -1;
        var skipDepth = 0;
        for (var sk = i + 1; sk < arr.length; sk++) {
          var skt = arr[sk];
          if (!skt) continue;
          if (skt.name === "if") skipDepth++;
          else if (skt.name === "endif") {
            if (skipDepth === 0) { skipEndif = sk; break; }
            skipDepth--;
          }
        }
        i = skipEndif >= 0 ? skipEndif + 1 : i + 1;
        continue;
      }
      if (tname === "if") {
        // Find matching elsif/else/endif at this nesting level
        var branches = [i + 1];
        var hasElse = false;
        var endifIdx = -1;
        var depth = 0;
        for (var si = i + 1; si < arr.length; si++) {
          var st = arr[si];
          if (!st) continue;
          if (st.name === "if") depth++;
          else if (st.name === "endif") {
            if (depth === 0) { endifIdx = si; break; }
            depth--;
          } else if (depth === 0 && (st.name === "elsif" || st.name === "else")) {
            branches.push(si + 1);
            if (st.name === "else") hasElse = true;
          }
        }
        var endBound = endifIdx >= 0 ? endifIdx : arr.length;
        if (!tyranoRangeHasContent(arr, i + 1, endBound)) {
          i = endifIdx >= 0 ? endifIdx + 1 : i + 1;
          continue;
        }
        if (branchPeek > 0 && hopsLeft > 0) {
          for (var bi = 0; bi < branches.length; bi++) {
            walkTyranoTags(
              tyrano, arr, scName, branches[bi], branchPeek, baseDist + linesCollected,
              0, hopsLeft - 1, copyVisitedMap(visited), [], steps, out, outSeen, true
            );
          }
          if (!hasElse && endifIdx >= 0) {
            walkTyranoTags(
              tyrano, arr, scName, endifIdx + 1, branchPeek, baseDist + linesCollected,
              0, hopsLeft - 1, copyVisitedMap(visited), [], steps, out, outSeen, stopAtEndifDepth
            );
          }
        }
        break;
      }
      if (tname === "endif" && ifNest > 0) {
        ifNest--;
        i++;
        continue;
      }
      if (tname === "link") {
        activeLinkTarget = { storage: pm.storage || "", target: pm.target || "" };
        if (pm.storage || pm.target) pendingChoices.push(activeLinkTarget);
        i++;
        continue;
      }
      if (tname === "endlink") {
        activeLinkTarget = null;
        i++;
        continue;
      }
      if (tname === "glink") {
        if (typeof pm.text === "string") {
          var glinkDist = baseDist + linesCollected + (choiceBlockCounted ? 0 : 1);
          pushItem(pm.text, "tyrano.glink", glinkDist);
        }
        if (pm.storage || pm.target) {
          pendingChoices.push({ storage: pm.storage || "", target: pm.target || "" });
        }
        i++;
        continue;
      }
      if (tname === "s") {
        if (pendingChoices.length > 0 && !choiceBlockCounted) {
          linesCollected++;
          choiceBlockCounted = true;
        }
        if (pendingChoices.length > 0 && branchPeek > 0 && hopsLeft > 0) {
          for (var pci = 0; pci < pendingChoices.length; pci++) {
            var ch = pendingChoices[pci];
            var resolvedCh = resolveTyranoScenario(tyrano, ch.storage, arr, scName);
            if (!resolvedCh) continue;
            var chIdx = findTyranoLabelIndex(resolvedCh.arr, resolvedCh.mapLabel, ch.target, tyrano, resolvedCh.name);
            if (chIdx >= 0) {
              walkTyranoTags(
                tyrano, resolvedCh.arr, resolvedCh.name, chIdx, branchPeek, baseDist + linesCollected,
                0, hopsLeft - 1, copyVisitedMap(visited), [], steps, out, outSeen, false
              );
            }
          }
        }
        break;
      }
      if (tname === "awakegame") {
        break;
      }
      if (tname === "jump" || tname === "call") {
        var hasCond = typeof pm.cond === "string" && pm.cond.replace(/^\s+|\s+$/g, "") !== "";
        var resolvedTarget = resolveTyranoScenario(tyrano, pm.storage, arr, scName);
        var tgtIdx = resolvedTarget
          ? findTyranoLabelIndex(resolvedTarget.arr, resolvedTarget.mapLabel, pm.target, tyrano, resolvedTarget.name)
          : -1;
        if (hasCond) {
          if (branchPeek > 0 && hopsLeft > 0) {
            if (resolvedTarget && tgtIdx >= 0) {
              walkTyranoTags(
                tyrano, resolvedTarget.arr, resolvedTarget.name, tgtIdx, branchPeek, baseDist + linesCollected,
                0, hopsLeft - 1, copyVisitedMap(visited), [], steps, out, outSeen, false
              );
            }
            walkTyranoTags(
              tyrano, arr, scName, i + 1, branchPeek, baseDist + linesCollected,
              0, hopsLeft - 1, copyVisitedMap(visited), [], steps, out, outSeen, stopAtEndifDepth
            );
          }
          break;
        }
        if (!resolvedTarget || tgtIdx < 0 || hopsLeft <= 0) {
          break;
        }
        if (tname === "call") {
          callStack.push({ arr: arr, scName: scName, index: i + 1 });
        }
        arr = resolvedTarget.arr;
        scName = resolvedTarget.name;
        i = tgtIdx;
        hopsLeft--;
        continue;
      }
      if (tname === "return") {
        if (callStack.length > 0) {
          var frame = callStack.pop();
          arr = frame.arr;
          scName = frame.scName;
          i = frame.index;
          continue;
        }
        break;
      }
      if (tname === "text" && typeof pm.val === "string") {
        var textCtx = activeLinkTarget ? "tyrano.link" : "tyrano.text";
        var trVal = pm.val.replace(/^\s+|\s+$/g, "");
        if (trVal && trVal.charAt(0) !== "&" && !/^\d+$/.test(trVal) && !isSingleJunkChar(trVal)) {
          if (activeLinkTarget) {
            pushItem(pm.val, textCtx, baseDist + linesCollected + (choiceBlockCounted ? 0 : 1));
          } else {
            linesCollected++;
            pushItem(pm.val, textCtx, baseDist + linesCollected);
          }
        }
      } else if ((tname === "ptext" || tname === "button") && typeof pm.text === "string") {
        pushItem(pm.text, "tyrano." + tname, baseDist + linesCollected + 1);
      } else if (tname === "chara_ptext" && typeof pm.name === "string") {
        pushItem(pm.name, "tyrano.speaker", baseDist + linesCollected + 1);
      }
      i++;
    }
    return linesCollected;
  }

  function findTyranoChoiceBlockStart(arr, idx) {
    var start = idx;
    var scanned = 0;
    while (start > 0 && scanned < 24) {
      var prev = arr[start - 1];
      if (!prev) break;
      var pn = prev.name;
      if (
        pn === "glink" || pn === "link" || pn === "endlink" || pn === "r" ||
        pn === "locate" || pn === "position" || pn === "wait" || pn === "font" || pn === "resetfont"
      ) {
        start--;
        scanned++;
      } else {
        break;
      }
    }
    return start;
  }

  function captureLookahead(tyrano, fromChoiceTag) {
    try {
      if (!transState.enabled || !transState.captureUntranslated || transState.lookaheadDepth <= 0) return;
      if (!tyrano || !tyrano.kag || !tyrano.kag.ftag) return;
      var ftag = tyrano.kag.ftag;
      if (!Array.isArray(ftag.array_tag) || typeof ftag.current_order_index !== "number") return;
      var scName = (tyrano.kag.stat && tyrano.kag.stat.current_scenario) || "__cur__";
      var startIdx = fromChoiceTag
        ? findTyranoChoiceBlockStart(ftag.array_tag, ftag.current_order_index)
        : ftag.current_order_index + 1;
      var out = [];
      var outSeen = Object.create(null);
      var visited = Object.create(null);
      var steps = { count: 0 };
      walkTyranoTags(
        tyrano,
        ftag.array_tag,
        scName,
        startIdx,
        transState.lookaheadDepth,
        0,
        transState.lookaheadBranchPeek,
        8,
        visited,
        [],
        steps,
        out,
        outSeen,
        false
      );
      transState.lookaheadQueue = out;
      transState.lookaheadDirty = true;
    } catch (_) {}
  }

  function maybePreloadCurrentScenario(tyrano, force) {
    try {
      if (!transState.enabled || !transState.captureUntranslated || !transState.preloadScene) return;
      if (!tyrano || !tyrano.kag) return;
      var ftag = tyrano.kag.ftag;
      var scName = (tyrano.kag.stat && tyrano.kag.stat.current_scenario) || "";
      var arr = (ftag && Array.isArray(ftag.array_tag) && ftag.array_tag.length > 0)
        ? ftag.array_tag
        : (tyrano.kag.cache_scenario && scName && tyrano.kag.cache_scenario[scName] && tyrano.kag.cache_scenario[scName].array_s) || null;
      if (!Array.isArray(arr) || arr.length === 0) return;
      var scKey = scName + "#" + arr.length;
      var prevKey = transState.lastPreloadedScenarioKey;
      if (!force && prevKey === scKey) return;
      transState.lastPreloadedScenarioKey = scKey;
      if (!force && prevKey && prevKey !== scKey) {
        transState.recentShown = [];
      }
      var items = [];
      var seen = Object.create(null);
      var MAX_PRELOAD = 300;
      var startAt = (ftag && ftag.array_tag === arr && typeof ftag.current_order_index === "number" && ftag.current_order_index > 0)
        ? ftag.current_order_index
        : 0;
      var inBlk = false;
      function pushPre(raw, ctx) {
        if (items.length >= MAX_PRELOAD || !isUntranslatedTyranoCandidate(raw) || seen[raw]) return;
        seen[raw] = true;
        items.push({ original: raw, context: ctx });
      }
      for (var i = startAt; i < arr.length && items.length < MAX_PRELOAD; i++) {
        var tag = arr[i];
        if (!tag) continue;
        if (tag.name === "iscript" || tag.name === "html") { inBlk = true; continue; }
        if (tag.name === "endscript" || tag.name === "endhtml") { inBlk = false; continue; }
        if (inBlk) continue;
        var pm = tag.pm || {};
        if (tag.name === "text" && typeof pm.val === "string") pushPre(pm.val, "tyrano.text");
        else if ((tag.name === "glink" || tag.name === "ptext" || tag.name === "button") && typeof pm.text === "string") {
          pushPre(pm.text, "tyrano." + tag.name);
        } else if (tag.name === "chara_ptext" && typeof pm.name === "string") {
          pushPre(pm.name, "tyrano.speaker");
        }
      }
      transState.preloadQueue = items;
      transState.preloadResetPending = true;
    } catch (_) {}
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
          '.message_inner, .current_span, .current_span span, .chara_name_area, .glink_button, .menu_item, .tyrano_ptext, .log_body { font-family: "Microsoft YaHei", "PingFang SC", "Noto Sans SC", "SimHei", sans-serif !important; }';
        document.head.appendChild(existing);
      }
    } catch (_) {}
  }

  function syncWindowTitle() {
    try {
      if (typeof document === "undefined") return;
      if (!transState.origWindowTitle) {
        var cur = String(document.title || "").replace(/^\s+|\s+$/g, "");
        if (cur && cur !== "Loading TyranoScript" && !transState.outputs[cur]) {
          transState.origWindowTitle = cur;
        }
      }
      if (!transState.origWindowTitle) return;
      if (transState.enabled) {
        var tr = translateStr(transState.origWindowTitle, "tyrano.windowTitle");
        if (typeof tr === "string" && tr !== "" && document.title !== tr) {
          document.title = tr;
        }
      } else if (document.title !== transState.origWindowTitle) {
        document.title = transState.origWindowTitle;
      }
    } catch (_) {}
  }

  function lookupTranslation(txt, newlyAddedMap) {
    if (!txt) return null;
    if (newlyAddedMap && typeof newlyAddedMap[txt] === "string" && newlyAddedMap[txt] !== "") {
      return newlyAddedMap[txt];
    }
    if (typeof transState.dict[txt] === "string" && transState.dict[txt] !== "") {
      return transState.dict[txt];
    }
    return tryNumTemplate(txt);
  }

  function isTag(node, tagUpper) {
    return Boolean(node && node.nodeType === 1 && String(node.tagName || "").toUpperCase() === tagUpper);
  }

  function findStyledTextChild(nodes) {
    if (!nodes) return null;
    var fallback = null;
    for (var i = 0; i < nodes.length; i++) {
      var n = nodes[i];
      if (!n || n.nodeType !== 1 || isTag(n, "BR") || isTag(n, "IMG")) continue;
      if (isTag(n, "P") && n.childNodes && n.childNodes.length > 0) {
        var nested = findStyledTextChild(n.childNodes);
        if (nested) return nested;
      }
      var t = (n.textContent || "").replace(/^\s+|\s+$/g, "");
      if (!t) continue;
      if ((n.style && n.style.cssText) || n.className) return n;
      if (!fallback) fallback = n;
    }
    return fallback;
  }

  function makeStyledSpan(doc, templateEl, text) {
    if (templateEl && typeof templateEl.cloneNode === "function") {
      var rep = templateEl.cloneNode(false);
      if (typeof rep.removeAttribute === "function") rep.removeAttribute("id");
      if (rep.style) {
        if (rep.style.visibility === "hidden") rep.style.visibility = "visible";
        if (rep.style.opacity === "0") rep.style.opacity = "1";
        if (rep.style.display === "none") rep.style.display = "";
      }
      rep.textContent = text;
      return rep;
    }
    if (doc && typeof doc.createElement === "function") {
      var sp = doc.createElement("span");
      sp.textContent = text;
      return sp;
    }
    return null;
  }

  function clearChildren(el) {
    if (typeof el.replaceChildren === "function") {
      el.replaceChildren();
      return;
    }
    while (el.firstChild && typeof el.removeChild === "function") {
      el.removeChild(el.firstChild);
    }
  }

  function replaceContainerPreservingStyle(el, tr, doc) {
    if (!el.childNodes || el.childNodes.length === 0 || !el.children || el.children.length === 0) {
      el.textContent = tr;
      return true;
    }
    var preservedImgs = [];
    for (var ci = 0; ci < el.childNodes.length; ci++) {
      var ch = el.childNodes[ci];
      if (isTag(ch, "IMG")) preservedImgs.push(ch);
    }
    var tpl = findStyledTextChild(el.childNodes);
    var lines = String(tr).split(/\r?\n/);
    var newNodes = [];
    for (var li = 0; li < lines.length; li++) {
      if (li > 0 && doc && typeof doc.createElement === "function") {
        newNodes.push(doc.createElement("br"));
      }
      var sp = makeStyledSpan(doc, tpl, lines[li]);
      if (sp) newNodes.push(sp);
    }
    if (newNodes.length === 0 || typeof el.appendChild !== "function") {
      el.textContent = tr;
      return true;
    }
    clearChildren(el);
    for (var ni = 0; ni < newNodes.length; ni++) el.appendChild(newNodes[ni]);
    for (var ii = 0; ii < preservedImgs.length; ii++) el.appendChild(preservedImgs[ii]);
    return true;
  }

  function replaceBrSegmentsPreservingStyle(el, newlyAddedMap, doc) {
    if (!el || !el.childNodes || typeof el.insertBefore !== "function" || typeof el.removeChild !== "function") {
      return false;
    }
    var segments = [];
    var cur = [];
    for (var i = 0; i < el.childNodes.length; i++) {
      var node = el.childNodes[i];
      if (isTag(node, "BR") || isTag(node, "IMG")) {
        if (cur.length > 0) {
          segments.push(cur);
          cur = [];
        }
      } else {
        cur.push(node);
      }
    }
    if (cur.length > 0) segments.push(cur);

    var changed = false;
    for (var si = 0; si < segments.length; si++) {
      var seg = segments[si];
      var segRaw = "";
      for (var sj = 0; sj < seg.length; sj++) {
        segRaw += seg[sj].textContent || "";
      }
      var segTxt = segRaw.replace(/^\s+|\s+$/g, "");
      if (!segTxt) continue;
      var tr = lookupTranslation(segTxt, newlyAddedMap);
      if (typeof tr === "string" && tr !== "" && tr !== segTxt) {
        var tpl = findStyledTextChild(seg);
        var rep = makeStyledSpan(doc, tpl, tr);
        if (rep) {
          el.insertBefore(rep, seg[0]);
          for (var sk = 0; sk < seg.length; sk++) {
            el.removeChild(seg[sk]);
          }
          transState.outputs[tr] = true;
          changed = true;
        }
      }
    }
    return changed;
  }

  function extractElementTextWithBr(el) {
    if (!el) return "";
    if (!el.childNodes || el.childNodes.length === 0) {
      return (el.textContent || "").replace(/^\s+|\s+$/g, "");
    }
    var out = "";
    for (var i = 0; i < el.childNodes.length; i++) {
      var n = el.childNodes[i];
      if (!n) continue;
      if (isTag(n, "BR")) out += "\n";
      else if (isTag(n, "IMG")) continue;
      else out += n.textContent || "";
    }
    return out.replace(/^\s+|\s+$/g, "");
  }

  function refreshTyranoDom(newlyAddedMap) {
    try {
      var tyrano = getTyranoRoot();
      if (tyrano && tyrano.kag && tyrano.kag.stat && tyrano.kag.stat.is_now_text) {
        if (transState.pendingDomRefreshRetries < 15 && typeof setTimeout === "function") {
          if (transState.pendingDomRefreshTimer) {
            clearTimeout(transState.pendingDomRefreshTimer);
          }
          transState.pendingDomRefreshRetries++;
          transState.pendingDomRefreshTimer = setTimeout(function () {
            transState.pendingDomRefreshTimer = null;
            refreshTyranoDom(null);
          }, 180);
          return;
        }
      }
      transState.pendingDomRefreshRetries = 0;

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
      var selectors = [
        ".current_span",
        ".chara_name_area",
        ".glink_button",
        ".menu_item",
        ".tyrano_ptext",
        ".log_body",
        ".save_list_item_text",
        ".message_inner"
      ];
      if (tyrano && tyrano.kag && tyrano.kag.stat && typeof tyrano.kag.stat.chara_ptext === "string") {
        var cp = tyrano.kag.stat.chara_ptext.replace(/^\s+|\s+$/g, "");
        if (cp) selectors.push("." + cp);
      }
      var sel = selectors.join(", ");
      for (var di = 0; di < docs.length; di++) {
        var doc = docs[di];
        var els = doc.querySelectorAll(sel);
        for (var ei = 0; ei < els.length; ei++) {
          var el = els[ei];
          if (!el) continue;
          var cls = String(el.className || "");
          if (cls.indexOf("message_inner") >= 0 && typeof el.querySelector === "function" && el.querySelector(".current_span")) {
            continue;
          }
          var txt = (el.textContent || "").replace(/^\s+|\s+$/g, "");
          var txtBr = extractElementTextWithBr(el);
          if (!txt && !txtBr) continue;
          var tr = lookupTranslation(txt, newlyAddedMap) || (txtBr !== txt ? lookupTranslation(txtBr, newlyAddedMap) : null);
          if (typeof tr === "string" && tr !== "" && tr !== txt && tr !== txtBr) {
            replaceContainerPreservingStyle(el, tr, doc);
            transState.outputs[tr] = true;
          } else if (el.childNodes && el.childNodes.length > 1) {
            replaceBrSegmentsPreservingStyle(el, newlyAddedMap, doc);
          }
        }
      }
    } catch (_) {}
  }

  function wrapTagStart(tagObj, propName, ctxName, allowLookahead) {
    if (!tagObj || typeof tagObj.start !== "function" || tagObj.start.__okmWrapped) return false;
    var origStart = tagObj.start;
    var wrapped = function (pm) {
      if (transState.enabled && !transState.inHook && pm && typeof pm[propName] === "string") {
        transState.inHook = true;
        try { pm[propName] = translateStr(pm[propName], ctxName); } finally { transState.inHook = false; }
      }
      if (allowLookahead && transState.enabled && transState.captureUntranslated) {
        captureLookahead(getTyranoRoot(), ctxName === "tyrano.glink");
      }
      return origStart.apply(this, arguments);
    };
    wrapped.__okmWrapped = true;
    tagObj.start = wrapped;
    return true;
  }

  function installTranslationHooks() {
    var tyrano = getTyranoRoot();
    if (!tyrano || !tyrano.kag) return;
    var hookedAny = false;
    var roots = [];
    if (tyrano.kag.tag) roots.push(tyrano.kag.tag);
    if (tyrano.kag.ftag && tyrano.kag.ftag.master_tag) roots.push(tyrano.kag.ftag.master_tag);
    for (var ri = 0; ri < roots.length; ri++) {
      var tags = roots[ri];
      if (!tags) continue;
      if (wrapTagStart(tags.text, "val", "tyrano.text", true)) hookedAny = true;
      if (wrapTagStart(tags.glink, "text", "tyrano.glink", true)) hookedAny = true;
      if (wrapTagStart(tags.chara_ptext, "name", "tyrano.speaker", true)) hookedAny = true;
      if (wrapTagStart(tags.ptext, "text", "tyrano.ptext", false)) hookedAny = true;
      if (wrapTagStart(tags.button, "text", "tyrano.button", false)) hookedAny = true;
    }
    if (hookedAny) transState.hooksInstalled = true;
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

  function serializeTree(val, depth, seen, budget) {
    depth = depth || 0;
    if (!budget) {
      budget = { nodes: 0, maxNodes: 2500, chars: 0, maxChars: 300000 };
    }
    if (val === null || val === undefined) {
      budget.chars += 4;
      return null;
    }
    if (typeof val === "boolean") {
      budget.chars += 5;
      return val;
    }
    if (typeof val === "number") {
      budget.chars += 8;
      return isFinite(val) ? val : null;
    }
    if (typeof val === "string") {
      if (val.length > SNAPSHOT_MAX_STRING) {
        var truncatedStr = val.slice(0, SNAPSHOT_MAX_STRING) + "... [Truncated " + val.length + " chars]";
        budget.chars += truncatedStr.length;
        return truncatedStr;
      }
      budget.chars += val.length;
      return val;
    }
    if (typeof val !== "object") {
      var strVal = String(val);
      if (strVal.length > SNAPSHOT_MAX_STRING) {
        strVal = strVal.slice(0, SNAPSHOT_MAX_STRING) + "... [Truncated " + strVal.length + " chars]";
      }
      budget.chars += strVal.length;
      return strVal;
    }
    var specialSummary = summarizeSpecialObject(val);
    if (specialSummary !== null) {
      budget.chars += specialSummary.length;
      return specialSummary;
    }
    if (depth >= 4) return Array.isArray(val) ? "[Array(" + val.length + ")]" : "{Object}";
    if (budget.nodes >= budget.maxNodes || budget.chars >= budget.maxChars) {
      return "[Truncated:SizeLimit]";
    }
    budget.nodes += 1;
    seen = seen || [];
    if (seen.indexOf(val) !== -1) return "<Circular>";
    seen.push(val);
    try {
      if (Array.isArray(val)) {
        var arr = [];
        for (var i = 0; i < val.length && i < 150; i++) {
          if (budget.nodes >= budget.maxNodes || budget.chars >= budget.maxChars) {
            arr.push("[... +" + (val.length - i) + " items]");
            break;
          }
          var elem;
          try {
            elem = val[i];
          } catch (_) {
            arr.push("[Unreadable]");
            continue;
          }
          if (typeof elem !== "function") arr.push(serializeTree(elem, depth + 1, seen, budget));
        }
        return arr;
      }
      var obj = {};
      var keys;
      try {
        keys = Object.keys(val);
      } catch (_) {
        return "[Unreadable]";
      }
      var cnt = 0;
      for (var k = 0; k < keys.length; k++) {
        if (budget.nodes >= budget.maxNodes || budget.chars >= budget.maxChars) {
          obj.__truncated__ = "[... +" + (keys.length - k) + " keys]";
          break;
        }
        var key = keys[k];
        if (key.indexOf("__OKM_") === 0) continue;
        var propVal;
        try {
          propVal = val[key];
        } catch (_) {
          obj[key] = "[Unreadable]";
          continue;
        }
        if (typeof propVal === "function") continue;
        budget.chars += key.length + 4;
        obj[key] = serializeTree(propVal, depth + 1, seen, budget);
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
    if (fBox) snap.f = serializeTree(fBox, 0, [], { nodes: 0, maxNodes: 2500, chars: 0, maxChars: 300000 });
    var sfBox = getScopeContainer("sf");
    if (sfBox) snap.sf = serializeTree(sfBox, 0, [], { nodes: 0, maxNodes: 2500, chars: 0, maxChars: 300000 });
    var tfBox = getScopeContainer("tf");
    if (tfBox) snap.tf = serializeTree(tfBox, 0, [], { nodes: 0, maxNodes: 2500, chars: 0, maxChars: 300000 });
    var lsBox = getScopeContainer("localStorage");
    if (lsBox && typeof lsBox.length === "number" && typeof lsBox.key === "function") {
      var lsObj = {};
      for (var i = 0; i < lsBox.length && i < 150; i++) {
        var k = String(lsBox.key(i));
        var lv = lsBox.getItem(k);
        if (typeof lv === "string" && lv.length > SNAPSHOT_MAX_STRING) {
          lv = lv.slice(0, SNAPSHOT_MAX_STRING) + "... [Truncated " + lv.length + " chars]";
        }
        lsObj[k] = lv;
      }
      snap.localStorage = lsObj;
    }
    return snap;
  }

  function applySnapshotPatch(path, value) {
    if (isSnapshotPlaceholder(value)) {
      throw new Error("cannot patch read-only truncated/summary placeholder");
    }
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
      var prevEnabled = transState.enabled;
      var prevCapture = transState.captureUntranslated;
      if (params.enabled !== undefined) transState.enabled = Boolean(params.enabled);
      if (params.captureUntranslated !== undefined) transState.captureUntranslated = Boolean(params.captureUntranslated);
      if (params.maxCaptured !== undefined) transState.maxCaptured = Math.max(100, Number(params.maxCaptured) || 2000);
      applyLookaheadConfig(params, prevEnabled, prevCapture);
      if (transState.enabled) {
        installTranslationHooks();
        maybePreloadCurrentScenario(getTyranoRoot(), false);
      }
      syncTransFontStyle(transState.enabled);
      syncWindowTitle();
      return {
        enabled: transState.enabled,
        captureUntranslated: transState.captureUntranslated,
        lookaheadPreset: transState.lookaheadPreset,
        lookaheadDepth: transState.lookaheadDepth,
        lookaheadBranchPeek: transState.lookaheadBranchPeek,
        preloadScene: transState.preloadScene,
        dictSize: Object.keys(transState.dict).length,
        hitCount: transState.hitCount,
        missCount: transState.missCount,
        capturedCount: transState.captured.length,
        hooksInstalled: transState.hooksInstalled,
      };
    }
    if (method === "translation.setEntries") {
      var txId = typeof params.txId === "string" ? params.txId : "";
      var silent = Boolean(params.silent);
      if (params.abort) {
        if (transState.staged && (!txId || !transState.staged.txId || transState.staged.txId === txId)) {
          transState.staged = null;
        }
        return { ok: true, aborted: true, dictSize: Object.keys(transState.dict).length };
      }
      var incoming = params.entries || {};
      var tKeys = Object.keys(incoming);
      if (params.staged || params.commit) {
        if (params.replace) {
          transState.staged = {
            txId: txId,
            dict: Object.create(null),
            numTemplates: Object.create(null),
            outputs: Object.create(null),
          };
        } else if (!transState.staged) {
          throw new Error("translation.setEntries staged transaction not initialized");
        } else if (transState.staged.txId !== txId) {
          throw new Error("translation.setEntries staged txId mismatch");
        }
        var stAdded = 0;
        for (var si = 0; si < tKeys.length; si++) {
          var sk = tKeys[si];
          var sv = incoming[sk];
          if (typeof sk === "string" && typeof sv === "string" && sv !== "") {
            transState.staged.dict[sk] = sv;
            registerNumTemplate(sk, sv, transState.staged.numTemplates);
            transState.staged.outputs[sv] = true;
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
            refreshTyranoDom(transState.dict);
          }
          return { ok: true, added: stAdded, committed: true, dictSize: Object.keys(transState.dict).length };
        }
        return {
          ok: true,
          added: stAdded,
          staged: true,
          stagedSize: Object.keys(transState.staged.dict).length,
          dictSize: Object.keys(transState.dict).length,
        };
      }
      if (params.replace) {
        transState.staged = null;
        transState.dict = Object.create(null);
        transState.numTemplates = Object.create(null);
        transState.outputs = Object.create(null);
      }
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
      if (tAdded > 0 && transState.enabled && !silent) {
        installTranslationHooks();
        syncWindowTitle();
        refreshTyranoDom(incoming);
      }
      return { ok: true, added: tAdded, dictSize: Object.keys(transState.dict).length };
    }
    if (method === "translation.pollCaptured") {
      if (transState.enabled) {
        installTranslationHooks();
        syncWindowTitle();
        if (transState.captureUntranslated && transState.preloadScene) {
          maybePreloadCurrentScenario(getTyranoRoot(), false);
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
      return {
        items: batch,
        remaining: transState.captured.length,
        hitCount: transState.hitCount,
        missCount: transState.missCount,
        dictSize: Object.keys(transState.dict).length,
        lookaheadItems: laItems,
        lookaheadReplace: laReplace,
        preloadItems: preBatch,
        preloadReset: preReset,
        recentContext: transState.recentShown.slice(),
      };
    }
    if (method === "translation.extractRuntime") {
      var extItems = [];
      var extSeen = Object.create(null);
      function pushTyrano(s, ctx) {
        if (typeof s !== "string") return;
        var tr = s.replace(/^\s+|\s+$/g, "");
        if (!tr || tr.charAt(0) === "&" || /^\d+$/.test(tr) || isSingleJunkChar(tr)) return;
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
          var inBlk = false;
          for (var ai = 0; ai < arrS.length; ai++) {
            var tag = arrS[ai];
            if (!tag) continue;
            if (tag.name === "iscript" || tag.name === "html") { inBlk = true; continue; }
            if (tag.name === "endscript" || tag.name === "endhtml") { inBlk = false; continue; }
            if (inBlk) continue;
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
                var inBlkKs = false;
                for (var lki = 0; lki < linesKs.length; lki++) {
                  var lt = linesKs[lki].replace(/^\s+|\s+$/g, "");
                  if (!lt) continue;
                  var ltLow = lt.toLowerCase();
                  if (inBlkKs) {
                    if (ltLow.indexOf("[endscript") === 0 || ltLow.indexOf("@endscript") === 0 || ltLow.indexOf("[endhtml") === 0 || ltLow.indexOf("@endhtml") === 0) {
                      inBlkKs = false;
                    }
                    continue;
                  }
                  if (ltLow.indexOf("[iscript") === 0 || ltLow.indexOf("@iscript") === 0 || ltLow.indexOf("[html") === 0 || ltLow.indexOf("@html") === 0) {
                    inBlkKs = true;
                    continue;
                  }
                  if (lt.charAt(0) === ";" || lt.charAt(0) === "*") continue;
                  if (lt.charAt(0) === "#") {
                    var spName = lt.slice(1).replace(/^\s+|\s+$/g, "");
                    if (spName) pushTyrano(spName, list[li] + " speaker");
                    continue;
                  }
                  var tm = lt.match(/\btext="([^"]+)"/);
                  if (tm) pushTyrano(tm[1], list[li]);
                  if (lt.charAt(0) === "@") continue;
                  var segs = [];
                  var curSeg = "";
                  var inBr = false;
                  var inQt = "";
                  var esc = false;
                  for (var sIdx = 0; sIdx < lt.length; sIdx++) {
                    var ch = lt.charAt(sIdx);
                    if (!inBr) {
                      if (ch === "[") {
                        segs.push(curSeg);
                        curSeg = "";
                        inBr = true;
                      } else {
                        curSeg += ch;
                      }
                    } else if (esc) {
                      esc = false;
                    } else if (inQt) {
                      if (ch === "\\") esc = true;
                      else if (ch === inQt) inQt = "";
                    } else {
                      if (ch === "\"" || ch === "'") inQt = ch;
                      else if (ch === "]") inBr = false;
                    }
                  }
                  if (!inBr && curSeg) segs.push(curSeg);
                  for (var sgi = 0; sgi < segs.length; sgi++) {
                    var segTxt = segs[sgi].replace(/^\s+|\s+$/g, "");
                    if (
                      segTxt &&
                      segTxt.charAt(0) !== "&" &&
                      segTxt.indexOf("exp=\"") === -1 &&
                      segTxt.indexOf("storage=\"") === -1 &&
                      segTxt.indexOf("&tf.") === -1 &&
                      segTxt.indexOf("&mp.") === -1
                    ) {
                      pushTyrano(segTxt, list[li]);
                    }
                  }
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
        if (ws.readyState === 1) {
          var framed = encodeSafeFrame(obj);
          if (framed) ws.send(framed.jsonStr);
        }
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
          var framed = encodeSafeFrame(obj);
          if (!framed) return;
          var jsonBuf = bufFromUtf8(framed.jsonStr);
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
