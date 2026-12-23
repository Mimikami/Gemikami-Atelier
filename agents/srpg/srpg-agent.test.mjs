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
callRpc("translation.setEntries", { entries: { "Iron Sword": "铁剑", "スタート": "开始", "タイトル": "标题" }, replace: true });
const ext = callRpc("translation.extractRuntime");
assert.ok(ext.items.some((it) => it.original === "Iron Sword"));

// 1) All TextRenderer methods + lazy hook retry + getTextWidth no-capture + single-kana skip
const drawn = [];
globalThis.TextRenderer = {
  drawRangeText(x, y, text) { drawn.push(["range", text]); },
  drawTitleText(x, y, text) { drawn.push(["title", text]); },
  drawScreenTopText(text) { drawn.push(["top", text]); },
  getTextWidth(text) { drawn.push(["width", text]); return text.length * 10; },
};
const cfg2 = callRpc("translation.configure", { enabled: true, captureUntranslated: true });
assert.ok(cfg2.hookedTargets.includes("TextRenderer.drawRangeText"));
assert.ok(cfg2.hookedTargets.includes("TextRenderer.getTextWidth"));

globalThis.TextRenderer.drawRangeText(0, 0, "スタート");
globalThis.TextRenderer.drawTitleText(0, 0, "タイトル");
globalThis.TextRenderer.drawScreenTopText("未知トップ");
globalThis.TextRenderer.drawRangeText(0, 0, "の");
globalThis.TextRenderer.drawRangeText(0, 0, "。");
assert.equal(globalThis.TextRenderer.getTextWidth("スタート"), 20);
assert.equal(globalThis.TextRenderer.getTextWidth("未収録幅"), 40);
assert.deepEqual(drawn, [
  ["range", "开始"],
  ["title", "标题"],
  ["top", "未知トップ"],
  ["range", "の"],
  ["range", "。"],
  ["width", "开始"],
  ["width", "未収録幅"],
]);
const polled1 = callRpc("translation.pollCaptured", { limit: 50 });
const origs1 = polled1.items.map((x) => x.original);
assert.ok(origs1.includes("未知トップ"));
assert.ok(!origs1.includes("の"));
assert.ok(!origs1.includes("。"));
assert.ok(!origs1.includes("未収録幅"));

// 2) Late MessageAnalyzer hook translates cleanly without double-replay
const msgCalls = [];
globalThis.MessageAnalyzer = {
  setMessageAnalyzerText(text) { msgCalls.push(text); },
};
callRpc("translation.pollCaptured", { limit: 50 }); // triggers lazy hook installation
globalThis.MessageAnalyzer.setMessageAnalyzerText("こんにちは、世界！");
assert.deepEqual(msgCalls, ["こんにちは、世界！"]);
callRpc("translation.setEntries", { entries: { "こんにちは、世界！": "你好，世界！" }, replace: false });
assert.deepEqual(msgCalls, ["こんにちは、世界！"]);
globalThis.MessageAnalyzer.setMessageAnalyzerText("こんにちは、世界！");
assert.deepEqual(msgCalls, ["こんにちは、世界！", "你好，世界！"]);

// 3) Window title capture, translation, and restore on disable
globalThis.__okmOrigWindowTitle = "竜と獣が沈む水槽";
callRpc("translation.configure", { enabled: true, captureUntranslated: true });
assert.equal(globalThis.__okmSrpgDesiredTitle(), "竜と獣が沈む水槽");
const titlePolled = callRpc("translation.pollCaptured", { limit: 50 });
assert.ok(titlePolled.items.some((x) => x.original === "竜と獣が沈む水槽"));
callRpc("translation.setEntries", { entries: { "竜と獣が沈む水槽": "龙与兽沉没的水槽" }, replace: false });
assert.equal(globalThis.__okmSrpgDesiredTitle(), "龙与兽沉没的水槽");
callRpc("translation.configure", { enabled: false });
assert.equal(globalThis.__okmSrpgDesiredTitle(), "竜と獣が沈む水槽");
callRpc("translation.configure", { enabled: true, captureUntranslated: true });

