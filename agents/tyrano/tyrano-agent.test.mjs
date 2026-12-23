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
    tag: {
      text: {
        lastVal: "",
        start(pm) {
          this.lastVal = pm.val;
        },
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

// Runtime translation tests
handleRpc("translation.configure", { enabled: true, captureUntranslated: true });
handleRpc("translation.setEntries", { entries: { "こんにちは": "你好", "残り5日": "剩余5天" }, replace: true });
globalThis.TYRANO.kag.tag.text.start({ val: "こんにちは" });
assert.equal(globalThis.TYRANO.kag.tag.text.lastVal, "你好");
globalThis.TYRANO.kag.tag.text.start({ val: "残り9日" });
assert.equal(globalThis.TYRANO.kag.tag.text.lastVal, "剩余9天");
globalThis.TYRANO.kag.cache_scenario["first.ks"] = {
  array_s: [
    { name: "text", pm: { val: "ティラノ台詞" } },
    { name: "glink", pm: { text: "選択肢A" } },
  ],
};
const extTyrano = handleRpc("translation.extractRuntime", {});
assert.ok(extTyrano.items.some((it) => it.original === "ティラノ台詞"));
assert.ok(extTyrano.items.some((it) => it.original === "選択肢A"));
globalThis.TYRANO.kag.tag.text.start({ val: "新しい台詞" });
const polled = handleRpc("translation.pollCaptured", { limit: 50 });
assert.equal(polled.items.length, 1);
assert.equal(polled.items[0].original, "新しい台詞");

// Tyrano DOM instant redraw on translation.setEntries
const mockDomEl = { textContent: "画面の台詞" };
globalThis.document = {
  head: null,
  querySelectorAll: (sel) => (sel.includes(".message_inner") ? [mockDomEl] : []),
};
handleRpc("translation.setEntries", { entries: { "画面の台詞": "屏幕上的台词" }, replace: false });
assert.equal(mockDomEl.textContent, "屏幕上的台词");

// Style-preserving DOM replacement helper for Tyrano tests
function makeMockNode(tagName, opts = {}) {
  const node = {
    nodeType: opts.nodeType ?? 1,
    tagName: tagName ? tagName.toUpperCase() : undefined,
    className: opts.className || "",
    style: opts.style ? { ...opts.style } : { cssText: "" },
    childNodes: [],
    get children() {
      return this.childNodes.filter((c) => c.nodeType === 1);
    },
    get firstChild() {
      return this.childNodes[0] || null;
    },
    _text: opts.text ?? "",
    get textContent() {
      if (this.childNodes.length === 0) return this._text;
      return this.childNodes.map((c) => c.textContent).join("");
    },
    set textContent(v) {
      this.childNodes = [];
      this._text = String(v);
    },
    appendChild(c) {
      this.childNodes.push(c);
      return c;
    },
    removeChild(c) {
      const idx = this.childNodes.indexOf(c);
      if (idx >= 0) this.childNodes.splice(idx, 1);
      return c;
    },
    insertBefore(newNode, refNode) {
      const idx = this.childNodes.indexOf(refNode);
      if (idx >= 0) this.childNodes.splice(idx, 0, newNode);
      else this.childNodes.push(newNode);
      return newNode;
    },
    removeAttribute() {},
    cloneNode(deep) {
      const cloned = makeMockNode(this.tagName, {
        nodeType: this.nodeType,
        className: this.className,
        style: { ...this.style },
        text: deep ? this._text : "",
      });
      if (deep) {
        for (const ch of this.childNodes) cloned.appendChild(ch.cloneNode(true));
      }
      return cloned;
    },
    querySelector(s) {
      if (s === ".current_span") {
        return this.childNodes.find((c) => String(c.className || "").includes("current_span")) || null;
      }
      return null;
    },
  };
  return node;
}

// 1) .current_span preserves color/fontSize/textShadow/visibility and .img_next without clobbering .message_inner
const msgInner = makeMockNode("div", { className: "message_inner" });
const curSpan = makeMockNode("span", { className: "current_span" });
const c1 = makeMockNode("span", {
  className: "char",
  text: "白",
  style: { cssText: "color: rgb(255, 220, 120); font-size: 28px; text-shadow: 1px 1px 2px #000;", visibility: "hidden", color: "rgb(255, 220, 120)", fontSize: "28px" },
});
const c2 = makeMockNode("span", {
  className: "char",
  text: "雪",
  style: { cssText: "color: rgb(255, 220, 120); font-size: 28px;", visibility: "visible", color: "rgb(255, 220, 120)", fontSize: "28px" },
});
const nextImg = makeMockNode("img", { className: "img_next" });
curSpan.appendChild(c1);
curSpan.appendChild(c2);
curSpan.appendChild(nextImg);
msgInner.appendChild(curSpan);

globalThis.document = {
  head: null,
  createElement: (tag) => makeMockNode(tag),
  querySelectorAll: (sel) => (sel.includes(".current_span") ? [curSpan, msgInner] : []),
};
handleRpc("translation.setEntries", { entries: { "白雪": "白雪译文" }, replace: false });
assert.equal(msgInner.childNodes[0], curSpan);
assert.equal(curSpan.childNodes.length, 2);
assert.equal(curSpan.childNodes[0].textContent, "白雪译文");
assert.equal(curSpan.childNodes[0].style.color, "rgb(255, 220, 120)");
assert.equal(curSpan.childNodes[0].style.fontSize, "28px");
assert.equal(curSpan.childNodes[0].style.visibility, "visible");
assert.equal(curSpan.childNodes[1], nextImg);

// 2) <br>-separated segments inside .current_span preserve each line's style and <br>
const multiSpan = makeMockNode("span", { className: "current_span" });
const line1a = makeMockNode("span", { className: "char", text: "一行", style: { cssText: "color: #fff; font-size: 24px;", color: "#fff", fontSize: "24px" } });
const brNode = makeMockNode("br");
const line2a = makeMockNode("span", { className: "char", text: "二行", style: { cssText: "color: #ff0; font-size: 22px;", color: "#ff0", fontSize: "22px" } });
multiSpan.appendChild(line1a);
multiSpan.appendChild(brNode);
multiSpan.appendChild(line2a);
globalThis.document = {
  head: null,
  createElement: (tag) => makeMockNode(tag),
  querySelectorAll: (sel) => (sel.includes(".current_span") ? [multiSpan] : []),
};
handleRpc("translation.setEntries", { entries: { "一行": "第一行", "二行": "第二行" }, replace: false });
assert.equal(multiSpan.childNodes.length, 3);
assert.equal(multiSpan.childNodes[0].textContent, "第一行");
assert.equal(multiSpan.childNodes[0].style.color, "#fff");
assert.equal(multiSpan.childNodes[1], brNode);
assert.equal(multiSpan.childNodes[2].textContent, "第二行");
assert.equal(multiSpan.childNodes[2].style.color, "#ff0");
delete globalThis.document;

// 3) Single-kana / punctuation rejection + look-ahead pre-capture + master_tag hooking
globalThis.TYRANO.kag.ftag.master_tag = {
  glink: {
    lastText: "",
    start(pm) {
      this.lastText = pm.text;
    },
  },
};
globalThis.TYRANO.kag.ftag.array_tag = [
  { name: "text", pm: { val: "現在行" } },
  { name: "text", pm: { val: "の" } },
  { name: "text", pm: { val: "次の行１" } },
  { name: "glink", pm: { text: "選択肢プレビュー" } },
  { name: "jump", pm: { storage: "other.ks" } },
  { name: "text", pm: { val: "ジャンプ後の行" } },
];
globalThis.TYRANO.kag.ftag.current_order_index = 0;
handleRpc("translation.pollCaptured", { limit: 100 }); // drain prior
globalThis.TYRANO.kag.tag.text.start({ val: "現在行" });
const lookPolled = handleRpc("translation.pollCaptured", { limit: 100 });
const origs = lookPolled.items.map((x) => x.original);
const laOrigs = lookPolled.lookaheadItems.map((x) => x.original);
assert.ok(origs.includes("現在行"));
assert.ok(!origs.includes("次の行１"), "lookahead items must not pollute live captured items");
assert.equal(lookPolled.lookaheadReplace, true);
assert.ok(laOrigs.includes("次の行１"));
assert.ok(laOrigs.includes("選択肢プレビュー"));
assert.ok(!laOrigs.includes("の"));
assert.ok(!laOrigs.includes("ジャンプ後の行"));

handleRpc("translation.setEntries", { entries: { "はい": "是" }, replace: false });
globalThis.TYRANO.kag.ftag.master_tag.glink.start({ text: "はい" });
assert.equal(globalThis.TYRANO.kag.ftag.master_tag.glink.lastText, "是");

// 4) Window title capture, translation, and restore on disable
globalThis.document = { head: null, title: "小さな神さま", querySelectorAll: () => [] };
handleRpc("translation.configure", { enabled: true, captureUntranslated: true });
const titlePoll = handleRpc("translation.pollCaptured", { limit: 50 });
assert.ok(titlePoll.items.some((x) => x.original === "小さな神さま"));
handleRpc("translation.setEntries", { entries: { "小さな神さま": "小神明" }, replace: false });
assert.equal(globalThis.document.title, "小神明");
handleRpc("translation.configure", { enabled: false });
assert.equal(globalThis.document.title, "小さな神さま");
delete globalThis.document;

// 5) data.snapshot string/binary truncation & applyPatch placeholder guard
globalThis.TYRANO.kag.stat.f.hugeStr = "S".repeat(2000);
globalThis.TYRANO.kag.stat.f.binData = new Uint8Array(4096);
const hardenedTyranoSnap = handleRpc("data.snapshot", {});
assert.ok(String(hardenedTyranoSnap.f.hugeStr).includes("[Truncated 2000 chars]"));
assert.equal(hardenedTyranoSnap.f.binData, "[Uint8Array(4096)]");
assert.throws(
  () => handleRpc("data.applyPatch", { path: "f.hugeStr", value: "SSSS... [Truncated 2000 chars]" }),
  /placeholder/
);

// 6) Staged multi-batch translation.setEntries: abort preserves previous dict, commit swaps atomically
const tyrInit = handleRpc("translation.setEntries", { entries: { "旧台詞": "旧台词" }, replace: true });
assert.equal(tyrInit.dictSize, 1);
const tyrSt1 = handleRpc("translation.setEntries", {
  entries: { "新台詞1": "新台词1" },
  replace: true,
  staged: true,
  commit: false,
  txId: "tyr-1",
});
assert.equal(tyrSt1.staged, true);
assert.equal(tyrSt1.dictSize, 1);
const tyrAb = handleRpc("translation.setEntries", { entries: {}, abort: true, txId: "tyr-1" });
assert.equal(tyrAb.aborted, true);
assert.equal(tyrAb.dictSize, 1);
assert.throws(
  () => handleRpc("translation.setEntries", { entries: { "x": "y" }, replace: false, staged: true, commit: true, txId: "tyr-orphan" }),
  /not initialized/
);
handleRpc("translation.setEntries", {
  entries: { "新台詞1": "新台词1" },
  replace: true,
  staged: true,
  commit: false,
  txId: "tyr-2",
});
assert.throws(
  () => handleRpc("translation.setEntries", { entries: { "x": "y" }, staged: true, commit: true, txId: "tyr-bad" }),
  /txId mismatch/
);
assert.throws(
  () => handleRpc("translation.setEntries", { entries: { "x": "y" }, staged: true, commit: true }),
  /txId mismatch/
);
const tyrCommit = handleRpc("translation.setEntries", {
  entries: { "新台詞2": "新台词2" },
  replace: false,
  staged: true,
  commit: true,
  txId: "tyr-2",
});
assert.equal(tyrCommit.committed, true);
assert.equal(tyrCommit.dictSize, 2);

// 7) Upgraded Tyrano lookahead: static jump/call, cycle guard, choices & if/else branch peek, preloadScene & recentContext
handleRpc("translation.setEntries", { entries: { "現在発話": "当前台词" }, replace: true });
globalThis.TYRANO.kag.cache_scenario["sub.ks"] = {
  array_s: [
    { name: "label", pm: { label_name: "sub_entry" } },
    { name: "text", pm: { val: "サブルーチン台詞" } },
    { name: "return", pm: {} },
  ],
  map_label: { sub_entry: { index: 0 } },
};
globalThis.TYRANO.kag.stat.current_scenario = "main_la.ks";
globalThis.TYRANO.kag.ftag.array_tag = [
  { name: "text", pm: { val: "現在発話" } },
  { name: "call", pm: { storage: "sub.ks", target: "*sub_entry" } },
  { name: "jump", pm: { target: "*after_skip" } },
  { name: "text", pm: { val: "到達不能行" } },
  { name: "label", pm: { label_name: "after_skip" } },
  { name: "glink", pm: { text: "ルートAへ", target: "*route_a" } },
  { name: "glink", pm: { text: "ルートBへ", target: "*route_b" } },
  { name: "s", pm: {} },
  { name: "label", pm: { label_name: "route_a" } },
  { name: "text", pm: { val: "A分岐1" } },
  { name: "text", pm: { val: "A分岐2" } },
  { name: "text", pm: { val: "A分岐3" } },
  { name: "s", pm: {} },
  { name: "label", pm: { label_name: "route_b" } },
  { name: "text", pm: { val: "B分岐1" } },
  { name: "text", pm: { val: "B分岐2" } },
  { name: "text", pm: { val: "B分岐3" } },
  { name: "s", pm: {} },
];
globalThis.TYRANO.kag.ftag.current_order_index = 0;

// Light: follows static call + jump, collects choices, stops at [s]
handleRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "light", preloadScene: false });
handleRpc("translation.pollCaptured", { limit: 100 });
globalThis.TYRANO.kag.tag.text.start({ val: "現在発話" });
const tLight = handleRpc("translation.pollCaptured", { limit: 100 });
const tLightOrigs = tLight.lookaheadItems.map((x) => x.original);
assert.ok(tLightOrigs.includes("サブルーチン台詞"));
assert.ok(!tLightOrigs.includes("到達不能行"));
assert.ok(tLightOrigs.includes("ルートAへ"));
assert.ok(tLightOrigs.includes("ルートBへ"));
assert.ok(!tLightOrigs.includes("A分岐1"));
assert.ok(tLight.recentContext.some((c) => c.original === "現在発話" && c.translated === "当前台词"));

