import assert from "node:assert/strict";
import net from "node:net";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const agentSource = fs.readFileSync(path.join(__dirname, "mvmz-agent.js"), "utf8");

function encodeFrame(obj) {
  const json = Buffer.from(JSON.stringify(obj), "utf8");
  const hdr = Buffer.allocUnsafe(4);
  hdr.writeUInt32LE(json.length, 0);
  return Buffer.concat([hdr, json]);
}

async function runTest() {
  const pipeName = `\\\\.\\pipe\\OpenKamiMod.mvmztest.${process.pid}.${Date.now()}`;

  // Build mock RPG Maker MZ global context
  const switchStore = { 1: false, 2: true };
  const varStore = { 1: 10, 2: 20 };
  const selfSwitchStore = { "1,4,A": false };
  const itemCounts = { 1: 3, 2: 0 };
  let inBattle = true;
  let victoryCalled = false;
  let realisticEscapeFlow = false;

  const mockActor = {
    _hp: 250,
    _mp: 40,
    _tp: 10,
    level: 5,
    _exp: 500,
    actorId: () => 1,
    name: () => "Reid",
    nickname: () => "Hero",
    currentClass: () => ({ name: "Warrior" }),
    param: (i) => 100 + i * 10,
    currentExp: () => mockActor._exp,
    get hp() { return this._hp; },
    get mhp() { return 500; },
    get mp() { return this._mp; },
    get mmp() { return 100; },
    get tp() { return this._tp; },
    maxTp: () => 100,
    setHp: (v) => { mockActor._hp = v; },
    setMp: (v) => { mockActor._mp = v; },
    setTp: (v) => { mockActor._tp = v; },
    changeLevel: (v) => { mockActor.level = v; },
    changeExp: (v) => { mockActor._exp = v; },
    addParam: () => {},
    learnSkill: () => {},
    forgetSkill: () => {},
    addState: () => {},
    removeState: () => {},
    recoverAll: () => { mockActor._hp = 500; mockActor._mp = 100; },
  };

  const mockEnemy = {
    hp: 300,
    mhp: 300,
    mp: 10,
    mmp: 10,
    enemyId: () => 7,
    name: () => "Slime",
    isAlive: () => mockEnemy.hp > 0,
    setHp: (v) => { mockEnemy.hp = v; },
    setMp: (v) => { mockEnemy.mp = v; },
  };

  const sandbox = {
    require: (id) => {
      if (id === "net") return net;
      throw new Error(`unexpected require: ${id}`);
    },
    process: { env: {} },
    Date,
    Math,
    Number,
    String,
    Boolean,
    Object,
    Array,
    JSON,
    Buffer,
    setInterval,
    clearInterval,
    Utils: { RPGMAKER_NAME: "MZ", RPGMAKER_VERSION: "1.8.0" },
    $dataSystem: { gameTitle: "MockMZ", switches: ["", "Intro", "Boss"], variables: ["", "Affinity", "Score"] },
    $dataActors: [null, { id: 1, name: "Reid", profile: "Heroic" }],
    $dataClasses: [null, { id: 1, name: "Warrior" }, { id: 2, name: "Mage" }],
    $dataStates: [null, { id: 1, name: "Death" }],
    $dataSkills: [null, { id: 1, name: "Slash" }],
    $dataItems: [null, { id: 1, name: "Potion", description: "Heal", iconIndex: 176, note: "<Title:秘密のポーション>" }, { id: 2, name: "Elixir", description: "Full", iconIndex: 177 }],
    $plugins: [{ name: "CustomHUD", status: true, parameters: { label: "体力ゲージ", nested: "{\"sub\":\"スタミナ\"}" } }],
    $dataWeapons: [null, { id: 1, name: "Sword" }],
    $dataArmors: [null, { id: 1, name: "Shield" }],
    $dataMapInfos: [null, { id: 1, name: "Capital" }],
    $dataMap: {
      displayName: "Capital",
      width: 20,
      height: 15,
      events: [null, { pages: [{ list: [{ code: 401, parameters: ["村へようこそ"] }, { code: 102, parameters: [["はい", "いいえ"]] }, { code: 357, parameters: ["Plug", "Cmd", "", { title: "クエスト" }] }, { code: 355, parameters: ["msg(\"スクリプト文字\")"] }] }] }],
    },
    $dataCommonEvents: [null, { id: 1, name: "Init", trigger: 0, switchId: 0, list: [{ code: 101, indent: 0, parameters: ["Actor1", 0, 0, 2, "リード"] }, { code: 401, indent: 0, parameters: ["冒険に出よう"] }, { code: 0, indent: 0, parameters: [] }] }],
    $gameSystem: { playtime: () => 125, playtimeText: () => "2m05s", _menuEnabled: true, _saveEnabled: true, _formationEnabled: true },
    $gameTemp: { _reservedCe: 0, reserveCommonEvent: (id) => { sandbox.$gameTemp._reservedCe = id; } },
    $gameParty: {
      _gold: 1000,
      _items: itemCounts,
      gold: () => sandbox.$gameParty._gold,
      itemContainer: () => itemCounts,
      numItems: (it) => itemCounts[it.id] || 0,
      gainItem: (it, delta) => { itemCounts[it.id] = (itemCounts[it.id] || 0) + delta; },
      members: () => [mockActor],
      inBattle: () => inBattle,
    },
    $gameActors: { actor: (id) => (id === 1 ? mockActor : null) },
    $gameSwitches: { value: (id) => !!switchStore[id], setValue: (id, v) => { switchStore[id] = v; } },
    $gameVariables: { value: (id) => (varStore[id] !== undefined ? varStore[id] : 0), setValue: (id, v) => { varStore[id] = v; } },
    $gameSelfSwitches: { _data: selfSwitchStore, value: (k) => !!selfSwitchStore[k.join(",")], setValue: (k, v) => { selfSwitchStore[k.join(",")] = v; } },
    $gameMap: {
      mapId: () => 1,
      requestRefresh: () => {},
      displayName: () => {
        if (!sandbox.$dataMap) throw new TypeError("Cannot read property 'displayName' of null");
        return sandbox.$dataMap.displayName;
      },
      width: () => {
        if (!sandbox.$dataMap) throw new TypeError("Cannot read property 'width' of null");
        return sandbox.$dataMap.width;
      },
      height: () => {
        if (!sandbox.$dataMap) throw new TypeError("Cannot read property 'height' of null");
        return sandbox.$dataMap.height;
      },
      events: () => {
        if (!sandbox.$dataMap) throw new TypeError("Cannot read property 'events' of null");
        return [{ eventId: () => 4, x: 5, y: 6, event: () => ({ id: 4, name: "Chest", note: "", pages: [{ conditions: {}, list: [{ code: 125, indent: 0, parameters: [0, 0, 100] }] }] }) }];
      },
      event: (id) => (id === 4 ? { eventId: () => 4, x: 5, y: 6, event: () => ({ id: 4, name: "Chest", note: "", pages: [{ conditions: {}, list: [{ code: 125, indent: 0, parameters: [0, 0, 100] }] }] }) } : null),
    },
    $gamePlayer: { x: 2, y: 3, locate: (x, y) => { sandbox.$gamePlayer.x = x; sandbox.$gamePlayer.y = y; }, canEncounter: () => true },
    $gameTroop: { members: () => [mockEnemy], turnCount: () => 1 },
    SceneManager: { updateMain: () => {} },
    BattleManager: { processVictory: () => { victoryCalled = true; inBattle = false; }, processAbort: () => {}, processDefeat: () => {} },
    Game_Player: { prototype: { canEncounter: () => true } },
    Game_Actor: {
      prototype: {
        setName(name) {
          this._name = name;
        },
      },
    },
    Game_Action: { prototype: { executeHpDamage: (_t, v) => v } },
    Game_Battler: { prototype: { gainHp: (v) => { mockActor._hp += v; } } },
    Window_Base: {
      prototype: {
        standardFontFace: () => "GameFont",
        actorName: function (n) {
          if (realisticEscapeFlow && sandbox.$gameActors && Array.isArray(sandbox.$gameActors._data)) {
            const a = sandbox.$gameActors._data[n];
            return a ? a.name() : "";
          }
          return n === 34 ? "ビキニメイド" : "";
        },
        partyMemberName: function (n) {
          if (realisticEscapeFlow && sandbox.$gameParty && typeof sandbox.$gameParty.members === "function") {
            const mem = sandbox.$gameParty.members()[n - 1];
            return mem ? mem.name() : "";
          }
          return n === 1 ? "リード" : "";
        },
        convertEscapeCharacters: function (t) {
          if (realisticEscapeFlow) {
            let s = String(t).replace(/\\/g, "\x1b");
            s = s.replace(/\x1b\x1b/g, "\\");
            s = s.replace(/\x1bN\[(\d+)\]/gi, (_m, id) => this.actorName(Number(id)));
            s = s.replace(/\x1bP\[(\d+)\]/gi, (_m, id) => this.partyMemberName(Number(id)));
            s = s.replace(/\x1bV\[5\]/gi, "\x1bC[1]キャットメイド\x1bC[0]");
            return s;
          }
          return String(t).replace(/\\N\[34\]/g, "ビキニメイド").replace(/\\V\[5\]/g, "\x1bC[1]キャットメイド\x1bC[0]");
        },
        drawTextEx: function (t) {
          if (realisticEscapeFlow) {
            return this.convertEscapeCharacters(t);
          }
          return t;
        },
      },
    },
    Game_System: { prototype: { mainFontFace: () => "rmmz-mainfont, GameFont" } },
    Bitmap: {
      prototype: {
        fontFace: "GameFont",
        _makeFontNameText: function () { return "28px " + (this.fontFace || "GameFont"); },
        drawText: (t) => t,
      },
    },
    PIXI: (() => {
      function MockText() {
        this._text = "";
        this.style = { fontFamily: "GameFont" };
      }
      Object.defineProperty(MockText.prototype, "text", {
        get() { return this._text; },
        set(v) { this._text = v; },
        configurable: true,
      });
      return { Text: MockText };
    })(),
    Game_Message: { prototype: { clear: () => {}, add: (t) => t, setChoices: (c) => c, setSpeakerName: (s) => s } },
    Game_Interpreter: {
      prototype: {
        command101() {
          if (this._mockBusy) return false;
          while (this._list && this._list[this._index + 1] && this._list[this._index + 1].code === 401) {
            this._index++;
          }
          if (this._mockAdvanceTo102 && this._list && this._list[this._index + 1] && this._list[this._index + 1].code === 102) {
            this._index++;
          }
          return true;
        },
        command102() {
          if (this._mockBusy) return false;
          return true;
        },
      },
    },
    Game_Map: {
      prototype: {
        setup() {},
      },
    },
  };
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;

  const pending = new Map();
  let readyResolve;
  const readyPromise = new Promise((r) => { readyResolve = r; });

  const server = net.createServer((socket) => {
    let rx = Buffer.alloc(0);
    socket.on("data", (chunk) => {
      rx = Buffer.concat([rx, chunk]);
      while (rx.length >= 4) {
        const len = rx.readUInt32LE(0);
        if (rx.length < 4 + len) break;
        const msg = JSON.parse(rx.subarray(4, 4 + len).toString("utf8"));
        rx = rx.subarray(4 + len);
        if (msg.method === "session.ready") {
          readyResolve(msg.params);
        } else if (typeof msg.id === "number" && pending.has(msg.id)) {
          pending.get(msg.id)(msg);
          pending.delete(msg.id);
        }
      }
    });

    function rpc(id, method, params = {}) {
      return new Promise((resolve) => {
        pending.set(id, resolve);
        socket.write(encodeFrame({ jsonrpc: "2.0", id, method, params }));
      });
    }

    (async () => {
      const ready = await readyPromise;
      assert.equal(ready.engineId, "rm-mvmz");
      assert.equal(ready.gameTitle, "MockMZ");
      assert.ok(ready.capabilities.includes("currency"));

      const ping = await rpc(1, "session.ping");
      assert.equal(ping.result.inBattle, true);

      await rpc(2, "currency.set", { value: 99999 });
      assert.equal(sandbox.$gameParty._gold, 99999);

      const invRes1 = await rpc(3, "inventory.set", { kind: "item", id: 2, count: 15 });
      assert.equal(itemCounts[2], 15);
      assert.deepEqual(invRes1.result, {
        ok: true,
        count: 15,
        requested: 15,
        clamped: false,
        fallbackUsed: false,
      });

      // Tier 2: plugin rejects bulk +100 delta -> falls back to direct container write
      const origGainItem = sandbox.$gameParty.gainItem;
      sandbox.$gameParty.gainItem = (it, delta) => {
        if (Math.abs(delta) > 10) return;
        origGainItem(it, delta);
      };
      const invRes2 = await rpc(301, "inventory.set", { kind: "item", id: 2, count: 115 });
      assert.equal(itemCounts[2], 115);
      assert.deepEqual(invRes2.result, {
        ok: true,
        count: 115,
        requested: 115,
        clamped: false,
        fallbackUsed: true,
      });

      // Tier 3: independent item skips direct container write; gainItem only allows +/-1 up to cap 5
      let customIndepCount = 1;
      sandbox.DataManager = { isIndependent: () => true };
      sandbox.$gameParty.numItems = (it) => (it.id === 1 ? customIndepCount : (itemCounts[it.id] || 0));
      sandbox.$gameParty.gainItem = (it, delta) => {
        if (it.id === 1) {
          if (Math.abs(delta) === 1) {
            customIndepCount = Math.min(5, Math.max(0, customIndepCount + delta));
          }
          return;
        }
        origGainItem(it, delta);
      };
      const invRes3 = await rpc(302, "inventory.set", { kind: "item", id: 1, count: 100 });
      assert.equal(customIndepCount, 5);
      assert.deepEqual(invRes3.result, {
        ok: true,
        count: 5,
        requested: 100,
        clamped: true,
        fallbackUsed: true,
      });
      delete sandbox.DataManager;
      sandbox.$gameParty.numItems = (it) => itemCounts[it.id] || 0;
      sandbox.$gameParty.gainItem = origGainItem;

      await rpc(4, "actors.patch", { actorId: 1, hp: 444, level: 20 });
      assert.equal(mockActor._hp, 444);
      assert.equal(mockActor.level, 20);

      await rpc(5, "switches.set", { id: 1, value: true });
      assert.equal(switchStore[1], true);

      await rpc(6, "variables.set", { id: 1, value: 777 });
      assert.equal(varStore[1], 777);

      const varByExact = await rpc(61, "variables.list", { valueFilter: 777 });
      assert.equal(varByExact.result.entries.length, 1);
      assert.equal(varByExact.result.entries[0].id, 1);
      assert.equal(varByExact.result.entries[0].value, 777);

      const varByQuery = await rpc(62, "variables.list", { query: "777" });
      assert.equal(varByQuery.result.entries.length, 1);
      assert.equal(varByQuery.result.entries[0].id, 1);

      const varPage2 = await rpc(63, "variables.list", { offset: 2, limit: 1 });
      assert.equal(varPage2.result.total, 2);
      assert.equal(varPage2.result.entries.length, 1);
      assert.equal(varPage2.result.entries[0].id, 2);

      const swPage2 = await rpc(64, "switches.list", { offset: 2, limit: 1 });
      assert.equal(swPage2.result.total, 2);
      assert.equal(swPage2.result.entries.length, 1);
      assert.equal(swPage2.result.entries[0].id, 2);

      await rpc(7, "lock.set", {
        rule: { id: "lock-hp", targetKind: "actorStat", targetPath: { actorId: 1, stat: "hp" }, mode: "min", value: 500, enabled: true },
      });
      // Simulate drop and tick
      mockActor._hp = 100;
      sandbox.SceneManager.updateMain();
      assert.equal(mockActor._hp, 500);

      await rpc(8, "battle.setFlags", { godMode: true, noEncounter: true });
      assert.equal(sandbox.Game_Player.prototype.canEncounter(), false);

      await rpc(9, "battle.enemies.patch", { index: 0, hp: 1 });
      assert.equal(mockEnemy.hp, 1);

      await rpc(10, "battle.action", { action: "win" });
      assert.equal(victoryCalled, true);

      // Extended RM parity checks
      await rpc(11, "rm.setFlags", {
        flags: { through: true, menuEnabled: false },
        godSettings: { mpLock: true, mpValue: 77, mpMax: false },
        speedRate: 2,
      });
      assert.equal(sandbox.$gameSystem._menuEnabled, false);
      mockActor._mp = 5;
      sandbox.SceneManager.updateMain();
      assert.equal(mockActor._mp, 77);

      await rpc(12, "variables.set", { id: 2, value: "木曜日" });
      assert.equal(varStore[2], "木曜日");

      await rpc(13, "lock.set", {
        rule: { id: "lock-item-1", targetKind: "item", targetPath: { id: 1 }, mode: "min", value: 10, enabled: true },
      });
      itemCounts[1] = 2;
      sandbox.SceneManager.updateMain();
      assert.equal(itemCounts[1], 10);

      const mapInfo = await rpc(14, "map.info");
      assert.equal(mapInfo.result.events.length, 1);
      await rpc(15, "map.teleport", { mapId: 1, x: 9, y: 11 });
      assert.equal(sandbox.$gamePlayer.x, 9);
      assert.equal(sandbox.$gamePlayer.y, 11);

      const ceList = await rpc(16, "commonEvents.list");
      assert.equal(ceList.result.total, 1);
      await rpc(17, "commonEvents.run", { id: 1 });
      assert.equal(sandbox.$gameTemp._reservedCe, 1);

      const snap = await rpc(18, "data.snapshot");
      assert.equal(snap.result.playTimeStr, "2m05s");
      await rpc(19, "data.applyPatch", { path: "contents.party._gold", value: 54321 });
      assert.equal(sandbox.$gameParty._gold, 54321);

      // Runtime translation tests
      assert.ok(ready.capabilities.includes("translation.runtime"));
      await rpc(20, "translation.configure", { enabled: true, captureUntranslated: true });
      await rpc(21, "translation.setEntries", { entries: { "薬草": "草药", "残り5日": "剩余5天" }, replace: true });
      assert.equal(sandbox.Window_Base.prototype.convertEscapeCharacters("薬草"), "草药");
      await rpc(209, "translation.setEntries", {
        entries: {
          "ビキニメイド": "比基尼女仆装",
          "キャットメイド": "猫耳女仆装",
          "リード": "里德",
        },
        replace: false,
      });
      assert.equal(sandbox.Window_Base.prototype.actorName(34), "比基尼女仆装");
      assert.equal(sandbox.Window_Base.prototype.partyMemberName(1), "里德");
      assert.equal(sandbox.Window_Base.prototype.convertEscapeCharacters("\\N[34]"), "比基尼女仆装");
      assert.equal(sandbox.Window_Base.prototype.convertEscapeCharacters("\\V[5]"), "\x1bC[1]猫耳女仆装\x1bC[0]");
      assert.equal(sandbox.Game_Message.prototype.add("  薬草  "), "  草药  ");
      assert.equal(sandbox.Bitmap.prototype.drawText("残り12日"), "剩余12天");
      const pixiTxt = new sandbox.PIXI.Text();
      pixiTxt.text = "薬草";
      assert.equal(pixiTxt.text, "草药");
      assert.ok(pixiTxt.style.fontFamily.includes("Microsoft YaHei"));
      // Deferred PIXI.Text + paused Window_Message + standalone Bitmap live redraw
      const deferredPixi = new sandbox.PIXI.Text();
      deferredPixi.text = "遅れて届く文字";
      assert.equal(deferredPixi.text, "遅れて届く文字");
      const drawnLog = [];
      const standaloneBmp = Object.create(sandbox.Bitmap.prototype);
      standaloneBmp.width = 300;
      standaloneBmp.clearRect = () => {};
      standaloneBmp.drawText = function (t, x, y, mw, lh, al) {
        drawnLog.push(t);
        return sandbox.Bitmap.prototype.drawText.call(this, t, x, y, mw, lh, al);
      };
      standaloneBmp.drawText("HUD未訳", 0, 0, 200, 24);
      const msgWin = {
        visible: true,
        openness: 255,
        pause: true,
        _textState: null,
        _showFast: false,
        _waitCount: 0,
        _rendered: "",
        contents: { clear: () => { msgWin._rendered = ""; } },
        resetFontSettings: () => {},
        createTextState: (t) => ({ index: 0, text: t, buffer: "", x: 0, y: 0, left: 0, height: 0 }),
        newPage: (ts) => { msgWin.contents.clear(); msgWin._textState = ts; },
        processCharacter: (ts) => { ts.buffer += ts.text.charAt(ts.index++); },
        flushTextState: (ts) => { msgWin._rendered += ts.buffer; ts.buffer = ""; },
      };
      sandbox.SceneManager._scene = { _windowLayer: { children: [msgWin] }, _messageWindow: msgWin };
      sandbox.Game_Message.prototype.clear();
      sandbox.Game_Message.prototype.add("ユーリは廊下で突然脱ぎだした");
      await rpc(210, "translation.setEntries", {
        entries: {
          "遅れて届く文字": "延迟到达的文字",
          "HUD未訳": "HUD已翻译",
          "ユーリは廊下で突然脱ぎだした": "尤里在走廊突然开始脱衣服",
        },
        replace: false,
      });
      assert.equal(deferredPixi.text, "延迟到达的文字");
      assert.ok(drawnLog.includes("HUD已翻译"));
      assert.equal(msgWin._rendered, "尤里在走廊突然开始脱衣服");
      assert.equal(msgWin.pause, true);
      assert.equal(msgWin._textState, null);
      sandbox.SceneManager._scene = null;
      assert.equal(sandbox.Bitmap.prototype.drawText("未知のテキスト"), "未知のテキスト");
      assert.ok(sandbox.Game_System.prototype.mainFontFace().includes("Microsoft YaHei"));
      assert.ok(sandbox.Window_Base.prototype.standardFontFace().includes("Microsoft YaHei"));
      const bmpInst = Object.create(sandbox.Bitmap.prototype);
      assert.ok(bmpInst._makeFontNameText().includes("Microsoft YaHei"));
      assert.equal(bmpInst.fontFace, "GameFont");
      await rpc(201, "translation.configure", { enabled: false });
      assert.equal(sandbox.Game_System.prototype.mainFontFace(), "rmmz-mainfont, GameFont");
      assert.equal(sandbox.Window_Base.prototype.standardFontFace(), "GameFont");
      assert.equal(bmpInst._makeFontNameText(), "28px GameFont");
      await rpc(202, "translation.configure", { enabled: true });
      const polled = await rpc(22, "translation.pollCaptured", { limit: 50 });
      assert.ok(polled.result.items.some((it) => it.original === "未知のテキスト"));
      const extracted = await rpc(23, "translation.extractRuntime");
      assert.ok(extracted.result.items.some((it) => it.original === "Potion"));
      assert.ok(extracted.result.items.some((it) => it.original === "冒険に出よう"));
      assert.ok(extracted.result.items.some((it) => it.original === "村へようこそ"));
      assert.ok(extracted.result.items.some((it) => it.original === "はい"));
      assert.ok(extracted.result.items.some((it) => it.original === "秘密のポーション"));
      assert.ok(extracted.result.items.some((it) => it.original === "体力ゲージ"));
      assert.ok(extracted.result.items.some((it) => it.original === "スタミナ"));
      assert.ok(extracted.result.items.some((it) => it.original === "クエスト"));
      assert.ok(extracted.result.items.some((it) => it.original === "スクリプト文字"));

      // Title screen regression: $dataMap is null
      sandbox.$dataMap = null;
      const ovTitle = await rpc(24, "state.overview");
      assert.equal(ovTitle.result.mapName, "");
      const mapTitle = await rpc(25, "map.info");
      assert.equal(mapTitle.result.mapName, "");
      const snapTitle = await rpc(26, "data.snapshot");
      assert.equal(snapTitle.result.mapName, "");

      // Window title capture, translation, and restore on disable
      sandbox.document = { title: "DemoRPGTitle" };
      sandbox.$dataSystem = { gameTitle: "DemoRPGTitle" };
      await rpc(27, "translation.configure", { enabled: true, captureUntranslated: true });
      await rpc(28, "translation.setEntries", { entries: { "DemoRPGTitle": "演示RPG标题" }, replace: false });
      assert.equal(sandbox.document.title, "演示RPG标题");
      await rpc(29, "translation.configure", { enabled: false });
      assert.equal(sandbox.document.title, "DemoRPGTitle");
      await rpc(30, "translation.configure", { enabled: true, captureUntranslated: true });

      // data.snapshot size/binary/getter/branch-fairness hardening & applyPatch placeholder guard
      const origDataManager = sandbox.DataManager;
      sandbox.DataManager = {
        makeSaveContents: () => ({
          hugePluginBlob: {
            base64: "B".repeat(20000),
            pixels: new Uint8Array(65536),
            bmp: Object.assign(Object.create({ constructor: { name: "Bitmap" } }), { width: 100 }),
            bigArray: Array.from({ length: 1000 }, (_, i) => ({ idx: i, txt: "Z".repeat(800) })),
          },
          party: sandbox.$gameParty,
          variables: sandbox.$gameVariables,
        }),
        loadGlobalInfo: () => [],
      };
      const origConfigManager = sandbox.ConfigManager;
      sandbox.ConfigManager = {
        volume: 80,
        get brokenGetter() {
          throw new Error("boom");
        },
      };
      const hardenedSnap = await rpc(31, "data.snapshot");
      const snapBytes = Buffer.byteLength(JSON.stringify(hardenedSnap.result), "utf8");
      assert.ok(snapBytes < 2 * 1024 * 1024, `snapshot too large: ${snapBytes}`);
      assert.equal(hardenedSnap.result.contents.party._gold, 54321);
      assert.ok(String(hardenedSnap.result.contents.hugePluginBlob.base64).includes("[Truncated 20000 chars]"));
      assert.equal(hardenedSnap.result.contents.hugePluginBlob.pixels, "[Uint8Array(65536)]");
      assert.equal(hardenedSnap.result.contents.hugePluginBlob.bmp, "[Object:Bitmap]");
      assert.equal(hardenedSnap.result.config.brokenGetter, "[Unreadable]");
      sandbox.DataManager = origDataManager;
      sandbox.ConfigManager = origConfigManager;

      const badPatch = await rpc(32, "data.applyPatch", {
        path: "contents.party._gold",
        value: "AAAA... [Truncated 20000 chars]",
      });
      assert.equal(badPatch.error.code, -32602);
      const badPatch2 = await rpc(33, "data.applyPatch", {
        path: "contents.party._gold",
        value: "[Uint8Array(65536)]",
      });
      assert.equal(badPatch2.error.code, -32602);

      // Oversized RPC response circuit breaker (> 12 MB) keeps pipe alive
      const origCommonEvents = sandbox.$dataCommonEvents;
      const bigCes = [null];
      const bigName = "X".repeat(700);
      for (let i = 1; i <= 20000; i++) {
        bigCes.push({ id: i, name: bigName, trigger: 0, switchId: 0, list: [] });
      }
      sandbox.$dataCommonEvents = bigCes;
      const tooBigResp = await rpc(34, "commonEvents.list");
      assert.equal(tooBigResp.error.code, -32010);
      sandbox.$dataCommonEvents = origCommonEvents;
      const pingAfter = await rpc(35, "session.ping");
      assert.ok(typeof pingAfter.result.uptimeMs === "number");

      // Staged multi-batch translation.setEntries: abort preserves previous dict, commit swaps atomically
      const initSet = await rpc(36, "translation.setEntries", { entries: { "古い言葉": "旧词" }, replace: true });
      assert.equal(initSet.result.dictSize, 1);
      const st1 = await rpc(37, "translation.setEntries", {
        entries: { "新しいA": "新A" },
        replace: true,
        staged: true,
        commit: false,
        txId: "tx-abort",
      });
      assert.equal(st1.result.staged, true);
      assert.equal(st1.result.dictSize, 1); // active dict untouched
      const stAbort = await rpc(38, "translation.setEntries", { entries: {}, abort: true, txId: "tx-abort" });
      assert.equal(stAbort.result.aborted, true);
      assert.equal(stAbort.result.dictSize, 1);

      const stUninit = await rpc(380, "translation.setEntries", {
        entries: { "孤立": "孤" },
        replace: false,
        staged: true,
        commit: true,
        txId: "tx-orphan",
      });
      assert.ok(stUninit.error, "uninitialized staged commit must fail and preserve active dict");

      const stc1 = await rpc(39, "translation.setEntries", {
        entries: { "新しいA": "新A" },
        replace: true,
        staged: true,
        commit: false,
        txId: "tx-ok",
      });
      assert.equal(stc1.result.stagedSize, 1);
      assert.equal(stc1.result.dictSize, 1);
      const stBadTx = await rpc(40, "translation.setEntries", {
        entries: { "不正": "错" },
        replace: false,
        staged: true,
        commit: true,
        txId: "tx-wrong",
      });
      assert.ok(stBadTx.error, "mismatched txId must fail");
      const stEmptyTx = await rpc(400, "translation.setEntries", {
        entries: { "無番号": "无号" },
        replace: false,
        staged: true,
        commit: true,
      });
      assert.ok(stEmptyTx.error, "missing txId for active staged tx must fail");
      const stc2 = await rpc(41, "translation.setEntries", {
        entries: { "新しいB": "新B" },
        replace: false,
        staged: true,
        commit: true,
        txId: "tx-ok",
      });
      assert.equal(stc2.result.committed, true);
      assert.equal(stc2.result.dictSize, 2);

      // Rolling lookahead: presets, static jump/common-event, cycle guard, choice/if branch peek, map preload & recentContext
      await rpc(42, "translation.setEntries", {
        entries: { "既訳メッセージ": "已译消息" },
        replace: true,
      });
      sandbox.$dataCommonEvents = [
        null,
        {
          id: 1,
          name: "CE1",
          list: [
            { code: 101, indent: 0, parameters: ["", 0, 0, 2, "共通話者"] },
            { code: 401, indent: 0, parameters: ["共通イベント1行目"] },
            { code: 0, indent: 0, parameters: [] },
          ],
        },
      ];
      const lookaheadList = [
        { code: 101, indent: 0, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 0, parameters: ["既訳メッセージ"] },
        { code: 111, indent: 0, parameters: [0, 1, 0] }, // pure switch check (no dialogue -> skip over!)
        { code: 121, indent: 1, parameters: [1, 1, 0] },
        { code: 412, indent: 0, parameters: [] },
        { code: 117, indent: 0, parameters: [1] }, // static common event
        { code: 119, indent: 0, parameters: ["JUMP_HERE"] }, // static label jump
        { code: 101, indent: 0, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 0, parameters: ["スキップされるべき行"] },
        { code: 118, indent: 0, parameters: ["JUMP_HERE"] },
        { code: 101, indent: 0, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 0, parameters: ["ジャンプ先行A"] },
        { code: 102, indent: 0, parameters: [["選択A", "選択B"], 1, 0, 2, 0] },
        { code: 402, indent: 0, parameters: [0, "選択A"] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["分岐A1"] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["分岐A2"] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["分岐A3"] },
        { code: 402, indent: 0, parameters: [1, "選択B"] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["分岐B1"] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["分岐B2"] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["分岐B3"] },
        { code: 404, indent: 0, parameters: [] },
        { code: 0, indent: 0, parameters: [] },
      ];
      // 1) Light preset: follows static CE + jump, translates choice texts, stops at branches
      await rpc(43, "translation.configure", {
        enabled: true,
        captureUntranslated: true,
        lookaheadPreset: "light",
        preloadScene: false,
      });
      await rpc(44, "translation.pollCaptured", { limit: 100 }); // drain
      const interp = Object.create(sandbox.Game_Interpreter.prototype);
      interp._list = lookaheadList;
      interp._index = 0;
      interp._mapId = 1;
      interp._eventId = 10;
      interp.command101();
      const pollLight = await rpc(45, "translation.pollCaptured", { limit: 100 });
      assert.equal(pollLight.result.lookaheadReplace, true);
      const lightOrigs = pollLight.result.lookaheadItems.map((x) => x.original);
      assert.ok(lightOrigs.includes("共通話者"));
      assert.ok(lightOrigs.includes("共通イベント1行目"));
      assert.ok(lightOrigs.includes("ジャンプ先行A"));
      assert.ok(!lightOrigs.includes("スキップされるべき行"));
      assert.ok(lightOrigs.includes("選択A"));
      assert.ok(lightOrigs.includes("選択B"));
      assert.ok(!lightOrigs.includes("分岐A1"), "light preset must stop at choice branches");
      assert.ok(!lightOrigs.includes("分岐B1"));
      assert.equal(pollLight.result.items.length, 0, "lookahead must NOT pollute live items");

      // 2) Balanced preset: peeks 2 lines into each branch
      await rpc(46, "translation.configure", {
        enabled: true,
        captureUntranslated: true,
        lookaheadPreset: "balanced",
        preloadScene: false,
      });
      interp._index = 0;
      interp.command101();
      const pollBal = await rpc(47, "translation.pollCaptured", { limit: 100 });
      const balOrigs = pollBal.result.lookaheadItems.map((x) => x.original);
      assert.ok(balOrigs.includes("分岐A1"));
      assert.ok(balOrigs.includes("分岐A2"));
      assert.ok(!balOrigs.includes("分岐A3"), "balanced peeks 2 lines per branch");
      assert.ok(balOrigs.includes("分岐B1"));
      assert.ok(balOrigs.includes("分岐B2"));
      assert.ok(!balOrigs.includes("分岐B3"));

      // 3) Aggressive preset: peeks 3 lines into each branch
      await rpc(48, "translation.configure", {
        enabled: true,
        captureUntranslated: true,
        lookaheadPreset: "aggressive",
        preloadScene: false,
      });
      interp._index = 0;
      interp.command101();
      const pollAgg = await rpc(49, "translation.pollCaptured", { limit: 100 });
      const aggOrigs = pollAgg.result.lookaheadItems.map((x) => x.original);
      assert.ok(aggOrigs.includes("分岐A3"), "aggressive peeks 3 lines per branch");
      assert.ok(aggOrigs.includes("分岐B3"));

      // 4) Cycle guard on infinite self-loop label jump
      const loopList = [
        { code: 101, indent: 0, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 0, parameters: ["開始"] },
        { code: 118, indent: 0, parameters: ["LOOP"] },
        { code: 101, indent: 0, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 0, parameters: ["ループ台詞"] },
        { code: 119, indent: 0, parameters: ["LOOP"] },
      ];
      interp._list = loopList;
      interp._index = 0;
      interp.command101();
      const pollLoop = await rpc(50, "translation.pollCaptured", { limit: 100 });
      assert.deepEqual(
        pollLoop.result.lookaheadItems.map((x) => x.original),
        ["ループ台詞"]
      );

      // 5) Off preset suppresses lookahead; preloadScene is title-screen-safe ($dataMap === null) and preloads once map loads
      await rpc(51, "translation.configure", {
        enabled: true,
        captureUntranslated: true,
        lookaheadPreset: "off",
        preloadScene: true,
      });
      const pollTitlePre = await rpc(510, "translation.pollCaptured", { limit: 100 });
      assert.equal(pollTitlePre.result.preloadItems.length, 0);
      sandbox.$dataMap = {
        displayName: "Capital",
        width: 20,
        height: 15,
        events: [
          null,
          {
            pages: [
              {
                list: [
                  { code: 401, parameters: ["村へようこそ"] },
                  { code: 102, parameters: [["はい", "いいえ"]] },
                ],
              },
            ],
          },
        ],
      };
      sandbox.Game_Map.prototype.setup(1);
      const pollPre = await rpc(52, "translation.pollCaptured", { limit: 100 });
      assert.equal(pollPre.result.preloadReset, true);
      const preOrigs = pollPre.result.preloadItems.map((x) => x.original);
      assert.ok(preOrigs.includes("村へようこそ"));
      assert.ok(preOrigs.includes("はい"));

      // 6) recentContext records translated displayed dialogue (both single-line Game_Message.add and multi-line convertEscapeCharacters)
      sandbox.Game_Message.prototype.add("既訳メッセージ");
      await rpc(530, "translation.setEntries", {
        entries: { "多行A\n多行B": "多行译文AB" },
        replace: false,
      });
      sandbox.Window_Base.prototype.convertEscapeCharacters("多行A\n多行B");
      const pollCtx = await rpc(53, "translation.pollCaptured", { limit: 100 });
      assert.ok(
        pollCtx.result.recentContext.some(
          (c) => c.original === "既訳メッセージ" && c.translated === "已译消息"
        )
      );
      assert.ok(
        pollCtx.result.recentContext.some(
          (c) => c.original === "多行A\n多行B" && c.translated === "多行译文AB"
        ),
        "multi-line convertEscapeCharacters hit must populate recentContext"
      );

      // 7) Regression: command101 busy returning false must NOT trigger lookahead;
      //    command101 advancing _index onto code 102 must respect Light/Balanced branch rules;
      //    walking from inside a taken 402/111 branch must skip untaken sibling 402/411 branches;
      //    disabling lookahead after drain must still emit lookaheadReplace=true.
      await rpc(54, "translation.configure", {
        enabled: true,
        captureUntranslated: true,
        lookaheadPreset: "light",
        preloadScene: false,
      });
      await rpc(55, "translation.pollCaptured", { limit: 100 }); // drain
      // Verify real busy behavior through the actual wrapped command101 hook:
      const busyInterp = Object.create(sandbox.Game_Interpreter.prototype);
      busyInterp._list = lookaheadList;
      busyInterp._index = 0;
      busyInterp._mockBusy = true;
      assert.equal(busyInterp.command101(), false);
      const pollBusy = await rpc(552, "translation.pollCaptured", { limit: 100 });
      assert.equal(pollBusy.result.lookaheadReplace, false, "busy command101 returning false must NOT trigger lookahead");
      assert.equal(pollBusy.result.lookaheadItems.length, 0);
      // Simulate real MV/MZ: command101 consumes 401 and advances _index onto following code 102
      const cmd101Plus102List = [
        { code: 101, indent: 0, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 0, parameters: ["質問文"] },
        { code: 102, indent: 0, parameters: [["はい選択", "いいえ選択"], 1, 0, 2, 0] },
        { code: 402, indent: 0, parameters: [0, "はい選択"] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["はい分岐内1"] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["はい分岐内2"] },
        { code: 402, indent: 0, parameters: [1, "いいえ選択"] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["いいえ分岐内1"] },
        { code: 404, indent: 0, parameters: [] },
        { code: 101, indent: 0, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 0, parameters: ["選択肢合流後の台詞"] },
        { code: 0, indent: 0, parameters: [] },
      ];
      const interpChoice = Object.create(sandbox.Game_Interpreter.prototype);
      interpChoice._list = cmd101Plus102List;
      interpChoice._index = 0;
      interpChoice._mockAdvanceTo102 = true;
      interpChoice.command101();
      assert.equal(interpChoice._index, 2);
      const pollOn102Light = await rpc(56, "translation.pollCaptured", { limit: 100 });
      const on102Origs = pollOn102Light.result.lookaheadItems.map((x) => x.original);
      assert.ok(on102Origs.includes("はい選択"));
      assert.ok(on102Origs.includes("いいえ選択"));
      assert.ok(!on102Origs.includes("はい分岐内1"), "command101 landing on 102 must NOT fall through 402 in Light preset");

      // Walking from inside taken 402 branch (index 4 -> 5) must skip untaken sibling 402 (いいえ分岐内1) and reach 合流後
      interpChoice._index = 5;
      interpChoice.command101();
      const pollInsideBranch = await rpc(57, "translation.pollCaptured", { limit: 100 });
      const insideOrigs = pollInsideBranch.result.lookaheadItems.map((x) => x.original);
      assert.ok(insideOrigs.includes("はい分岐内2"));
      assert.ok(!insideOrigs.includes("いいえ分岐内1"), "must skip untaken sibling 402 branch");
      assert.ok(insideOrigs.includes("選択肢合流後の台詞"), "must continue past 404 to post-choice dialogue");

      // Walking from inside taken 111 If branch must skip untaken 411 Else branch and reach post-412
      const ifElseList = [
        { code: 111, indent: 0, parameters: [0, 1, 0] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["IF内1"] },
        { code: 411, indent: 0, parameters: [] },
        { code: 101, indent: 1, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 1, parameters: ["ELSE内スキップ対象"] },
        { code: 412, indent: 0, parameters: [] },
        { code: 101, indent: 0, parameters: ["", 0, 0, 2, ""] },
        { code: 401, indent: 0, parameters: ["IF合流後の台詞"] },
        { code: 0, indent: 0, parameters: [] },
      ];
      interpChoice._list = ifElseList;
      interpChoice._index = 2;
      interpChoice.command101();
      const pollInsideIf = await rpc(58, "translation.pollCaptured", { limit: 100 });
      const insideIfOrigs = pollInsideIf.result.lookaheadItems.map((x) => x.original);
      assert.ok(!insideIfOrigs.includes("ELSE内スキップ対象"), "must skip untaken 411 Else branch");
      assert.ok(insideIfOrigs.includes("IF合流後の台詞"), "must continue past 412 to post-If dialogue");

      // Disabling lookahead AFTER queue was already drained must still send lookaheadReplace=true to clear backend queue
      await rpc(59, "translation.configure", {
        enabled: true,
        captureUntranslated: true,
        lookaheadPreset: "off",
        preloadScene: false,
      });
      const pollOffFlush = await rpc(60, "translation.pollCaptured", { limit: 100 });
      assert.equal(pollOffFlush.result.lookaheadReplace, true, "disabling lookahead must flush backend queue even when local queue was already drained");
      assert.equal(pollOffFlush.result.lookaheadItems.length, 0);

      // Silent setEntries updates dict/numTemplates/outputs for future hits WITHOUT calling refreshOpenWindows
      const silentPixi = new sandbox.PIXI.Text();
      silentPixi.text = "サイレント待機文字";
      let silentMsgRedraws = 0;
      const silentMsgWin = {
        visible: true,
        openness: 255,
        pause: true,
        _textState: null,
        _showFast: false,
        _waitCount: 0,
        _rendered: "",
        contents: { clear: () => { silentMsgWin._rendered = ""; } },
        resetFontSettings: () => {},
        createTextState: (t) => ({ index: 0, text: t, buffer: "", x: 0, y: 0, left: 0, height: 0 }),
        newPage: (ts) => { silentMsgRedraws++; silentMsgWin.contents.clear(); silentMsgWin._textState = ts; },
        processCharacter: (ts) => { ts.buffer += ts.text.charAt(ts.index++); },
        flushTextState: (ts) => { silentMsgWin._rendered += ts.buffer; ts.buffer = ""; },
      };
      sandbox.SceneManager._scene = { _windowLayer: { children: [silentMsgWin] }, _messageWindow: silentMsgWin };
      sandbox.Game_Message.prototype.clear();
      sandbox.Game_Message.prototype.add("サイレント待機文字");
      const silentSet = await rpc(61, "translation.setEntries", {
        entries: {
          "サイレント待機文字": "静默等待文本",
          "サイレント先読み台詞": "静默预翻台词",
          "体力10回復": "体力恢复10",
        },
        replace: false,
        silent: true,
      });
      assert.equal(silentSet.result.added, 3);
      assert.equal(silentMsgRedraws, 0, "silent setEntries must NOT trigger refreshOpenWindows redraw");
      assert.equal(silentPixi.text, "サイレント待機文字", "silent setEntries must NOT mutate live PIXI.Text");
      // Future lookups hit immediately from the silently updated dictionary & numeric template table
      assert.equal(sandbox.Game_Message.prototype.add("サイレント先読み台詞"), "静默预翻台词");
      assert.equal(sandbox.Window_Base.prototype.convertEscapeCharacters("体力88回復"), "体力恢复88");
      // Staged commit with silent=true must also swap dict without calling refreshOpenWindows
      const stagedSilentSet = await rpc(62, "translation.setEntries", {
        entries: {
          "サイレント待機文字": "静默等待文本",
          "ステージ静默台詞": "分阶段静默台词",
        },
        replace: true,
        staged: true,
        commit: true,
        txId: "mvmz-silent-tx",
        silent: true,
      });
      assert.equal(stagedSilentSet.result.committed, true);
      assert.equal(silentMsgRedraws, 0, "silent staged commit must NOT trigger refreshOpenWindows redraw");
      assert.equal(silentPixi.text, "サイレント待機文字", "silent staged commit must NOT mutate live PIXI.Text");
      assert.equal(sandbox.Game_Message.prototype.add("ステージ静默台詞"), "分阶段静默台词");

      // Non-silent setEntries (e.g. caught-up live line) refreshes open windows immediately
      sandbox.Game_Message.prototype.clear();
      sandbox.Game_Message.prototype.add("追いつき再描画台詞");
      await rpc(63, "translation.setEntries", {
        entries: { "追いつき再描画台詞": "追赶重绘台词" },
        replace: false,
        silent: false,
      });
      assert.equal(silentPixi.text, "静默等待文本", "silent=false setEntries must refresh live PIXI.Text");
      assert.ok(silentMsgRedraws >= 1, "silent=false setEntries must trigger refreshOpenWindows");
      assert.equal(silentMsgWin._rendered, "追赶重绘台词");
      sandbox.SceneManager._scene = null;

      // 8) Player-customized actor names, drawTextEx + convertEscapeCharacters double-capture/backflow,
      //    \x1bn<...> splitting, and Lunatlazur_ActorNameWindow redraws
      // Drain any previously captured entries first
      await rpc(64, "translation.pollCaptured", { limit: 500 });

      // Simulate Actors[2] with empty DB name customized by player to "ミミカミ",
      // Actors[3] with default DB name "デフォ" renamed by player to "カスタム名",
      // and Actors[4] with default DB name "ビキニメイド" NOT renamed (must still translate)
      const customActor2 = Object.assign(Object.create(sandbox.Game_Actor.prototype), {
        _actorId: 2,
        _name: "ミミカミ",
        actorId() { return 2; },
        name() { return this._name; },
      });
      const customActor3 = Object.assign(Object.create(sandbox.Game_Actor.prototype), {
        _actorId: 3,
        _name: "カスタム名",
        actorId() { return 3; },
        name() { return this._name; },
      });
      const defaultActor4 = Object.assign(Object.create(sandbox.Game_Actor.prototype), {
        _actorId: 4,
        _name: "ビキニメイド",
        actorId() { return 4; },
        name() { return this._name; },
      });
      sandbox.$dataActors[2] = { id: 2, name: "" };
      sandbox.$dataActors[3] = { id: 3, name: "デフォ" };
      sandbox.$dataActors[4] = { id: 4, name: "ビキニメイド" };
      sandbox.$gameActors._data = [null, mockActor, customActor2, customActor3, defaultActor4];
      const origPartyMembers = sandbox.$gameParty.members;
      sandbox.$gameParty.members = () => [customActor2, defaultActor4];
      realisticEscapeFlow = true;

      await rpc(65, "translation.setEntries", {
        entries: {
          "ミミカミ": "耳神",
          "カスタム名": "自定义名",
          "新カスタム名": "新自定义名",
          "ビキニメイド": "比基尼女仆装",
          "キャットメイド": "猫耳女仆装",
          "リード": "里德",
          "共に冒険をしている少女。\n\\n[2]に絶大な信頼を置いている。": "一同冒险的少女。\n对\\n[2]抱有极大的信赖。",
          "\\n<プラネッタ>こんにちは": "\\n<普拉涅塔>你好",
        },
        replace: true,
        silent: true,
      });

      const winInst = Object.create(sandbox.Window_Base.prototype);

      // Customized player names must NEVER be translated (even if present in dict!) or captured
      assert.equal(winInst.actorName(2), "ミミカミ");
      assert.equal(winInst.actorName(3), "カスタム名");
      assert.equal(winInst.actorName(4), "比基尼女仆装", "non-customized default actor name must still translate");
      assert.equal(winInst.partyMemberName(1), "ミミカミ", "customized party leader name must stay verbatim");
      assert.equal(winInst.partyMemberName(2), "比基尼女仆装", "non-customized party member must still translate");
      const customBmp = Object.assign(Object.create(sandbox.Bitmap.prototype), {
        width: 200,
        fontSize: 24,
        _redrawn: [],
        clearRect() {},
      });
      const origCustomBmpDraw = customBmp.drawText;
      customBmp.drawText = function (text, x, y, mw, lh, al) {
        const res = origCustomBmpDraw.call(this, text, x, y, mw, lh, al);
        this._redrawn.push(res);
        return res;
      };
      assert.equal(customBmp.drawText("ミミカミ", 0, 0, 120, 28, "left"), "ミミカミ");
      const customPixi = new sandbox.PIXI.Text();
      customPixi.text = "ミミカミ";
      assert.equal(customPixi.text, "ミミカミ");
      assert.equal(sandbox.Bitmap.prototype.drawText("カスタム名"), "カスタム名");
      assert.equal(winInst.drawTextEx("ミミカミ"), "ミミカミ");
      assert.equal(sandbox.Game_Message.prototype.setSpeakerName("ミミカミ"), "ミミカミ");

      // Trigger non-silent setEntries (refreshOpenWindows): customized player name on Bitmap/PIXI
      // MUST NOT be overwritten with dict entry ("耳神") during delayed redraw!
      await rpc(651, "translation.setEntries", {
        entries: {
          "別の未訳文字列": "其他译文",
          "一行目台詞": "第一行译文",
          "二行目台詞": "第二行译文",
          "\\n<\\C[2]プラネッタ>彩り挨拶": "\\n<\\C[2]普拉涅塔>彩色问候",
        },
        replace: false,
        silent: false,
      });
      assert.equal(customPixi.text, "ミミカミ", "refreshOpenWindows must NEVER overwrite customized PIXI.Text with dict value");
      assert.ok(
        !customBmp._redrawn.includes("耳神"),
        "refreshOpenWindows must NEVER overwrite customized Bitmap drawText with dict value"
      );

      // Lazily adding a new customized actor into the SAME $gameActors._data array must immediately
      // invalidate customNameCache without waiting for the 500ms TTL.
      sandbox.$dataActors[5] = { id: 5, name: "" };
      const lazyActor5 = Object.assign(Object.create(sandbox.Game_Actor.prototype), {
        _actorId: 5,
        _name: "遅延主人公",
        actorId() { return 5; },
        name() { return this._name; },
      });
      await rpc(652, "translation.setEntries", {
        entries: { "遅延主人公": "延迟主角" },
        replace: false,
        silent: true,
      });
      sandbox.$gameActors._data[5] = lazyActor5;
      assert.equal(sandbox.Bitmap.prototype.drawText("遅延主人公"), "遅延主人公", "lazy actor insertion must immediately invalidate customNameCache");

      // Multi-line Window_Message where each line was individually translated by Game_Message.add
      // must NOT backflow joined Chinese text in convertEscapeCharacters, and partial translation
      // must NOT capture mixed Chinese+Japanese Frankenstein string.
      sandbox.Game_Message.prototype.clear();
      const l1 = sandbox.Game_Message.prototype.add("一行目台詞");
      const l2 = sandbox.Game_Message.prototype.add("二行目台詞");
      assert.equal(l1, "第一行译文");
      assert.equal(l2, "第二行译文");
      assert.equal(winInst.convertEscapeCharacters(l1 + "\n" + l2), "第一行译文\n第二行译文");
      const l3Untrans = sandbox.Game_Message.prototype.add("部分未訳の二行目");
      assert.equal(l3Untrans, "部分未訳の二行目");
      assert.equal(winInst.convertEscapeCharacters(l1 + "\n" + l3Untrans), "第一行译文\n部分未訳の二行目");

      // Colored speaker inside \n<\C[2]普拉涅塔> must also be registered in outputs to prevent backflow
      assert.equal(winInst.drawTextEx("\\C[2]普拉涅塔"), "\x1bC[2]普拉涅塔");

      // setName must immediately invalidate custom name cache without waiting for TTL
      customActor3.setName("新カスタム名");
      assert.equal(winInst.actorName(3), "新カスタム名");
      assert.equal(sandbox.Bitmap.prototype.drawText("新カスタム名"), "新カスタム名");

      // Pure \N[4] and \V[5] escape expansions MUST keep working
      assert.equal(winInst.convertEscapeCharacters("\\N[4]"), "比基尼女仆装");
      assert.equal(winInst.convertEscapeCharacters("\\V[5]"), "\x1bC[1]猫耳女仆装\x1bC[0]");

      // Real nested drawTextEx -> convertEscapeCharacters -> actorName chain:
      // a) Untranslated line with \n[2] must capture ONCE (drawTextEx only, NO window.expanded duplicate!)
      const rawProfileUntrans = "共に冒険をしている幼女。\n\\n[2]なら何でもできると信じている。";
      const renderedUntrans = winInst.drawTextEx(rawProfileUntrans, 0, 0);
      assert.equal(renderedUntrans, "共に冒険をしている幼女。\nミミカミなら何でもできると信じている。");

      // b) Already-translated line with \n[2] must render translated text + verbatim player name with ZERO backflow!
      const renderedTrans = winInst.drawTextEx("共に冒険をしている少女。\n\\n[2]に絶大な信頼を置いている。", 0, 0);
      assert.equal(renderedTrans, "一同冒险的少女。\n对ミミカミ抱有极大的信赖。");

      // c) Untranslated \n<プラネッタ>テスト must NOT split \x1bn<プラネッタ> into \x1bn + <プラネッタ>テスト!
      const renderedNameBoxUntrans = winInst.convertEscapeCharacters("\\n<プラネッタ>テスト");
      assert.equal(renderedNameBoxUntrans, "\x1bn<プラネッタ>テスト");

      // d) Translated \n<普拉涅塔>你好 must NOT backflow "普拉涅塔" or "你好" when Lunatlazur_ActorNameWindow draws them
      assert.equal(winInst.drawTextEx("普拉涅塔"), "普拉涅塔");
      assert.equal(winInst.drawTextEx("你好"), "你好");

      // e) Lunatlazur_ActorNameWindow redraw during redrawMessageWindow
      let lunaActorName = "";
      const lunaNameWin = {
        visible: true,
        _text: "プラネッタ",
        processActorName(txt) {
          const m = txt.match(/(?:\\|\x1b)n<([^>]+)>/i);
          if (m) {
            lunaActorName = m[1];
            this._text = m[1];
            return txt.replace(m[0], "");
          }
          return txt;
        },
        refresh() {},
      };
      const lunaMsgWin = {
        visible: true,
        openness: 255,
        pause: true,
        _textState: null,
        _showFast: false,
        _waitCount: 0,
        _rendered: "",
        _nameWindow: lunaNameWin,
        contents: { clear: () => { lunaMsgWin._rendered = ""; } },
        resetFontSettings: () => {},
        createTextState: (t) => ({ index: 0, text: t, buffer: "", x: 0, y: 0, left: 0, height: 0 }),
        newPage: (ts) => { lunaMsgWin.contents.clear(); lunaMsgWin._textState = ts; },
        processCharacter: (ts) => { ts.buffer += ts.text.charAt(ts.index++); },
        flushTextState: (ts) => { lunaMsgWin._rendered += ts.buffer; ts.buffer = ""; },
      };
      sandbox.SceneManager._scene = { _windowLayer: { children: [lunaMsgWin, lunaNameWin] }, _messageWindow: lunaMsgWin };
      sandbox.Game_Message.prototype.clear();
      sandbox.Game_Message.prototype.add("\\n<プラネッタ>おはよう");
      await rpc(66, "translation.setEntries", {
        entries: { "\\n<プラネッタ>おはよう": "\\n<普拉涅塔>早安" },
        replace: false,
        silent: false,
      });
      assert.equal(lunaActorName, "普拉涅塔", "Lunatlazur_ActorNameWindow must extract and redraw translated speaker name");
      assert.equal(lunaMsgWin._rendered, "早安", "Message body must strip \\n<...> after Lunatlazur processActorName");
      sandbox.SceneManager._scene = null;
      sandbox.$gameParty.members = origPartyMembers;
      realisticEscapeFlow = false;

      const capAfter = await rpc(67, "translation.pollCaptured", { limit: 500 });
      const capItems = capAfter.result.items || [];
      const capOrigs = capItems.map((it) => it.original);
      assert.ok(!capOrigs.includes("ミミカミ"), "customized player name must not be captured");
      assert.ok(!capOrigs.includes("カスタム名"), "renamed actor name must not be captured");
      assert.ok(!capOrigs.includes("新カスタム名"), "setName-updated actor name must not be captured");
      assert.ok(capOrigs.includes(rawProfileUntrans), "raw untranslated drawTextEx profile must be captured once");
      assert.ok(
        !capOrigs.includes("共に冒険をしている幼女。\nミミカミなら何でもできると信じている。"),
        "convertEscapeCharacters inside drawTextEx must NOT double-capture window.expanded"
      );
      assert.ok(
        !capOrigs.some((o) => o.includes("一同冒险的少女")),
        "expanded translated profile must not backflow Chinese"
      );
      assert.ok(
        !capOrigs.some((o) => o.startsWith("<プラネッタ>")),
        "\\x1bn<...> must not split into corrupted <プラネッタ> fragment"
      );
      assert.ok(!capOrigs.includes("普拉涅塔"), "translated Lunatlazur speaker must not backflow");
      assert.ok(!capOrigs.includes("你好"), "translated Lunatlazur body must not backflow");
      assert.ok(!capOrigs.includes("遅延主人公"), "lazily instantiated custom actor name must not be captured");
      assert.ok(
        !capOrigs.includes("第一行译文\n第二行译文"),
        "joined per-line translated message must not backflow in convertEscapeCharacters"
      );
      assert.ok(
        !capOrigs.includes("第一行译文\n部分未訳の二行目"),
        "partial translated multiline message must not capture mixed Chinese+Japanese hybrid"
      );
      assert.ok(
        !capOrigs.includes("\\C[2]普拉涅塔"),
        "colored translated speaker name must not backflow"
      );

      console.log("mvmz-agent E2E test passed (67/67 RPCs + custom actor names + escape backflow/Lunatlazur + silent setEntries + lookahead/preload + branch isolation + frame lock + RM parity + snapshot hardening + circuit breaker + staged dict verified)");
      transport.close();
      server.close();
    })().catch((err) => {
      console.error(err);
      process.exit(1);
    });
  });

  await new Promise((r) => server.listen(pipeName, r));
  vm.runInNewContext(agentSource, sandbox);
  const transport = sandbox.__OKM_START_MVMZ__({ pipeName, authNonce: "test" });
}

runTest();