// 4) Title screen (active === false) still extracts getBaseData()
globalThis.root.getBaseScene = () => 0; // SceneType.TITLE
const extTitle = callRpc("translation.extractRuntime");
assert.ok(extTitle.items.some((it) => it.original === "Iron Sword"));

// 5) Staged multi-batch translation.setEntries: abort preserves active dict, commit swaps atomically
const srpgInit = callRpc("translation.setEntries", { entries: { "Old Sword": "旧剑" }, replace: true });
assert.equal(srpgInit.dictSize, 1);
const srpgSt = callRpc("translation.setEntries", {
  entries: { "New Axe": "新斧" },
  replace: true,
  staged: true,
  commit: false,
  txId: "srpg-1",
});
assert.equal(srpgSt.staged, true);
assert.equal(srpgSt.dictSize, 1);
const srpgAb = callRpc("translation.setEntries", { entries: {}, abort: true, txId: "srpg-1" });
assert.equal(srpgAb.aborted, true);
assert.equal(srpgAb.dictSize, 1);
const srpgUninit = JSON.parse(
  globalThis.__okmSrpgDispatch("translation.setEntries", JSON.stringify({
    entries: { "Rogue": "孤" },
    replace: false,
    staged: true,
    commit: true,
    txId: "srpg-orphan",
  }))
);
assert.equal(srpgUninit.ok, false);
assert.match(srpgUninit.message, /not initialized/);
callRpc("translation.setEntries", {
  entries: { "New Axe": "新斧" },
  replace: true,
  staged: true,
  commit: false,
  txId: "srpg-2",
});
const srpgBadTx = JSON.parse(
  globalThis.__okmSrpgDispatch("translation.setEntries", JSON.stringify({
    entries: { "Bad": "错" },
    replace: false,
    staged: true,
    commit: true,
    txId: "srpg-wrong",
  }))
);
assert.equal(srpgBadTx.ok, false);
assert.match(srpgBadTx.message, /txId mismatch/);
const srpgCommit = callRpc("translation.setEntries", {
  entries: { "New Bow": "新弓" },
  replace: false,
  staged: true,
  commit: true,
  txId: "srpg-2",
});
assert.equal(srpgCommit.committed, true);
assert.equal(srpgCommit.dictSize, 2);

// 6) SRPG Studio rolling lookahead (MessageAnalyzer -> EventCommandList), branch peek, map & rest-area preload, Title-Screen guard & recentContext
globalThis.EventCommandType = { MESSAGESHOW: 0, CHOICESHOW: 4 };
const makeCmd = (text, speaker, choices) => ({
  getEventCommandType: () => (choices ? 4 : 0),
  getText: () => text || "",
  getUnit: () => (speaker ? { getName: () => speaker } : null),
  getChoiceCount: () => (choices ? choices.length : 0),
  getChoiceText: (i) => (choices ? choices[i] : ""),
});
const map1OpeningCmds = makeList([
  makeCmd("第1話の開始台詞", "ルナン"),
  makeCmd("次の会話ライン1", "ルナン"),
  makeCmd("次の会話ライン2", "騎士"),
  makeCmd("", null, ["選択肢：進む", "選択肢：退く"]),
  makeCmd("分岐後の台詞1", "ルナン"),
  makeCmd("分岐後の台詞2", "ルナン"),
  makeCmd("分岐後の台詞3", "ルナン"),
]);
const map1Info = {
  getId: () => 1,
  getName: () => "第1章 王都防衛",
  getDescription: () => "王都を守る戦い",
  getLocalSwitchTable: () => swTable,
  getOpeningEventList: () => makeList([{ getName: () => "OP", getEventCommandList: () => map1OpeningCmds }]),
  getTalkEventList: () => makeList([{ getName: () => "会話", getEventCommandList: () => makeList([makeCmd("会話イベント台詞", "村人")]) }]),
  getEnemyList: () => makeList([{ getName: () => "帝国兵", getDescription: () => "帝国の歩兵" }]),
};
const restAreaInfo = {
  getId: () => 10,
  getName: () => "王都の拠点",
  getDescription: () => "次の出撃に備える",
  getLocalSwitchTable: () => swTable,
  getTalkEventList: () => makeList([{ getName: () => "拠点会話", getEventCommandList: () => makeList([makeCmd("拠点での作戦会議", "軍師")]) }]),
};
let activeContainer = map1Info;
globalThis.root.getCurrentSession = () => ({
  getCurrentMapInfo: () => {
    if (currentScene === 0) throw new Error("Must not call getCurrentMapInfo on Title Screen!");
    return activeContainer;
  },
});