// Balanced: peeks 2 lines into each choice branch
handleRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "balanced", preloadScene: false });
globalThis.TYRANO.kag.tag.text.start({ val: "現在発話" });
const tBal = handleRpc("translation.pollCaptured", { limit: 100 });
const tBalOrigs = tBal.lookaheadItems.map((x) => x.original);
assert.ok(tBalOrigs.includes("A分岐1"));
assert.ok(tBalOrigs.includes("A分岐2"));
assert.ok(!tBalOrigs.includes("A分岐3"));
assert.ok(tBalOrigs.includes("B分岐1"));
assert.ok(tBalOrigs.includes("B分岐2"));
assert.ok(!tBalOrigs.includes("B分岐3"));

// Aggressive: peeks 3 lines into each choice branch
handleRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "aggressive", preloadScene: false });
globalThis.TYRANO.kag.tag.text.start({ val: "現在発話" });
const tAgg = handleRpc("translation.pollCaptured", { limit: 100 });
const tAggOrigs = tAgg.lookaheadItems.map((x) => x.original);
assert.ok(tAggOrigs.includes("A分岐3"));
assert.ok(tAggOrigs.includes("B分岐3"));

// Preload current scenario (must NOT wipe recentContext when toggled on mid-dialogue)
handleRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "off", preloadScene: true });
const tPre = handleRpc("translation.pollCaptured", { limit: 100 });
assert.equal(tPre.preloadReset, true);
assert.ok(tPre.preloadItems.some((x) => x.original === "A分岐3"));
assert.ok(tPre.preloadItems.some((x) => x.original === "B分岐3"));
assert.ok(
  tPre.recentContext.some((c) => c.original === "現在発話" && c.translated === "当前台词"),
  "toggling preloadScene on mid-dialogue must preserve recentContext"
);

