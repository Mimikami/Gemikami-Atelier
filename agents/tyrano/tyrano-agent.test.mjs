import assert from "node:assert/strict";

globalThis.TYRANO = {
  kag: {
    stat: {
      current_scenario: "scene1.ks",
      current_label: "*start",
      is_skip: false,
      is_auto: false,
      f: { affection: 10, flag_a: true, heroName: "Alice" },
    },
    variable: {
      sf: { cleared_endings: 2 },
      tf: { temp_counter: 5 },
    },
    config: { chSpeed: 30, projectID: "DemoTyrano" },
    cache_scenario: {
      "scene1.ks": { map_label: { start: {}, ending: {} } },
      "scene2.ks": { map_label: { boss: {} } },
    },
    savedSystemCount: 0,
    saveSystemVariable() {
      this.savedSystemCount += 1;
    },
    ftag: {
      lastCall: null,
      startTag(tag, pm) {
        this.lastCall = { tag, pm };
      },
    },
    menu: {
      quickSaved: 0,
      snapSave() {
        this.quickSaved += 1;
      },
    },
  },
};

const { handleRpc, applyLocks, detectFlavor } = await import("./tyrano-agent.js");

assert.equal(detectFlavor(), "tyrano");

const status = handleRpc("tyrano.status", {});
assert.equal(status.flavor, "tyrano");
assert.equal(status.currentScenario, "scene1.ks");

// List and filter f scope
const fList = handleRpc("store.list", { scope: "f", query: "aff" });
assert.equal(fList.total, 1);
assert.equal(fList.entries[0].value, 10);

// Mutate sf triggers saveSystemVariable
handleRpc("store.set", { scope: "sf", key: "cleared_endings", value: "7" });
assert.equal(globalThis.TYRANO.kag.variable.sf.cleared_endings, 7);
assert.equal(globalThis.TYRANO.kag.savedSystemCount, 1);

// Delete tf key
handleRpc("store.delete", { scope: "tf", key: "temp_counter" });
assert.equal("temp_counter" in globalThis.TYRANO.kag.variable.tf, false);

// Scenarios & jump
const scenarios = handleRpc("adv.scenarios", { query: "ending" });
assert.equal(scenarios.total, 1);
assert.equal(scenarios.entries[0].scenario, "scene1.ks");

handleRpc("adv.control", { action: "jump", storage: "scene2.ks", target: "*boss" });
assert.deepEqual(globalThis.TYRANO.kag.ftag.lastCall, {
  tag: "jump",
  pm: { storage: "scene2.ks", target: "*boss" },
});

handleRpc("adv.control", { action: "skip", value: true });
assert.equal(globalThis.TYRANO.kag.stat.is_skip, true);

// Script eval
const evalRes = handleRpc("script.eval", { code: "TYRANO.kag.stat.f.affection + 5" });
assert.equal(evalRes.result, 15);

// Lock rule (min mode)
handleRpc("lock.set", {
  rule: {
    id: "lock_aff",
    targetKind: "storeKey",
    targetPath: { scope: "f", key: "affection" },
    mode: "min",
    value: 50,
    enabled: true,
  },
});
assert.equal(globalThis.TYRANO.kag.stat.f.affection, 50);
globalThis.TYRANO.kag.stat.f.affection = 12;
applyLocks();
assert.equal(globalThis.TYRANO.kag.stat.f.affection, 50);

handleRpc("lock.remove", { id: "lock_aff" });
assert.equal(handleRpc("lock.list", {}).length, 0);

// data.snapshot & data.applyPatch
const snap = handleRpc("data.snapshot", {});
assert.equal(snap.f.affection, 50);
assert.equal(snap.sf.cleared_endings, 7);

handleRpc("data.applyPatch", { path: "f.affection", value: 333 });
assert.equal(globalThis.TYRANO.kag.stat.f.affection, 333);

console.log("tyrano-agent.test.mjs: ALL TESTS PASSED");
