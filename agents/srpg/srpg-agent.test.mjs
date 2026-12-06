import assert from "node:assert/strict";

const makeList = (arr) => ({
  getCount: () => arr.length,
  getData: (i) => arr[i],
  getDataFromId: (id) => arr.find((x) => x.getId() === id),
});

function createMockUnit(id, name, hp, pow) {
  let _lv = 1;
  let _exp = 0;
  let _hp = hp;
  let _wait = false;
  let _alive = 0;
  const params = [hp, pow, 3, 8, 9, 5, 4, 2, 5, 1, 6];
  return {
    getId: () => id,
    getName: () => name,
    getClass: () => ({ getName: () => "Knight" }),
    getLv: () => _lv,
    setLv: (v) => { _lv = v; },
    getExp: () => _exp,
    setExp: (v) => { _exp = v; },
    getHp: () => _hp,
    setHp: (v) => { _hp = v; },
    isWait: () => _wait,
    setWait: (v) => { _wait = v; },
    getAliveState: () => _alive,
    setAliveState: (v) => { _alive = v; },
    getParamValue: (i) => params[i],
    setParamValue: (i, v) => { params[i] = v; },
  };
}

let gold = 500;
let bonus = 50;
const switches = [false, true];
const vars = [10, 20];
const stock = [];
const hero = createMockUnit(1, "Runan", 30, 10);
const weaponsDb = [{ getId: () => 101, getName: () => "Iron Sword", getLimit: () => 40 }];
const itemsDb = [{ getId: () => 201, getName: () => "Potion", getLimit: () => 3 }];

let currentScene = 0; // Start on Title Screen (SceneType.TITLE = 0)
globalThis.SceneType = { TITLE: 0, FREE: 1, BATTLESETUP: 2, BATTLERESULT: 3, REST: 4, EVENT: 5, GAMEOVER: 6 };
globalThis.ParamType = { HP: 0, POW: 1, MAG: 2, SKI: 3, SPD: 4, LCK: 5, DEF: 6, MDF: 7, MOV: 8, WLV: 9, BLD: 10 };
const titleGuardList = {
  getCount: () => {
    if (currentScene === 0) throw new Error("DataList::getCount called on Title Screen (NULL pointer in game.exe!)");
    return 1;
  },
  getData: () => hero,
};
globalThis.PlayerList = {
  getMainList: () => (currentScene === 0 ? titleGuardList : makeList([hero])),
  getSortieDefaultList: () => (currentScene === 0 ? titleGuardList : makeList([hero])),
};
globalThis.AllyList = { getAliveList: () => makeList([]) };
globalThis.EnemyList = { getAliveList: () => makeList([]) };
globalThis.StockItemControl = {
  getStockItemArray: () => stock,
  pushStockItem: (x) => stock.push(x),
};

const swTable = {
  getSwitchCount: () => switches.length,
  getSwitchName: (i) => `SW_${i}`,
  isSwitchOn: (i) => switches[i],
  setSwitch: (i, v) => { switches[i] = v; },
};
const varTable = {
  getVariableCount: () => vars.length,
  getVariableName: (i) => `VAR_${i}`,
  getVariable: (i) => vars[i],
  setVariable: (i, v) => { vars[i] = v; },
};

globalThis.root = {
  getBaseScene: () => currentScene,
  getMetaSession: () => ({
    getGameTitle: () => "Mock SRPG",
    getGold: () => gold,
    setGold: (v) => { gold = v; },
    getBonus: () => bonus,
    setBonus: (v) => { bonus = v; },
    getGlobalSwitchTable: () => swTable,
    getVariableTable: () => varTable,
  }),
  getCurrentSession: () => ({
    getCurrentMapInfo: () => ({ getName: () => "Stage 1", getLocalSwitchTable: () => swTable }),
  }),
  getBaseData: () => ({
    getWeaponList: () => makeList(weaponsDb),
    getItemList: () => makeList(itemsDb),
  }),
  duplicateItem: (src) => {
    let lim = 15;
    return {
      getId: src.getId,
      getName: src.getName,
      isWeapon: () => true,
      getLimit: () => lim,
      getLimitMax: () => src.getLimit(),
      setLimit: (v) => { lim = v; },
    };
  },
};

await import("./srpg-agent.js");