// 8) Regression: sequential glink.start must keep ALL sibling choice branch peeks;
//    5-option menu under Light must collect all 5 choices;
//    walking from inside [if] must skip [elsif]/[else] to post-[endif];
//    disabling lookahead after drain must emit lookaheadReplace=true.
handleRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "balanced", preloadScene: false });
handleRpc("translation.pollCaptured", { limit: 100 });
globalThis.TYRANO.kag.ftag.current_order_index = 5; // first glink (*route_a)
globalThis.TYRANO.kag.ftag.master_tag.glink.start({ text: "ルートAへ", target: "*route_a" });
globalThis.TYRANO.kag.ftag.current_order_index = 6; // second glink (*route_b, right before [s]!)
globalThis.TYRANO.kag.ftag.master_tag.glink.start({ text: "ルートBへ", target: "*route_b" });
const tAfterLastGlink = handleRpc("translation.pollCaptured", { limit: 100 });
const tGlinkOrigs = tAfterLastGlink.lookaheadItems.map((x) => x.original);
assert.ok(tGlinkOrigs.includes("A分岐1"), "last glink must NOT wipe sibling route_a branch peek");
assert.ok(tGlinkOrigs.includes("B分岐1"), "last glink must keep route_b branch peek");

// 5-option glink menu under Light preset (depth=5) must collect all 5 options without overflowing maxLines
globalThis.TYRANO.kag.ftag.array_tag = [
  { name: "text", pm: { val: "メニュー前" } },
  { name: "glink", pm: { text: "択1", target: "*c1" } },
  { name: "glink", pm: { text: "択2", target: "*c2" } },
  { name: "glink", pm: { text: "択3", target: "*c3" } },
  { name: "glink", pm: { text: "択4", target: "*c4" } },
  { name: "glink", pm: { text: "択5", target: "*c5" } },
  { name: "glink", pm: { text: "択6", target: "*c6" } },
  { name: "s", pm: {} },
  { name: "label", pm: { label_name: "c1" } },
  { name: "text", pm: { val: "択1分岐先" } },
];
globalThis.TYRANO.kag.ftag.current_order_index = 0;
handleRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "light", preloadScene: false });
handleRpc("translation.pollCaptured", { limit: 100 });
globalThis.TYRANO.kag.tag.text.start({ val: "メニュー前" });
const tSixChoices = handleRpc("translation.pollCaptured", { limit: 100 });
const sixOrigs = tSixChoices.lookaheadItems.map((x) => x.original);
assert.ok(sixOrigs.includes("択6"), "choice block must count as 1 unit so all 6 options are captured");
assert.ok(!sixOrigs.includes("択1分岐先"), "Light preset must still stop at [s]");

