import json
import sys
import types

# Build a minimal mock `renpy` module tree with RevertableObject & engine built-in objects
renpy_mod = types.ModuleType("renpy")
renpy_mod.version_string = "Ren'Py 7.4.11.2266"

renpy_char_mod = types.ModuleType("renpy.character")
class ADVCharacter(object):
    def do_display(self, who, what, *args, **kwargs):
        t = renpy_text_mod.Text(what, id="what", font="Lato.ttf")
        if t.text != what:
            raise Exception("id 'what' displayable did not receive exact what variable!")
        return t
ADVCharacter.__module__ = "renpy.character"
renpy_char_mod.ADVCharacter = ADVCharacter
sys.modules["renpy.character"] = renpy_char_mod
renpy_mod.character = renpy_char_mod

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
config_mod.searchpath = ["game"]
config_mod.font_name_map = {}
renpy_mod.config = config_mod

renpy_loader_mod = types.ModuleType("renpy.loader")
renpy_loader_mod.load = lambda name, *a, **kw: None
renpy_loader_mod.load_core = lambda name, *a, **kw: None
renpy_loader_mod.loadable = lambda name, *a, **kw: False
renpy_loader_mod.transfn = lambda name, *a, **kw: None
sys.modules["renpy.loader"] = renpy_loader_mod
renpy_mod.loader = renpy_loader_mod

renpy_tr_mod = types.ModuleType("renpy.translation")
renpy_tr_mod.translate_string = lambda s, *a, **kw: s
sys.modules["renpy.translation"] = renpy_tr_mod
renpy_mod.translation = renpy_tr_mod

class MockStyle(object):
    def __init__(self):
        self.font = "DejaVuSans.ttf"

class MockText(object):
    def __init__(self, text, *args, **kwargs):
        self.style = MockStyle()
        scope = kwargs.get("scope") or {}
        if kwargs.get("substitute") and isinstance(text, str) and text == "[page]" and "page" in scope:
            self.text = str(scope["page"])
        else:
            self.text = text
        self.font_kwarg = kwargs.get("font")
        if self.font_kwarg:
            self.style.font = self.font_kwarg
        self.updated = 0
        self.set_calls = 0
    def set_text(self, text, *args, **kwargs):
        self.set_calls += 1
        self.text = text
    def update(self):
        self.updated += 1

renpy_text_pkg = types.ModuleType("renpy.text")
renpy_font_mod = types.ModuleType("renpy.text.font")
renpy_font_mod.get_font = lambda fn, size=24, *a, **kw: fn
renpy_text_mod = types.ModuleType("renpy.text.text")
renpy_text_mod.Text = MockText
renpy_text_mod.get_font = renpy_font_mod.get_font
renpy_text_pkg.font = renpy_font_mod
renpy_text_pkg.text = renpy_text_mod
sys.modules["renpy.text"] = renpy_text_pkg
sys.modules["renpy.text.font"] = renpy_font_mod
sys.modules["renpy.text.text"] = renpy_text_mod
renpy_mod.text = renpy_text_pkg

renpy_exp_mod = types.ModuleType("renpy.exports")
def mock_display_menu(items, *args, **kwargs):
    return items
renpy_exp_mod.display_menu = mock_display_menu
sys.modules["renpy.exports"] = renpy_exp_mod
renpy_mod.exports = renpy_exp_mod

renpy_disp_pkg = types.ModuleType("renpy.display")
renpy_render_mod = types.ModuleType("renpy.display.render")
renpy_render_mod.redrawn = []
def mock_redraw(d, delay):
    renpy_render_mod.redrawn.append(d)
renpy_render_mod.redraw = mock_redraw
renpy_disp_pkg.render = renpy_render_mod
sys.modules["renpy.display"] = renpy_disp_pkg
sys.modules["renpy.display.render"] = renpy_render_mod
renpy_mod.display = renpy_disp_pkg

renpy_mod.restart_count = 0
def mock_restart_interaction():
    renpy_mod.restart_count += 1
renpy_mod.restart_interaction = mock_restart_interaction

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

class MockScreenDisp(object):
    def __init__(self, scope):
        self.scope = scope

mock_say_screen = MockScreenDisp({"what": "The garden is being upgraded.", "who": "Ashley"})

class SceneListsObj(object):
    def get_all_displayables(self):
        return [mock_say_screen]

class ContextObj(object):
    current = "start"
    scene_lists = SceneListsObj()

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
renpy_mod.restart_interaction = mock_restart_interaction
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

# data.snapshot truncation & binary summary + placeholder patch guard
store_mod.huge_str = "R" * 2000
store_mod.raw_bytes = b"x" * 1024
hardened_rp_snap = call_rpc("data.snapshot")
assert "[Truncated 2000 chars]" in hardened_rp_snap["store"]["huge_str"]
assert hardened_rp_snap["store"]["raw_bytes"] == "[Binary(1024 bytes)]"
try:
    call_rpc("data.applyPatch", {"path": "store.huge_str", "value": "RRRR... [Truncated 2000 chars]"})
    assert False, "expected placeholder patch rejection"
