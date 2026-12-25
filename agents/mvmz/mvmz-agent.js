(function (globalScope) {
  "use strict";

  if (globalScope.__OKM_MVMZ_INSTALLED__) {
    return;
  }
  globalScope.__OKM_MVMZ_INSTALLED__ = true;

  var MAX_SAFE_FRAME_BYTES = 12 * 1024 * 1024;
  var SNAPSHOT_MAX_STRING = 512;
  var SNAPSHOT_GLOBAL_MAX_NODES = 12000;
  var SNAPSHOT_GLOBAL_MAX_CHARS = 1500000;
  var SNAPSHOT_SPECIAL_CTORS = {
    Bitmap: true,
    Sprite: true,
    Window: true,
    Stage: true,
    Texture: true,
    BaseTexture: true,
    Graphics: true,
    WebAudio: true,
    AudioBuffer: true,
    HTMLCanvasElement: true,
    HTMLImageElement: true,
    CanvasRenderingContext2D: true,
    WebGLRenderingContext: true,
    WebGL2RenderingContext: true,
  };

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
      if (globalScope.PIXI && globalScope.PIXI.DisplayObject && val instanceof globalScope.PIXI.DisplayObject) {
        var pixiName = (val.constructor && val.constructor.name) || "DisplayObject";
        return "[Object:" + pixiName + "]";
      }
      var ctorName = val && val.constructor && typeof val.constructor.name === "string" ? val.constructor.name : "";
      if (
        ctorName &&
        (SNAPSHOT_SPECIAL_CTORS[ctorName] ||
          ctorName.indexOf("Scene_") === 0 ||
          ctorName.indexOf("Sprite_") === 0 ||
          ctorName.indexOf("Window_") === 0 ||
          ctorName.indexOf("Spriteset_") === 0)
      ) {
        return "[Object:" + ctorName + "]";
      }
    } catch (_) {}
    return null;
  }

  var startedAt = Date.now();
  var locks = [];
  var flags = {
    godMode: false,
    noEncounter: false,
    through: false,
    clickTeleport: false,
    menuEnabled: true,
    saveEnabled: true,
    formationEnabled: true,
    showFollowers: true,
    alwaysDash: false,
    unlockEquip: false,
    unlockChoices: false,
    touchMove: true,
    fixResourceError: false,
    globalSpeed: false,
  };
  var godSettings = {
    hpLock: false,
    hpValue: 9999,
    hpMax: true,
    mpLock: false,
    mpValue: 9999,
    mpMax: true,
    tpLock: false,
    tpValue: 100,
    tpMax: true,
  };
  var speedRate = 1;
  var moveSpeedBonus = 0;
  var expRate = 1;
  var fontSizeOffset = 0;
  var lastInBattle = false;
  var UNIFIED_CJK_FONT = '"Microsoft YaHei", "PingFang SC", "Noto Sans SC", "Hiragino Sans GB", "SimHei", sans-serif';
  var transState = {
    enabled: false,
    captureUntranslated: false,
    maxCaptured: 2000,
    unifyFont: true,
    fontFace: UNIFIED_CJK_FONT,
    dict: Object.create(null),
    numTemplates: Object.create(null),
    outputs: Object.create(null),
    staged: null,
    captured: [],
    capturedSet: Object.create(null),
    lastMessageRaw: "",
    lastMessageAllRaw: "",
    lastMessageLines: [],
    lastSpeakerRaw: "",
    pixiNodes: [],
    pendingBitmaps: [],
    origWindowTitle: "",
    hitCount: 0,
    missCount: 0,
    hooksInstalled: false,
    inHook: false,
    drawTextExDepth: 0,
    drawTextExTranslatedDepth: 0,
    customNameCache: {
      ga: null,
      dataArr: null,
      da: null,
      dataLen: -1,
      nonNull: -1,
      partyLen: -1,
      gen: 0,
      lastBuiltGen: -1,
      ts: 0,
      map: Object.create(null),
      byId: Object.create(null),
    },
    lookaheadPreset: "balanced",
    lookaheadDepth: 12,
    lookaheadBranchPeek: 2,
    preloadScene: false,
    lookaheadQueue: [],
    lookaheadDirty: false,
    preloadQueue: [],
    preloadResetPending: false,
    lastPreloadedMapId: null,
    recentShown: [],
  };
  var hooksInstalled = {
    updateMain: false,
    canEncounter: false,
    execHpDmg: false,
    gainHp: false,
    through: false,
    moveSpeed: false,
    gainExp: false,
    fontSize: false,
    equip: false,
    choices: false,
    touchInput: false,
    resourceError: false,
  };

  function bufAlloc(n) {
    return typeof Buffer.alloc === "function" ? Buffer.alloc(n) : new Buffer(n);
  }

  function bufFromUtf8(s) {
    return typeof Buffer.from === "function" ? Buffer.from(s, "utf8") : new Buffer(s, "utf8");
  }

  function bufAllocUnsafe(n) {
    return typeof Buffer.allocUnsafe === "function" ? Buffer.allocUnsafe(n) : new Buffer(n);
  }

  function readBootConfig() {
    if (globalScope.__OKM_BOOT_CONFIG__) {
      return globalScope.__OKM_BOOT_CONFIG__;
    }
    try {
      if (typeof process !== "undefined" && process.env && process.env.OKM_BOOT_CONFIG) {
        return JSON.parse(process.env.OKM_BOOT_CONFIG);
      }
    } catch (_) {}
    return null;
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

  function createWebSocketTransport(cfg, onMessage, onOpen, onClose) {
    if (!cfg.wsUrl || typeof WebSocket === "undefined") return null;
    var ws = new WebSocket(cfg.wsUrl);
    var authed = false;
    var closedNotified = false;
    function fireClose() {
      if (closedNotified) return;
      closedNotified = true;
      if (typeof onClose === "function") onClose();
    }
    ws.addEventListener("open", function () {
      ws.send(
        JSON.stringify({
          jsonrpc: "2.0",
          id: 0,
          method: "auth.hello",
          params: { token: cfg.authNonce || "" },
        })
      );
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
    ws.addEventListener("close", fireClose);
    return {
      send: function (obj) {
        if (ws.readyState === 1) {
          var framed = encodeSafeFrame(obj);
          if (framed) ws.send(framed.jsonStr);
        }
      },
      close: function () {
        ws.close();
        fireClose();
      },
    };
  }

  function createTransport(cfg, onMessage, onOpen, onClose) {
    var nodeRequire =
      typeof require === "function"
        ? require
        : typeof globalScope.nw !== "undefined" && typeof globalScope.require === "function"
          ? globalScope.require
          : null;

    if (cfg.pipeName && nodeRequire && typeof Buffer !== "undefined") {
      try {
        var net = nodeRequire("net");
        var wsFallback = null;
        var pipeOpened = false;
        var fellBack = false;
        var fallbackTimer = null;
        var pipeClosed = false;
        function firePipeClose() {
          if (pipeClosed || fellBack) return;
          pipeClosed = true;
          if (typeof onClose === "function") onClose();
        }
        var sock = net.connect(cfg.pipeName, function () {
          pipeOpened = true;
          if (fallbackTimer && typeof clearTimeout === "function") {
            clearTimeout(fallbackTimer);
            fallbackTimer = null;
          }
          onOpen("pipe");
        });
        if (cfg.wsUrl && typeof setTimeout === "function") {
          fallbackTimer = setTimeout(function () {
            if (!pipeOpened && !fellBack) {
              fellBack = true;
              try {
                sock.destroy();
              } catch (_) {}
              wsFallback = createWebSocketTransport(cfg, onMessage, onOpen, onClose);
            }
          }, 2000);
        }
        var rxBuf = bufAlloc(0);
        sock.on("data", function (chunk) {
          rxBuf = Buffer.concat([rxBuf, chunk]);
          while (rxBuf.length >= 4) {
            var frameLen = rxBuf.readUInt32LE(0);
            if (rxBuf.length < 4 + frameLen) break;
            var payload = rxBuf.slice(4, 4 + frameLen).toString("utf8");
            rxBuf = rxBuf.slice(4 + frameLen);
            try {
              onMessage(JSON.parse(payload));
            } catch (_) {}
          }
        });
        sock.on("error", function () {
          if (!pipeOpened && !fellBack && cfg.wsUrl) {
            fellBack = true;
            wsFallback = createWebSocketTransport(cfg, onMessage, onOpen, onClose);
          }
        });
        sock.on("end", function () {
          if (pipeOpened) firePipeClose();
        });
        sock.on("close", function () {
          if (pipeOpened) firePipeClose();
        });
        return {
          send: function (obj) {
            if (fellBack && wsFallback) {
              wsFallback.send(obj);
              return;
            }
            try {
              var framed = encodeSafeFrame(obj);
              if (!framed) return;
              var json = bufFromUtf8(framed.jsonStr);
              var hdr = bufAllocUnsafe(4);
              hdr.writeUInt32LE(json.length, 0);
              sock.write(Buffer.concat([hdr, json]));
            } catch (_) {
              if (!pipeOpened && !fellBack && cfg.wsUrl) {
                fellBack = true;
                wsFallback = createWebSocketTransport(cfg, onMessage, onOpen, onClose);
                if (wsFallback) wsFallback.send(obj);
              }
            }
          },
          close: function () {
            if (fellBack && wsFallback) {
              wsFallback.close();
              return;
            }
            sock.end();
            firePipeClose();
          },
        };
      } catch (_) {}
    }

    return createWebSocketTransport(cfg, onMessage, onOpen, onClose);
  }

  function clampValue(current, rule) {
    var target = Number(rule.value);
    if (!isFinite(target)) return current;
    if (rule.mode === "exact") return target;
    if (rule.mode === "min") return current < target ? target : current;
    if (rule.mode === "max") return current > target ? target : current;
    return current;
  }

  function getDataPool(kind) {
    if (kind === "weapon") return globalScope.$dataWeapons || [];
    if (kind === "armor") return globalScope.$dataArmors || [];
    return globalScope.$dataItems || [];
  }

  function setItemCountExact(kind, itemObj, targetCount) {
    var party = globalScope.$gameParty;
    var target = Math.max(0, Math.round(Number(targetCount) || 0));
    if (!party || !itemObj || typeof party.numItems !== "function") {
      return { count: 0, requested: target, clamped: target !== 0, fallbackUsed: false };
    }
    var cur = party.numItems(itemObj);
    if (cur === target) {
      return { count: cur, requested: target, clamped: false, fallbackUsed: false };
    }
    var fallbackUsed = false;
    // Tier 1: standard gainItem (preserves plugin hooks & independent items)
    if (typeof party.gainItem === "function") {
      try {
        party.gainItem(itemObj, target - cur, false);
      } catch (_) {}
    }
    var after = party.numItems(itemObj);

    // Tier 2: direct container write fallback when gainItem rejects bulk deltas or clamps at maxItems
    if (after !== target) {
      var isIndependent = Boolean(
        globalScope.DataManager &&
          typeof globalScope.DataManager.isIndependent === "function" &&
          globalScope.DataManager.isIndependent(itemObj)
      );
      if (!isIndependent) {
        var container = null;
        if (typeof party.itemContainer === "function") {
          try {
            container = party.itemContainer(itemObj);
          } catch (_) {
            container = null;
          }
        }
        if (!container || typeof container !== "object") {
          container = kind === "weapon" ? party._weapons : (kind === "armor" ? party._armors : party._items);
        }
        if (container && typeof container === "object") {
          if (target <= 0) {
            delete container[itemObj.id];
          } else {
            container[itemObj.id] = target;
          }
          if (globalScope.$gameMap && typeof globalScope.$gameMap.requestRefresh === "function") {
            try {
              globalScope.$gameMap.requestRefresh();
            } catch (_) {}
          }
          fallbackUsed = true;
          after = party.numItems(itemObj);
        }
      }
    }

    // Tier 3: step-by-step +/-1 fallback for custom storage or independent items rejecting bulk deltas
    if (after !== target && typeof party.gainItem === "function") {
      var step = target > after ? 1 : -1;
      var maxSteps = Math.min(Math.abs(target - after), 200);
      for (var s = 0; s < maxSteps; s++) {
        var prev = after;
        try {
          party.gainItem(itemObj, step, false);
        } catch (_) {
          break;
        }
        after = party.numItems(itemObj);
        if (after === prev) break;
        fallbackUsed = true;
        if (after === target) break;
      }
    }

    return {
      count: after,
      requested: target,
      clamped: after !== target,
      fallbackUsed: fallbackUsed,
    };
  }

  function applyFrameLocks() {
    if (globalScope.$gameParty) {
      for (var i = 0; i < locks.length; i++) {
        var rule = locks[i];
        if (!rule || !rule.enabled) continue;
        var p = rule.targetPath || {};
        if (rule.targetKind === "currency") {
          globalScope.$gameParty._gold = clampValue(globalScope.$gameParty._gold || 0, rule);
        } else if (rule.targetKind === "actorStat" && globalScope.$gameActors) {
          var actor = globalScope.$gameActors.actor(Number(p.actorId));
          if (!actor) continue;
          var stat = String(p.stat || "hp");
          if (stat === "hp") actor._hp = clampValue(actor._hp, rule);
          else if (stat === "mp") actor._mp = clampValue(actor._mp, rule);
          else if (stat === "tp") actor._tp = clampValue(actor._tp, rule);
        } else if (rule.targetKind === "variable" && globalScope.$gameVariables) {
          var vid = Number(p.id);
          if (typeof rule.value === "string") {
            if (globalScope.$gameVariables.value(vid) !== rule.value) {
              globalScope.$gameVariables.setValue(vid, rule.value);
            }
          } else {
            var curV = Number(globalScope.$gameVariables.value(vid) || 0);
            var nextV = clampValue(curV, rule);
            if (nextV !== curV) globalScope.$gameVariables.setValue(vid, nextV);
          }
        } else if (rule.targetKind === "switch" && globalScope.$gameSwitches) {
          var sid = Number(p.id);
          var targetBool = Boolean(rule.value);
          if (Boolean(globalScope.$gameSwitches.value(sid)) !== targetBool) {
            globalScope.$gameSwitches.setValue(sid, targetBool);
          }
        } else if (
          (rule.targetKind === "item" || rule.targetKind === "weapon" || rule.targetKind === "armor") &&
          globalScope.$gameParty.numItems
        ) {
          var pool = getDataPool(rule.targetKind);
          var itemObj = pool[Number(p.id)];
          if (itemObj) {
            var curCnt = globalScope.$gameParty.numItems(itemObj);
            var nxtCnt = Math.max(0, Math.round(clampValue(curCnt, rule)));
            if (nxtCnt !== curCnt) {
              setItemCountExact(rule.targetKind, itemObj, nxtCnt);
            }
          }
        }
      }

      if (godSettings.hpLock || godSettings.mpLock || godSettings.tpLock) {
        var partyMembers = globalScope.$gameParty.members ? globalScope.$gameParty.members() : [];
        for (var pm = 0; pm < partyMembers.length; pm++) {
          var m = partyMembers[pm];
          if (!m) continue;
          if (godSettings.hpLock) {
            var targetHp = godSettings.hpMax ? m.mhp : Math.max(0, Number(godSettings.hpValue) || 0);
            if (m._hp !== targetHp) m._hp = targetHp;
          }
          if (godSettings.mpLock) {
            var targetMp = godSettings.mpMax ? m.mmp : Math.max(0, Number(godSettings.mpValue) || 0);
            if (m._mp !== targetMp) m._mp = targetMp;
          }
          if (godSettings.tpLock) {
            var maxTpVal = m.maxTp ? m.maxTp() : 100;
            var targetTp = godSettings.tpMax ? maxTpVal : Math.max(0, Number(godSettings.tpValue) || 0);
            if (m._tp !== targetTp) m._tp = targetTp;
          }
        }
      }
    }
  }

  function applySystemFlagsToGame() {
    if (globalScope.$gameSystem) {
      if (typeof globalScope.$gameSystem._menuEnabled !== "undefined") {
        globalScope.$gameSystem._menuEnabled = flags.menuEnabled;
      }
      if (typeof globalScope.$gameSystem._saveEnabled !== "undefined") {
        globalScope.$gameSystem._saveEnabled = flags.saveEnabled;
      }
      if (typeof globalScope.$gameSystem._formationEnabled !== "undefined") {
        globalScope.$gameSystem._formationEnabled = flags.formationEnabled;
      }
    }
    if (globalScope.$gamePlayer && globalScope.$gamePlayer._followers) {
      globalScope.$gamePlayer._followers._visible = flags.showFollowers;
    }
    if (globalScope.ConfigManager && typeof globalScope.ConfigManager.alwaysDash !== "undefined") {
      if (flags.alwaysDash) globalScope.ConfigManager.alwaysDash = true;
    }
  }

  function installEngineHooks(notifyFn) {
    if (!hooksInstalled.updateMain && globalScope.SceneManager && typeof globalScope.SceneManager.updateMain === "function") {
      hooksInstalled.updateMain = true;
      var origUpdateMain = globalScope.SceneManager.updateMain;
      var inExtraTick = false;
      globalScope.SceneManager.updateMain = function () {
        var ret = origUpdateMain.apply(this, arguments);
        applyFrameLocks();
        var inBattle = Boolean(globalScope.$gameParty && globalScope.$gameParty.inBattle && globalScope.$gameParty.inBattle());
        if (inBattle !== lastInBattle) {
          lastInBattle = inBattle;
          notifyFn("battle.state", { inBattle: inBattle, turn: globalScope.$gameTroop ? globalScope.$gameTroop.turnCount() : 0 });
        }
        if (!inExtraTick && speedRate > 1) {
          inExtraTick = true;
          var extra = Math.min(8, Math.floor(speedRate) - 1);
          for (var s = 0; s < extra; s++) {
            origUpdateMain.apply(this, arguments);
            applyFrameLocks();
          }
          inExtraTick = false;
        }
        return ret;
      };
    }

    if (!hooksInstalled.canEncounter && globalScope.Game_Player && globalScope.Game_Player.prototype && typeof globalScope.Game_Player.prototype.canEncounter === "function") {
      hooksInstalled.canEncounter = true;
      var origCanEncounter = globalScope.Game_Player.prototype.canEncounter;
      globalScope.Game_Player.prototype.canEncounter = function () {
        if (flags.noEncounter) return false;
        return origCanEncounter.apply(this, arguments);
      };
    }

    if (!hooksInstalled.through && globalScope.Game_CharacterBase && globalScope.Game_CharacterBase.prototype && typeof globalScope.Game_CharacterBase.prototype.isThrough === "function") {
      hooksInstalled.through = true;
      var origIsThrough = globalScope.Game_CharacterBase.prototype.isThrough;
      globalScope.Game_CharacterBase.prototype.isThrough = function () {
        if (flags.through && this === globalScope.$gamePlayer) return true;
        return origIsThrough.apply(this, arguments);
      };
    }

    if (!hooksInstalled.moveSpeed && globalScope.Game_Player && globalScope.Game_Player.prototype && typeof globalScope.Game_Player.prototype.realMoveSpeed === "function") {
      hooksInstalled.moveSpeed = true;
      var origRealMoveSpeed = globalScope.Game_Player.prototype.realMoveSpeed;
      globalScope.Game_Player.prototype.realMoveSpeed = function () {
        var base = origRealMoveSpeed.apply(this, arguments);
        return base + (Number(moveSpeedBonus) || 0);
      };
    }

    if (!hooksInstalled.execHpDmg && globalScope.Game_Action && globalScope.Game_Action.prototype && typeof globalScope.Game_Action.prototype.executeHpDamage === "function") {
      hooksInstalled.execHpDmg = true;
      var origExecHpDmg = globalScope.Game_Action.prototype.executeHpDamage;
      globalScope.Game_Action.prototype.executeHpDamage = function (target, value) {
        if ((flags.godMode || godSettings.hpLock) && target && typeof target.isActor === "function" && target.isActor() && value > 0) {
          value = 0;
        }
        return origExecHpDmg.call(this, target, value);
      };
    }

    if (!hooksInstalled.gainHp && globalScope.Game_Battler && globalScope.Game_Battler.prototype && typeof globalScope.Game_Battler.prototype.gainHp === "function") {
      hooksInstalled.gainHp = true;
      var origGainHp = globalScope.Game_Battler.prototype.gainHp;
      globalScope.Game_Battler.prototype.gainHp = function (value) {
        if ((flags.godMode || godSettings.hpLock) && typeof this.isActor === "function" && this.isActor() && value < 0) {
          return;
        }
        return origGainHp.call(this, value);
      };
    }

    if (!hooksInstalled.gainExp && globalScope.Game_Actor && globalScope.Game_Actor.prototype && typeof globalScope.Game_Actor.prototype.gainExp === "function") {
      hooksInstalled.gainExp = true;
      var origGainExp = globalScope.Game_Actor.prototype.gainExp;
      globalScope.Game_Actor.prototype.gainExp = function (exp) {
        var mult = Number(expRate) || 1;
        return origGainExp.call(this, Math.round(exp * mult));
      };
    }

    if (!hooksInstalled.fontSize && globalScope.Window_Base && globalScope.Window_Base.prototype && typeof globalScope.Window_Base.prototype.standardFontSize === "function") {
      hooksInstalled.fontSize = true;
      var origFontSize = globalScope.Window_Base.prototype.standardFontSize;
      globalScope.Window_Base.prototype.standardFontSize = function () {
        return Math.max(12, origFontSize.apply(this, arguments) + (Number(fontSizeOffset) || 0));
      };
    }

    if (!hooksInstalled.equip && globalScope.Game_Actor && globalScope.Game_Actor.prototype && typeof globalScope.Game_Actor.prototype.isEquipChangeOk === "function") {
      hooksInstalled.equip = true;
      var origEquipOk = globalScope.Game_Actor.prototype.isEquipChangeOk;
      globalScope.Game_Actor.prototype.isEquipChangeOk = function (slotId) {
        if (flags.unlockEquip) return true;
        return origEquipOk.call(this, slotId);
      };
    }

    if (!hooksInstalled.choices && globalScope.Game_Message && globalScope.Game_Message.prototype && typeof globalScope.Game_Message.prototype.setChoices === "function") {
      hooksInstalled.choices = true;
      var origSetChoices = globalScope.Game_Message.prototype.setChoices;
      globalScope.Game_Message.prototype.setChoices = function (choices, defaultType, cancelType) {
        if (flags.unlockChoices && cancelType < 0) {
          cancelType = 0;
        }
        return origSetChoices.call(this, choices, defaultType, cancelType);
      };
    }

    if (!hooksInstalled.touchInput && globalScope.Scene_Map && globalScope.Scene_Map.prototype && typeof globalScope.Scene_Map.prototype.processMapTouch === "function") {
      hooksInstalled.touchInput = true;
      var origMapTouch = globalScope.Scene_Map.prototype.processMapTouch;
      globalScope.Scene_Map.prototype.processMapTouch = function () {
        if (flags.clickTeleport && globalScope.TouchInput && globalScope.TouchInput.isTriggered && globalScope.TouchInput.isTriggered() && globalScope.$gameMap && globalScope.$gamePlayer) {
          var x = globalScope.$gameMap.canvasToMapX(globalScope.TouchInput.x);
          var y = globalScope.$gameMap.canvasToMapY(globalScope.TouchInput.y);
          globalScope.$gamePlayer.locate(x, y);
          return;
        }
        if (!flags.touchMove) return;
        return origMapTouch.apply(this, arguments);
      };
    }

    if (!hooksInstalled.resourceError) {
      hooksInstalled.resourceError = true;
      if (globalScope.Bitmap && globalScope.Bitmap.prototype && typeof globalScope.Bitmap.prototype._onError === "function") {
        var origBmpErr = globalScope.Bitmap.prototype._onError;
        globalScope.Bitmap.prototype._onError = function () {
          if (flags.fixResourceError) {
            this._hasError = false;
            this._loadingState = "loaded";
            return;
          }
          return origBmpErr.apply(this, arguments);
        };
      }
      if (globalScope.WebAudio && globalScope.WebAudio.prototype && typeof globalScope.WebAudio.prototype._onError === "function") {
        var origAudioErr = globalScope.WebAudio.prototype._onError;
        globalScope.WebAudio.prototype._onError = function () {
          if (flags.fixResourceError) {
            this._hasError = false;
            return;
          }
          return origAudioErr.apply(this, arguments);
        };
      }
      if (globalScope.SceneManager && typeof globalScope.SceneManager.catchException === "function") {
        var origCatch = globalScope.SceneManager.catchException;
        globalScope.SceneManager.catchException = function (e) {
          if (flags.fixResourceError && e && String(e.message || e).indexOf("Failed to load") !== -1) {
            return;
          }
          return origCatch.apply(this, arguments);
        };
      }
    }
  }

  function hasCjkOrKana(s) {
    return /[\u3040-\u30FF\u3400-\u4DBF\u4E00-\u9FFF\uAC00-\uD7AF\uF900-\uFAFF]/.test(s);
  }

  function isSafeCodeString(raw) {
    if (typeof raw !== "string") return false;
    var t = raw.replace(/^\s+|\s+$/g, "");
    if (!t || /^\d+$/.test(t) || t.length > 2000 || !hasCjkOrKana(t)) return false;
    var low = t.toLowerCase();
    if (
      /^(https?:\/\/|file:\/\/|data:|chrome-extension:\/\/|@(param|desc|text|default|type|command|arg|plugindesc|help))/.test(low) ||
      /\.(png|jpg|jpeg|webp|gif|bmp|ogg|m4a|wav|mp3|mp4|webm|json|js|css|html|ttf|otf|woff2?|svg|rpgmvp|rpgmvo)$/i.test(low) ||
      low.indexOf("/*") !== -1 ||
      low.indexOf("*/") !== -1 ||
      low.indexOf("function(") !== -1 ||
      low.indexOf("function (") !== -1 ||
      low.indexOf("=>") !== -1 ||
      low.indexOf("===") !== -1 ||
      low.indexOf("!==") !== -1 ||
      low.indexOf("console.") !== -1 ||
      low.indexOf("return ") !== -1 ||
      low.indexOf("module.exports") !== -1
    ) {
      return false;
    }
    return true;
  }

  var TECH_JSON_KEYS = {
    file: 1, filename: 1, image: 1, img: 1, picture: 1, pic: 1, icon: 1, se: 1, bgm: 1, bgs: 1, me: 1,
    audio: 1, sound: 1, voice: 1, font: 1, color: 1, rgba: 1, script: 1, eval: 1, code: 1, formula: 1,
    regex: 1, pattern: 1, "switch": 1, variable: 1, key: 1, id: 1, tag: 1, path: 1, url: 1, dir: 1,
    folder: 1, plugin: 1, command: 1, symbol: 1, align: 1, blend: 1, opacity: 1, x: 1, y: 1,
    width: 1, height: 1, tone: 1, shader: 1,
  };

  function isTechJsonKey(k) {
    return typeof k === "string" && Boolean(TECH_JSON_KEYS[k.replace(/^\s+|\s+$/g, "").toLowerCase()]);
  }

  function stripJsComments(src) {
    var out = "";
    var i = 0;
    var quote = null;
    while (i < src.length) {
      var ch = src.charAt(i);
      if (quote) {
        out += ch;
        if (ch === "\\" && i + 1 < src.length) {
          out += src.charAt(i + 1);
          i += 2;
          continue;
        }
        if (ch === quote) quote = null;
        i++;
        continue;
      }
      if (ch === '"' || ch === "'" || ch === "`") {
        quote = ch;
        out += ch;
        i++;
        continue;
      }
      if (ch === "/" && i + 1 < src.length) {
        var nx = src.charAt(i + 1);
        if (nx === "/") {
          i += 2;
          while (i < src.length && src.charAt(i) !== "\n") i++;
          continue;
        }
        if (nx === "*") {
          i += 2;
          while (i + 1 < src.length && !(src.charAt(i) === "*" && src.charAt(i + 1) === "/")) i++;
          i = Math.min(src.length, i + 2);
          out += " ";
          continue;
        }
      }
      out += ch;
      i++;
    }
    return out;
  }

  function extractJsLiterals(src, ctx, pushExt) {
    if (typeof src !== "string" || !src) return;
    var clean = stripJsComments(src);
    var i = 0;
    while (i < clean.length) {
      var q = clean.charAt(i);
      if (q === '"' || q === "'" || q === "`") {
        i++;
        var s = "";
        var hasTpl = false;
        var closed = false;
        while (i < clean.length) {
          var c = clean.charAt(i);
          if (c === "\\" && i + 1 < clean.length) {
            var esc = clean.charAt(i + 1);
            if (esc === "n") s += "\n";
            else if (esc === "r") s += "\r";
            else if (esc === "t") s += "\t";
            else s += esc;
            i += 2;
            continue;
          }
          if (q === "`" && c === "$" && i + 1 < clean.length && clean.charAt(i + 1) === "{") {
            hasTpl = true;
          }
          if (c === q) {
            closed = true;
            i++;
            break;
          }
          if ((q === '"' || q === "'") && (c === "\n" || c === "\r")) break;
          s += c;
          i++;
        }
        if (closed && !hasTpl && isSafeCodeString(s)) pushExt(s, ctx);
      } else {
        i++;
      }
    }
  }

  function extractNoteValues(note, ctx, pushExt) {
    if (typeof note !== "string" || !note) return;
    var re = /<[^:<>]+:([^<>]+)>/g;
    var m;
    while ((m = re.exec(note)) !== null) {
      var v = String(m[1] || "").replace(/^\s+|\s+$/g, "");
      if (isSafeCodeString(v)) pushExt(v, ctx);
    }
  }

  function extractJsonRecursive(val, keyHint, ctx, depth, pushExt) {
    if (depth > 8 || val === null || val === undefined) return;
    if (typeof val === "string") {
      var t = val.replace(/^\s+|\s+$/g, "");
      if ((t.charAt(0) === "{" && t.charAt(t.length - 1) === "}") || (t.charAt(0) === "[" && t.charAt(t.length - 1) === "]")) {
        try {
          var parsed = JSON.parse(t);
          extractJsonRecursive(parsed, keyHint, ctx, depth + 1, pushExt);
          return;
        } catch (_) {}
      }
      if (!isTechJsonKey(keyHint) && isSafeCodeString(val)) pushExt(val, ctx);
      return;
    }
    if (Array.isArray(val)) {
      for (var ai = 0; ai < val.length; ai++) {
        extractJsonRecursive(val[ai], keyHint, ctx, depth + 1, pushExt);
      }
      return;
    }
    if (typeof val === "object") {
      var keys = Object.keys(val);
      for (var ki = 0; ki < keys.length; ki++) {
        var k = keys[ki];
        if (isTechJsonKey(k)) continue;
        extractJsonRecursive(val[k], k, ctx, depth + 1, pushExt);
      }
    }
  }

  function registerNumTemplate(orig, tr, targetMap) {
    if (!/\d/.test(orig) || /^\s*\d+\s*$/.test(orig)) return;
    var oNums = orig.match(/\d+/g);
    var tNums = tr.match(/\d+/g);
    if (!oNums || !tNums || oNums.length !== tNums.length) return;
    var oKey = orig.replace(/\d+/g, "\u0000N\u0000");
    var tVal = tr.replace(/\d+/g, "\u0000N\u0000");
    (targetMap || transState.numTemplates)[oKey] = tVal;
  }

  function tryNumTemplate(raw) {
    if (!/\d/.test(raw)) return null;
    var oKey = raw.replace(/\d+/g, "\u0000N\u0000");
    var tpl = transState.numTemplates[oKey];
    if (typeof tpl !== "string" || !tpl) return null;
    var nums = raw.match(/\d+/g) || [];
    var idx = 0;
    var out = tpl.replace(/\u0000N\u0000/g, function () {
      return idx < nums.length ? nums[idx++] : "";
    });
    transState.outputs[out] = true;
    return out;
  }

  function registerTranslatedOutput(orig, tr, targetOutputs, targetDict) {
    if (typeof tr !== "string" || !tr) return;
    var outs = targetOutputs || transState.outputs;
    var dict = targetDict || transState.dict;
    outs[tr] = true;
    // Also mark inner speaker name and body stripped of \n<...> / \x1bn<...> wrappers
    // so plugins like Lunatlazur_ActorNameWindow / YEP_MessageCore drawing the extracted
    // speaker text into Window_ActorName do not backflow Chinese into captured entries.
    if (tr.indexOf("<") !== -1 && (tr.indexOf("\\") !== -1 || tr.indexOf("\x1b") !== -1)) {
      var re = /(?:\\|\x1b)[A-Za-z]{1,6}<([^>]+)>/g;
      var m;
      var matchedAny = false;
      while ((m = re.exec(tr)) !== null) {
        matchedAny = true;
        var inner = m[1];
        if (typeof inner === "string") {
          var innerTrim = inner.replace(/^\s+|\s+$/g, "");
          var innerStartsEsc = innerTrim.charAt(0) === "\\" || innerTrim.charAt(0) === "\x1b";
          if (
            innerTrim &&
            (!innerStartsEsc || hasTranslatableTextOutsideEscapes(innerTrim)) &&
            !dict[innerTrim] &&
            (!orig || orig.indexOf(innerTrim) === -1)
          ) {
            outs[inner] = true;
            outs[innerTrim] = true;
          }
        }
      }
      if (matchedAny) {
        var body = tr.replace(/(?:\\|\x1b)[A-Za-z]{1,6}<[^>]+>/g, "");
        var bodyTrim = body.replace(/^\s+|\s+$/g, "");
        if (bodyTrim && body !== tr && body !== orig && !dict[body] && !dict[bodyTrim]) {
          outs[body] = true;
          outs[bodyTrim] = true;
        }
      }
    }
  }

  function getCustomActorNamesState() {
    try {
      var ga = globalScope.$gameActors;
      var da = globalScope.$dataActors;
      if (!ga || !Array.isArray(da)) return null;
      var dataArr = Array.isArray(ga._data) ? ga._data : null;
      var dataLen = dataArr ? dataArr.length : 0;
      var nonNull = 0;
      if (dataArr) {
        for (var ni = 1; ni < dataArr.length; ni++) {
          if (dataArr[ni]) nonNull++;
        }
      }
      var partyMems = null;
      if (globalScope.$gameParty && typeof globalScope.$gameParty.members === "function") {
        try {
          var pm = globalScope.$gameParty.members();
          if (Array.isArray(pm)) partyMems = pm;
        } catch (_) {}
      }
      var partyLen = partyMems ? partyMems.length : 0;
      var now = Date.now();
      var cache = transState.customNameCache;
      if (
        cache.ga === ga &&
        cache.dataArr === dataArr &&
        cache.da === da &&
        cache.dataLen === dataLen &&
        cache.nonNull === nonNull &&
        cache.partyLen === partyLen &&
        cache.gen === cache.lastBuiltGen &&
        now - cache.ts < 500
      ) {
        return cache;
      }
      var map = Object.create(null);
      var byId = Object.create(null);
      function inspectActor(actor) {
        if (!actor) return;
        var id = typeof actor._actorId === "number"
          ? actor._actorId
          : (typeof actor.actorId === "function" ? Number(actor.actorId()) : 0);
        if (!id || id < 1) return;
        var dbActor = da[id];
        if (!dbActor) return;
        var liveName = typeof actor._name === "string"
          ? actor._name
          : (typeof actor.name === "function" ? actor.name() : "");
        if (typeof liveName !== "string") return;
        var liveTrim = liveName.replace(/^\s+|\s+$/g, "");
        if (!liveTrim) return;
        var dbName = typeof dbActor.name === "string" ? dbActor.name : "";
        var dbTrim = dbName.replace(/^\s+|\s+$/g, "");
        if (dbTrim === "" || liveTrim !== dbTrim) {
          map[liveName] = true;
          map[liveTrim] = true;
          byId[id] = liveName;
        }
      }
      if (dataArr) {
        for (var ai = 1; ai < dataArr.length; ai++) inspectActor(dataArr[ai]);
      }
      if (partyMems) {
        for (var mi = 0; mi < partyMems.length; mi++) inspectActor(partyMems[mi]);
      }
      cache.ga = ga;
      cache.dataArr = dataArr;
      cache.da = da;
      cache.dataLen = dataLen;
      cache.nonNull = nonNull;
      cache.partyLen = partyLen;
      cache.lastBuiltGen = cache.gen;
      cache.ts = now;
      cache.map = map;
      cache.byId = byId;
      return cache;
    } catch (_) {
      return null;
    }
  }

  function isCustomActorName(raw) {
    if (typeof raw !== "string" || !raw) return false;
    var st = getCustomActorNamesState();
    if (!st) return false;
    if (st.map[raw]) return true;
    var trimmed = raw.replace(/^\s+|\s+$/g, "");
    return Boolean(trimmed && st.map[trimmed]);
  }

  function isActorCustomizedById(actorId) {
    try {
      var id = Number(actorId);
      if (!id || id < 1) return false;
      var da = globalScope.$dataActors;
      if (!Array.isArray(da) || !da[id]) return false;
      var dbName = typeof da[id].name === "string" ? da[id].name : "";
      var dbTrim = dbName.replace(/^\s+|\s+$/g, "");
      if (dbTrim === "") return true;
      var ga = globalScope.$gameActors;
      var actor = null;
      if (ga) {
        if (Array.isArray(ga._data)) {
          actor = ga._data[id] || null;
        } else if (typeof ga.actor === "function") {
          actor = ga.actor(id);
        }
      }
      if (!actor) return false;
      var liveName = typeof actor._name === "string"
        ? actor._name
        : (typeof actor.name === "function" ? actor.name() : "");
      if (typeof liveName !== "string") return false;
      var liveTrim = liveName.replace(/^\s+|\s+$/g, "");
      return Boolean(liveTrim && liveTrim !== dbTrim);
    } catch (_) {
      return false;
    }
  }

  function hasTranslatableTextOutsideEscapes(raw) {
    if (typeof raw !== "string" || !raw) return false;
    var stripped = raw.replace(/(?:\\|\x1b)([A-Za-z_]+)(\[[^\]]*\]|<[^>]*>)/g, function (_m, cmd, arg) {
      var low = String(cmd || "").toLowerCase();
      if (arg.charAt(0) === "<" || low === "name" || low === "ruby" || low === "rb" || low === "r") {
        var inner = arg.slice(1, -1);
        var innerNoEsc = inner.replace(/(?:\\|\x1b)[A-Za-z_]+\[[^\]]*\]/g, "");
        if (/[A-Za-z\u0400-\u04FF\u3040-\u30FF\u3400-\u9FFF\uAC00-\uD7AF]/.test(innerNoEsc)) {
          return " " + innerNoEsc + " ";
        }
      }
      return "";
    });
    stripped = stripped.replace(/(?:\\|\x1b)[nrgG.!|^<>{}$@\\]/g, "");
    return /[A-Za-z\u0400-\u04FF\u3040-\u30FF\u3400-\u9FFF\uAC00-\uD7AF]/.test(stripped);
  }

  function isKnownTranslatedOutput(raw) {
    if (typeof raw !== "string" || !raw) return false;
    if (transState.outputs[raw]) return true;
    var norm = raw.indexOf("\r") !== -1 ? raw.replace(/\r\n/g, "\n") : raw;
    if (norm !== raw && transState.outputs[norm]) return true;
    if (norm.indexOf("\n") !== -1) {
      var lines = norm.split("\n");
      var nonEmpty = 0;
      for (var i = 0; i < lines.length; i++) {
        var ln = lines[i];
        if (!ln.replace(/^\s+|\s+$/g, "")) continue;
        nonEmpty++;
        if (!transState.outputs[ln]) return false;
      }
      return nonEmpty > 0;
    }
    return false;
  }

  function hasAnyTranslatedOutputLine(raw) {
    if (typeof raw !== "string" || raw.indexOf("\n") === -1) return false;
    var lines = raw.split(/\r?\n/);
    for (var i = 0; i < lines.length; i++) {
      var ln = lines[i];
      if (!ln.replace(/^\s+|\s+$/g, "")) continue;
      if (transState.outputs[ln] && !transState.dict[ln]) return true;
    }
    return false;
  }

  function lookupDictOnly(raw) {
    if (!transState.enabled || typeof raw !== "string") return raw;
    var trimmed = raw.replace(/^\s+|\s+$/g, "");
    if (!trimmed || /^\d+$/.test(trimmed) || transState.outputs[raw]) return raw;
    if (isCustomActorName(raw) || isCustomActorName(trimmed)) return raw;
    if (trimmed.length === 1 && /^[\x21-\x7e]$/.test(trimmed)) return raw;
    var norm = raw.indexOf("\r") !== -1 ? raw.replace(/\r\n/g, "\n") : raw;
    if (typeof transState.dict[raw] === "string" && transState.dict[raw] !== "") {
      return transState.dict[raw];
    }
    if (norm !== raw && typeof transState.dict[norm] === "string" && transState.dict[norm] !== "") {
      return transState.dict[norm];
    }
    if (trimmed !== raw && typeof transState.dict[trimmed] === "string" && transState.dict[trimmed] !== "") {
      var leadMatch = raw.match(/^\s*/);
      var trailMatch = raw.match(/\s*$/);
      var out = (leadMatch ? leadMatch[0] : "") + transState.dict[trimmed] + (trailMatch ? trailMatch[0] : "");
      registerTranslatedOutput(raw, out, transState.outputs, transState.dict);
      return out;
    }
    var tpl = tryNumTemplate(raw);
    return tpl !== null ? tpl : raw;
  }

  function translateStr(raw, ctx, isDialogue) {
    if (!transState.enabled || typeof raw !== "string") return raw;
    var trimmed = raw.replace(/^\s+|\s+$/g, "");
    if (!trimmed || /^\d+$/.test(trimmed) || transState.outputs[raw]) return raw;
    if (isCustomActorName(raw) || isCustomActorName(trimmed)) return raw;
    if (trimmed.length === 1 && /^[\x21-\x7e]$/.test(trimmed)) return raw;
    if (ctx === "drawText" && trimmed.length === 1) return raw;

    var resolved = null;
    var norm = raw.indexOf("\r") !== -1 ? raw.replace(/\r\n/g, "\n") : raw;
    if (typeof transState.dict[raw] === "string" && transState.dict[raw] !== "") {
      resolved = transState.dict[raw];
    } else if (norm !== raw && typeof transState.dict[norm] === "string" && transState.dict[norm] !== "") {
      resolved = transState.dict[norm];
    } else if (trimmed !== raw && typeof transState.dict[trimmed] === "string" && transState.dict[trimmed] !== "") {
      var leadMatch = raw.match(/^\s*/);
      var trailMatch = raw.match(/\s*$/);
      resolved = (leadMatch ? leadMatch[0] : "") + transState.dict[trimmed] + (trailMatch ? trailMatch[0] : "");
      transState.outputs[resolved] = true;
    } else if (norm.indexOf("\n") !== -1) {
      var parts = norm.split("\n");
      var anyHit = false;
      var mapped = [];
      for (var pi = 0; pi < parts.length; pi++) {
        var lp = transState.dict[parts[pi]];
        if (typeof lp === "string" && lp !== "") {
          mapped.push(lp);
          anyHit = true;
        } else {
          mapped.push(parts[pi]);
        }
      }
      if (anyHit) {
        resolved = mapped.join("\n");
        transState.outputs[resolved] = true;
      }
    } else {
      resolved = tryNumTemplate(raw);
    }

    if (resolved !== null) {
      registerTranslatedOutput(raw, resolved, transState.outputs, transState.dict);
      transState.hitCount++;
      if (isDialogue) {
        transState.lastMessageRaw = raw;
        if (ctx === "message") {
          recordRecentShown(raw, resolved);
        }
      } else if (
        ctx === "window" &&
        (raw.indexOf("\n") !== -1 || (transState.lastMessageAllRaw && raw === transState.lastMessageAllRaw))
      ) {
        recordRecentShown(raw, resolved);
      }
      return resolved;
    }

    transState.missCount++;
    if (isDialogue) {
      transState.lastMessageRaw = raw;
    }
    if (transState.captureUntranslated && transState.captured.length < transState.maxCaptured && !transState.capturedSet[raw]) {
      transState.capturedSet[raw] = true;
      transState.captured.push({ original: raw, context: ctx || "runtime" });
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

  function isUntranslatedLookaheadCandidate(raw) {
    if (typeof raw !== "string") return false;
    var trimmed = raw.replace(/^\s+|\s+$/g, "");
    if (!trimmed || /^\d+$/.test(trimmed) || transState.outputs[raw]) return false;
    if (isCustomActorName(raw) || isCustomActorName(trimmed)) return false;
    if (trimmed.length === 1 && /^[\x21-\x7e]$/.test(trimmed)) return false;
    var norm = raw.indexOf("\r") !== -1 ? raw.replace(/\r\n/g, "\n") : raw;
    if (typeof transState.dict[raw] === "string" && transState.dict[raw] !== "") return false;
    if (norm !== raw && typeof transState.dict[norm] === "string" && transState.dict[norm] !== "") return false;
    if (trimmed !== raw && typeof transState.dict[trimmed] === "string" && transState.dict[trimmed] !== "") return false;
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
      transState.lastPreloadedMapId = null;
    } else if (!prevPreload && transState.preloadScene) {
      maybePreloadCurrentMap(true);
    }
  }

  function copyVisitedMap(src) {
    var out = Object.create(null);
    if (!src) return out;
    var ks = Object.keys(src);
    for (var i = 0; i < ks.length; i++) out[ks[i]] = true;
    return out;
  }

  function listHasNarrativeOrFlow(list, fromIdx, toIdx) {
    for (var k = fromIdx; k < toIdx && k < list.length; k++) {
      var c = list[k];
      if (!c) continue;
      var code = c.code;
      if (
        code === 101 || code === 401 || code === 102 || code === 105 || code === 405 ||
        code === 115 || code === 117 || code === 119 || code === 201 || code === 353 || code === 354
      ) {
        return true;
      }
    }
    return false;
  }

  function walkMvmzEventList(list, startIdx, listKey, maxLines, baseDist, branchPeek, hopsLeft, visited, steps, out, outSeen, stopAtIndent) {
    if (!Array.isArray(list) || maxLines <= 0) return 0;
    function pushItem(raw, ctx, dist) {
      if (!isUntranslatedLookaheadCandidate(raw) || outSeen[raw]) return;
      outSeen[raw] = true;
      out.push({ original: raw, context: ctx, distance: dist });
    }
    var linesCollected = 0;
    var i = startIdx;
    while (i >= 0 && i < list.length && linesCollected < maxLines) {
      if (++steps.count > 600) break;
      var vKey = listKey + ":" + i;
      if (visited[vKey]) break;
      visited[vKey] = true;
      var cmd = list[i];
      if (!cmd) { i++; continue; }
      var code = cmd.code;
      var indent = cmd.indent || 0;
      var p = Array.isArray(cmd.parameters) ? cmd.parameters : [];
      if (stopAtIndent >= 0) {
        if (indent < stopAtIndent) break;
        if (indent === stopAtIndent && (code === 402 || code === 403 || code === 404 || code === 411 || code === 412)) {
          break;
        }
      }
      // Walking forward out of an already-taken Choice/If branch: skip untaken sibling branches.
      if (code === 402 || code === 403) {
        var skipChoiceEnd = -1;
        for (var sc404 = i + 1; sc404 < list.length; sc404++) {
          var c404 = list[sc404];
          if (!c404) continue;
          var ind404 = c404.indent || 0;
          if (ind404 < indent) break;
          if (ind404 === indent && c404.code === 404) {
            skipChoiceEnd = sc404;
            break;
          }
        }
        i = skipChoiceEnd >= 0 ? skipChoiceEnd + 1 : i + 1;
        continue;
      }
      if (code === 411) {
        var skipElseEnd = -1;
        for (var sc412 = i + 1; sc412 < list.length; sc412++) {
          var c412 = list[sc412];
          if (!c412) continue;
          var ind412 = c412.indent || 0;
          if (ind412 < indent) break;
          if (ind412 === indent && c412.code === 412) {
            skipElseEnd = sc412;
            break;
          }
        }
        i = skipElseEnd >= 0 ? skipElseEnd + 1 : i + 1;
        continue;
      }
      if (code === 101) {
        if (typeof p[4] === "string" && p[4].replace(/^\s+|\s+$/g, "")) {
          pushItem(p[4], "speaker", baseDist + linesCollected + 1);
        }
        var j1 = i + 1;
        var msgLines = [];
        while (j1 < list.length && list[j1] && list[j1].code === 401) {
          var p401 = Array.isArray(list[j1].parameters) ? list[j1].parameters : [];
          if (typeof p401[0] === "string") msgLines.push(p401[0]);
          j1++;
        }
        if (msgLines.length > 0) {
          linesCollected++;
          pushItem(msgLines.join("\n"), "message", baseDist + linesCollected);
        }
        i = j1;
        continue;
      }
      if (code === 401) {
        var j2 = i;
        var orphanLines = [];
        while (j2 < list.length && list[j2] && list[j2].code === 401) {
          var po = Array.isArray(list[j2].parameters) ? list[j2].parameters : [];
          if (typeof po[0] === "string") orphanLines.push(po[0]);
          j2++;
        }
        if (orphanLines.length > 0) {
          linesCollected++;
          pushItem(orphanLines.join("\n"), "message", baseDist + linesCollected);
        }
        i = j2;
        continue;
      }
      if (code === 105 || code === 405) {
        var j3 = code === 105 ? i + 1 : i;
        var scrollLines = [];
        while (j3 < list.length && list[j3] && list[j3].code === 405) {
          var ps = Array.isArray(list[j3].parameters) ? list[j3].parameters : [];
          if (typeof ps[0] === "string") scrollLines.push(ps[0]);
          j3++;
        }
        if (scrollLines.length > 0) {
          linesCollected++;
          pushItem(scrollLines.join("\n"), "message", baseDist + linesCollected);
        }
        i = j3 > i ? j3 : i + 1;
        continue;
      }
      if (code === 102) {
        var choices = Array.isArray(p[0]) ? p[0] : [];
        var choiceDist = baseDist + linesCollected + 1;
        for (var ci = 0; ci < choices.length; ci++) {
          if (typeof choices[ci] === "string") pushItem(choices[ci], "choice", choiceDist);
        }
        if (choices.length > 0) linesCollected++;
        if (branchPeek > 0 && hopsLeft > 0) {
          var branchStarts = [];
          for (var scan = i + 1; scan < list.length; scan++) {
            var sc = list[scan];
            if (!sc) continue;
            var scInd = sc.indent || 0;
            if (scInd < indent) break;
            if (scInd === indent) {
              if (sc.code === 402 || sc.code === 403) branchStarts.push(scan + 1);
              else if (sc.code === 404) break;
            }
          }
          for (var bi = 0; bi < branchStarts.length; bi++) {
            walkMvmzEventList(
              list,
              branchStarts[bi],
              listKey,
              branchPeek,
              baseDist + linesCollected,
              0,
              hopsLeft - 1,
              copyVisitedMap(visited),
              steps,
              out,
              outSeen,
              indent
            );
          }
        }
        break;
      }
      if (code === 111) {
        var elseIdx = -1;
        var endIdx = -1;
        for (var scanIf = i + 1; scanIf < list.length; scanIf++) {
          var sif = list[scanIf];
          if (!sif) continue;
          var sifInd = sif.indent || 0;
          if (sifInd < indent) break;
          if (sifInd === indent) {
            if (sif.code === 411 && elseIdx === -1) elseIdx = scanIf;
            else if (sif.code === 412) { endIdx = scanIf; break; }
          }
        }
        var blockEnd = endIdx >= 0 ? endIdx : list.length;
        if (!listHasNarrativeOrFlow(list, i + 1, blockEnd)) {
          i = endIdx >= 0 ? endIdx + 1 : i + 1;
          continue;
        }
        if (branchPeek > 0 && hopsLeft > 0) {
          walkMvmzEventList(
            list,
            i + 1,
            listKey,
            branchPeek,
            baseDist + linesCollected,
            0,
            hopsLeft - 1,
            copyVisitedMap(visited),
            steps,
            out,
            outSeen,
            indent
          );
          if (elseIdx >= 0) {
            walkMvmzEventList(
              list,
              elseIdx + 1,
              listKey,
              branchPeek,
              baseDist + linesCollected,
              0,
              hopsLeft - 1,
              copyVisitedMap(visited),
              steps,
              out,
              outSeen,
              indent
            );
          } else if (endIdx >= 0) {
            walkMvmzEventList(
              list,
              endIdx + 1,
              listKey,
              branchPeek,
              baseDist + linesCollected,
              0,
              hopsLeft - 1,
              copyVisitedMap(visited),
              steps,
              out,
              outSeen,
              stopAtIndent
            );
          }
        }
        break;
      }
      if (code === 117) {
        var ceId = Number(p[0] || 0);
        var ce = Array.isArray(globalScope.$dataCommonEvents) ? globalScope.$dataCommonEvents[ceId] : null;
        if (ce && Array.isArray(ce.list) && hopsLeft > 0) {
          linesCollected += walkMvmzEventList(
            ce.list,
            0,
            "ce:" + ceId,
            maxLines - linesCollected,
            baseDist + linesCollected,
            branchPeek,
            hopsLeft - 1,
            visited,
            steps,
            out,
            outSeen,
            -1
          );
        }
        i++;
        continue;
      }
      if (code === 119) {
        var lblName = typeof p[0] === "string" ? p[0] : "";
        var lblTarget = -1;
        if (lblName && hopsLeft > 0) {
          for (var li = 0; li < list.length; li++) {
            var lc = list[li];
            if (lc && lc.code === 118 && Array.isArray(lc.parameters) && lc.parameters[0] === lblName) {
              lblTarget = li;
              break;
            }
          }
        }
        if (lblTarget >= 0) {
          hopsLeft--;
          i = lblTarget + 1;
          continue;
        }
        break;
      }
      if (code === 115 || code === 201 || code === 353 || code === 354) {
        break;
      }
      if (code === 0 && indent === 0) {
        break;
      }
      i++;
    }
    return linesCollected;
  }

  function captureMvmzLookahead(interpreter, startAtCurrent) {
    try {
      if (!transState.enabled || !transState.captureUntranslated || transState.lookaheadDepth <= 0) return;
      if (!interpreter || !Array.isArray(interpreter._list) || typeof interpreter._index !== "number") return;
      var startIdx = startAtCurrent ? interpreter._index : interpreter._index + 1;
      var out = [];
      var outSeen = Object.create(null);
      var visited = Object.create(null);
      var steps = { count: 0 };
      var listKey = "ev:" + (interpreter._mapId || 0) + ":" + (interpreter._eventId || 0) + ":" + (interpreter._depth || 0);
      walkMvmzEventList(
        interpreter._list,
        startIdx,
        listKey,
        transState.lookaheadDepth,
        0,
        transState.lookaheadBranchPeek,
        8,
        visited,
        steps,
        out,
        outSeen,
        -1
      );
      transState.lookaheadQueue = out;
      transState.lookaheadDirty = true;
    } catch (_) {}
  }

  function maybePreloadCurrentMap(force) {
    try {
      if (!transState.enabled || !transState.captureUntranslated || !transState.preloadScene) return;
      var curMap = globalScope.$dataMap;
      if (!curMap) return;
      var mapId = safeMapId();
      var mapKey = mapId > 0 ? "map:" + mapId : "map:" + String(curMap.displayName || "cur");
      if (!force && transState.lastPreloadedMapId === mapKey) return;
      transState.lastPreloadedMapId = mapKey;
      var items = [];
      var seen = Object.create(null);
      var MAX_PRELOAD = 300;
      function pushPre(raw, ctx) {
        if (items.length >= MAX_PRELOAD || !isUntranslatedLookaheadCandidate(raw) || seen[raw]) return;
        seen[raw] = true;
        items.push({ original: raw, context: ctx });
      }
      if (typeof curMap.displayName === "string" && curMap.displayName) {
        pushPre(curMap.displayName, "MapCurrent.displayName");
      }
      if (Array.isArray(curMap.events)) {
        for (var ei = 1; ei < curMap.events.length && items.length < MAX_PRELOAD; ei++) {
          var ev = curMap.events[ei];
          if (!ev || !Array.isArray(ev.pages)) continue;
          for (var pi = 0; pi < ev.pages.length && items.length < MAX_PRELOAD; pi++) {
            var cmds = ev.pages[pi] && ev.pages[pi].list;
            if (!Array.isArray(cmds)) continue;
            for (var ci = 0; ci < cmds.length && items.length < MAX_PRELOAD; ci++) {
              var cmd = cmds[ci];
              if (!cmd) continue;
              var pr = Array.isArray(cmd.parameters) ? cmd.parameters : [];
              if (cmd.code === 101) {
                if (typeof pr[4] === "string" && pr[4]) pushPre(pr[4], "speaker");
              } else if (cmd.code === 401) {
                var lines = [];
                while (ci < cmds.length && cmds[ci] && cmds[ci].code === 401) {
                  var lp = Array.isArray(cmds[ci].parameters) ? cmds[ci].parameters : [];
                  if (typeof lp[0] === "string") lines.push(lp[0]);
                  ci++;
                }
                if (lines.length > 0) pushPre(lines.join("\n"), "message");
                ci--;
              } else if (cmd.code === 102 && Array.isArray(pr[0])) {
                for (var chi = 0; chi < pr[0].length; chi++) {
                  if (typeof pr[0][chi] === "string") pushPre(pr[0][chi], "choice");
                }
              } else if (cmd.code === 405) {
                var slines = [];
                while (ci < cmds.length && cmds[ci] && cmds[ci].code === 405) {
                  var sp = Array.isArray(cmds[ci].parameters) ? cmds[ci].parameters : [];
                  if (typeof sp[0] === "string") slines.push(sp[0]);
                  ci++;
                }
                if (slines.length > 0) pushPre(slines.join("\n"), "message");
                ci--;
              }
            }
          }
        }
      }
      transState.preloadQueue = items;
      transState.preloadResetPending = true;
    } catch (_) {}
  }

  function resolveMessageText() {
    var candidates = [];
    if (transState.lastMessageAllRaw) candidates.push(transState.lastMessageAllRaw);
    if (transState.lastMessageLines.length > 0) candidates.push(transState.lastMessageLines.join("\n"));
    if (transState.lastMessageRaw) candidates.push(transState.lastMessageRaw);

    for (var ci = 0; ci < candidates.length; ci++) {
      var cand = candidates[ci];
      if (isCustomActorName(cand)) continue;
      var fullTr = transState.dict[cand];
      if (typeof fullTr === "string" && fullTr !== "") {
        return { text: fullTr, joined: cand };
      }
      var tplTr = tryNumTemplate(cand);
      if (tplTr !== null) {
        return { text: tplTr, joined: cand };
      }
    }

    if (transState.lastMessageLines.length > 0) {
      var joined = transState.lastMessageLines.join("\n");
      var mapped = [];
      var anyTr = false;
      for (var li = 0; li < transState.lastMessageLines.length; li++) {
        var line = transState.lastMessageLines[li];
        var lt = isCustomActorName(line) ? null : (transState.dict[line] || tryNumTemplate(line));
        if (typeof lt === "string" && lt !== "") {
          mapped.push(lt);
          anyTr = true;
        } else {
          mapped.push(line);
        }
      }
      if (anyTr) {
        return { text: mapped.join("\n"), joined: joined };
      }
    }
    return null;
  }

  function redrawMessageWindow(win, translatedText) {
    if (!win || win.visible === false) return;
    if (typeof win.openness === "number" && win.openness <= 0) return;
    if (typeof win.isOpen === "function" && !win.isOpen() && !win.pause && !win._textState) return;
    var wasPaused = Boolean(win.pause);
    var prevShowFast = Boolean(win._showFast);
    var prevInHook = transState.inHook;
    transState.inHook = true;
    try {
      win.pause = false;
      win._waitCount = 0;
      win._showFast = true;
      if (typeof win.resetFontSettings === "function") win.resetFontSettings();

      var ts = null;
      if (typeof win.createTextState === "function") {
        ts = win.createTextState(translatedText, 0, 0, 0);
        if (typeof win.newLineX === "function") {
          ts.x = win.newLineX(ts);
          ts.startX = ts.x;
        }
      } else {
        var conv = typeof win.convertEscapeCharacters === "function" ? win.convertEscapeCharacters(translatedText) : translatedText;
        ts = { index: 0, text: conv, x: 0, y: 0, left: 0, height: 0 };
      }
      if (win._nameWindow && ts && typeof ts.text === "string") {
        try {
          if (
            typeof win._nameWindow.processActorName === "function" &&
            /(?:\\|\x1b)[A-Za-z]{1,6}<[^>]+>/.test(ts.text)
          ) {
            ts.text = win._nameWindow.processActorName(ts.text);
          } else if (
            typeof win.processActorName === "function" &&
            /(?:\\|\x1b)[A-Za-z]{1,6}<[^>]+>/.test(ts.text)
          ) {
            ts.text = win.processActorName(ts.text);
          } else if (win._nameWindow.visible !== false && typeof win._nameWindow.refresh === "function") {
            if (win._nameWindow.refresh.length === 0) {
              transState.inHook = false;
              try { win._nameWindow.refresh(); } finally { transState.inHook = true; }
            } else if (typeof win._nameWindow._text === "string" && win._nameWindow._text !== "") {
              var trNameText = lookupDictOnly(win._nameWindow._text);
              win._nameWindow.refresh(trNameText, win._nameWindow._position || 1);
            }
          }
        } catch (_) {}
      }
      win._textState = ts;
      if (typeof win.newPage === "function") {
        win.newPage(ts);
      } else if (win.contents && typeof win.contents.clear === "function") {
        win.contents.clear();
      }

      if (typeof win.processCharacter === "function") {
        var guard = 0;
        while (ts.index < ts.text.length && guard++ < 4000) {
          win._waitCount = 0;
          win.processCharacter(ts);
          if (wasPaused && win.pause) win.pause = false;
        }
        if (typeof win.flushTextState === "function") {
          win.flushTextState(ts);
        }
      } else if (typeof win.drawTextEx === "function") {
        win.drawTextEx(translatedText, ts.left || 0, 0);
      }

      if (wasPaused) {
        win._textState = null;
        win.pause = true;
      }
    } catch (_) {
    } finally {
      transState.inHook = prevInHook;
      win._showFast = prevShowFast;
      if (wasPaused) win.pause = true;
    }
  }

  function collectSceneWindows(root, depth, out, seen) {
    if (!root || depth > 6 || seen.indexOf(root) !== -1) return;
    seen.push(root);
    if (typeof root.refresh === "function") {
      out.push(root);
    }
    if (root._windowLayer && Array.isArray(root._windowLayer.children)) {
      for (var wi = 0; wi < root._windowLayer.children.length; wi++) {
        collectSceneWindows(root._windowLayer.children[wi], depth + 1, out, seen);
      }
    }
    if (Array.isArray(root.children)) {
      for (var ci = 0; ci < root.children.length; ci++) {
        collectSceneWindows(root.children[ci], depth + 1, out, seen);
      }
    }
  }

  function syncWindowTitle() {
    try {
      if (typeof document === "undefined") return;
      if (!transState.origWindowTitle) {
        var rawTitle = (globalScope.$dataSystem && globalScope.$dataSystem.gameTitle)
          ? String(globalScope.$dataSystem.gameTitle)
          : String(document.title || "");
        rawTitle = rawTitle.replace(/^\s+|\s+$/g, "");
        if (rawTitle && !transState.outputs[rawTitle]) {
          transState.origWindowTitle = rawTitle;
        }
      }
      if (!transState.origWindowTitle) return;
      if (transState.enabled) {
        var trTitle = translateStr(transState.origWindowTitle, "system.gameTitle", false);
        if (typeof trTitle === "string" && trTitle !== "" && document.title !== trTitle) {
          document.title = trTitle;
        }
      } else if (document.title !== transState.origWindowTitle) {
        document.title = transState.origWindowTitle;
      }
    } catch (_) {}
  }

  function refreshOpenWindows(newlyAddedMap) {
    try {
      syncWindowTitle();

      var scene = globalScope.SceneManager && globalScope.SceneManager._scene;
      if (scene) {
        var windows = [];
        collectSceneWindows(scene, 0, windows, []);
        if (scene._messageWindow && windows.indexOf(scene._messageWindow) === -1) {
          windows.push(scene._messageWindow);
        }
        if (scene._messageWindow && scene._messageWindow._nameWindow && windows.indexOf(scene._messageWindow._nameWindow) === -1) {
          windows.push(scene._messageWindow._nameWindow);
        }
        if (scene._nameBoxWindow && windows.indexOf(scene._nameBoxWindow) === -1) {
          windows.push(scene._nameBoxWindow);
        }
        if (scene._nameWindow && windows.indexOf(scene._nameWindow) === -1) {
          windows.push(scene._nameWindow);
        }
        for (var wi = 0; wi < windows.length; wi++) {
          var child = windows[wi];
          if (!child || child.visible === false) continue;
          if (typeof child.resetFontSettings === "function") {
            try { child.resetFontSettings(); } catch (_) {}
          }
          if (child === scene._messageWindow) {
            var resolvedMsg = resolveMessageText();
            var shouldRedrawMsg = false;
            if (newlyAddedMap === null) {
              shouldRedrawMsg = true;
            } else if (newlyAddedMap && resolvedMsg) {
              if (
                (transState.lastMessageAllRaw && typeof newlyAddedMap[transState.lastMessageAllRaw] === "string") ||
                (transState.lastMessageRaw && typeof newlyAddedMap[transState.lastMessageRaw] === "string") ||
                typeof newlyAddedMap[resolvedMsg.joined] === "string"
              ) {
                shouldRedrawMsg = true;
              } else {
                for (var ml = 0; ml < transState.lastMessageLines.length; ml++) {
                  if (typeof newlyAddedMap[transState.lastMessageLines[ml]] === "string") {
                    shouldRedrawMsg = true;
                    break;
                  }
                }
              }
            }
            if (shouldRedrawMsg && resolvedMsg && transState.enabled) {
              redrawMessageWindow(child, resolvedMsg.text);
            } else if (shouldRedrawMsg && newlyAddedMap === null && child._textState) {
              redrawMessageWindow(child, transState.lastMessageAllRaw || child._textState.text || "");
            }
            continue;
          }
          if (child === scene._nameBoxWindow && transState.lastSpeakerRaw && transState.enabled) {
            if (!isCustomActorName(transState.lastSpeakerRaw)) {
              var spTr = transState.dict[transState.lastSpeakerRaw] || tryNumTemplate(transState.lastSpeakerRaw);
              if (spTr && typeof child.setName === "function" && child._name !== spTr) {
                try { child.setName(spTr); } catch (_) {}
              }
            }
          }
          var isPluginNameWin =
            (scene._messageWindow && child === scene._messageWindow._nameWindow) ||
            child === scene._nameWindow;
          if (isPluginNameWin) {
            if (typeof child.refresh === "function") {
              try {
                if (child.refresh.length === 0) {
                  child.refresh();
                } else if (typeof child._text === "string" && child._text !== "") {
                  var nwText = transState.enabled ? lookupDictOnly(child._text) : child._text;
                  child.refresh(nwText, child._position || 1);
                }
              } catch (_) {}
            }
            continue;
          }
          if (typeof child.refresh === "function") {
            try { child.refresh(); } catch (_) {}
          }
        }
      }

      // Live redraw for tracked PIXI.Text nodes
      var nextPixi = [];
      for (var pi = 0; pi < transState.pixiNodes.length; pi++) {
        var entry = transState.pixiNodes[pi];
        if (!entry || !entry.node || entry.node._destroyed) continue;
        if (isCustomActorName(entry.orig)) continue;
        var pTr = transState.dict[entry.orig] || tryNumTemplate(entry.orig);
        if (typeof pTr === "string" && pTr !== "" && transState.enabled) {
          transState.inHook = true;
          try {
            if (transState.unifyFont && transState.fontFace && entry.node.style) {
              entry.node.style.fontFamily = transState.fontFace;
            }
            entry.node.text = pTr;
          } catch (_) {
          } finally {
            transState.inHook = false;
          }
        } else {
          nextPixi.push(entry);
        }
      }
      transState.pixiNodes = nextPixi;

      // Live redraw for standalone HUD/plugin Bitmaps
      var nextBmps = [];
      for (var bi = 0; bi < transState.pendingBitmaps.length; bi++) {
        var bmp = transState.pendingBitmaps[bi];
        if (!bmp || bmp._destroyed || !Array.isArray(bmp._okmDraws) || bmp._okmDraws.length === 0) continue;
        var remainingDraws = [];
        for (var di = 0; di < bmp._okmDraws.length; di++) {
          var d = bmp._okmDraws[di];
          if (isCustomActorName(d.raw)) continue;
          var bTr = transState.dict[d.raw] || tryNumTemplate(d.raw);
          if (typeof bTr === "string" && bTr !== "" && transState.enabled) {
            transState.inHook = true;
            try {
              var prevF = bmp.fontFace;
              var prevSz = bmp.fontSize;
              var prevB = bmp.fontBold;
              var prevI = bmp.fontItalic;
              var prevC = bmp.textColor;
              var prevOC = bmp.outlineColor;
              var prevOW = bmp.outlineWidth;
              if (transState.unifyFont && transState.fontFace) bmp.fontFace = transState.fontFace;
              if (d.fontSize !== undefined) bmp.fontSize = d.fontSize;
              if (d.fontBold !== undefined) bmp.fontBold = d.fontBold;
              if (d.fontItalic !== undefined) bmp.fontItalic = d.fontItalic;
              if (d.textColor !== undefined) bmp.textColor = d.textColor;
              if (d.outlineColor !== undefined) bmp.outlineColor = d.outlineColor;
              if (d.outlineWidth !== undefined) bmp.outlineWidth = d.outlineWidth;
              if (typeof bmp.clearRect === "function") {
                bmp.clearRect(d.x || 0, d.y || 0, d.maxWidth || bmp.width || 400, d.lineHeight || (bmp.fontSize ? bmp.fontSize + 8 : 36));
              }
              if (typeof bmp.drawText === "function") {
                bmp.drawText(bTr, d.x, d.y, d.maxWidth, d.lineHeight, d.align);
              }
              bmp.fontFace = prevF;
              bmp.fontSize = prevSz;
              bmp.fontBold = prevB;
              bmp.fontItalic = prevI;
              bmp.textColor = prevC;
              bmp.outlineColor = prevOC;
              bmp.outlineWidth = prevOW;
            } catch (_) {
            } finally {
              transState.inHook = false;
            }
          } else {
            remainingDraws.push(d);
          }
        }
        bmp._okmDraws = remainingDraws;
        if (remainingDraws.length > 0) nextBmps.push(bmp);
      }
      transState.pendingBitmaps = nextBmps;
    } catch (_) {}
  }

  function installTranslationHooks() {
    if (transState.hooksInstalled) return;
    transState.hooksInstalled = true;
    if (globalScope.Game_System && globalScope.Game_System.prototype && typeof globalScope.Game_System.prototype.mainFontFace === "function") {
      var origMainFontFace = globalScope.Game_System.prototype.mainFontFace;
      globalScope.Game_System.prototype.mainFontFace = function () {
        if (transState.enabled && transState.unifyFont && transState.fontFace) {
          return transState.fontFace;
        }
        return origMainFontFace.apply(this, arguments);
      };
    }
    if (globalScope.Game_Actor && globalScope.Game_Actor.prototype) {
      if (typeof globalScope.Game_Actor.prototype.setName === "function" && !globalScope.Game_Actor.prototype.setName.__okmWrapped) {
        var origActorSetName = globalScope.Game_Actor.prototype.setName;
        var wrappedActorSetName = function () {
          var res = origActorSetName.apply(this, arguments);
          transState.customNameCache.gen++;
          return res;
        };
        wrappedActorSetName.__okmWrapped = true;
        globalScope.Game_Actor.prototype.setName = wrappedActorSetName;
      }
      if (typeof globalScope.Game_Actor.prototype.setup === "function" && !globalScope.Game_Actor.prototype.setup.__okmWrapped) {
        var origActorSetup = globalScope.Game_Actor.prototype.setup;
        var wrappedActorSetup = function () {
          var res = origActorSetup.apply(this, arguments);
          transState.customNameCache.gen++;
          return res;
        };
        wrappedActorSetup.__okmWrapped = true;
        globalScope.Game_Actor.prototype.setup = wrappedActorSetup;
      }
    }
    function translateExpandedEscapeText(out, allowCapture) {
      if (typeof out !== "string" || out === "" || transState.outputs[out]) {
        return out;
      }
      if (isCustomActorName(out)) {
        return out;
      }
      var xlate = allowCapture
        ? function (s) { return translateStr(s, "window.expanded", false); }
        : lookupDictOnly;
      var whole = xlate(out);
      if (whole !== out) {
        return whole;
      }
      if (out.indexOf("\x1b") !== -1) {
        var parts = out.split(/(\x1b(?:[A-Za-z_]+(?:\[[^\]]*\]|<[^>]*>)?|[.!|^<>{}$@\\]))/g);
        var changed = false;
        for (var pi = 0; pi < parts.length; pi++) {
          var part = parts[pi];
          if (!part || part.charAt(0) === "\x1b") continue;
          var trPart = xlate(part);
          if (trPart !== part) {
            parts[pi] = trPart;
            changed = true;
          }
        }
        if (changed) {
          var joined = parts.join("");
          registerTranslatedOutput(out, joined, transState.outputs, transState.dict);
          return joined;
        }
      }
      return out;
    }

    if (globalScope.Window_Base && globalScope.Window_Base.prototype) {
      if (typeof globalScope.Window_Base.prototype.standardFontFace === "function") {
        var origStdFontFace = globalScope.Window_Base.prototype.standardFontFace;
        globalScope.Window_Base.prototype.standardFontFace = function () {
          if (transState.enabled && transState.unifyFont && transState.fontFace) {
            return transState.fontFace;
          }
          return origStdFontFace.apply(this, arguments);
        };
      }
      if (typeof globalScope.Window_Base.prototype.actorName === "function") {
        var origActorName = globalScope.Window_Base.prototype.actorName;
        globalScope.Window_Base.prototype.actorName = function (n) {
          var res = origActorName.apply(this, arguments);
          if (transState.enabled && !transState.inHook && typeof res === "string" && res !== "") {
            if (!isActorCustomizedById(n) && !isCustomActorName(res)) {
              transState.inHook = true;
              try { res = translateStr(res, "window.actorName", false); } finally { transState.inHook = false; }
            }
          }
          return res;
        };
      }
      if (typeof globalScope.Window_Base.prototype.partyMemberName === "function") {
        var origPartyName = globalScope.Window_Base.prototype.partyMemberName;
        globalScope.Window_Base.prototype.partyMemberName = function (n) {
          var res = origPartyName.apply(this, arguments);
          if (transState.enabled && !transState.inHook && typeof res === "string" && res !== "") {
            var memberId = 0;
            try {
              var mems = globalScope.$gameParty && typeof globalScope.$gameParty.members === "function"
                ? globalScope.$gameParty.members()
                : null;
              var mem = Array.isArray(mems) ? mems[Number(n) - 1] : null;
              if (mem) {
                memberId = typeof mem._actorId === "number"
                  ? mem._actorId
                  : (typeof mem.actorId === "function" ? Number(mem.actorId()) : 0);
              }
            } catch (_) {}
            if (!(memberId > 0 && isActorCustomizedById(memberId)) && !isCustomActorName(res)) {
              transState.inHook = true;
              try { res = translateStr(res, "window.partyName", false); } finally { transState.inHook = false; }
            }
          }
          return res;
        };
      }
      if (typeof globalScope.Window_Base.prototype.drawTextEx === "function") {
        var origDrawEx = globalScope.Window_Base.prototype.drawTextEx;
        globalScope.Window_Base.prototype.drawTextEx = function (text, x, y, width) {
          var wasTranslated = false;
          if (transState.enabled && !transState.inHook && typeof text === "string") {
            var rawEx = text;
            wasTranslated = Boolean(transState.outputs[rawEx]);
            if (!wasTranslated) {
              transState.inHook = true;
              try { text = translateStr(text, "drawTextEx", false); } finally { transState.inHook = false; }
              if (text !== rawEx) wasTranslated = true;
            }
          }
          transState.drawTextExDepth++;
          if (wasTranslated) transState.drawTextExTranslatedDepth++;
          try {
            return origDrawEx.call(this, text, x, y, width);
          } finally {
            if (wasTranslated) transState.drawTextExTranslatedDepth--;
            transState.drawTextExDepth--;
          }
        };
      }
      if (typeof globalScope.Window_Base.prototype.convertEscapeCharacters === "function") {
        var origConv = globalScope.Window_Base.prototype.convertEscapeCharacters;
        globalScope.Window_Base.prototype.convertEscapeCharacters = function (text) {
          var rawIn = text;
          var inDrawEx = transState.drawTextExDepth > 0;
          var preTranslated = typeof rawIn === "string" && (
            isKnownTranslatedOutput(rawIn) ||
            (inDrawEx && transState.drawTextExTranslatedDepth > 0)
          );
          var partialTranslatedMulti = !preTranslated && typeof rawIn === "string" && hasAnyTranslatedOutputLine(rawIn);
          if (transState.enabled && !transState.inHook && !inDrawEx && !preTranslated && !partialTranslatedMulti && typeof text === "string") {
            if (text.indexOf("\n") !== -1 && transState.captured.length > 0) {
              var subLines = text.split(/\r?\n/);
              if (subLines.length > 1) {
                var subSet = Object.create(null);
                for (var si = 0; si < subLines.length; si++) subSet[subLines[si]] = true;
                transState.captured = transState.captured.filter(function (c) {
                  if (c && subSet[c.original]) {
                    delete transState.capturedSet[c.original];
                    return false;
                  }
                  return true;
                });
              }
            }
            transState.inHook = true;
            try { text = translateStr(text, "window", false); } finally { transState.inHook = false; }
            if (text !== rawIn) preTranslated = true;
          }
          var out = origConv.call(this, text);
          if (transState.enabled && !transState.inHook && typeof out === "string" && out !== rawIn) {
            if (preTranslated || partialTranslatedMulti) {
              transState.inHook = true;
              try {
                if (out.indexOf("\x1b") !== -1) {
                  out = translateExpandedEscapeText(out, false);
                }
                if (preTranslated) {
                  registerTranslatedOutput(rawIn, out, transState.outputs, transState.dict);
                }
              } finally {
                transState.inHook = false;
              }
            } else if (!transState.outputs[out]) {
              var allowCapture = !hasTranslatableTextOutsideEscapes(rawIn);
              transState.inHook = true;
              try { out = translateExpandedEscapeText(out, allowCapture); } finally { transState.inHook = false; }
            }
          }
          return out;
        };
      }
    }
    if (globalScope.Window_Message && globalScope.Window_Message.prototype && typeof globalScope.Window_Message.prototype.startMessage === "function") {
      var origStartMsg = globalScope.Window_Message.prototype.startMessage;
      globalScope.Window_Message.prototype.startMessage = function () {
        if (globalScope.$gameMessage && typeof globalScope.$gameMessage.allText === "function") {
          try { transState.lastMessageAllRaw = globalScope.$gameMessage.allText() || ""; } catch (_) {}
        }
        return origStartMsg.apply(this, arguments);
      };
    }
    if (globalScope.Bitmap && globalScope.Bitmap.prototype) {
      if (typeof globalScope.Bitmap.prototype.clear === "function") {
        var origBmpClear = globalScope.Bitmap.prototype.clear;
        globalScope.Bitmap.prototype.clear = function () {
          if (!transState.inHook) this._okmDraws = [];
          return origBmpClear.apply(this, arguments);
        };
      }
      if (typeof globalScope.Bitmap.prototype.clearRect === "function") {
        var origBmpClearRect = globalScope.Bitmap.prototype.clearRect;
        globalScope.Bitmap.prototype.clearRect = function () {
          if (!transState.inHook && Array.isArray(this._okmDraws) && this._okmDraws.length > 0) {
            this._okmDraws = [];
          }
          return origBmpClearRect.apply(this, arguments);
        };
      }
      if (typeof globalScope.Bitmap.prototype._makeFontNameText === "function") {
        var origMakeFont = globalScope.Bitmap.prototype._makeFontNameText;
        globalScope.Bitmap.prototype._makeFontNameText = function () {
          if (transState.enabled && transState.unifyFont && transState.fontFace && this.fontFace !== transState.fontFace) {
            var prevFace = this.fontFace;
            this.fontFace = transState.fontFace;
            try {
              return origMakeFont.apply(this, arguments);
            } finally {
              this.fontFace = prevFace;
            }
          }
          return origMakeFont.apply(this, arguments);
        };
      }
      if (typeof globalScope.Bitmap.prototype.drawText === "function") {
        var origDraw = globalScope.Bitmap.prototype.drawText;
        globalScope.Bitmap.prototype.drawText = function (text, x, y, maxWidth, lineHeight, align) {
          if (transState.enabled && !transState.inHook && typeof text === "string") {
            var origBmpText = text;
            transState.inHook = true;
            try { text = translateStr(text, "drawText", false); } finally { transState.inHook = false; }
            if (
              text === origBmpText &&
              origBmpText.replace(/^\s+|\s+$/g, "").length > 1 &&
              !/^\d+$/.test(origBmpText.replace(/^\s+|\s+$/g, "")) &&
              !isCustomActorName(origBmpText)
            ) {
              if (!Array.isArray(this._okmDraws)) this._okmDraws = [];
              if (this._okmDraws.length < 16) {
                this._okmDraws.push({
                  raw: origBmpText,
                  x: x,
                  y: y,
                  maxWidth: maxWidth,
                  lineHeight: lineHeight,
                  align: align,
                  fontSize: this.fontSize,
                  fontBold: this.fontBold,
                  fontItalic: this.fontItalic,
                  textColor: this.textColor,
                  outlineColor: this.outlineColor,
                  outlineWidth: this.outlineWidth,
                });
              }
              if (transState.pendingBitmaps.indexOf(this) === -1) {
                if (transState.pendingBitmaps.length >= 40) transState.pendingBitmaps.shift();
                transState.pendingBitmaps.push(this);
              }
            }
          }
          return origDraw.call(this, text, x, y, maxWidth, lineHeight, align);
        };
      }
    }
    if (globalScope.Game_Message && globalScope.Game_Message.prototype) {
      if (typeof globalScope.Game_Message.prototype.clear === "function") {
        var origClearMsg = globalScope.Game_Message.prototype.clear;
        globalScope.Game_Message.prototype.clear = function () {
          transState.lastMessageLines = [];
          transState.lastMessageRaw = "";
          transState.lastMessageAllRaw = "";
          transState.lastSpeakerRaw = "";
          return origClearMsg.apply(this, arguments);
        };
      }
      if (typeof globalScope.Game_Message.prototype.add === "function") {
        var origAddMsg = globalScope.Game_Message.prototype.add;
        globalScope.Game_Message.prototype.add = function (text) {
          if (transState.enabled && !transState.inHook && typeof text === "string") {
            if (!transState.outputs[text]) {
              transState.lastMessageLines.push(text);
            }
            transState.inHook = true;
            try { text = translateStr(text, "message", true); } finally { transState.inHook = false; }
          }
          return origAddMsg.call(this, text);
        };
      }
      if (typeof globalScope.Game_Message.prototype.setChoices === "function") {
        var origChoices = globalScope.Game_Message.prototype.setChoices;
        globalScope.Game_Message.prototype.setChoices = function (choices, defaultType, cancelType) {
          if (transState.enabled && !transState.inHook && Array.isArray(choices)) {
            transState.inHook = true;
            try {
              var next = [];
              for (var ci = 0; ci < choices.length; ci++) next.push(translateStr(choices[ci], "choice", true));
              choices = next;
            } finally { transState.inHook = false; }
          }
          return origChoices.call(this, choices, defaultType, cancelType);
        };
      }
      if (typeof globalScope.Game_Message.prototype.setSpeakerName === "function") {
        var origSpeaker = globalScope.Game_Message.prototype.setSpeakerName;
        globalScope.Game_Message.prototype.setSpeakerName = function (speakerName) {
          if (transState.enabled && !transState.inHook && typeof speakerName === "string") {
            if (!transState.outputs[speakerName]) transState.lastSpeakerRaw = speakerName;
            transState.inHook = true;
            try { speakerName = translateStr(speakerName, "speaker", true); } finally { transState.inHook = false; }
          }
          return origSpeaker.call(this, speakerName);
        };
      }
    }
    if (globalScope.Game_Interpreter && globalScope.Game_Interpreter.prototype) {
      if (typeof globalScope.Game_Interpreter.prototype.command101 === "function" && !globalScope.Game_Interpreter.prototype.command101.__okmWrapped) {
        var origCmd101 = globalScope.Game_Interpreter.prototype.command101;
        var wrappedCmd101 = function () {
          var res = origCmd101.apply(this, arguments);
          if (res !== false) {
            var curCmd = Array.isArray(this._list) ? this._list[this._index] : null;
            var landedOnChoices = Boolean(curCmd && curCmd.code === 102);
            captureMvmzLookahead(this, landedOnChoices);
          }
          return res;
        };
        wrappedCmd101.__okmWrapped = true;
        globalScope.Game_Interpreter.prototype.command101 = wrappedCmd101;
      }
      if (typeof globalScope.Game_Interpreter.prototype.command102 === "function" && !globalScope.Game_Interpreter.prototype.command102.__okmWrapped) {
        var origCmd102 = globalScope.Game_Interpreter.prototype.command102;
        var wrappedCmd102 = function () {
          var res = origCmd102.apply(this, arguments);
          if (res !== false) {
            captureMvmzLookahead(this, true);
          }
          return res;
        };
        wrappedCmd102.__okmWrapped = true;
        globalScope.Game_Interpreter.prototype.command102 = wrappedCmd102;
      }
    }
    if (globalScope.Game_Map && globalScope.Game_Map.prototype) {
      if (typeof globalScope.Game_Map.prototype.setup === "function" && !globalScope.Game_Map.prototype.setup.__okmWrapped) {
        var origMapSetup = globalScope.Game_Map.prototype.setup;
        var wrappedMapSetup = function () {
          var res = origMapSetup.apply(this, arguments);
          transState.recentShown = [];
          maybePreloadCurrentMap(false);
          return res;
        };
        wrappedMapSetup.__okmWrapped = true;
        globalScope.Game_Map.prototype.setup = wrappedMapSetup;
      }
    }
    if (globalScope.PIXI && globalScope.PIXI.Text && globalScope.PIXI.Text.prototype && typeof Object.getOwnPropertyDescriptor === "function") {
      try {
        var pixiDesc = Object.getOwnPropertyDescriptor(globalScope.PIXI.Text.prototype, "text");
        if (pixiDesc && typeof pixiDesc.set === "function") {
          var origPixiSet = pixiDesc.set;
          Object.defineProperty(globalScope.PIXI.Text.prototype, "text", {
            get: pixiDesc.get,
            set: function (value) {
              if (transState.enabled && !transState.inHook && typeof value === "string") {
                var origPixiVal = value;
                transState.inHook = true;
                try {
                  value = translateStr(value, "pixi.text", false);
                  if (transState.unifyFont && transState.fontFace && this.style) {
                    this.style.fontFamily = transState.fontFace;
                  }
                } finally {
                  transState.inHook = false;
                }
                if (
                  value === origPixiVal &&
                  origPixiVal.replace(/^\s+|\s+$/g, "").length > 1 &&
                  !isCustomActorName(origPixiVal)
                ) {
                  var foundPixi = false;
                  for (var pni = 0; pni < transState.pixiNodes.length; pni++) {
                    if (transState.pixiNodes[pni].node === this) {
                      transState.pixiNodes[pni].orig = origPixiVal;
                      foundPixi = true;
                      break;
                    }
                  }
                  if (!foundPixi) {
                    if (transState.pixiNodes.length >= 80) transState.pixiNodes.shift();
                    transState.pixiNodes.push({ node: this, orig: origPixiVal });
                  }
                }
              }
              return origPixiSet.call(this, value);
            },
            configurable: true,
            enumerable: pixiDesc.enumerable,
          });
        }
      } catch (_) {}
    }
  }

  function decodeEventCommand(cmd) {
    if (!cmd) return "";
    var c = cmd.code;
    var p = cmd.parameters || [];
    if (c === 101) return "显示文字 (" + (p[0] || "无头像") + ")";
    if (c === 401) return "  " + String(p[0] || "");
    if (c === 102) return "显示选项: " + (Array.isArray(p[0]) ? p[0].join(" / ") : "");
    if (c === 111) return "条件分歧 (type=" + p[0] + ", id=" + p[1] + ")";
    if (c === 117) return "公共事件 #" + p[0];
    if (c === 121) return "开关操作 #" + p[0] + "~" + p[1] + " = " + (p[2] === 0 ? "ON" : "OFF");
    if (c === 122) return "变量操作 #" + p[0] + "~" + p[1] + " op=" + p[2];
    if (c === 123) return "独立开关 " + p[0] + " = " + (p[1] === 0 ? "ON" : "OFF");
    if (c === 125) return "增减金钱 " + (p[0] === 0 ? "+" : "-") + p[2];
    if (c === 126) return "增减物品 #" + p[0] + " " + (p[1] === 0 ? "+" : "-") + p[3];
    if (c === 201) return "场所移动 Map#" + p[1] + " (" + p[2] + "," + p[3] + ")";
    if (c === 231) return "显示图片 #" + p[0] + ": " + p[1];
    if (c === 235) return "消除图片 #" + p[0];
    if (c === 355) return "脚本: " + String(p[0] || "");
    return "Code " + c + (p.length ? " " + JSON.stringify(p) : "");
  }

  function decodeCommandList(list) {
    if (!Array.isArray(list)) return [];
    var out = [];
    for (var i = 0; i < Math.min(list.length, 400); i++) {
      var cmd = list[i];
      if (!cmd || cmd.code === 0) continue;
      out.push({
        index: i,
        code: cmd.code,
        indent: cmd.indent || 0,
        summary: decodeEventCommand(cmd),
      });
    }
    return out;
  }

  function safeCloneJson(val, depth, seen, budget) {
    if (!budget) {
      budget = { nodes: 0, maxNodes: 2000, chars: 0, maxChars: 250000 };
    }
    if (depth > 4) return "[MaxDepth]";
    if (val === null || val === undefined) {
      budget.chars += 4;
      return null;
    }
    var t = typeof val;
    if (t === "boolean") {
      budget.chars += 5;
      return val;
    }
    if (t === "number") {
      budget.chars += 8;
      return isFinite(val) ? val : null;
    }
    if (t === "string") {
      if (val.length > SNAPSHOT_MAX_STRING) {
        var truncatedStr = val.slice(0, SNAPSHOT_MAX_STRING) + "... [Truncated " + val.length + " chars]";
        budget.chars += truncatedStr.length;
        return truncatedStr;
      }
      budget.chars += val.length;
      return val;
    }
    if (t === "function") return undefined;
    if (t !== "object") {
      var sVal = String(val);
      if (sVal.length > SNAPSHOT_MAX_STRING) {
        sVal = sVal.slice(0, SNAPSHOT_MAX_STRING) + "... [Truncated " + sVal.length + " chars]";
      }
      budget.chars += sVal.length;
      return sVal;
    }

    var specialSummary = summarizeSpecialObject(val);
    if (specialSummary !== null) {
      budget.chars += specialSummary.length;
      return specialSummary;
    }

    if (budget.nodes >= budget.maxNodes || budget.chars >= budget.maxChars) {
      return "[Truncated:SizeLimit]";
    }
    budget.nodes += 1;

    for (var si = 0; si < seen.length; si++) {
      if (seen[si] === val) return "[Circular]";
    }
    seen.push(val);
    try {
      if (Array.isArray(val)) {
        var arr = [];
        var maxArr = Math.min(val.length, 200);
        for (var i = 0; i < maxArr; i++) {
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
          var cv = safeCloneJson(elem, depth + 1, seen, budget);
          arr.push(cv === undefined ? null : cv);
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
      var maxKeys = Math.min(keys.length, 150);
      for (var k = 0; k < maxKeys; k++) {
        if (budget.nodes >= budget.maxNodes || budget.chars >= budget.maxChars) {
          obj.__truncated__ = "[... +" + (keys.length - k) + " keys]";
          break;
        }
        var key = keys[k];
        if (key.indexOf("__OKM") === 0) continue;
        var propVal;
        try {
          propVal = val[key];
        } catch (_) {
          obj[key] = "[Unreadable]";
          continue;
        }
        budget.chars += key.length + 4;
        var v = safeCloneJson(propVal, depth + 1, seen, budget);
        if (v !== undefined) obj[key] = v;
      }
      return obj;
    } finally {
      seen.pop();
    }
  }

  function serializeActor(actor, dataActor, partyIds) {
    var paramArr = [];
    for (var p = 0; p < 8; p++) paramArr.push(actor.param(p));
    var paramPlus = Array.isArray(actor._paramPlus) ? actor._paramPlus.slice(0, 8) : [0, 0, 0, 0, 0, 0, 0, 0];
    var equips = [];
    if (typeof actor.equips === "function") {
      var eqs = actor.equips();
      for (var ei = 0; ei < eqs.length; ei++) {
        var eq = eqs[ei];
        equips.push({
          slotId: ei,
          id: eq ? eq.id : 0,
          name: eq ? eq.name : "",
          kind: ei === 0 ? "weapon" : "armor",
        });
      }
    }
    var states = [];
    if (typeof actor.states === "function") {
      var sts = actor.states();
      for (var si = 0; si < sts.length; si++) {
        if (sts[si]) states.push({ id: sts[si].id, name: sts[si].name });
      }
    }
    var skills = [];
    if (typeof actor.skills === "function") {
      var sks = actor.skills();
      for (var ski = 0; ski < sks.length; ski++) {
        if (sks[ski]) skills.push({ id: sks[ski].id, name: sks[ski].name });
      }
    }
    return {
      id: actor.actorId(),
      name: actor.name(),
      nickname: actor.nickname ? actor.nickname() : "",
      profile: actor.profile ? actor.profile() : (dataActor && dataActor.profile) || "",
      classId: actor._classId || 1,
      className: actor.currentClass && actor.currentClass() ? actor.currentClass().name : "",
      inParty: Boolean(partyIds[actor.actorId()]),
      level: actor.level,
      maxLevel: actor.maxLevel ? actor.maxLevel() : 99,
      exp: actor.currentExp(),
      hp: actor.hp,
      maxHp: actor.mhp,
      mp: actor.mp,
      maxMp: actor.mmp,
      tp: actor.tp,
      maxTp: actor.maxTp ? actor.maxTp() : 100,
      params: paramArr,
      paramPlus: paramPlus,
      equips: equips,
      states: states,
      skills: skills,
    };
  }

  function safeMapId() {
    try {
      return globalScope.$gameMap && typeof globalScope.$gameMap.mapId === "function"
        ? Number(globalScope.$gameMap.mapId() || 0)
        : 0;
    } catch (_) {
      return 0;
    }
  }

  function safeMapName() {
    try {
      if (!globalScope.$dataMap || !globalScope.$gameMap || typeof globalScope.$gameMap.displayName !== "function") {
        return "";
      }
      return String(globalScope.$gameMap.displayName() || "");
    } catch (_) {
      return "";
    }
  }

  function safeMapWidth() {
    try {
      if (!globalScope.$dataMap || !globalScope.$gameMap || typeof globalScope.$gameMap.width !== "function") {
        return 0;
      }
      return Number(globalScope.$gameMap.width() || 0);
    } catch (_) {
      return 0;
    }
  }

  function safeMapHeight() {
    try {
      if (!globalScope.$dataMap || !globalScope.$gameMap || typeof globalScope.$gameMap.height !== "function") {
        return 0;
      }
      return Number(globalScope.$gameMap.height() || 0);
    } catch (_) {
      return 0;
    }
  }

  function safeMapEvents() {
    try {
      if (!globalScope.$dataMap || !globalScope.$gameMap || typeof globalScope.$gameMap.events !== "function") {
        return [];
      }
      return globalScope.$gameMap.events() || [];
    } catch (_) {
      return [];
    }
  }

  function handleRpc(method, params, notifyFn) {
    params = params || {};
    if (method === "session.ping") {
      var inBattle = Boolean(globalScope.$gameParty && globalScope.$gameParty.inBattle && globalScope.$gameParty.inBattle());
      return { uptimeMs: Date.now() - startedAt, inBattle: inBattle };
    }
    if (method === "state.overview") {
      var sceneName = "";
      if (globalScope.SceneManager && globalScope.SceneManager._scene && globalScope.SceneManager._scene.constructor) {
        sceneName = globalScope.SceneManager._scene.constructor.name || "";
      }
      var playTime = globalScope.$gameSystem && globalScope.$gameSystem.playtime ? globalScope.$gameSystem.playtime() : 0;
      var playTimeStr = globalScope.$gameSystem && globalScope.$gameSystem.playtimeText ? globalScope.$gameSystem.playtimeText() : "";
      return {
        currency: globalScope.$gameParty ? globalScope.$gameParty.gold() : 0,
        mapId: safeMapId(),
        mapName: safeMapName(),
        playerX: globalScope.$gamePlayer ? globalScope.$gamePlayer.x : 0,
        playerY: globalScope.$gamePlayer ? globalScope.$gamePlayer.y : 0,
        sceneName: sceneName,
        playTime: playTime,
        playTimeStr: playTimeStr,
        inBattle: Boolean(globalScope.$gameParty && globalScope.$gameParty.inBattle && globalScope.$gameParty.inBattle()),
        godMode: flags.godMode,
        noEncounter: flags.noEncounter,
        flags: Object.assign({}, flags),
        godSettings: Object.assign({}, godSettings),
        speedRate: speedRate,
        moveSpeedBonus: moveSpeedBonus,
        expRate: expRate,
        fontSizeOffset: fontSizeOffset,
        activeLockCount: locks.filter(function (l) { return l.enabled; }).length,
      };
    }
    if (method === "rm.setFlags") {
      if (params.flags && typeof params.flags === "object") {
        var fKeys = Object.keys(params.flags);
        for (var fk = 0; fk < fKeys.length; fk++) {
          var key = fKeys[fk];
          if (Object.prototype.hasOwnProperty.call(flags, key)) {
            flags[key] = Boolean(params.flags[key]);
          }
        }
        applySystemFlagsToGame();
      }
      if (params.godSettings && typeof params.godSettings === "object") {
        var gKeys = Object.keys(params.godSettings);
        for (var gk = 0; gk < gKeys.length; gk++) {
          var gKey = gKeys[gk];
          if (Object.prototype.hasOwnProperty.call(godSettings, gKey)) {
            godSettings[gKey] = params.godSettings[gKey];
          }
        }
        applyFrameLocks();
      }
      if (params.speedRate !== undefined) speedRate = Math.max(1, Math.min(10, Number(params.speedRate) || 1));
      if (params.moveSpeedBonus !== undefined) moveSpeedBonus = Math.max(-3, Math.min(5, Number(params.moveSpeedBonus) || 0));
      if (params.expRate !== undefined) expRate = Math.max(0.1, Math.min(100, Number(params.expRate) || 1));
      if (params.fontSizeOffset !== undefined) fontSizeOffset = Math.max(-12, Math.min(12, Number(params.fontSizeOffset) || 0));
      return {
        flags: Object.assign({}, flags),
        godSettings: Object.assign({}, godSettings),
        speedRate: speedRate,
        moveSpeedBonus: moveSpeedBonus,
        expRate: expRate,
        fontSizeOffset: fontSizeOffset,
      };
    }
    if (method === "rm.scenePush") {
      if (!globalScope.SceneManager) throw { code: -32002, message: "SceneManager not ready" };
      var sc = String(params.scene || "");
      if (sc === "pop") {
        if (globalScope.SceneManager.pop) globalScope.SceneManager.pop();
        return { ok: true };
      }
      var sceneMap = {
        status: globalScope.Scene_Status,
        equip: globalScope.Scene_Equip,
        skill: globalScope.Scene_Skill,
        item: globalScope.Scene_Item,
        menu: globalScope.Scene_Menu,
        load: globalScope.Scene_Load,
        save: globalScope.Scene_Save,
        options: globalScope.Scene_Options,
        debug: globalScope.Scene_Debug,
      };
      var ctor = sceneMap[sc];
      if (!ctor) throw { code: -32004, message: "Scene not available: " + sc };
      globalScope.SceneManager.push(ctor);
      return { ok: true };
    }
    if (method === "rm.recovery") {
      var rec = String(params.action || "");
      if (rec === "clearPictures" && globalScope.$gameScreen && globalScope.$gameScreen.clearPictures) {
        globalScope.$gameScreen.clearPictures();
      } else if (rec === "clearEvent" && globalScope.$gameMap && globalScope.$gameMap._interpreter) {
        globalScope.$gameMap._interpreter.clear();
        if (globalScope.$gameTemp && globalScope.$gameTemp.clearCommonEvent) {
          globalScope.$gameTemp.clearCommonEvent();
        }
      } else if (rec === "clearMoveRoute" && globalScope.$gamePlayer) {
        globalScope.$gamePlayer._moveRouteForcing = false;
        globalScope.$gamePlayer._moveRoute = null;
      } else if (rec === "closeWindows" && globalScope.SceneManager && globalScope.SceneManager._scene && globalScope.SceneManager._scene._windowLayer) {
        var children = globalScope.SceneManager._scene._windowLayer.children || [];
        for (var ci = 0; ci < children.length; ci++) {
          if (children[ci] && typeof children[ci].close === "function") children[ci].close();
        }
      } else if (rec === "gotoTitle" && globalScope.SceneManager && globalScope.Scene_Title) {
        globalScope.SceneManager.goto(globalScope.Scene_Title);
      } else if (rec === "gotoMap" && globalScope.SceneManager && globalScope.Scene_Map) {
        globalScope.SceneManager.goto(globalScope.Scene_Map);
      } else if (rec === "fadeIn" && globalScope.$gameScreen && globalScope.$gameScreen.startFadeIn) {
        globalScope.$gameScreen.startFadeIn(15);
      } else if (rec === "fixFreeze") {
        if (globalScope.$gameMap && globalScope.$gameMap._interpreter) globalScope.$gameMap._interpreter.clear();
        if (globalScope.$gamePlayer) {
          globalScope.$gamePlayer._moveRouteForcing = false;
          globalScope.$gamePlayer._moveRoute = null;
        }
        if (globalScope.$gameMessage && globalScope.$gameMessage.clear) globalScope.$gameMessage.clear();
      } else if (rec === "resetBgm" && globalScope.AudioManager && globalScope.AudioManager.stopAll) {
        globalScope.AudioManager.stopAll();
      } else if (rec === "openDevTools") {
        try {
          if (globalScope.nw && globalScope.nw.Window) {
            globalScope.nw.Window.get().showDevTools();
          }
        } catch (_) {}
      } else if (rec === "fixGlobalInfo" && globalScope.DataManager && globalScope.DataManager.saveGlobalInfo) {
        var gInfo = globalScope.DataManager.loadGlobalInfo ? globalScope.DataManager.loadGlobalInfo() : [];
        if (Array.isArray(gInfo)) {
          globalScope.DataManager.saveGlobalInfo(gInfo.filter(function (x) { return x === null || typeof x === "object"; }));
        }
      }
      return { ok: true };
    }
    if (method === "rm.currentEvent") {
      var interp = globalScope.$gameMap && globalScope.$gameMap._interpreter;
      if (!interp || !interp._list) return { active: false, eventId: 0, commands: [] };
      return {
        active: true,
        eventId: interp._eventId || 0,
        mapId: interp._mapId || 0,
        index: interp._index || 0,
        commands: decodeCommandList(interp._list),
      };
    }
    if (method === "currency.set") {
      if (!globalScope.$gameParty) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      globalScope.$gameParty._gold = Math.max(0, Number(params.value) || 0);
      return { currency: globalScope.$gameParty.gold() };
    }
    if (method === "inventory.list") {
      var pool = getDataPool(params.kind || "item");
      var ownedOnly = Boolean(params.ownedOnly);
      var q = String(params.query || "").toLowerCase();
      var offset = Number(params.offset || 0);
      var limit = Math.min(2000, Number(params.limit || 1000));
      var all = [];
      for (var i = 1; i < pool.length; i++) {
        var it = pool[i];
        if (!it) continue;
        var nm = it.name || "";
        var count = globalScope.$gameParty ? globalScope.$gameParty.numItems(it) : 0;
        if (ownedOnly && count <= 0) continue;
        if (q && nm.toLowerCase().indexOf(q) === -1 && String(it.id).indexOf(q) === -1) continue;
        all.push({
          id: it.id,
          name: nm,
          description: it.description || "",
          count: count,
          iconIndex: it.iconIndex || 0,
        });
      }
      return { total: all.length, entries: all.slice(offset, offset + limit) };
    }
    if (method === "inventory.set") {
      if (!globalScope.$gameParty) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      var kindS = params.kind || "item";
      var poolS = getDataPool(kindS);
      var itemS = poolS[Number(params.id)];
      if (!itemS) throw { code: -32004, message: "invalid item id" };
      var targetCount = Math.max(0, Math.round(Number(params.count) || 0));
      var setRes = setItemCountExact(kindS, itemS, targetCount);
      return {
        ok: true,
        count: setRes.count,
        requested: setRes.requested,
        clamped: setRes.clamped,
        fallbackUsed: setRes.fallbackUsed,
      };
    }
    if (method === "inventory.unlockAll") {
      if (!globalScope.$gameParty) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      var kindU = params.kind || "item";
      var poolU = getDataPool(kindU);
      var cU = Math.max(1, Number(params.count) || 99);
      for (var j = 1; j < poolU.length; j++) {
        var itU = poolU[j];
        if (!itU || !itU.name) continue;
        var curU = globalScope.$gameParty.numItems(itU);
        if (curU < cU) setItemCountExact(kindU, itU, cU);
      }
      return { ok: true };
    }
    if (method === "actors.list") {
      if (!globalScope.$gameActors) return [];
      var dataActors = globalScope.$dataActors || [];
      var partyIds = {};
      var members = globalScope.$gameParty ? globalScope.$gameParty.members() : [];
      for (var m = 0; m < members.length; m++) partyIds[members[m].actorId()] = true;
      var out = [];
      for (var a = 1; a < dataActors.length; a++) {
        if (!dataActors[a]) continue;
        var actor = globalScope.$gameActors.actor(a);
        if (!actor) continue;
        out.push(serializeActor(actor, dataActors[a], partyIds));
      }
      return out;
    }
    if (method === "actors.meta") {
      function mapPool(poolArr) {
        var res = [];
        for (var i = 1; i < (poolArr ? poolArr.length : 0); i++) {
          if (poolArr[i] && poolArr[i].name) res.push({ id: poolArr[i].id || i, name: poolArr[i].name });
        }
        return res;
      }
      return {
        classes: mapPool(globalScope.$dataClasses),
        states: mapPool(globalScope.$dataStates),
        skills: mapPool(globalScope.$dataSkills),
        weapons: mapPool(globalScope.$dataWeapons),
        armors: mapPool(globalScope.$dataArmors),
      };
    }
    if (method === "actors.patch") {
      if (!globalScope.$gameActors) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      var actorId = Number(params.actorId);
      var act = globalScope.$gameActors.actor(actorId);
      if (!act) throw { code: -32004, message: "invalid actorId" };
      if (params.name !== undefined && act.setName) act.setName(String(params.name));
      if (params.nickname !== undefined && act.setNickname) act.setNickname(String(params.nickname));
      if (params.profile !== undefined && act.setProfile) act.setProfile(String(params.profile));
      if (params.classId !== undefined && act.changeClass) act.changeClass(Number(params.classId), false);
      if (params.inParty !== undefined && globalScope.$gameParty) {
        if (params.inParty && globalScope.$gameParty.addActor) globalScope.$gameParty.addActor(actorId);
        else if (!params.inParty && globalScope.$gameParty.removeActor) globalScope.$gameParty.removeActor(actorId);
      }
      if (params.hp !== undefined) act.setHp(Number(params.hp));
      if (params.mp !== undefined) act.setMp(Number(params.mp));
      if (params.tp !== undefined) act.setTp(Number(params.tp));
      if (params.level !== undefined) act.changeLevel(Number(params.level), false);
      if (params.exp !== undefined) act.changeExp(Number(params.exp), false);
      if (params.paramOffsets) {
        var keys = Object.keys(params.paramOffsets);
        for (var pk = 0; pk < keys.length; pk++) {
          var pid = Number(keys[pk]);
          act.addParam(pid, Number(params.paramOffsets[keys[pk]]));
        }
      }
      if (Array.isArray(params.paramPlus) && Array.isArray(act._paramPlus)) {
        for (var pp = 0; pp < Math.min(8, params.paramPlus.length); pp++) {
          act._paramPlus[pp] = Number(params.paramPlus[pp]) || 0;
        }
        if (act.refresh) act.refresh();
      }
      if (params.equipSlot !== undefined && params.equipItemId !== undefined && act.forceChangeEquip) {
        var slotIdx = Number(params.equipSlot);
        var eqId = Number(params.equipItemId);
        var eqObj = eqId <= 0 ? null : (slotIdx === 0 ? (globalScope.$dataWeapons || [])[eqId] : (globalScope.$dataArmors || [])[eqId]);
        act.forceChangeEquip(slotIdx, eqObj || null);
      }
      return { ok: true };
    }
    if (method === "actors.setSkill") {
      if (!globalScope.$gameActors) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      var actSk = globalScope.$gameActors.actor(Number(params.actorId));
      if (!actSk) throw { code: -32004, message: "invalid actorId" };
      if (params.learned) actSk.learnSkill(Number(params.skillId));
      else actSk.forgetSkill(Number(params.skillId));
      return { ok: true };
    }
    if (method === "actors.setState") {
      if (!globalScope.$gameActors) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      var actSt = globalScope.$gameActors.actor(Number(params.actorId));
      if (!actSt) throw { code: -32004, message: "invalid actorId" };
      if (params.active) actSt.addState(Number(params.stateId));
      else actSt.removeState(Number(params.stateId));
      return { ok: true };
    }
    if (method === "switches.list") {
      var swNames = (globalScope.$dataSystem && globalScope.$dataSystem.switches) || [];
      var swData = (globalScope.$gameSwitches && globalScope.$gameSwitches._data) || [];
      var swMax = Math.max(swNames.length, swData.length || 0);
      var swOff = Number(params.offset || 1);
      var swLim = Number(params.limit || 200);
      var swQ = String(params.query || "").toLowerCase();
      var hasSwFilter = typeof params.valueFilter === "boolean";
      var swFilterVal = Boolean(params.valueFilter);
      var swIds = Array.isArray(params.ids) ? params.ids : null;
      var swEntries = [];
      function pushSwitch(si) {
        if (si < 1 || si >= swMax) return;
        var sn = swNames[si] || "";
        var sv = globalScope.$gameSwitches ? Boolean(globalScope.$gameSwitches.value(si)) : false;
        if (hasSwFilter && sv !== swFilterVal) return;
        if (swQ) {
          var svText = sv ? "on true" : "off false";
          if (sn.toLowerCase().indexOf(swQ) === -1 && String(si).indexOf(swQ) === -1 && svText.indexOf(swQ) === -1) return;
        }
        swEntries.push({ id: si, name: sn, value: sv });
      }
      if (swIds) {
        var seenSw = {};
        for (var ski = 0; ski < swIds.length; ski++) {
          var swId = Number(swIds[ski]);
          if (seenSw[swId]) continue;
          seenSw[swId] = true;
          pushSwitch(swId);
        }
      } else {
        for (var si = 1; si < swMax; si++) {
          pushSwitch(si);
        }
      }
      var swStart = Math.max(0, swOff - 1);
      return { total: swEntries.length, entries: swEntries.slice(swStart, swStart + swLim) };
    }
    if (method === "switches.set") {
      if (!globalScope.$gameSwitches) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      globalScope.$gameSwitches.setValue(Number(params.id), Boolean(params.value));
      return { ok: true };
    }
    if (method === "variables.list") {
      var varNames = (globalScope.$dataSystem && globalScope.$dataSystem.variables) || [];
      var varData = (globalScope.$gameVariables && globalScope.$gameVariables._data) || [];
      var varMax = Math.max(varNames.length, varData.length || 0);
      var vOff = Number(params.offset || 1);
      var vLim = Number(params.limit || 200);
      var vQ = String(params.query || "").toLowerCase();
      var hasValFilter = params.valueFilter !== undefined && params.valueFilter !== null && String(params.valueFilter) !== "";
      var targetNum = hasValFilter ? Number(params.valueFilter) : NaN;
      var targetIsNum = hasValFilter && isFinite(targetNum);
      var targetStr = hasValFilter ? String(params.valueFilter) : "";
      var vIds = Array.isArray(params.ids) ? params.ids : null;
      var vEntries = [];
      function pushVar(vi) {
        if (vi < 1 || vi >= varMax) return;
        var vn = varNames[vi] || "";
        var vv = globalScope.$gameVariables ? globalScope.$gameVariables.value(vi) : 0;
        if (hasValFilter) {
          if (targetIsNum) {
            if (Number(vv) !== targetNum) return;
          } else if (String(vv) !== targetStr) {
            return;
          }
        }
        if (vQ) {
          var vvStr = String(vv).toLowerCase();
          if (vn.toLowerCase().indexOf(vQ) === -1 && String(vi).indexOf(vQ) === -1 && vvStr.indexOf(vQ) === -1) return;
        }
        vEntries.push({ id: vi, name: vn, value: vv });
      }
      if (vIds) {
        var seenV = {};
        for (var vki = 0; vki < vIds.length; vki++) {
          var vId = Number(vIds[vki]);
          if (seenV[vId]) continue;
          seenV[vId] = true;
          pushVar(vId);
        }
      } else {
        for (var vi = 1; vi < varMax; vi++) {
          pushVar(vi);
        }
      }
      var vStart = Math.max(0, vOff - 1);
      return { total: vEntries.length, entries: vEntries.slice(vStart, vStart + vLim) };
    }
    if (method === "variables.set") {
      if (!globalScope.$gameVariables) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      var rawV = params.value;
      var finalV = typeof rawV === "string" && (rawV === "" || isNaN(Number(rawV))) ? rawV : Number(rawV);
      globalScope.$gameVariables.setValue(Number(params.id), finalV);
      return { ok: true };
    }
    if (method === "selfSwitches.list") {
      var mapId = Number(params.mapId !== undefined ? params.mapId : (globalScope.$gameMap ? globalScope.$gameMap.mapId() : 1));
      var ssData = (globalScope.$gameSelfSwitches && globalScope.$gameSelfSwitches._data) || {};
      var ssList = [];
      var ssKeys = Object.keys(ssData);
      for (var sk = 0; sk < ssKeys.length; sk++) {
        var parts = ssKeys[sk].split(",");
        if (parts.length === 3 && (mapId === 0 || Number(parts[0]) === mapId)) {
          ssList.push({ mapId: Number(parts[0]), eventId: Number(parts[1]), key: parts[2], value: Boolean(ssData[ssKeys[sk]]) });
        }
      }
      return { mapId: mapId, entries: ssList };
    }
    if (method === "selfSwitches.set") {
      if (!globalScope.$gameSelfSwitches) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      globalScope.$gameSelfSwitches.setValue([Number(params.mapId), Number(params.eventId), String(params.key)], Boolean(params.value));
      return { ok: true };
    }
    if (method === "map.info") {
      var curMapId = safeMapId();
      var maps = [];
      var mapInfos = globalScope.$dataMapInfos || [];
      for (var mi = 1; mi < mapInfos.length; mi++) {
        if (mapInfos[mi]) maps.push({ id: mi, name: mapInfos[mi].name || ("Map " + mi) });
      }
      var evs = [];
      var gameEvs = safeMapEvents();
      for (var ge = 0; ge < gameEvs.length; ge++) {
        var ev = gameEvs[ge];
        if (!ev) continue;
        var dEv = ev.event ? ev.event() : null;
        evs.push({
          id: ev.eventId ? ev.eventId() : (dEv ? dEv.id : ge),
          name: dEv ? (dEv.name || "") : "",
          note: dEv ? (dEv.note || "") : "",
          x: ev.x,
          y: ev.y,
          pageCount: dEv && dEv.pages ? dEv.pages.length : 0,
        });
      }
      return {
        mapId: curMapId,
        mapName: safeMapName(),
        width: safeMapWidth(),
        height: safeMapHeight(),
        playerX: globalScope.$gamePlayer ? globalScope.$gamePlayer.x : 0,
        playerY: globalScope.$gamePlayer ? globalScope.$gamePlayer.y : 0,
        through: flags.through,
        maps: maps,
        events: evs,
      };
    }
    if (method === "map.eventDetail") {
      if (!globalScope.$gameMap || !globalScope.$gameMap.event) throw { code: -32002, message: "Map not loaded" };
      var evId = Number(params.eventId);
      var evObj = globalScope.$gameMap.event(evId);
      if (!evObj) throw { code: -32004, message: "invalid eventId" };
      var dataEv = evObj.event ? evObj.event() : {};
      var curMap = globalScope.$gameMap.mapId();
      var ssState = {};
      var ssLetters = ["A", "B", "C", "D"];
      for (var li = 0; li < ssLetters.length; li++) {
        var lt = ssLetters[li];
        ssState[lt] = globalScope.$gameSelfSwitches ? Boolean(globalScope.$gameSelfSwitches.value([curMap, evId, lt])) : false;
      }
      var pages = [];
      var rawPages = dataEv.pages || [];
      for (var pi = 0; pi < rawPages.length; pi++) {
        var pg = rawPages[pi];
        pages.push({
          pageIndex: pi,
          conditions: pg.conditions || {},
          commands: decodeCommandList(pg.list),
        });
      }
      return {
        id: evId,
        mapId: curMap,
        name: dataEv.name || "",
        note: dataEv.note || "",
        x: evObj.x,
        y: evObj.y,
        selfSwitches: ssState,
        pages: pages,
      };
    }
    if (method === "map.teleport") {
      if (!globalScope.$gamePlayer) throw { code: -32002, message: "Player not ready" };
      var tMap = Number(params.mapId || (globalScope.$gameMap ? globalScope.$gameMap.mapId() : 1));
      var tx = Number(params.x || 0);
      var ty = Number(params.y || 0);
      if (globalScope.$gameMap && tMap === globalScope.$gameMap.mapId()) {
        globalScope.$gamePlayer.locate(tx, ty);
      } else if (globalScope.$gamePlayer.reserveTransfer) {
        globalScope.$gamePlayer.reserveTransfer(tMap, tx, ty, 2, 0);
      }
      return { ok: true };
    }
    if (method === "map.toggleAllSelfSwitches") {
      if (!globalScope.$gameSelfSwitches || !globalScope.$gameMap) throw { code: -32002, message: "Map not ready" };
      var curM = globalScope.$gameMap.mapId();
      var val = Boolean(params.value);
      var mapEvs = globalScope.$gameMap.events ? globalScope.$gameMap.events() : [];
      var letters = ["A", "B", "C", "D"];
      for (var ei2 = 0; ei2 < mapEvs.length; ei2++) {
        var id2 = mapEvs[ei2].eventId ? mapEvs[ei2].eventId() : 0;
        if (!id2) continue;
        for (var l2 = 0; l2 < letters.length; l2++) {
          globalScope.$gameSelfSwitches.setValue([curM, id2, letters[l2]], val);
        }
      }
      return { ok: true };
    }
    if (method === "map.runEvent") {
      if (!globalScope.$gameMap || !globalScope.$gameMap.event) throw { code: -32002, message: "Map not ready" };
      var rEv = globalScope.$gameMap.event(Number(params.eventId));
      if (!rEv) throw { code: -32004, message: "invalid eventId" };
      if (rEv.start) rEv.start();
      return { ok: true };
    }
    if (method === "commonEvents.list") {
      var ces = globalScope.$dataCommonEvents || [];
      var cq = String(params.query || "").toLowerCase();
      var ceOut = [];
      for (var ci2 = 1; ci2 < ces.length; ci2++) {
        var ce = ces[ci2];
        if (!ce) continue;
        var cName = ce.name || "";
        if (cq && cName.toLowerCase().indexOf(cq) === -1 && String(ce.id || ci2).indexOf(cq) === -1) continue;
        ceOut.push({
          id: ce.id || ci2,
          name: cName,
          trigger: ce.trigger || 0,
          switchId: ce.switchId || 0,
          commandCount: Array.isArray(ce.list) ? ce.list.length : 0,
        });
      }
      return { total: ceOut.length, entries: ceOut };
    }
    if (method === "commonEvents.detail") {
      var ces2 = globalScope.$dataCommonEvents || [];
      var ce2 = ces2[Number(params.id)];
      if (!ce2) throw { code: -32004, message: "invalid common event id" };
      return {
        id: ce2.id || Number(params.id),
        name: ce2.name || "",
        commands: decodeCommandList(ce2.list),
      };
    }
    if (method === "commonEvents.run") {
      if (!globalScope.$gameTemp || !globalScope.$gameTemp.reserveCommonEvent) throw { code: -32002, message: "Game not ready" };
      globalScope.$gameTemp.reserveCommonEvent(Number(params.id));
      return { ok: true };
    }
    if (method === "data.snapshot") {
      var scName = "";
      if (globalScope.SceneManager && globalScope.SceneManager._scene && globalScope.SceneManager._scene.constructor) {
        scName = globalScope.SceneManager._scene.constructor.name || "";
      }
      var remainingNodes = SNAPSHOT_GLOBAL_MAX_NODES;
      var remainingChars = SNAPSHOT_GLOBAL_MAX_CHARS;
      function cloneWithBranchBudget(val, capNodes, capChars) {
        if (remainingNodes <= 0 || remainingChars <= 0) {
          return "[Truncated:SizeLimit]";
        }
        var b = {
          nodes: 0,
          maxNodes: Math.min(capNodes, remainingNodes),
          chars: 0,
          maxChars: Math.min(capChars, remainingChars),
        };
        var cloned = safeCloneJson(val, 0, [], b);
        remainingNodes = Math.max(0, remainingNodes - b.nodes);
        remainingChars = Math.max(0, remainingChars - b.chars);
        return cloned;
      }

      var rawContents = null;
      if (globalScope.DataManager && typeof globalScope.DataManager.makeSaveContents === "function" && globalScope.$gameParty) {
        try {
          rawContents = globalScope.DataManager.makeSaveContents();
        } catch (_) {}
      }
      if (!rawContents || typeof rawContents !== "object") {
        rawContents = {
          system: globalScope.$gameSystem,
          party: globalScope.$gameParty,
          switches: globalScope.$gameSwitches ? globalScope.$gameSwitches._data : [],
          variables: globalScope.$gameVariables ? globalScope.$gameVariables._data : [],
        };
      }

      var contents = {};
      var priorityKeys = [
        "party",
        "actors",
        "variables",
        "switches",
        "selfSwitches",
        "system",
        "map",
        "player",
        "screen",
        "timer",
      ];
      var visitedContentKeys = Object.create(null);
      for (var pki = 0; pki < priorityKeys.length; pki++) {
        var pk = priorityKeys[pki];
        if (Object.prototype.hasOwnProperty.call(rawContents, pk)) {
          visitedContentKeys[pk] = true;
          try {
            contents[pk] = cloneWithBranchBudget(rawContents[pk], 1800, 220000);
          } catch (_) {
            contents[pk] = "[Unreadable]";
          }
        }
      }
      var allContentKeys = [];
      try {
        allContentKeys = Object.keys(rawContents);
      } catch (_) {}
      for (var cki = 0; cki < allContentKeys.length && cki < 150; cki++) {
        var ck = allContentKeys[cki];
        if (visitedContentKeys[ck] || ck.indexOf("__OKM") === 0) continue;
        try {
          contents[ck] = cloneWithBranchBudget(rawContents[ck], 1800, 220000);
        } catch (_) {
          contents[ck] = "[Unreadable]";
        }
      }

      var globalInfo = [];
      try {
        var rawGlobalInfo = null;
        if (globalScope.DataManager && typeof globalScope.DataManager.loadGlobalInfo === "function") {
          rawGlobalInfo = globalScope.DataManager.loadGlobalInfo();
        } else if (globalScope.DataManager && globalScope.DataManager._globalInfo) {
          rawGlobalInfo = globalScope.DataManager._globalInfo;
        }
        if (rawGlobalInfo !== null && rawGlobalInfo !== undefined) {
          globalInfo = cloneWithBranchBudget(rawGlobalInfo, 1000, 120000);
        }
      } catch (_) {}

      var configSnap = {};
      if (globalScope.ConfigManager) {
        try {
          configSnap = cloneWithBranchBudget(globalScope.ConfigManager, 1000, 120000);
        } catch (_) {}
      }

      return {
        sceneName: scName,
        mapName: safeMapName(),
        playTime: globalScope.$gameSystem && globalScope.$gameSystem.playtime ? globalScope.$gameSystem.playtime() : 0,
        playTimeStr: globalScope.$gameSystem && globalScope.$gameSystem.playtimeText ? globalScope.$gameSystem.playtimeText() : "",
        contents: contents,
        globalInfo: globalInfo,
        config: configSnap,
      };
    }
    if (method === "data.applyPatch") {
      if (isSnapshotPlaceholder(params.value)) {
        throw { code: -32602, message: "cannot patch read-only truncated/summary placeholder" };
      }
      var pathStr = String(params.path || "");
      var parts = pathStr.split(".");
      if (parts.length < 2) throw { code: -32602, message: "invalid data path" };
      var rootMap = {
        contents: {
          system: globalScope.$gameSystem,
          screen: globalScope.$gameScreen,
          timer: globalScope.$gameTimer,
          switches: globalScope.$gameSwitches,
          variables: globalScope.$gameVariables,
          selfSwitches: globalScope.$gameSelfSwitches,
          actors: globalScope.$gameActors,
          party: globalScope.$gameParty,
          map: globalScope.$gameMap,
          player: globalScope.$gamePlayer,
        },
        config: globalScope.ConfigManager,
      };
      var curObj = rootMap[parts[0]];
      for (var pi2 = 1; pi2 < parts.length - 1; pi2++) {
        if (!curObj) break;
        curObj = curObj[parts[pi2]];
      }
      var leafKey = parts[parts.length - 1];
      if (!curObj || typeof curObj !== "object") throw { code: -32004, message: "target path not writable: " + pathStr };
      curObj[leafKey] = params.value;
      return { ok: true };
    }
    if (method === "lock.list") {
      return locks;
    }
    if (method === "lock.set") {
      var rule = params.rule;
      locks = locks.filter(function (l) { return l.id !== rule.id; });
      locks.push(rule);
      applyFrameLocks();
      return { ok: true };
    }
    if (method === "lock.remove") {
      locks = locks.filter(function (l) { return l.id !== params.id; });
      return { ok: true };
    }
    if (method === "battle.setFlags") {
      if (params.godMode !== undefined) flags.godMode = Boolean(params.godMode);
      if (params.noEncounter !== undefined) flags.noEncounter = Boolean(params.noEncounter);
      return { godMode: flags.godMode, noEncounter: flags.noEncounter };
    }
    if (method === "battle.action") {
      if (!globalScope.$gameParty) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      var action = params.action;
      if (action === "recoverParty") {
        var pMembers = globalScope.$gameParty.members();
        for (var pm2 = 0; pm2 < pMembers.length; pm2++) pMembers[pm2].recoverAll();
        return { ok: true };
      }
      if (action === "partyHp1" || action === "partyHp0") {
        var valP = action === "partyHp1" ? 1 : 0;
        var pMembers2 = globalScope.$gameParty.members();
        for (var pm3 = 0; pm3 < pMembers2.length; pm3++) pMembers2[pm3].setHp(valP);
        return { ok: true };
      }
      if (!globalScope.$gameParty.inBattle()) {
        throw { code: -32003, message: "not in battle" };
      }
      if (action === "enemiesHp1" || action === "enemiesHpMax") {
        var enemies = globalScope.$gameTroop ? globalScope.$gameTroop.members() : [];
        for (var ei3 = 0; ei3 < enemies.length; ei3++) {
          enemies[ei3].setHp(action === "enemiesHp1" ? 1 : enemies[ei3].mhp);
        }
        return { ok: true };
      }
      if (action === "win") globalScope.BattleManager.processVictory();
      else if (action === "escape") globalScope.BattleManager.processAbort();
      else if (action === "lose") globalScope.BattleManager.processDefeat();
      return { ok: true };
    }
    if (method === "battle.enemies.list") {
      if (!globalScope.$gameTroop || !globalScope.$gameParty || !globalScope.$gameParty.inBattle()) return [];
      return globalScope.$gameTroop.members().map(function (e, idx) {
        return {
          index: idx,
          enemyId: e.enemyId(),
          name: e.name(),
          hp: e.hp,
          maxHp: e.mhp,
          mp: e.mp,
          maxMp: e.mmp,
          alive: e.isAlive(),
        };
      });
    }
    if (method === "battle.enemies.patch") {
      if (!globalScope.$gameTroop) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      var enemy = globalScope.$gameTroop.members()[Number(params.index)];
      if (!enemy) throw { code: -32004, message: "invalid enemy index" };
      if (params.hp !== undefined) enemy.setHp(Number(params.hp));
      if (params.mp !== undefined) enemy.setMp(Number(params.mp));
      return { ok: true };
    }
    if (method === "translation.configure") {
      var prevEnabled = transState.enabled;
      var prevCapture = transState.captureUntranslated;
      if (params.enabled !== undefined) transState.enabled = Boolean(params.enabled);
      if (params.captureUntranslated !== undefined) transState.captureUntranslated = Boolean(params.captureUntranslated);
      if (params.maxCaptured !== undefined) transState.maxCaptured = Math.max(100, Number(params.maxCaptured) || 2000);
      if (params.unifyFont !== undefined) transState.unifyFont = Boolean(params.unifyFont);
      if (typeof params.fontFace === "string" && params.fontFace.trim()) transState.fontFace = params.fontFace.trim();
      applyLookaheadConfig(params, prevEnabled, prevCapture);
      if (transState.enabled) {
        installTranslationHooks();
        refreshOpenWindows(null);
        maybePreloadCurrentMap(false);
      } else if (transState.hooksInstalled) {
        refreshOpenWindows(null);
      }
      syncWindowTitle();
      return {
        enabled: transState.enabled,
        captureUntranslated: transState.captureUntranslated,
        unifyFont: transState.unifyFont,
        fontFace: transState.fontFace,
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
      var keys = Object.keys(incoming);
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
        var stCount = 0;
        for (var si = 0; si < keys.length; si++) {
          var sk = keys[si];
          var sv = incoming[sk];
          if (typeof sk === "string" && typeof sv === "string" && sv !== "") {
            transState.staged.dict[sk] = sv;
            registerNumTemplate(sk, sv, transState.staged.numTemplates);
            registerTranslatedOutput(sk, sv, transState.staged.outputs, transState.staged.dict);
            stCount++;
          }
        }
        if (params.commit) {
          var nextStaged = transState.staged;
          transState.dict = nextStaged.dict;
          transState.numTemplates = nextStaged.numTemplates;
          transState.outputs = nextStaged.outputs;
          transState.staged = null;
          if (transState.enabled && !silent) {
            refreshOpenWindows(null);
          }
          return { ok: true, added: stCount, committed: true, dictSize: Object.keys(transState.dict).length };
        }
        return {
          ok: true,
          added: stCount,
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
      var count = 0;
      for (var ti = 0; ti < keys.length; ti++) {
        var tk = keys[ti];
        var tv = incoming[tk];
        if (typeof tk === "string" && typeof tv === "string" && tv !== "") {
          transState.dict[tk] = tv;
          registerNumTemplate(tk, tv);
          registerTranslatedOutput(tk, tv, transState.outputs, transState.dict);
          count++;
        }
      }
      if (count > 0 && transState.enabled && !silent) {
        refreshOpenWindows(incoming);
      }
      return { ok: true, added: count, dictSize: Object.keys(transState.dict).length };
    }
    if (method === "translation.pollCaptured") {
      if (transState.enabled && transState.captureUntranslated && transState.preloadScene) {
        maybePreloadCurrentMap(false);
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
      function pushExt(s, ctx) {
        if (typeof s !== "string") return;
        var tr = s.replace(/^\s+|\s+$/g, "");
        if (!tr || /^\d+$/.test(tr)) return;
        if (!extSeen[s]) {
          extSeen[s] = true;
          extItems.push({ original: s, context: ctx });
        }
      }
      function extractEventCommands(cmds, ctx) {
        if (!Array.isArray(cmds)) return;
        for (var ci = 0; ci < cmds.length; ci++) {
          var cmd = cmds[ci];
          if (!cmd) continue;
          var code = cmd.code;
          var p = Array.isArray(cmd.parameters) ? cmd.parameters : [];
          if (code === 101) {
            if (typeof p[4] === "string") pushExt(p[4], ctx + " speaker");
          } else if (code === 401) {
            var lines = [];
            while (ci < cmds.length && cmds[ci] && cmds[ci].code === 401) {
              var lp = Array.isArray(cmds[ci].parameters) ? cmds[ci].parameters : [];
              if (typeof lp[0] === "string") lines.push(lp[0]);
              ci++;
            }
            if (lines.length > 1) pushExt(lines.join("\n"), ctx);
            for (var li = 0; li < lines.length; li++) pushExt(lines[li], ctx);
            ci--;
          } else if (code === 102) {
            var choices = Array.isArray(p[0]) ? p[0] : [];
            for (var chi = 0; chi < choices.length; chi++) {
              if (typeof choices[chi] === "string") pushExt(choices[chi], ctx + " choice");
            }
          } else if (code === 405) {
            if (typeof p[0] === "string") pushExt(p[0], ctx);
          } else if (code === 320) {
            if (typeof p[1] === "string") pushExt(p[1], ctx + " change_actor_name");
          } else if (code === 324 || code === 325) {
            if (typeof p[1] === "string") pushExt(p[1], ctx);
          } else if (code === 356 && typeof p[0] === "string") {
            var mvCmd = p[0].replace(/^\s+|\s+$/g, "");
            var spIdx = mvCmd.search(/\s/);
            if (spIdx > 0) {
              var mvRest = mvCmd.slice(spIdx + 1).replace(/^\s+|\s+$/g, "");
              if (isSafeCodeString(mvRest)) pushExt(mvRest, ctx + " pluginCmd");
            }
            extractJsLiterals(mvCmd, ctx + " pluginCmd", pushExt);
          } else if (code === 357 && p[3] && typeof p[3] === "object") {
            extractJsonRecursive(p[3], "", ctx + " pluginCmdMZ", 0, pushExt);
          } else if ((code === 355 || code === 655) && typeof p[0] === "string") {
            extractJsLiterals(p[0], ctx + " script", pushExt);
          }
        }
      }
      var sys = globalScope.$dataSystem;
      if (sys) {
        pushExt(sys.gameTitle, "System.gameTitle");
        pushExt(sys.currencyUnit, "System.currencyUnit");
        var arrFields = ["elements", "skillTypes", "weaponTypes", "armorTypes", "equipTypes"];
        for (var af = 0; af < arrFields.length; af++) {
          var aList = sys[arrFields[af]] || [];
          for (var ai = 0; ai < aList.length; ai++) pushExt(aList[ai], "System." + arrFields[af]);
        }
        if (sys.terms) {
          var tSub = ["basic", "commands", "params"];
          for (var ts = 0; ts < tSub.length; ts++) {
            var tl = sys.terms[tSub[ts]] || [];
            for (var tli = 0; tli < tl.length; tli++) pushExt(tl[tli], "System.terms." + tSub[ts]);
          }
          if (sys.terms.messages) {
            var mKeys = Object.keys(sys.terms.messages);
            for (var mki = 0; mki < mKeys.length; mki++) pushExt(sys.terms.messages[mKeys[mki]], "System.messages." + mKeys[mki]);
          }
        }
      }
      var dbTables = [
        ["Actors", globalScope.$dataActors],
        ["Classes", globalScope.$dataClasses],
        ["Skills", globalScope.$dataSkills],
        ["Items", globalScope.$dataItems],
        ["Weapons", globalScope.$dataWeapons],
        ["Armors", globalScope.$dataArmors],
        ["Enemies", globalScope.$dataEnemies],
        ["States", globalScope.$dataStates],
      ];
      for (var dt = 0; dt < dbTables.length; dt++) {
        var tName = dbTables[dt][0];
        var tArr = dbTables[dt][1];
        if (!Array.isArray(tArr)) continue;
        for (var di = 1; di < tArr.length; di++) {
          var row = tArr[di];
          if (!row) continue;
          var rFields = ["name", "description", "nickname", "profile", "message1", "message2", "message3", "message4"];
          for (var rf = 0; rf < rFields.length; rf++) {
            if (row[rFields[rf]]) pushExt(row[rFields[rf]], tName + "#" + di + "." + rFields[rf]);
          }
          if (row.note) extractNoteValues(row.note, tName + "#" + di + ".note", pushExt);
        }
      }
      var pluginsArr = globalScope.$plugins;
      var enabledPlugins = Object.create(null);
      var hasPluginList = false;
      if (Array.isArray(pluginsArr)) {
        hasPluginList = true;
        for (var pgi = 0; pgi < pluginsArr.length; pgi++) {
          var pg = pluginsArr[pgi];
          if (!pg || pg.status === false) continue;
          if (pg.name) enabledPlugins[pg.name + ".js"] = true;
          if (pg.parameters) extractJsonRecursive(pg.parameters, "", "PluginParam:" + (pg.name || pgi), 0, pushExt);
        }
      }
      var cesExt = globalScope.$dataCommonEvents;
      if (Array.isArray(cesExt)) {
        for (var cei = 1; cei < cesExt.length; cei++) {
          if (cesExt[cei] && Array.isArray(cesExt[cei].list)) {
            extractEventCommands(cesExt[cei].list, "CommonEvent#" + cei);
          }
        }
      }
      var trpExt = globalScope.$dataTroops;
      if (Array.isArray(trpExt)) {
        for (var tri = 1; tri < trpExt.length; tri++) {
          var trp = trpExt[tri];
          if (trp && Array.isArray(trp.pages)) {
            for (var tpi = 0; tpi < trp.pages.length; tpi++) {
              if (trp.pages[tpi] && Array.isArray(trp.pages[tpi].list)) {
                extractEventCommands(trp.pages[tpi].list, "Troop#" + tri);
              }
            }
          }
        }
      }
      var miExt = globalScope.$dataMapInfos;
      if (Array.isArray(miExt)) {
        for (var mii = 1; mii < miExt.length; mii++) {
          if (miExt[mii] && miExt[mii].name) pushExt(miExt[mii].name, "MapInfo#" + mii);
        }
      }
      var curMap = globalScope.$dataMap;
      if (curMap) {
        if (curMap.displayName) pushExt(curMap.displayName, "MapCurrent.displayName");
        if (curMap.note) extractNoteValues(curMap.note, "MapCurrent.note", pushExt);
        if (Array.isArray(curMap.events)) {
          for (var evi = 1; evi < curMap.events.length; evi++) {
            var evObj = curMap.events[evi];
            if (evObj && Array.isArray(evObj.pages)) {
              for (var epi = 0; epi < evObj.pages.length; epi++) {
                if (evObj.pages[epi] && Array.isArray(evObj.pages[epi].list)) {
                  extractEventCommands(evObj.pages[epi].list, "MapCurrent.E" + evi);
                }
              }
            }
          }
        }
      }
      for (var capi = 0; capi < transState.captured.length; capi++) {
        var cap = transState.captured[capi];
        if (cap && cap.original) pushExt(cap.original, cap.context || "captured");
      }
      // Fallback: read virtualized/packed Map*.json in-process via Node fs when available
      try {
        var extReq =
          typeof require === "function"
            ? require
            : typeof globalScope.nw !== "undefined" && typeof globalScope.require === "function"
              ? globalScope.require
              : null;
        if (extReq && typeof process !== "undefined") {
          var fsMod = extReq("fs");
          var pathMod = extReq("path");
          var baseCwd = typeof process.cwd === "function" ? process.cwd() : "";
          var baseExe = process.execPath ? pathMod.dirname(process.execPath) : "";
          var candDirs = [];
          if (baseCwd) {
            candDirs.push(pathMod.join(baseCwd, "data"), pathMod.join(baseCwd, "www", "data"));
          }
          if (baseExe && baseExe !== baseCwd) {
            candDirs.push(pathMod.join(baseExe, "data"), pathMod.join(baseExe, "www", "data"));
          }
          for (var cdi = 0; cdi < candDirs.length; cdi++) {
            var dPath = candDirs[cdi];
            if (!fsMod.existsSync(dPath)) continue;
            var entries = fsMod.readdirSync(dPath).sort();
            var mapScanned = 0;
            for (var fi = 0; fi < entries.length && mapScanned < 250; fi++) {
              var fn = entries[fi];
              if (fn === "MapInfos.json") {
                try {
                  var miJson = JSON.parse(fsMod.readFileSync(pathMod.join(dPath, fn), "utf8"));
                  if (Array.isArray(miJson)) {
                    for (var mii2 = 1; mii2 < miJson.length; mii2++) {
                      if (miJson[mii2] && miJson[mii2].name) pushExt(miJson[mii2].name, "MapInfo#" + mii2);
                    }
                  }
                } catch (_) {}
                continue;
              }
              if (!/^Map\d+\.json$/i.test(fn)) continue;
              mapScanned++;
              try {
                var mJson = JSON.parse(fsMod.readFileSync(pathMod.join(dPath, fn), "utf8"));
                var mStem = fn.replace(/\.json$/i, "");
                if (mJson && mJson.displayName) pushExt(mJson.displayName, mStem + ".displayName");
                if (mJson && mJson.note) extractNoteValues(mJson.note, mStem + ".note", pushExt);
                if (mJson && Array.isArray(mJson.events)) {
                  for (var me = 1; me < mJson.events.length; me++) {
                    var mEv = mJson.events[me];
                    if (mEv && Array.isArray(mEv.pages)) {
                      for (var mp = 0; mp < mEv.pages.length; mp++) {
                        if (mEv.pages[mp] && Array.isArray(mEv.pages[mp].list)) {
                          extractEventCommands(mEv.pages[mp].list, mStem + ".E" + me);
                        }
                      }
                    }
                  }
                }
              } catch (_) {}
            }
            if (mapScanned > 0) break;
          }
          var pluginDirs = [];
          if (baseCwd) pluginDirs.push(pathMod.join(baseCwd, "js", "plugins"), pathMod.join(baseCwd, "www", "js", "plugins"));
          if (baseExe && baseExe !== baseCwd) pluginDirs.push(pathMod.join(baseExe, "js", "plugins"), pathMod.join(baseExe, "www", "js", "plugins"));
          for (var pdi = 0; pdi < pluginDirs.length; pdi++) {
            var pdPath = pluginDirs[pdi];
            if (!fsMod.existsSync(pdPath)) continue;
            var pFiles = fsMod.readdirSync(pdPath).sort();
            var pScanned = 0;
            for (var pfi = 0; pfi < pFiles.length && pScanned < 250; pfi++) {
              var pfn = pFiles[pfi];
              if (!/\.js$/i.test(pfn)) continue;
              if (hasPluginList && !enabledPlugins[pfn]) continue;
              try {
                var fullP = pathMod.join(pdPath, pfn);
                if (fsMod.statSync(fullP).size > 2 * 1024 * 1024) continue;
                var pSrc = fsMod.readFileSync(fullP, "utf8");
                extractJsLiterals(pSrc, "PluginJS:" + pfn, pushExt);
                pScanned++;
              } catch (_) {}
            }
            break;
          }
        }
      } catch (_) {}
      return { items: extItems };
    }
    if (method === "__tick_test__") {
      applyFrameLocks();
      return { ok: true };
    }
    void notifyFn;
    throw { code: -32601, message: "method not found: " + method };
  }

  function startAgent(bootCfg) {
    if (globalScope.__OKM_MVMZ_STARTED__ && globalScope.__OKM_MVMZ_TRANSPORT__) {
      return globalScope.__OKM_MVMZ_TRANSPORT__;
    }
    var cfg = bootCfg || readBootConfig();
    if (!cfg) return null;
    globalScope.__OKM_MVMZ_STARTED__ = true;

    if (cfg.jpLocale) {
      flags.fixResourceError = true;
      applyJpBrowserLocale();
    }

    var transport = null;
    var lockTimer = null;
    function cleanupAgent() {
      if (lockTimer) {
        clearInterval(lockTimer);
        lockTimer = null;
      }
      if (transState.enabled || transState.captureUntranslated) {
        transState.enabled = false;
        transState.captureUntranslated = false;
        refreshOpenWindows(null);
      }
      globalScope.__OKM_MVMZ_STARTED__ = false;
      globalScope.__OKM_MVMZ_TRANSPORT__ = null;
    }
    function notify(method, params) {
      if (transport) {
        transport.send({ jsonrpc: "2.0", method: method, params: params || {} });
      }
    }

    transport = createTransport(
      cfg,
      function (msg) {
        if (!msg || typeof msg.id === "undefined" || !msg.method) return;
        try {
          var result = handleRpc(msg.method, msg.params, notify);
          transport.send({ jsonrpc: "2.0", id: msg.id, result: result });
        } catch (err) {
          var code = err && typeof err.code === "number" ? err.code : -32603;
          var message = err && err.message ? err.message : String(err);
          transport.send({ jsonrpc: "2.0", id: msg.id, error: { code: code, message: message } });
        }
      },
      function (kind) {
        notify("log", { level: "info", message: "mvmz-agent connected via " + (kind || "ipc") });
        var timer = setInterval(function () {
          if (globalScope.SceneManager && (globalScope.$dataSystem || globalScope.$dataItems || globalScope.$gameParty)) {
            clearInterval(timer);
            installEngineHooks(notify);
            var isMz = Boolean(globalScope.Utils && globalScope.Utils.RPGMAKER_NAME === "MZ");
            var ver = (globalScope.Utils && globalScope.Utils.RPGMAKER_VERSION) || "1.x";
            notify("session.ready", {
              engineId: "rm-mvmz",
              engineVersion: (isMz ? "MZ " : "MV ") + ver,
              gameTitle: (globalScope.$dataSystem && globalScope.$dataSystem.gameTitle) || "RPG Maker Game",
              capabilities: [
                "currency",
                "inventory.items",
                "inventory.weapons",
                "inventory.armors",
                "actors.list",
                "actors.skills",
                "actors.states",
                "actors.equip",
                "switches",
                "variables",
                "selfSwitches",
                "locks",
                "battle.godMode",
                "battle.instantWin",
                "battle.noEncounter",
                "battle.enemies",
                "world.noclip",
                "world.speed",
                "world.moveSpeed",
                "world.teleport",
                "scene.control",
                "save.backup",
                "debug.events",
                "debug.devtools",
                "data.inspector",
                "commonEvents",
                "translation.runtime",
              ],
            });
          }
        }, 100);
      },
      cleanupAgent
    );
    lockTimer = setInterval(function () {
      var anyLock = godSettings.hpLock || godSettings.mpLock || godSettings.tpLock;
      if (!anyLock) {
        for (var li = 0; li < locks.length; li++) {
          if (locks[li] && locks[li].enabled) {
            anyLock = true;
            break;
          }
        }
      }
      if (anyLock) applyFrameLocks();
    }, 100);
    var wrappedTransport = {
      send: function (obj) {
        if (transport) transport.send(obj);
      },
      close: function () {
        if (lockTimer) {
          clearInterval(lockTimer);
          lockTimer = null;
        }
        if (transport) transport.close();
      },
    };
    globalScope.__OKM_MVMZ_TRANSPORT__ = wrappedTransport;
    return wrappedTransport;
  }

  globalScope.__OKM_START_MVMZ__ = startAgent;
  if (readBootConfig()) {
    startAgent();
  }
})(typeof window !== "undefined" ? window : (typeof globalThis !== "undefined" ? globalThis : this));