// Walking from inside [if] must skip untaken [elsif]/[else] and reach post-[endif]
globalThis.TYRANO.kag.ftag.array_tag = [
  { name: "if", pm: { exp: "f.a == 1" } },
  { name: "text", pm: { val: "IF内現在行" } },
  { name: "text", pm: { val: "IF内次行" } },
  { name: "else", pm: {} },
  { name: "text", pm: { val: "ELSEスキップ対象" } },
  { name: "endif", pm: {} },
  { name: "text", pm: { val: "ENDIF合流後" } },
];
globalThis.TYRANO.kag.ftag.current_order_index = 1;
globalThis.TYRANO.kag.tag.text.start({ val: "IF内現在行" });
const tInsideIf = handleRpc("translation.pollCaptured", { limit: 100 });
const tIfOrigs = tInsideIf.lookaheadItems.map((x) => x.original);
assert.ok(tIfOrigs.includes("IF内次行"));
assert.ok(!tIfOrigs.includes("ELSEスキップ対象"), "must skip untaken [else] branch");
assert.ok(tIfOrigs.includes("ENDIF合流後"), "must continue past [endif]");

// Disabling lookahead after queue was drained must still emit lookaheadReplace=true
handleRpc("translation.configure", { enabled: true, captureUntranslated: true, lookaheadPreset: "off", preloadScene: false });
const tOffFlush = handleRpc("translation.pollCaptured", { limit: 100 });
assert.equal(tOffFlush.lookaheadReplace, true);
assert.equal(tOffFlush.lookaheadItems.length, 0);