except AssertionError as exc:
    assert "placeholder" in str(exc)

# Runtime translation tests
assert "translation.runtime" in ready["capabilities"]
call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True})
call_rpc("translation.setEntries", {"entries": {"おはよう": "早上好", "残り5日": "剩余5天"}, "replace": True})
assert renpy_agent._translate_text("おはよう") == "早上好"
assert renpy_agent._translate_text("残り12日") == "剩余12天"
assert renpy_agent._translate_text("知らない台詞") == "知らない台詞"
assert renpy_agent._translate_text("[config.name!t]") == "[config.name!t]"
polled = call_rpc("translation.pollCaptured", {"limit": 50})
assert any(it["original"] == "知らない台詞" for it in polled["items"])
assert not any(it["original"] == "[config.name!t]" for it in polled["items"])
ext_rp = call_rpc("translation.extractRuntime")
assert isinstance(ext_rp["items"], list)

# Live Text, display_menu, screen scope redraw, restart_interaction & CJK font fallback
live_t = renpy_text_mod.Text("Fresh HUD line")
assert live_t.text == "Fresh HUD line"
polled_live = call_rpc("translation.pollCaptured", {"limit": 50})
assert any(it["original"] == "Fresh HUD line" for it in polled_live["items"])

prev_restarts = renpy_mod.restart_count
call_rpc("translation.setEntries", {
    "entries": {
        "Fresh HUD line": "新HUD文本",
        "The garden is being upgraded.": "花园正在升级中。",
        "Harvest Crop": "收获作物",
    },
    "replace": False,
})
assert live_t.updated >= 1
assert renpy_mod.restart_count > prev_restarts
tok = renpy_agent._TRANS["cjk_font_token"]
assert live_t.text == "新HUD文本"
assert mock_say_screen.scope["what"] == "花园正在升级中。"
if tok:
    assert live_t.style.font == tok
    assert renpy_loader_mod.loadable(tok) is True
    assert renpy_loader_mod.loadable("fonts/" + tok) is True
    with renpy_loader_mod.load("fonts/" + tok, directory="fonts") as fh:
        assert len(fh.read(16)) == 16
    pre_tr = renpy_tr_mod.translate_string("おはよう")
    assert pre_tr == "早上好"
    pre_t = renpy_text_mod.Text(pre_tr)
    assert pre_t.text == "早上好"
    assert pre_t.font_kwarg == tok
    say_t = ADVCharacter().do_display("Ashley", "おはよう")
    assert say_t.text == "早上好"
    assert say_t.font_kwarg == tok
    assert say_t.style.font == tok
    assert renpy_font_mod.get_font("Lato.ttf", 24) == tok
    assert renpy_text_mod.get_font("Lato.ttf", 24) == tok
    assert renpy_font_mod.get_font("FontAwesome.ttf", 24) == "FontAwesome.ttf"
    tpl_t = renpy_text_mod.Text("[tooltip]")
    assert tpl_t.font_kwarg == tok
    page_t = renpy_text_mod.Text("[page]", scope={"page": 1}, substitute=True)
    assert page_t.text == "1"
    unt_t = renpy_text_mod.Text("Untranslated label")
    prev_unt_calls = unt_t.set_calls
    call_rpc("translation.setEntries", {"entries": {"Another": "另一个"}, "replace": False})
    assert page_t.text == "1"
    assert page_t.set_calls == 0
    assert unt_t.set_calls == prev_unt_calls
    num_t = renpy_text_mod.Text("1")
    assert num_t.font_kwarg == tok
    call_rpc("translation.configure", {"enabled": False})
    assert live_t.text == "Fresh HUD line"
    assert page_t.text == "1"
    assert renpy_font_mod.get_font("Lato.ttf", 24) == "Lato.ttf"
    call_rpc("translation.configure", {"enabled": True})
    assert live_t.text == "新HUD文本"

menu_out = renpy_exp_mod.display_menu([("Harvest Crop", 1), ("Back", 2)])
assert menu_out[0][0] == "收获作物"
assert menu_out[1][0] == "Back"

# Window title capture, translation, and restore on disable
renpy_mod.config.window_title = "My RenPy Novel"
call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True})
polled_title = call_rpc("translation.pollCaptured", {"limit": 50})
assert any(it["original"] == "My RenPy Novel" for it in polled_title["items"])
call_rpc("translation.setEntries", {"entries": {"My RenPy Novel": "我的RenPy小说"}, "replace": False})
assert renpy_mod.config.window_title == "我的RenPy小说"
call_rpc("translation.configure", {"enabled": False})
assert renpy_mod.config.window_title == "My RenPy Novel"

print("renpy_agent.test.py: ALL TESTS PASSED")