function callRpc(method, params = {}) {
  const res = JSON.parse(globalThis.__okmSrpgDispatch(method, JSON.stringify(params)));
  assert.equal(res.ok, true, res.message);
  return res.result;
}

const ready = JSON.parse(globalThis.__okmSrpgReadyInfo());
assert.equal(ready.engineId, "srpg-studio");
assert.ok(ready.capabilities.includes("srpg.panel"));

// Title Screen safety: none of these may touch DataList::getCount or crash
assert.equal(callRpc("srpg.status").inGame, false);
assert.equal(callRpc("srpg.units.list", { group: "player" }).units.length, 0);
assert.equal(callRpc("srpg.items.list", { scope: "stock" }).entries.length, 0);
assert.equal(callRpc("srpg.switches.list", { scope: "global" }).entries.length, 0);
assert.equal(callRpc("srpg.variables.list", { tableIndex: 0 }).entries.length, 0);
assert.equal(globalThis.__okmSrpgTickLocks(), 0);

// Enter active map (SceneType.FREE = 1)
currentScene = 1;

// Currency & bonus
callRpc("currency.set", { value: 9999 });
assert.equal(gold, 9999);
callRpc("srpg.bonus.set", { value: 888 });
assert.equal(bonus, 888);

// Units patch
const patched = callRpc("srpg.units.patch", { unitId: 1, lv: 15, pow: 25, fullHeal: true });
assert.equal(patched.lv, 15);
assert.equal(patched.stats.pow, 25);

// Give item + restore durability
callRpc("srpg.items.give", { id: 101, isWeapon: true, count: 1 });
assert.equal(stock.length, 1);
callRpc("srpg.items.restoreDurability", { index: 0 });
assert.equal(stock[0].getLimit(), 40);

// Switches & variables
callRpc("srpg.switches.set", { scope: "global", index: 0, value: true });
assert.equal(switches[0], true);
callRpc("srpg.variables.set", { tableIndex: 0, index: 1, value: 777 });
assert.equal(vars[1], 777);

// Unit stat lock
callRpc("lock.set", {
  rule: {
    id: "lock_pow",
    targetKind: "srpgUnitStat",
    targetPath: { unitId: 1, stat: "pow" },
    mode: "min",
    value: 50,
    enabled: true,
  },
});
assert.equal(hero.getParamValue(1), 50);

// Verify ES3 JSON polyfill works even when global JSON is undefined
const SavedJSON = globalThis.JSON;
globalThis.JSON = undefined;
const polyRaw = globalThis.__okmSrpgDispatch("currency.get", '{"unused":1}');
globalThis.JSON = SavedJSON;
const polyParsed = JSON.parse(polyRaw);
assert.equal(polyParsed.ok, true);
assert.equal(polyParsed.result.value, 9999);

// Verify Windows jscript.dll-like VM environment (no globalThis, no JSON)
import fs from "node:fs";
import vm from "node:vm";
const agentCode = fs.readFileSync(new URL("./srpg-agent.js", import.meta.url), "utf8");
const jscriptSandbox = {
  SceneType: globalThis.SceneType,
  ParamType: globalThis.ParamType,
  PlayerList: globalThis.PlayerList,
  AllyList: globalThis.AllyList,
  EnemyList: globalThis.EnemyList,
  StockItemControl: globalThis.StockItemControl,
  root: globalThis.root,
};
vm.createContext(jscriptSandbox);
vm.runInContext(agentCode, jscriptSandbox);
const vmReady = JSON.parse(vm.runInContext("__okmSrpgReadyInfo()", jscriptSandbox));
assert.equal(vmReady.engineId, "srpg-studio");
const vmStatus = JSON.parse(vm.runInContext('__okmSrpgDispatch("srpg.status", "{}")', jscriptSandbox));
assert.equal(vmStatus.ok, true);
assert.equal(vmStatus.result.gold, 9999);

// Runtime translation tests
assert.ok(ready.capabilities.includes("translation.runtime"));
callRpc("translation.configure", { enabled: true, captureUntranslated: true });
callRpc("translation.setEntries", { entries: { "Iron Sword": "铁剑" }, replace: true });
const ext = callRpc("translation.extractRuntime");
assert.ok(ext.items.some((it) => it.original === "Iron Sword"));

console.log("srpg-agent.test.mjs: ALL TESTS PASSED");
