(function (globalScope) {
  "use strict";

  if (globalScope.__OKM_MVMZ_INSTALLED__) {
    return;
  }
  globalScope.__OKM_MVMZ_INSTALLED__ = true;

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

  function createWebSocketTransport(cfg, onMessage, onOpen) {
    if (!cfg.wsUrl || typeof WebSocket === "undefined") return null;
    var ws = new WebSocket(cfg.wsUrl);
    var authed = false;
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
    return {
      send: function (obj) {
        if (ws.readyState === 1) ws.send(JSON.stringify(obj));
      },
      close: function () {
        ws.close();
      },
    };
  }

  function createTransport(cfg, onMessage, onOpen) {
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
              wsFallback = createWebSocketTransport(cfg, onMessage, onOpen);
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
            wsFallback = createWebSocketTransport(cfg, onMessage, onOpen);
          }
        });
        return {
          send: function (obj) {
            if (fellBack && wsFallback) {
              wsFallback.send(obj);
              return;
            }
            try {
              var json = bufFromUtf8(JSON.stringify(obj));
              var hdr = bufAllocUnsafe(4);
              hdr.writeUInt32LE(json.length, 0);
              sock.write(Buffer.concat([hdr, json]));
            } catch (_) {
              if (!pipeOpened && !fellBack && cfg.wsUrl) {
                fellBack = true;
                wsFallback = createWebSocketTransport(cfg, onMessage, onOpen);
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
          },
        };
      } catch (_) {}
    }

    return createWebSocketTransport(cfg, onMessage, onOpen);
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
          globalScope.$gameParty.numItems &&
          globalScope.$gameParty.gainItem
        ) {
          var pool = getDataPool(rule.targetKind);
          var itemObj = pool[Number(p.id)];
          if (itemObj) {
            var curCnt = globalScope.$gameParty.numItems(itemObj);
            var nxtCnt = Math.max(0, Math.round(clampValue(curCnt, rule)));
            if (nxtCnt !== curCnt) {
              globalScope.$gameParty.gainItem(itemObj, nxtCnt - curCnt, false);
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

  function safeCloneJson(val, depth, seen) {
    if (depth > 4) return "[MaxDepth]";
    if (val === null || val === undefined) return null;
    var t = typeof val;
    if (t === "boolean" || t === "number" || t === "string") return val;
    if (t === "function") return undefined;
    if (t !== "object") return String(val);
    for (var si = 0; si < seen.length; si++) {
      if (seen[si] === val) return "[Circular]";
    }
    seen.push(val);
    if (Array.isArray(val)) {
      var arr = [];
      var maxArr = Math.min(val.length, 200);
      for (var i = 0; i < maxArr; i++) {
        var cv = safeCloneJson(val[i], depth + 1, seen);
        arr.push(cv === undefined ? null : cv);
      }
      seen.pop();
      return arr;
    }
    var obj = {};
    var keys = Object.keys(val);
    var maxKeys = Math.min(keys.length, 150);
    for (var k = 0; k < maxKeys; k++) {
      var key = keys[k];
      if (key.indexOf("__OKM") === 0) continue;
      var v = safeCloneJson(val[key], depth + 1, seen);
      if (v !== undefined) obj[key] = v;
    }
    seen.pop();
    return obj;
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
        mapId: globalScope.$gameMap ? globalScope.$gameMap.mapId() : 0,
        mapName: globalScope.$gameMap && globalScope.$gameMap.displayName ? globalScope.$gameMap.displayName() : "",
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
      var poolS = getDataPool(params.kind || "item");
      var itemS = poolS[Number(params.id)];
      if (!itemS) throw { code: -32004, message: "invalid item id" };
      var curCount = globalScope.$gameParty.numItems(itemS);
      var targetCount = Math.max(0, Number(params.count) || 0);
      globalScope.$gameParty.gainItem(itemS, targetCount - curCount, false);
      return { ok: true };
    }
    if (method === "inventory.unlockAll") {
      if (!globalScope.$gameParty) throw { code: -32002, message: "Game save not loaded yet (on title screen)" };
      var poolU = getDataPool(params.kind || "item");
      var cU = Math.max(1, Number(params.count) || 99);
      for (var j = 1; j < poolU.length; j++) {
        var itU = poolU[j];
        if (!itU || !itU.name) continue;
        var curU = globalScope.$gameParty.numItems(itU);
        if (curU < cU) globalScope.$gameParty.gainItem(itU, cU - curU, false);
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
      var swStart = swIds ? 0 : Math.max(0, swOff - 1);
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
      var vStart = vIds ? 0 : Math.max(0, vOff - 1);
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
      var curMapId = globalScope.$gameMap ? globalScope.$gameMap.mapId() : 0;
      var maps = [];
      var mapInfos = globalScope.$dataMapInfos || [];
      for (var mi = 1; mi < mapInfos.length; mi++) {
        if (mapInfos[mi]) maps.push({ id: mi, name: mapInfos[mi].name || ("Map " + mi) });
      }
      var evs = [];
      if (globalScope.$gameMap && globalScope.$gameMap.events) {
        var gameEvs = globalScope.$gameMap.events();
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
      }
      return {
        mapId: curMapId,
        mapName: globalScope.$gameMap && globalScope.$gameMap.displayName ? globalScope.$gameMap.displayName() : "",
        width: globalScope.$gameMap && globalScope.$gameMap.width ? globalScope.$gameMap.width() : 0,
        height: globalScope.$gameMap && globalScope.$gameMap.height ? globalScope.$gameMap.height() : 0,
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
      var contents = {};
      if (globalScope.DataManager && typeof globalScope.DataManager.makeSaveContents === "function" && globalScope.$gameParty) {
        try {
          contents = safeCloneJson(globalScope.DataManager.makeSaveContents(), 0, []);
        } catch (_) {}
      } else {
        contents = safeCloneJson({
          system: globalScope.$gameSystem,
          party: globalScope.$gameParty,
          switches: globalScope.$gameSwitches ? globalScope.$gameSwitches._data : [],
          variables: globalScope.$gameVariables ? globalScope.$gameVariables._data : [],
        }, 0, []);
      }
      var globalInfo = [];
      if (globalScope.DataManager && typeof globalScope.DataManager.loadGlobalInfo === "function") {
        try {
          globalInfo = safeCloneJson(globalScope.DataManager.loadGlobalInfo(), 0, []);
        } catch (_) {}
      }
      return {
        sceneName: scName,
        mapName: globalScope.$gameMap && globalScope.$gameMap.displayName ? globalScope.$gameMap.displayName() : "",
        playTime: globalScope.$gameSystem && globalScope.$gameSystem.playtime ? globalScope.$gameSystem.playtime() : 0,
        playTimeStr: globalScope.$gameSystem && globalScope.$gameSystem.playtimeText ? globalScope.$gameSystem.playtimeText() : "",
        contents: contents,
        globalInfo: globalInfo,
        config: globalScope.ConfigManager ? safeCloneJson(globalScope.ConfigManager, 0, []) : {},
      };
    }
    if (method === "data.applyPatch") {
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
              ],
            });
          }
        }, 100);
      }
    );
    var lockTimer = setInterval(function () {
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