// Silent setEntries populates dict/numTemplates/outputs without calling refreshTyranoDom or scheduling 180ms timers
const silentSpan = makeMockNode("span", { className: "current_span" });
silentSpan.appendChild(makeMockNode("span", { className: "char", text: "静默DOM未刷新", style: { cssText: "color: #fff;", color: "#fff" } }));
let domQueryCount = 0;
let scheduledTimers = 0;
const origSetTimeout = globalThis.setTimeout;
const origClearTimeout = globalThis.clearTimeout;
const fakeTimerIds = [];
globalThis.setTimeout = (...args) => {
  scheduledTimers++;
  const id = { fake: scheduledTimers };
  fakeTimerIds.push(id);
  return id;
};
globalThis.clearTimeout = () => {};
globalThis.TYRANO.kag.stat.is_now_text = true;
globalThis.document = {
  head: null,
  title: "SilentTitle",
  createElement: (tag) => makeMockNode(tag),
  querySelectorAll: (sel) => {
    domQueryCount++;
    return sel.includes(".current_span") ? [silentSpan] : [];
  },
};
const tSilentRes = handleRpc("translation.setEntries", {
  entries: {
    "静默DOM未刷新": "已刷新DOM译文",
    "先読み台詞T": "预翻台词T",
    "残り3ターン": "剩余3回合",
  },
  replace: false,
  silent: true,
});
assert.equal(tSilentRes.added, 3);
assert.equal(domQueryCount, 0, "silent setEntries must NOT query/refresh Tyrano DOM");
assert.equal(scheduledTimers, 0, "silent setEntries must NOT schedule 180ms retry timer during typing");
assert.equal(silentSpan.childNodes[0].textContent, "静默DOM未刷新");
// Future tag.text.start translates immediately using silently loaded entries & numeric templates
const futurePm = { val: "先読み台詞T" };
globalThis.TYRANO.kag.tag.text.start(futurePm);
assert.equal(futurePm.val, "预翻台词T");
const tplPm = { val: "残り9ターン" };
globalThis.TYRANO.kag.tag.text.start(tplPm);
assert.equal(tplPm.val, "剩余9回合");
// Staged commit with silent=true must also skip DOM refresh & 180ms timer
const tStagedSilent = handleRpc("translation.setEntries", {
  entries: {
    "静默DOM未刷新": "已刷新DOM译文",
    "ステージ先読みT": "分阶段预翻T",
  },
  replace: true,
  staged: true,
  commit: true,
  txId: "tyrano-silent-tx",
  silent: true,
});
assert.equal(tStagedSilent.committed, true);
assert.equal(domQueryCount, 0, "silent staged commit must NOT query Tyrano DOM");
assert.equal(scheduledTimers, 0, "silent staged commit must NOT schedule 180ms retry timer");
const stagedPm = { val: "ステージ先読みT" };
globalThis.TYRANO.kag.tag.text.start(stagedPm);
assert.equal(stagedPm.val, "分阶段预翻T");
// Non-silent setEntries while typing schedules the 180ms retry timer
handleRpc("translation.setEntries", {
  entries: { "静默DOM未刷新": "已刷新DOM译文" },
  replace: false,
  silent: false,
});
assert.equal(scheduledTimers, 1, "silent=false during active typing must schedule 180ms retry timer");
// Non-silent setEntries refreshes live DOM when text is not actively typing
globalThis.TYRANO.kag.stat.is_now_text = false;
handleRpc("translation.setEntries", {
  entries: { "静默DOM未刷新": "已刷新DOM译文" },
  replace: false,
  silent: false,
});
assert.ok(domQueryCount >= 1, "silent=false setEntries must refresh Tyrano DOM");
assert.equal(silentSpan.childNodes[0].textContent, "已刷新DOM译文");
globalThis.setTimeout = origSetTimeout;
globalThis.clearTimeout = origClearTimeout;
delete globalThis.document;

console.log("tyrano-agent.test.mjs: ALL TESTS PASSED");