// Title screen safety with preloadScene=true
currentScene = 0;
globalThis.root.getBaseScene = () => currentScene;
callRpc("translation.setEntries", { entries: { "第1話の開始台詞": "第1话的开场台词" }, replace: true });
callRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "light", preloadScene: true });
const srpgTitlePre = callRpc("translation.pollCaptured", { limit: 100 });
assert.equal(srpgTitlePre.preloadItems.length, 0);

// Enter Map 1 (SceneType.FREE = 1): preloadScene preloads map events + units
currentScene = 1;
const srpgMapPre = callRpc("translation.pollCaptured", { limit: 100 });
assert.equal(srpgMapPre.preloadReset, true);
const mapPreOrigs = srpgMapPre.preloadItems.map((x) => x.original);
assert.ok(mapPreOrigs.includes("第1章 王都防衛"));
assert.ok(mapPreOrigs.includes("会話イベント台詞"));
assert.ok(mapPreOrigs.includes("帝国兵"));
assert.equal(srpgMapPre.items.length, 0, "preload must not pollute live captured items");

// Light lookahead: translates upcoming lines + choice labels, stops at ChoiceShow
globalThis.MessageAnalyzer.setMessageAnalyzerText("第1話の開始台詞");
const srpgLight = callRpc("translation.pollCaptured", { limit: 100 });
assert.equal(srpgLight.lookaheadReplace, true);
const sLightOrigs = srpgLight.lookaheadItems.map((x) => x.original);
assert.ok(sLightOrigs.includes("次の会話ライン1"));
assert.ok(sLightOrigs.includes("次の会話ライン2"));
assert.ok(sLightOrigs.includes("選択肢：進む"));
assert.ok(sLightOrigs.includes("選択肢：退く"));
assert.ok(!sLightOrigs.includes("分岐後の台詞1"), "light must stop at ChoiceShow");
assert.ok(srpgLight.recentContext.some((c) => c.original === "第1話の開始台詞" && c.translated === "第1话的开场台词"));

// Balanced lookahead: peeks 2 lines past ChoiceShow
callRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "balanced", preloadScene: true });
globalThis.MessageAnalyzer.setMessageAnalyzerText("第1話の開始台詞");
const srpgBal = callRpc("translation.pollCaptured", { limit: 100 });
const sBalOrigs = srpgBal.lookaheadItems.map((x) => x.original);
assert.ok(sBalOrigs.includes("分岐後の台詞1"));
assert.ok(sBalOrigs.includes("分岐後の台詞2"));
assert.ok(!sBalOrigs.includes("分岐後の台詞3"));

// Aggressive lookahead: peeks 3 lines past ChoiceShow
callRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "aggressive", preloadScene: true });
globalThis.MessageAnalyzer.setMessageAnalyzerText("第1話の開始台詞");
const srpgAgg = callRpc("translation.pollCaptured", { limit: 100 });
assert.ok(srpgAgg.lookaheadItems.some((x) => x.original === "分岐後の台詞3"));

