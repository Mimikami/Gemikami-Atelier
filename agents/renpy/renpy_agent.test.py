import json
import sys
import types

# Build a minimal mock `renpy` module tree with RevertableObject & engine built-in objects
renpy_mod = types.ModuleType("renpy")
renpy_mod.version_string = "Ren'Py 7.4.11.2266"

renpy_char_mod = types.ModuleType("renpy.character")
class ADVCharacter(object):
    pass
ADVCharacter.__module__ = "renpy.character"
renpy_char_mod.ADVCharacter = ADVCharacter
sys.modules["renpy.character"] = renpy_char_mod

renpy_rev_mod = types.ModuleType("renpy.revertable")
class RevertableObject(object):
    pass
RevertableObject.__module__ = "renpy.revertable"
sys.modules["renpy.revertable"] = renpy_rev_mod

store_mod = types.ModuleType("renpy.store")
store_mod.gold = 120
store_mod.affection = 15
store_mod.player_name = "Alice"
ashley = RevertableObject()
ashley.affection = 42
ashley.mood = "happy"
ashley.self_ref = ashley  # Cyclic reference to test snapshot cycle safety
store_mod.ashley = ashley
store_mod.hero_char = ADVCharacter()  # Should be hidden by default
store_mod.narrator = ADVCharacter()   # Defaultstore key, hidden by default
renpy_mod.store = store_mod

config_mod = types.ModuleType("renpy.config")
config_mod.name = "Test Ren'Py Story"
config_mod.developer = False
config_mod.console = False
config_mod.skipping = False
config_mod.rollback_enabled = True
renpy_mod.config = config_mod

class PersistentObj(object):
    def __init__(self):
        self.unlocked_cg = 3
        self.saved = 0
    def save(self):
        self.saved += 1

pers_obj = PersistentObj()
renpy_mod.persistent = pers_obj

class ScriptObj(object):
    namemap = {"start": object(), "chapter_2": object(), "_private_lbl": object()}

class PrefObj(object):
    afm_enable = False

class ContextObj(object):
    current = "start"

class GameObj(object):
    persistent = pers_obj
    script = ScriptObj()
    preferences = PrefObj()
    def context(self):
        return ContextObj()

renpy_mod.game = GameObj()
renpy_mod.jumped_to = None
renpy_mod.called_label = None
renpy_mod.rolled_back = False

renpy_mod.jump = lambda label: setattr(renpy_mod, "jumped_to", label)
renpy_mod.call = lambda label: setattr(renpy_mod, "called_label", label)
renpy_mod.rollback = lambda force=False: setattr(renpy_mod, "rolled_back", force)
renpy_mod.save = lambda slot, title="": None
renpy_mod.load = lambda slot: None
renpy_mod.restart_interaction = lambda: None
renpy_mod.invoke_in_main_thread = lambda fn, *a, **kw: fn(*a, **kw)

sys.modules["renpy"] = renpy_mod

import renpy_agent

def call_rpc(method, params=None):
    raw = renpy_agent.__okm_renpy_dispatch(method, json.dumps(params or {}))
    parsed = json.loads(raw)
    assert parsed["ok"] is True, parsed
    return parsed["result"]

assert renpy_agent.__okm_renpy_is_ready() == "1"

ready = json.loads(renpy_agent.__okm_renpy_ready_info())
assert ready["engineId"] == "renpy"
assert "renpy.panel" in ready["capabilities"]

# Default store.list hides hero_char & narrator, keeps user scalars + RevertableObject ashley
root_list = call_rpc("store.list", {"scope": "store"})
root_keys = [e["key"] for e in root_list["entries"]]
assert "gold" in root_keys
assert "ashley" in root_keys
assert "hero_char" not in root_keys
assert "narrator" not in root_keys

# showEngineObjects=True reveals hero_char & narrator
full_list = call_rpc("store.list", {"scope": "store", "showEngineObjects": True})
full_keys = [e["key"] for e in full_list["entries"]]
assert "hero_char" in full_keys
assert "narrator" in full_keys

# Nested drill-down into ashley
ash_list = call_rpc("store.list", {"scope": "store", "path": "ashley"})
assert ash_list["total"] == 3
assert ash_list["entries"][0]["path"] == "ashley.affection"

# Nested store.set
call_rpc("store.set", {"scope": "store", "key": "ashley.affection", "value": "99"})
assert ashley.affection == 99

# Dot-path lock clamping
call_rpc("lock.set", {
    "rule": {
        "id": "lock_ash",
        "targetKind": "storeKey",
        "targetPath": {"scope": "store", "key": "ashley.affection"},
        "mode": "min",
        "value": 500,
        "enabled": True,
    }
})
assert ashley.affection == 500
ashley.affection = 10
renpy_agent.__okm_renpy_tick_locks()
assert ashley.affection == 500

call_rpc("lock.remove", {"id": "lock_ash"})
assert len(call_rpc("lock.list")) == 0

# Persistent & jump
call_rpc("store.set", {"scope": "persistent", "key": "unlocked_cg", "value": "9"})
assert pers_obj.unlocked_cg == 9
assert pers_obj.saved == 1
call_rpc("adv.control", {"action": "jump", "label": "chapter_2"})
assert renpy_mod.jumped_to == "chapter_2"

# data.snapshot & data.applyPatch (including cyclic ref handling)
snap = call_rpc("data.snapshot")
assert snap["store"]["gold"] == 120
assert snap["store"]["ashley"]["affection"] == 500
assert snap["store"]["ashley"]["self_ref"] == "<Circular>"
assert "hero_char" not in snap["store"]
assert snap["persistent"]["unlocked_cg"] == 9
assert snap["config"]["name"] == "Test Ren'Py Story"

call_rpc("data.applyPatch", {"path": "store.ashley.affection", "value": 888})
assert ashley.affection == 888

# Runtime translation tests
assert "translation.runtime" in ready["capabilities"]
call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True})
call_rpc("translation.setEntries", {"entries": {"おはよう": "早上好", "残り5日": "剩余5天"}, "replace": True})
assert renpy_agent._translate_text("おはよう") == "早上好"
assert renpy_agent._translate_text("残り12日") == "剩余12天"
assert renpy_agent._translate_text("知らない台詞") == "知らない台詞"
polled = call_rpc("translation.pollCaptured", {"limit": 50})
assert len(polled["items"]) == 1
assert polled["items"][0]["original"] == "知らない台詞"
ext_rp = call_rpc("translation.extractRuntime")
assert isinstance(ext_rp["items"], list)

print("renpy_agent.test.py: ALL TESTS PASSED")
