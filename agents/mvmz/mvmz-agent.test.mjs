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
    $dataItems: [null, { id: 1, name: "Potion", description: "Heal", iconIndex: 176 }, { id: 2, name: "Elixir", description: "Full", iconIndex: 177 }],
    $dataWeapons: [null, { id: 1, name: "Sword" }],
    $dataArmors: [null, { id: 1, name: "Shield" }],
    $dataMapInfos: [null, { id: 1, name: "Capital" }],
    $dataCommonEvents: [null, { id: 1, name: "Init", trigger: 0, switchId: 0, list: [{ code: 101, indent: 0, parameters: ["Actor1"] }, { code: 0, indent: 0, parameters: [] }] }],
    $gameSystem: { playtime: () => 125, playtimeText: () => "2m05s", _menuEnabled: true, _saveEnabled: true, _formationEnabled: true },
    $gameTemp: { _reservedCe: 0, reserveCommonEvent: (id) => { sandbox.$gameTemp._reservedCe = id; } },
    $gameParty: {
      _gold: 1000,
      gold: () => sandbox.$gameParty._gold,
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
      displayName: () => "Capital",
      width: () => 20,
      height: () => 15,
      events: () => [{ eventId: () => 4, x: 5, y: 6, event: () => ({ id: 4, name: "Chest", note: "", pages: [{ conditions: {}, list: [{ code: 125, indent: 0, parameters: [0, 0, 100] }] }] }) }],
      event: (id) => (id === 4 ? { eventId: () => 4, x: 5, y: 6, event: () => ({ id: 4, name: "Chest", note: "", pages: [{ conditions: {}, list: [{ code: 125, indent: 0, parameters: [0, 0, 100] }] }] }) } : null),
    },
    $gamePlayer: { x: 2, y: 3, locate: (x, y) => { sandbox.$gamePlayer.x = x; sandbox.$gamePlayer.y = y; }, canEncounter: () => true },
    $gameTroop: { members: () => [mockEnemy], turnCount: () => 1 },
    SceneManager: { updateMain: () => {} },
    BattleManager: { processVictory: () => { victoryCalled = true; inBattle = false; }, processAbort: () => {}, processDefeat: () => {} },
    Game_Player: { prototype: { canEncounter: () => true } },
    Game_Action: { prototype: { executeHpDamage: (_t, v) => v } },
    Game_Battler: { prototype: { gainHp: (v) => { mockActor._hp += v; } } },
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

      await rpc(3, "inventory.set", { kind: "item", id: 2, count: 15 });
      assert.equal(itemCounts[2], 15);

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

      console.log("mvmz-agent E2E test passed (19/19 RPCs + frame lock + RM parity verified)");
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