// Switch to Rest Area (SceneType.REST = 4): triggers preloadReset + preloads rest area talks
currentScene = 4;
activeContainer = restAreaInfo;
const srpgRestPre = callRpc("translation.pollCaptured", { limit: 100 });
assert.equal(srpgRestPre.preloadReset, true);
const restOrigs = srpgRestPre.preloadItems.map((x) => x.original);
assert.ok(restOrigs.includes("王都の拠点"));
assert.ok(restOrigs.includes("拠点での作戦会議"));

// Regression: disabling lookahead & preload after drain must still emit lookaheadReplace & preloadReset
callRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "off", preloadScene: false });
const srpgOffFlush = callRpc("translation.pollCaptured", { limit: 100 });
assert.equal(srpgOffFlush.lookaheadReplace, true, "disabling lookahead must emit lookaheadReplace after drain");
assert.equal(srpgOffFlush.preloadReset, true, "disabling preload must emit preloadReset after drain");
assert.equal(srpgOffFlush.lookaheadItems.length, 0);
assert.equal(srpgOffFlush.preloadItems.length, 0);

// Silent setEntries (incremental + staged commit) updates dictionary & numeric templates
// WITHOUT calling syncWindowTitle(), while silent=false still invokes syncWindowTitle().
// Note: transState.origWindowTitle was already latched above as "竜と獣が沈む水槽".
const beforeSilentPoll = callRpc("translation.pollCaptured", { limit: 100 });
const srpgSilent = callRpc("translation.setEntries", {
  entries: {
    "竜と獣が沈む水槽": "龙与兽沉没的水槽",
    "静默先読み台詞": "静默预翻SRPG台词",
    "第2章": "第2章译文",
  },
  replace: false,
  silent: true,
});
assert.equal(srpgSilent.added, 3);
const afterSilentPoll = callRpc("translation.pollCaptured", { limit: 100 });
assert.equal(afterSilentPoll.hitCount, beforeSilentPoll.hitCount, "silent=true incremental setEntries must NOT invoke syncWindowTitle");
assert.equal(afterSilentPoll.missCount, beforeSilentPoll.missCount, "silent=true incremental setEntries must NOT increment missCount");
globalThis.MessageAnalyzer.setMessageAnalyzerText("静默先読み台詞");
assert.equal(msgCalls[msgCalls.length - 1], "静默预翻SRPG台词");
globalThis.MessageAnalyzer.setMessageAnalyzerText("第9章");
assert.equal(msgCalls[msgCalls.length - 1], "第9章译文");

// Staged commit with silent=true must also skip syncWindowTitle
const beforeStagedPoll = callRpc("translation.pollCaptured", { limit: 100 });
callRpc("translation.setEntries", {
  entries: {
    "竜と獣が沈む水槽": "龙与兽沉没的水槽",
    "ステージ静默台詞": "分阶段静默台词",
  },
  replace: true,
  staged: true,
  commit: true,
  txId: "srpg-silent-tx",
  silent: true,
});
const afterStagedPoll = callRpc("translation.pollCaptured", { limit: 100 });
assert.equal(afterStagedPoll.hitCount, beforeStagedPoll.hitCount, "silent=true staged commit must NOT invoke syncWindowTitle");
assert.equal(afterStagedPoll.missCount, beforeStagedPoll.missCount, "silent=true staged commit must NOT increment missCount");
globalThis.MessageAnalyzer.setMessageAnalyzerText("ステージ静默台詞");
assert.equal(msgCalls[msgCalls.length - 1], "分阶段静默台词");

// Non-silent (silent=false) invokes syncWindowTitle (translating origWindowTitle and bumping hitCount)
const beforeLoudPoll = callRpc("translation.pollCaptured", { limit: 100 });
callRpc("translation.setEntries", {
  entries: { "追いつきSRPG台詞": "追赶SRPG台词" },
  replace: false,
  silent: false,
});
const afterLoudPoll = callRpc("translation.pollCaptured", { limit: 100 });
assert.equal(afterLoudPoll.hitCount, beforeLoudPoll.hitCount + 1, "silent=false setEntries must invoke syncWindowTitle");

console.log("srpg-agent.test.mjs: ALL TESTS PASSED");
