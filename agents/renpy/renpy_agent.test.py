import json
import sys
import types

# Build a minimal mock `renpy` module tree with RevertableObject & engine built-in objects
renpy_mod = types.ModuleType("renpy")
renpy_mod.version_string = "Ren'Py 7.4.11.2266"

renpy_char_mod = types.ModuleType("renpy.character")
def mock_display_say(who, what, *args, **kwargs):
    t = renpy_text_mod.Text(what, id="what", font="Lato.ttf")
    t.set_text(what)
    if t.text != what:
        raise Exception("The displayable with id 'what' was not given the exact contents of the what variable given to the say screen.")
    return t
renpy_char_mod.display_say = mock_display_say
class ADVCharacter(object):
    def do_display(self, who, what, *args, **kwargs):
        return renpy_char_mod.display_say(who, what, *args, **kwargs)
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
config_mod.periodic_callbacks = []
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
    def __init__(self, scope, screen_name=None):
        self.scope = scope
        if screen_name is not None:
            self.screen_name = screen_name

mock_say_screen = MockScreenDisp({"what": "The garden is being upgraded.", "who": "Ashley"}, screen_name="say")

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

# Regression: background RPC thread must NEVER call SDL2/UI set_title or refresh off main thread,
# and unrelated setEntries must not trigger redundant restart_interaction()
import threading

title_calls = []
class MockInterface(object):
    def set_title(self, t):
        is_main = threading.current_thread() is threading.main_thread()
        assert is_main, "set_title called off main thread!"
        title_calls.append((t, is_main))

class MockCore(object):
    interface = MockInterface()

renpy_disp_pkg.core = MockCore()
call_rpc("translation.configure", {"enabled": True})
title_calls.clear()

# Empty setEntries (added == 0) must not increment restart_count, while added > 0 triggers immediate screen refresh
prev_restarts_idle = renpy_mod.restart_count
call_rpc("translation.setEntries", {"entries": {}, "replace": False})
assert renpy_mod.restart_count == prev_restarts_idle
call_rpc("translation.setEntries", {"entries": {"Unseen Line XYZ": "未出现文本"}, "replace": False})
assert renpy_mod.restart_count == prev_restarts_idle + 1

# Early boot regression: if interface is None when configure runs on bg thread, refresh_queued must NOT get stuck
renpy_disp_pkg.core.interface = None
renpy_mod.game.interface = None
queued_early = []
renpy_mod.invoke_in_main_thread = lambda fn, *a, **kw: queued_early.append((fn, a, kw))
def bg_early_cfg():
    call_rpc("translation.configure", {"enabled": True})
t_early = threading.Thread(target=bg_early_cfg)
t_early.start()
t_early.join()
assert renpy_agent._TRANS["refresh_queued"] is False
assert len(queued_early) == 0

# Restore interface and verify subsequent bg setEntries queues both title and refresh to main thread
renpy_disp_pkg.core.interface = MockInterface()
queued_callbacks = []
renpy_mod.invoke_in_main_thread = lambda fn, *a, **kw: queued_callbacks.append((fn, a, kw))
renpy_mod.config.window_title = "Thread Safe Title"
renpy_agent._TRANS["orig_window_title"] = "Thread Safe Title"
renpy_agent._TRANS["last_applied_title"] = None
bg_err_a = []
def bg_worker_a():
    try:
        call_rpc("translation.setEntries", {"entries": {"Thread Safe Title": "线程安全标题"}, "replace": False})
    except Exception as exc:
        bg_err_a.append(exc)

t_a = threading.Thread(target=bg_worker_a)
t_a.start()
t_a.join()
assert not bg_err_a, bg_err_a
assert len(title_calls) == 0
assert len(queued_callbacks) >= 1
for fn, a, kw in queued_callbacks:
    fn(*a, **kw)
assert ("线程安全标题", True) in title_calls

# Case B: background thread without invoke_in_main_thread skips SDL2 set_title safely
delattr(renpy_mod, "invoke_in_main_thread")
title_calls_before_b = len(title_calls)
renpy_mod.config.window_title = "No Invoker Title"
renpy_agent._TRANS["orig_window_title"] = "No Invoker Title"
renpy_agent._TRANS["last_applied_title"] = None
bg_err_b = []
def bg_worker_b():
    try:
        call_rpc("translation.setEntries", {"entries": {"No Invoker Title": "无调度器标题"}, "replace": False})
    except Exception as exc:
        bg_err_b.append(exc)

t_b = threading.Thread(target=bg_worker_b)
t_b.start()
t_b.join()
assert not bg_err_b, bg_err_b
assert len(title_calls) == title_calls_before_b

# Window title None regression: config.window_title = None must fall back to config.name and never become "None"
renpy_mod.config.window_title = None
renpy_mod.config.name = "Imperial Chronicles"
renpy_agent._TRANS["orig_window_title"] = None
renpy_agent._TRANS["last_applied_title"] = None
call_rpc("translation.configure", {"enabled": True})
assert renpy_agent._TRANS["orig_window_title"] == "Imperial Chronicles"
assert renpy_mod.config.window_title is None
call_rpc("translation.setEntries", {"entries": {"Imperial Chronicles": "帝国编年史"}, "replace": False})
assert renpy_mod.config.window_title == "帝国编年史"

# Realistic Ren'Py 8 ScreenDisplayable (with .screen blueprint, ._kwargs, ._args, Transform wrapper)
class MockTransform(object):
    def __init__(self, child):
        self.child = child

class MockRealScreenDisplayable(object):
    def __init__(self, scope, screen_name="say"):
        self.screen = object()  # blueprint has NO .scope
        self.screen_name = screen_name
        self.scope = scope

real_scr = MockRealScreenDisplayable({
    "who": "耳神",
    "what": "From one castle to another.",
    "_kwargs": {"who": "耳神", "what": "From one castle to another."},
    "_args": ("Loading will lose unsaved progress.",),
})
real_scr_who_t = renpy_text_mod.Text("耳神")
real_scr_arg_t = renpy_text_mod.Text("Loading will lose unsaved progress.")
wrapped_scr = MockTransform(real_scr)

class MockSLE(object):
    def __init__(self, disp):
        self.displayable = disp

class LayersSceneLists(object):
    layers = {"transient": [MockSLE(wrapped_scr), MockSLE(real_scr_arg_t)]}
    def get_all_displayables(self):
        return []

orig_ctx_fn = renpy_mod.game.context
class LayersCtx(object):
    scene_lists = LayersSceneLists()
renpy_mod.game.context = lambda: LayersCtx()
call_rpc("translation.setEntries", {
    "entries": {
        "From one castle to another.": "从一座城堡到另一座城堡。",
        "Loading will lose unsaved progress.": "读取将丢失未保存的进度。",
    },
    "replace": False,
})
assert real_scr.scope["what"] == "从一座城堡到另一座城堡。"
assert real_scr.scope["_kwargs"]["what"] == "From one castle to another."
assert real_scr.scope["_args"] == ("Loading will lose unsaved progress.",)
assert real_scr_arg_t.text == "读取将丢失未保存的进度。"

call_rpc("translation.configure", {"enabled": False})
assert real_scr.scope["what"] == "From one castle to another."
assert real_scr.scope["_kwargs"]["what"] == "From one castle to another."
assert real_scr.scope["_args"] == ("Loading will lose unsaved progress.",)
assert real_scr_arg_t.text == "Loading will lose unsaved progress."
call_rpc("translation.configure", {"enabled": True})
renpy_mod.game.context = orig_ctx_fn

# Active do_display must NOT block Load/Yes UI Text translation
class BlockingADV(ADVCharacter):
    def do_display(self, who, what, *args, **kwargs):
        self.load_t = renpy_text_mod.Text("Load")
        self.yes_t = renpy_text_mod.Text("Yes")
        return ADVCharacter.do_display(self, who, what, *args, **kwargs)

call_rpc("translation.setEntries", {"entries": {"Load": "读取", "Yes": "是"}, "replace": False})
blocking_adv = BlockingADV()
blocking_adv.do_display("Ashley", "おはよう")
assert blocking_adv.load_t.text == "读取"
assert blocking_adv.yes_t.text == "是"

# Periodic pump registration, _duplicate() tree refresh from bg thread, and 250ms screen watchdog
assert renpy_agent._TRANS["periodic_installed"] is True
assert len(renpy_mod.config.periodic_callbacks) >= 1
pump_fn = renpy_mod.config.periodic_callbacks[0]

dup_text = MockText("Duplicated English Line")  # NOT in _TRANS["live_texts"]
class DupScreenDisplayable(object):
    def __init__(self):
        self.screen = object()
        self.scope = {"screen_name": "say"}
        self.widgets = {"what": dup_text}
        self.child = dup_text

dup_scr = DupScreenDisplayable()
class DupSceneLists(object):
    layers = {"screens": [MockSLE(dup_scr)]}
    def get_all_displayables(self):
        return []
class DupCtx(object):
    scene_lists = DupSceneLists()
renpy_mod.game.context = lambda: DupCtx()

prev_restarts_dup = renpy_mod.restart_count
dup_resp = []
def bg_dup_worker():
    dup_resp.append(call_rpc("translation.setEntries", {
        "entries": {"Duplicated English Line": "复制后的中文台词"},
        "replace": False,
    }))
t_dup = threading.Thread(target=bg_dup_worker)
t_dup.start()
t_dup.join()
assert dup_resp and "debug" in dup_resp[0]
assert dup_text.text == "Duplicated English Line"  # bg thread must not touch UI directly
pump_fn()  # simulate Ren'Py 50ms main-thread periodic tick
assert dup_text.text == "复制后的中文台词"
assert renpy_mod.restart_count > prev_restarts_dup

# 250ms screen watchdog captures untranslated English text directly from live tree
uncaptured_text = MockText("Uncaptured screen text")
dup_scr.widgets["extra"] = uncaptured_text
call_rpc("translation.pollCaptured", {"limit": 200})  # drain prior
for _ in range(5):
    pump_fn()
watchdog_poll = call_rpc("translation.pollCaptured", {"limit": 50})
assert any(
    it["original"] == "Uncaptured screen text" and it["context"] == "renpy.screen"
    for it in watchdog_poll["items"]
), watchdog_poll

renpy_mod.game.context = orig_ctx_fn

# Regression: display_say + id='what' invariant (must never mutate Text(id='what') behind display_say's back)
call_rpc("translation.setEntries", {"entries": {"耳神?": "耳神？"}, "replace": False})
say_res = renpy_char_mod.display_say("ukrad", "耳神?")
assert say_res.text == "耳神？"
raw_what = renpy_text_mod.Text("耳神?", id="what")
assert raw_what.text == "耳神?"
raw_what.set_text("耳神?")
assert raw_what.text == "耳神?"
dup_scr.widgets = {"what": raw_what}
dup_scr.child = raw_what
renpy_mod.game.context = lambda: DupCtx()
pump_fn()
assert raw_what.text == "耳神？"
renpy_mod.game.context = orig_ctx_fn

# Regression: Text(..., id="who") captures with context == "renpy.who"
call_rpc("translation.pollCaptured", {"limit": 200})
who_t = renpy_text_mod.Text("Corwin", id="who")
assert who_t.text == "Corwin"
who_poll = call_rpc("translation.pollCaptured", {"limit": 50})
assert any(
    it["original"] == "Corwin" and it["context"] == "renpy.who"
    for it in who_poll["items"]
), who_poll

# Regression: multilingual Ren'Py game (e.g. Russian base + tl/english/) resolves
# active language BEFORE capture so only English is captured, with fallback when missing.
call_rpc("translation.pollCaptured", {"limit": 200})
_prev_orig_ts = renpy_agent._TRANS["orig_translate_string"]
_prev_lang = getattr(renpy_mod.game.preferences, "language", None)
_ru_to_en = {
    "Клавиатура": "Keyboard",
    "Поблагодарить ее": "Thank her",
    "Корвин": "Corwin",
    "Привет!": "Hi!",
}
def _mock_ru_to_en_ts(s, *args, **kwargs):
    return _ru_to_en.get(s, s)
renpy_agent._TRANS["orig_translate_string"] = _mock_ru_to_en_ts
renpy_mod.game.preferences.language = "english"
try:
    t_ui = renpy_text_mod.Text("Клавиатура")
    assert t_ui.text == "Keyboard", t_ui.text
    menu_res = renpy_exp_mod.display_menu([("Поблагодарить ее", "act")])
    assert menu_res[0][0] == "Thank her", menu_res
    say_res = renpy_char_mod.display_say("Корвин", "Привет!")
    assert say_res.text == "Hi!", say_res.text
    t_fallback = renpy_text_mod.Text("Непереведенная строка")
    assert t_fallback.text == "Непереведенная строка", t_fallback.text

    ml_poll = call_rpc("translation.pollCaptured", {"limit": 100})
    ml_originals = {it["original"]: it["context"] for it in ml_poll["items"]}
    assert "Keyboard" in ml_originals, ml_originals
    assert "Thank her" in ml_originals, ml_originals
    assert ml_originals.get("Corwin") == "renpy.who", ml_originals
    assert ml_originals.get("Hi!") == "renpy.say", ml_originals
    assert "Непереведенная строка" in ml_originals, ml_originals
    for ru_src in ("Клавиатура", "Поблагодарить ее", "Корвин", "Привет!"):
        assert ru_src not in ml_originals, (ru_src, ml_originals)
finally:
    renpy_agent._TRANS["orig_translate_string"] = _prev_orig_ts
    renpy_mod.game.preferences.language = _prev_lang

# Regression: Ren'Py save-slot timestamps ({#file_time} and pure strftime templates)
# are skipped across translate_string, Text (including outer-tagged), and capture,
# while plain untagged dates and mixed strings like "Day %d" are still captured.
call_rpc("translation.pollCaptured", {"limit": 200})
call_rpc("translation.setEntries", {
    "entries": {
        "{#file_time}%A, %d %B %Y, %H:%M": "{#file_time}%Y年%m月%d日 %A, %H:%M",
        "{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36": "{#file_time}{#weekday}2026年12月13日 星期日, 20:36",
    },
    "replace": False,
})
assert renpy_tr_mod.translate_string("{#file_time}%A, %d %B %Y, %H:%M") == "{#file_time}%A, %d %B %Y, %H:%M"
ft_t1 = renpy_text_mod.Text("{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36")
assert ft_t1.text == "{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36", ft_t1.text
ft_t2 = renpy_text_mod.Text("{size=16}{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36{/size}")
assert ft_t2.text == "{size=16}{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36{/size}", ft_t2.text
ft_t3 = renpy_text_mod.Text("%Y-%m-%d %H:%M")
assert ft_t3.text == "%Y-%m-%d %H:%M", ft_t3.text
ft_plain = renpy_text_mod.Text("Sunday, 13 December 2026, 20:36")
assert ft_plain.text == "Sunday, 13 December 2026, 20:36"
ft_mixed = renpy_text_mod.Text("Day %d")
assert ft_mixed.text == "Day %d"

ft_poll = call_rpc("translation.pollCaptured", {"limit": 100})
ft_originals = set(it["original"] for it in ft_poll["items"])
assert "{#file_time}%A, %d %B %Y, %H:%M" not in ft_originals, ft_originals
assert "{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36" not in ft_originals, ft_originals
assert "{size=16}{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36{/size}" not in ft_originals, ft_originals
assert "%Y-%m-%d %H:%M" not in ft_originals, ft_originals
assert "Sunday, 13 December 2026, 20:36" in ft_originals, ft_originals
assert "Day %d" in ft_originals, ft_originals

# Regression: Ren'Py runtime safety fuse rejects corrupted [var]/{tag} translations
# in setEntries and falls back to original text on lookup if directly poisoned.
unsafe_res = call_rpc("translation.setEntries", {
    "entries": {
        "Staring at [mom]": "盯着[妈]",
        "Hello!": "你好[注释]！",
        "{color=#f00}Red{/color}": "{颜色=#f00}红{/color}",
        "{i}Hi{/i}": "{i}你好",
        "Unbalanced": "未闭合[abc",
        "Safe [mom] and {i}hi{/i}": "安全的[mom]和{i}嗨{/i}",
        "Press [[Enter]]": "按 [[Enter]]",
    },
    "replace": False,
})
assert unsafe_res["rejectedUnsafe"] == 5, unsafe_res
assert unsafe_res["added"] == 2, unsafe_res
assert renpy_text_mod.Text("Safe [mom] and {i}hi{/i}").text == "安全的[mom]和{i}嗨{/i}"
assert renpy_text_mod.Text("Press [[Enter]]").text == "按 [[Enter]]"

renpy_agent._TRANS["dict"]["Poisoned [mom]"] = "中毒[妈]"
renpy_agent._TRANS["dict"]["{i}Poisoned{/i}"] = "{i}中毒"
assert renpy_text_mod.Text("Poisoned [mom]").text == "Poisoned [mom]"
assert renpy_text_mod.Text("{i}Poisoned{/i}").text == "{i}Poisoned{/i}"

# Regression: Ren'Py backflow prevention skips interpolated [var] outputs and tag-stripped outputs
call_rpc("translation.pollCaptured", {"limit": 200})
call_rpc("translation.setEntries", {
    "entries": {
        "If [jen] is in there, I'm dead.": "如果[jen]在里面，我就死定了。",
        "{size=+8}To the tough guy!{/size}": "{size=+8}敬硬汉！{/size}",
    },
    "replace": False,
})
renpy_char_mod.display_say("MC", "如果Guinevere在里面，我就死定了。")
renpy_text_mod.Text("敬硬汉！")
bf_poll = call_rpc("translation.pollCaptured", {"limit": 100})
bf_originals = set(it["original"] for it in bf_poll["items"])
assert "如果Guinevere在里面，我就死定了。" not in bf_originals, bf_originals
assert "敬硬汉！" not in bf_originals, bf_originals

# Main-thread RPC dispatch: store.set from worker thread executes on periodic_callbacks pump thread
import time
renpy_mod.config.periodic_callbacks = []
pump_stop = threading.Event()
rpc_holder = {}

def worker_store_set():
    rpc_holder["worker_tid"] = threading.get_ident()
    rpc_holder["res"] = call_rpc("store.set", {"key": "gold", "value": 9876})

orig_store_set = renpy_agent._store_set
def wrapped_store_set(p):
    rpc_holder["exec_tid"] = threading.get_ident()
    return orig_store_set(p)

renpy_agent._store_set = wrapped_store_set
try:
    t_rpc = threading.Thread(target=worker_store_set)
    t_rpc.start()
    deadline = time.time() + 2.0
    while t_rpc.is_alive() and time.time() < deadline:
        for cb in list(renpy_mod.config.periodic_callbacks):
            cb()
        time.sleep(0.01)
    t_rpc.join(timeout=1.0)
finally:
    renpy_agent._store_set = orig_store_set

assert not t_rpc.is_alive()
assert rpc_holder["res"]["ok"] is True
assert renpy_mod.store.gold == 9876
assert rpc_holder["exec_tid"] == threading.get_ident()
assert rpc_holder["exec_tid"] != rpc_holder["worker_tid"]

# Staged multi-batch translation.setEntries: abort preserves active dict, commit swaps atomically
rp_init = call_rpc("translation.setEntries", {"entries": {"Old Line": "旧行"}, "replace": True})
assert rp_init["dictSize"] == 1
rp_st1 = call_rpc("translation.setEntries", {
    "entries": {"New Line 1": "新行1"},
    "replace": True,
    "staged": True,
    "commit": False,
    "txId": "rp-1",
})
assert rp_st1["staged"] is True
assert rp_st1["dictSize"] == 1
assert "Old Line" in renpy_agent._TRANS["dict"]
rp_ab = call_rpc("translation.setEntries", {"entries": {}, "abort": True, "txId": "rp-1"})
assert rp_ab["aborted"] is True
assert rp_ab["dictSize"] == 1
assert renpy_agent._TRANS["staged"] is None
uninit_raw = renpy_agent.__okm_renpy_dispatch("translation.setEntries", json.dumps({
    "entries": {"Orphan": "孤"},
    "replace": False,
    "staged": True,
    "commit": True,
    "txId": "rp-orphan",
}))
uninit_parsed = json.loads(uninit_raw)
assert uninit_parsed["ok"] is False and "not initialized" in uninit_parsed["message"], uninit_parsed
assert "Old Line" in renpy_agent._TRANS["dict"] and len(renpy_agent._TRANS["dict"]) == 1
call_rpc("translation.setEntries", {
    "entries": {"New Line 1": "新行1"},
    "replace": True,
    "staged": True,
    "commit": False,
    "txId": "rp-2",
})
bad_raw = renpy_agent.__okm_renpy_dispatch("translation.setEntries", json.dumps({
    "entries": {"Bad": "坏"},
    "replace": False,
    "staged": True,
    "commit": True,
    "txId": "rp-wrong",
}))
bad_parsed = json.loads(bad_raw)
assert bad_parsed["ok"] is False and "txId mismatch" in bad_parsed["message"], bad_parsed
empty_tx_raw = renpy_agent.__okm_renpy_dispatch("translation.setEntries", json.dumps({
    "entries": {"NoTx": "无"},
    "replace": False,
    "staged": True,
    "commit": True,
}))
empty_tx_parsed = json.loads(empty_tx_raw)
assert empty_tx_parsed["ok"] is False and "txId mismatch" in empty_tx_parsed["message"], empty_tx_parsed
rp_commit = call_rpc("translation.setEntries", {
    "entries": {"New Line 2": "新行2"},
    "replace": False,
    "staged": True,
    "commit": True,
    "txId": "rp-2",
})
assert rp_commit["committed"] is True
assert rp_commit["dictSize"] == 2
assert "Old Line" not in renpy_agent._TRANS["dict"]
assert renpy_agent._TRANS["dict"]["New Line 1"] == "新行1"
assert renpy_agent._TRANS["dict"]["New Line 2"] == "新行2"

# Rolling lookahead & scene preload tests for Ren'Py AST
class Say(object):
    def __init__(self, who, what, nxt=None, filename="game/ch1.rpy", name=None):
        self.who = who
        self.what = what
        self.next = nxt
        self.filename = filename
        self.name = name

class Menu(object):
    def __init__(self, items, nxt=None, filename="game/ch1.rpy", name=None):
        self.items = items
        self.next = nxt
        self.filename = filename
        self.name = name

class Jump(object):
    def __init__(self, target, expression=False, filename="game/ch1.rpy", name=None):
        self.target = target
        self.expression = expression
        self.next = None
        self.filename = filename
        self.name = name

class Call(object):
    def __init__(self, label, nxt=None, expression=False, filename="game/ch1.rpy", name=None):
        self.label = label
        self.next = nxt
        self.expression = expression
        self.filename = filename
        self.name = name

class Return(object):
    def __init__(self, filename="game/ch1.rpy", name=None):
        self.next = None
        self.filename = filename
        self.name = name

class If(object):
    def __init__(self, entries, nxt=None, filename="game/ch1.rpy", name=None):
        self.entries = entries
        self.next = nxt
        self.filename = filename
        self.name = name

class Python(object):
    def __init__(self, nxt=None, filename="game/ch1.rpy", name=None):
        self.next = nxt
        self.filename = filename
        self.name = name

# Character in store for speaker resolution
renpy_mod.store.eileen = ADVCharacter()
renpy_mod.store.eileen.name = "Eileen"

# Build AST: say0 -> pure_if -> call(sub_lbl) -> jump(after_lbl) -> menu([ChoiceA, ChoiceB])
sub_ret = Return(name="sub_ret")
sub_say = Say("eileen", "Subroutine line.", nxt=sub_ret, name="sub_say")

a3 = Say("eileen", "Branch A line 3.", name="a3")
a2 = Say("eileen", "Branch A line 2.", nxt=a3, name="a2")
a1 = Say("eileen", "Branch A line 1.", nxt=a2, name="a1")

b3 = Say("eileen", "Branch B line 3.", name="b3")
b2 = Say("eileen", "Branch B line 2.", nxt=b3, name="b2")
b1 = Say("eileen", "Branch B line 1.", nxt=b2, name="b1")

menu_node = Menu([
    ("Choose A", "True", [a1]),
    ("Choose B", "True", [b1]),
], name="menu1")
after_say = Say("eileen", "After jump line.", nxt=menu_node, name="after_say")
unreachable_say = Say("eileen", "Unreachable line.", name="unreach")
jump_node = Jump("after_lbl", name="jmp1")
call_node = Call("sub_lbl", nxt=jump_node, name="call1")
pure_if = If([("flag", [Python(name="py1")])], nxt=call_node, name="pure_if")
say0 = Say("eileen", "Current spoken line.", nxt=pure_if, name="la_start")

# Infinite loop AST to verify cycle guard
loop_jmp = Jump("loop_lbl", name="loop_jmp")
loop_say = Say("eileen", "Loop line once.", nxt=loop_jmp, name="loop_say")
loop_start = Say("eileen", "Before loop.", nxt=loop_say, name="loop_start")

# Different file node to verify scene preload respects filename boundary
other_file_say = Say("eileen", "Chapter 2 text.", filename="game/ch2.rpy", name="ch2_say")
a3.next = other_file_say

renpy_mod.game.script.namemap.update({
    "la_start": say0,
    "sub_lbl": sub_say,
    "after_lbl": after_say,
    "unreach": unreachable_say,
    "loop_start": loop_start,
    "loop_lbl": loop_say,
})
ContextObj.current = "la_start"

call_rpc("translation.setEntries", {"entries": {"Current spoken line.": "当前台词。"}, "replace": True})

# 1) Light preset: follows pure If, static Call/Return, static Jump, translates choices, stops at branches
call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True, "lookaheadPreset": "light", "preloadScene": False})
call_rpc("translation.pollCaptured", {"limit": 100})
renpy_mod.character.display_say("Eileen", "Current spoken line.")
rp_light = call_rpc("translation.pollCaptured", {"limit": 100})
assert rp_light["lookaheadReplace"] is True
rp_l_origs = [x["original"] for x in rp_light["lookaheadItems"]]
assert "Subroutine line." in rp_l_origs
assert "After jump line." in rp_l_origs
assert "Unreachable line." not in rp_l_origs
assert "Choose A" in rp_l_origs and "Choose B" in rp_l_origs
assert "Branch A line 1." not in rp_l_origs
assert "Branch B line 1." not in rp_l_origs
assert all(x["original"] != "Subroutine line." for x in rp_light["items"])
assert any(c["original"] == "Current spoken line." and c["translated"] == "当前台词。" for c in rp_light["recentContext"])

# 2) Balanced preset: peeks 2 lines into each branch
call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True, "lookaheadPreset": "balanced", "preloadScene": False})
renpy_mod.character.display_say("Eileen", "Current spoken line.")
rp_bal = call_rpc("translation.pollCaptured", {"limit": 100})
rp_b_origs = [x["original"] for x in rp_bal["lookaheadItems"]]
assert "Branch A line 1." in rp_b_origs and "Branch A line 2." in rp_b_origs
assert "Branch A line 3." not in rp_b_origs
assert "Branch B line 1." in rp_b_origs and "Branch B line 2." in rp_b_origs
assert "Branch B line 3." not in rp_b_origs

# 3) Aggressive preset: peeks 3 lines into each branch
call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True, "lookaheadPreset": "aggressive", "preloadScene": False})
renpy_mod.character.display_say("Eileen", "Current spoken line.")
rp_agg = call_rpc("translation.pollCaptured", {"limit": 100})
rp_a_origs = [x["original"] for x in rp_agg["lookaheadItems"]]
assert "Branch A line 3." in rp_a_origs and "Branch B line 3." in rp_a_origs

# 4) Cycle guard on infinite Jump loop
ContextObj.current = "loop_start"
renpy_mod.character.display_say("Eileen", "Before loop.")
rp_loop = call_rpc("translation.pollCaptured", {"limit": 100})
assert [x["original"] for x in rp_loop["lookaheadItems"] if x["context"] == "renpy.say"] == ["Loop line once."]

# 5) Scene preload stays within current file and preserves recentContext when toggled on mid-dialogue
ContextObj.current = "la_start"
call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True, "lookaheadPreset": "off", "preloadScene": True})
rp_pre = call_rpc("translation.pollCaptured", {"limit": 100})
assert rp_pre["preloadReset"] is True
rp_p_origs = [x["original"] for x in rp_pre["preloadItems"]]
assert "Branch A line 3." in rp_p_origs
assert "Chapter 2 text." not in rp_p_origs
assert any(c["original"] == "Current spoken line." and c["translated"] == "当前台词。" for c in rp_pre["recentContext"]), \
    "toggling preloadScene on mid-dialogue must preserve recentContext"

# 6) Regression: foreign-language Translate blocks must be skipped during lookahead/preload,
#    and disabling lookahead/preload after drain must emit lookaheadReplace/preloadReset.
class Translate(object):
    def __init__(self, language, block, nxt=None, filename="game/ch1.rpy", name=None):
        self.language = language
        self.block = block
        self.next = nxt
        self.filename = filename
        self.name = name

after_tr_say = Say("eileen", "English follow-up line.", name="after_tr")
ru_say = Say("eileen", "Привет, это русский текст.", name="ru_say")
ru_translate = Translate("russian", [ru_say], nxt=after_tr_say, name="ru_tr")
lang_start = Say("eileen", "Current spoken line.", nxt=ru_translate, name="lang_start")
renpy_mod.game.script.namemap["lang_start"] = lang_start
ContextObj.current = "lang_start"
call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True, "lookaheadPreset": "balanced", "preloadScene": False})
call_rpc("translation.pollCaptured", {"limit": 100})
renpy_mod.character.display_say("Eileen", "Current spoken line.")
rp_lang = call_rpc("translation.pollCaptured", {"limit": 100})
rp_lang_origs = [x["original"] for x in rp_lang["lookaheadItems"]]
assert "English follow-up line." in rp_lang_origs
assert "Привет, это русский текст." not in rp_lang_origs, "foreign-language Translate block must be skipped"

call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True, "lookaheadPreset": "off", "preloadScene": False})
rp_off = call_rpc("translation.pollCaptured", {"limit": 100})
assert rp_off["lookaheadReplace"] is True, "disabling lookahead after drain must emit lookaheadReplace=True"
assert rp_off["lookaheadItems"] == []

# 7) Regression: translation.setEntries with silent=True populates dict/num_tpl/outputs
#    without triggering _refresh_live_renpy_texts / renpy.restart_interaction() or window title sync.
prev_restarts_silent = renpy_mod.restart_count
prev_refreshes_silent = renpy_agent._TRANS["refresh_runs"]
silent_res = call_rpc("translation.setEntries", {
    "entries": {"Silent Prefetch Line.": "静默预翻台词。", "Level 5": "等级5"},
    "replace": False,
    "silent": True,
})
assert silent_res["ok"] is True and silent_res["added"] == 2
assert renpy_mod.restart_count == prev_restarts_silent, "silent setEntries must NOT call restart_interaction()"
assert renpy_agent._TRANS["refresh_runs"] == prev_refreshes_silent, "silent setEntries must NOT run live refresh"
assert renpy_agent._TRANS["dict"].get("Silent Prefetch Line.") == "静默预翻台词。"
assert "静默预翻台词。" in renpy_agent._TRANS["outputs"]
# Future dialogue and numeric template lookup hit immediately from silently loaded dict
t_silent = renpy_mod.character.display_say("Eileen", "Silent Prefetch Line.")
assert t_silent.text == "静默预翻台词。"
t_tpl = renpy_mod.character.display_say("Eileen", "Level 99")
assert t_tpl.text == "等级99"
# Staged commit with silent=True must also swap dict without restart_interaction() or live refresh
staged_silent_res = call_rpc("translation.setEntries", {
    "entries": {"Staged Silent Line.": "分阶段静默台词。"},
    "replace": True,
    "staged": True,
    "commit": True,
    "txId": "renpy-silent-tx",
    "silent": True,
})
assert staged_silent_res["ok"] is True and staged_silent_res["committed"] is True
assert renpy_mod.restart_count == prev_restarts_silent, "silent staged commit must NOT call restart_interaction()"
assert renpy_agent._TRANS["refresh_runs"] == prev_refreshes_silent, "silent staged commit must NOT run live refresh"
t_staged_silent = renpy_mod.character.display_say("Eileen", "Staged Silent Line.")
assert t_staged_silent.text == "分阶段静默台词。"
# Non-silent (silent=False) still refreshes live screen immediately
call_rpc("translation.setEntries", {
    "entries": {"Loud Catchup Line.": "追赶即时台词。"},
    "replace": False,
    "silent": False,
})
assert renpy_mod.restart_count == prev_restarts_silent + 1, "silent=False setEntries must refresh immediately"

# 8) Regression: Input widgets, bound input variables, _console screen, and deferred restart_interaction()
renpy_beh_mod = types.ModuleType("renpy.display.behavior")
class MockInput(MockText):
    def __init__(self, default="", value=None, mask=None, editable=True, prefix="", suffix="", *args, **kwargs):
        self.default = default
        self.value = value
        self.mask = mask
        self.editable = editable
        self.prefix = prefix
        self.suffix = suffix
        self.content = default
        self.caret_pos = len(default)
        self.edit_text = ""
        self.caret = object()
        MockText.__init__(self, default, *args, **kwargs)
        self.update_text(default, editable=editable, edit_text="")
    def update_text(self, new_content, editable=None, edit_text=None, caret_pos=None):
        self.content = new_content
        if editable is not None:
            self.editable = editable
        if edit_text is not None:
            self.edit_text = edit_text
        if caret_pos is not None:
            self.caret_pos = caret_pos
        shown = (self.mask * len(new_content)) if self.mask else new_content
        left = shown[:self.caret_pos]
        right = shown[self.caret_pos:]
        self.set_text([self.prefix, left, self.edit_text, self.caret, right, self.suffix])
MockInput.__module__ = "renpy.display.behavior"
renpy_beh_mod.Input = MockInput
sys.modules["renpy.display.behavior"] = renpy_beh_mod
renpy_disp_pkg.behavior = renpy_beh_mod

class CustomInput(MockInput):
    pass
CustomInput.__module__ = "__main__"

class ScreenVariableInputValue(object):
    def __init__(self, variable):
        self.variable = variable

class DictInputValue(object):
    def __init__(self, target_dict, key):
        self.dict = target_dict
        self.key = key

renpy_scr_mod = types.ModuleType("renpy.display.screen")
renpy_scr_mod.current_screen = None
sys.modules["renpy.display.screen"] = renpy_scr_mod
renpy_disp_pkg.screen = renpy_scr_mod

# Populate dict with strings matching typed inputs, IME, console commands, and prompt
call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True})
call_rpc("translation.pollCaptured", {"limit": 500})
call_rpc("translation.setEntries", {
    "entries": {
        "Alice": "爱丽丝",
        "Al": "人工智能前缀",
        "nihao": "你好",
        "{u}nihao{/u}": "{u}你好{/u}",
        "Enter your name:": "请输入你的名字：",
        "Start": "开始",
        "St": "街",
        "store.gold = 999": "商店金币 = 999",
        "Console Output": "控制台输出",
        "Live Prompt": "实时提示",
    },
    "replace": False,
    "silent": True,
})

# Scenario 1: Input.__init__ + update_text across keystrokes, mid-cursor, IME, mask, editable=False
prev_live_len = len(renpy_agent._TRANS["live_texts"])
inp_main = MockInput("", editable=True, prefix=">", suffix="<")
assert getattr(inp_main, "_okm_skip_translate", False) is True
if tok:
    assert inp_main.font_kwarg == tok, "Input must still receive CJK font injection"
    assert inp_main.style.font == tok
for typed, cpos, et in [
    ("A", 1, ""),
    ("Al", 2, ""),
    ("Ali", 3, ""),
    ("Alice", 5, ""),
    ("Alice", 2, ""),        # mid-cursor Al|ice
    ("Alice", 2, "{u}nihao{/u}"),  # IME composing
]:
    inp_main.update_text(typed, editable=True, edit_text=et, caret_pos=cpos)
    assert inp_main.text[1] == typed[:cpos], inp_main.text
    assert inp_main.text[2] == et, inp_main.text
    assert inp_main.text[4] == typed[cpos:], inp_main.text
inp_masked = MockInput("Alice", mask="x", editable=False)
assert inp_masked.text[1] == "xxxxx"
inp_masked.update_text("Alice", editable=False, edit_text="")
assert inp_masked.text[1] == "xxxxx"
assert not any(ref() is inp_main or ref() is inp_masked for ref in renpy_agent._TRANS["live_texts"])
assert len(renpy_agent._TRANS["live_texts"]) == prev_live_len
polled_inp = call_rpc("translation.pollCaptured", {"limit": 100})
assert polled_inp["items"] == [], "Input keystrokes/IME must never be captured: %r" % (polled_inp["items"],)

# Scenario 2: Input subclass + pre-existing Input created before hook installation
sub_inp = CustomInput("Alice", editable=True)
assert getattr(sub_inp, "_okm_skip_translate", False) is True
sub_inp.update_text("Alice", editable=True, edit_text="nihao")
assert sub_inp.text[1] == "Alice" and sub_inp.text[2] == "nihao"
assert not any(ref() is sub_inp for ref in renpy_agent._TRANS["live_texts"])

pre_inp_str = object.__new__(MockInput)
pre_inp_str.style = MockStyle()
pre_inp_str.text = "Alice"
pre_inp_str.editable = False
pre_inp_str.edit_text = ""
pre_inp_str.set_calls = 0
pre_inp_str.updated = 0
pre_inp_str.value = None

pre_inp_list = object.__new__(MockInput)
pre_inp_list.style = MockStyle()
pre_inp_list.text = ["Alice"]
pre_inp_list.editable = False
pre_inp_list.edit_text = ""
pre_inp_list.set_calls = 0
pre_inp_list.updated = 0
pre_inp_list.value = None

# Calling hooked set_text on a pre-existing Input (without _okm_skip_translate yet) skips translation
pre_inp_str.set_text("Alice")
assert pre_inp_str.text == "Alice"
assert getattr(pre_inp_str, "_okm_skip_translate", False) is True
del pre_inp_str._okm_skip_translate  # test _do_live_refresh guard directly too

class PreInputScreen(object):
    def __init__(self, children):
        self.screen = object()
        self.screen_name = ("input",)
        self.scope = {"screen_name": "input"}
        self.children = children

pre_scr = PreInputScreen([pre_inp_str, pre_inp_list])
class TempSceneLists(object):
    def __init__(self, disps):
        self.disps = disps
        self.layers = {"screens": [MockSLE(d) for d in disps]}
    def get_all_displayables(self):
        return []
class TempCtx(object):
    def __init__(self, disps):
        self.scene_lists = TempSceneLists(disps)

orig_ctx_for_inp = renpy_mod.game.context
orig_get_screen = getattr(renpy_mod, "get_screen", None)
orig_lcc = getattr(renpy_text_mod, "layout_cache_clear", None)
lcc_calls = [0]
renpy_text_mod.layout_cache_clear = lambda: lcc_calls.__setitem__(0, lcc_calls[0] + 1)
mock_iface_inp = MockInterface()
mock_iface_inp.force_redraw = False
orig_core = renpy_disp_pkg.core
class TempCore(object):
    interface = mock_iface_inp
renpy_disp_pkg.core = TempCore()

try:
    renpy_mod.game.context = lambda: TempCtx([pre_scr])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=True)
    assert pre_inp_str.text == "Alice"
    assert pre_inp_list.text == ["Alice"]
    assert not hasattr(pre_inp_str, "_okm_orig_text")
    assert not hasattr(pre_inp_list, "_okm_orig_text")

    # Scenario 3: screen input(prompt) translates/captures prompt while sibling Input is untouched
    prompt_t = renpy_text_mod.Text("Enter your name:")
    assert prompt_t.text == "请输入你的名字："
    untr_prompt_t = renpy_text_mod.Text("Type nickname:")
    sib_inp = MockInput("Alice", editable=False)
    inp_scr = PreInputScreen([prompt_t, untr_prompt_t, sib_inp])
    inp_scr.scope = {"screen_name": "input", "prompt": "Enter your name:"}
    renpy_mod.game.context = lambda: TempCtx([inp_scr])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=True)
    assert inp_scr.scope["prompt"] == "Enter your name:"
    assert prompt_t.text == "请输入你的名字："
    assert sib_inp.text[1] == "Alice"
    polled_prompt = call_rpc("translation.pollCaptured", {"limit": 100})
    assert any(it["original"] == "Type nickname:" for it in polled_prompt["items"])
    assert not any(it["original"] == "Alice" for it in polled_prompt["items"])

    # Scenario 4: ScreenVariableInputValue ("text" and "custom_var") + DictInputValue(scope, "text")
    sv_scope = {
        "screen_name": "input_sv",
        "text": "Start",
        "custom_var": "Al",
        "_kwargs": {"text": "Start", "custom_var": "Al"},
    }
    sv_inp_text = MockInput("Start", editable=False, value=ScreenVariableInputValue("text"))
    sv_inp_custom = MockInput("Al", editable=False, value=ScreenVariableInputValue("custom_var"))
    sv_scr = PreInputScreen([sv_inp_text, sv_inp_custom])
    sv_scr.screen_name = ("input_sv",)
    sv_scr.scope = sv_scope
    # Pre-pollute orig_scope to ensure _update_scope_dict pops bound keys
    sv_scr._okm_orig_scope = {"text": "Start", "_kwargs": {"text": "Start"}}

    dict_scope = {
        "screen_name": "input_dict",
        "text": "Start",
        "_kwargs": {"text": "Start"},
    }
    dict_inp = MockInput("Start", editable=False, value=DictInputValue(dict_scope, "text"))
    dict_scr = PreInputScreen([dict_inp])
    dict_scr.screen_name = ("input_dict",)
    dict_scr.scope = dict_scope

    # Also test ScreenVariableInputValue stored only in scope.values()
    sv_only_scope = {
        "screen_name": "input_sv_scope_only",
        "text": "Start",
        "iv_ref": ScreenVariableInputValue("text"),
    }
    sv_only_scr = PreInputScreen([])
    sv_only_scr.screen_name = ("input_sv_scope_only",)
    sv_only_scr.scope = sv_only_scope

    renpy_mod.game.context = lambda: TempCtx([sv_scr, dict_scr, sv_only_scr])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=True)
    assert sv_scope["text"] == "Start"
    assert sv_scope["_kwargs"]["text"] == "Start"
    assert sv_scope["custom_var"] == "Al"
    assert sv_scope["_kwargs"]["custom_var"] == "Al"
    assert dict_scope["text"] == "Start"
    assert dict_scope["_kwargs"]["text"] == "Start"
    assert sv_only_scope["text"] == "Start"

    # Simulate user typing "St" / "" and toggling translation off: must never wipe or roll back
    sv_scope["text"] = "St"
    sv_scope["_kwargs"]["text"] = "St"
    sv_scope["custom_var"] = "Alice"
    dict_scope["text"] = "St"
    renpy_agent._TRANS["enabled"] = False
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=True)
    assert sv_scope["text"] == "St"
    assert sv_scope["_kwargs"]["text"] == "St"
    assert sv_scope["custom_var"] == "Alice"
    assert dict_scope["text"] == "St"
    renpy_agent._TRANS["enabled"] = True
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=True)
    assert sv_scope["text"] == "St"
    assert sv_scope["_kwargs"]["text"] == "St"
    assert sv_scope["custom_var"] == "Alice"
    assert dict_scope["text"] == "St"

    # Verify normalized screen names (tuple -> string)
    assert "input_sv" in renpy_agent._TRANS["refresh_last_screens"]
    assert "input_dict" in renpy_agent._TRANS["refresh_last_screens"]

    # Scenario 5: screen _console (tuple, string, and style_prefix) excluded from hooks & tree
    call_rpc("translation.pollCaptured", {"limit": 500})
    class ConsoleScreenObj(object):
        def __init__(self, sname, children=None, style_prefix=None):
            self.screen = object()
            self.screen_name = sname
            self.scope = {"screen_name": sname, "what": "Console Output"}
            if style_prefix is not None:
                self.scope["style_prefix"] = style_prefix
            self.children = children or []

    # Text created while current_screen is _console (tuple form)
    renpy_scr_mod.current_screen = ConsoleScreenObj(("_console",))
    ct1 = renpy_text_mod.Text("store.gold = 999")
    assert ct1.text == "store.gold = 999"
    assert getattr(ct1, "_okm_skip_translate", False) is True
    ct1.set_text("Console Output")
    assert ct1.text == "Console Output"

    # Text created while current_screen is _console (string form)
    renpy_scr_mod.current_screen = ConsoleScreenObj("_console")
    ct2 = renpy_text_mod.Text("debug_var = 42")
    assert ct2.text == "debug_var = 42"
    assert getattr(ct2, "_okm_skip_translate", False) is True

    # Text created with style_prefix="_console"
    renpy_scr_mod.current_screen = None
    ct3 = renpy_text_mod.Text("Console Output", style_prefix="_console")
    assert ct3.text == "Console Output"
    assert getattr(ct3, "_okm_skip_translate", False) is True

    # Pre-existing _console tree nodes (tuple and string screen_name) not captured or translated
    pre_ct_tuple = object.__new__(MockText)
    pre_ct_tuple.style = MockStyle()
    pre_ct_tuple.text = "store.gold = 999"
    pre_ct_tuple.set_calls = 0
    pre_ct_tuple.updated = 0
    pre_ct_str = object.__new__(MockText)
    pre_ct_str.style = MockStyle()
    pre_ct_str.text = "Console Output"
    pre_ct_str.set_calls = 0
    pre_ct_str.updated = 0
    c_scr_tuple = ConsoleScreenObj(("_console",), [pre_ct_tuple])
    c_scr_str = ConsoleScreenObj("_console", [pre_ct_str])
    renpy_mod.game.context = lambda: TempCtx([c_scr_tuple, c_scr_str])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=True)
    assert pre_ct_tuple.text == "store.gold = 999"
    assert pre_ct_str.text == "Console Output"
    assert c_scr_tuple.scope["what"] == "Console Output"
    assert c_scr_str.scope["what"] == "Console Output"
    assert "_console" not in renpy_agent._TRANS["refresh_last_screens"]
    assert "('_console',)" not in renpy_agent._TRANS["refresh_last_screens"]
    polled_console = call_rpc("translation.pollCaptured", {"limit": 100})
    assert polled_console["items"] == [], "Console entries must never be captured: %r" % (polled_console["items"],)

    # Scenario 6: Defer restart_interaction() while active Input is editable or composing IME, even force_restart=True
    live_prompt = object.__new__(MockText)
    live_prompt.style = MockStyle()
    live_prompt.text = "Live Prompt"
    live_prompt.set_calls = 0
    live_prompt.updated = 0
    active_inp = MockInput("Al", editable=True)
    act_scr = PreInputScreen([live_prompt, active_inp])
    act_scr.scope = {"screen_name": "input"}
    renpy_mod.game.context = lambda: TempCtx([act_scr])

    renpy_mod.restart_count = 0
    lcc_calls[0] = 0
    mock_iface_inp.force_redraw = False
    renpy_render_mod.redrawn[:] = []
    renpy_agent._TRANS["deferred_restart_for_input"] = False
    renpy_agent._do_live_refresh(renpy_mod, force_restart=True, allow_capture=False)
    assert live_prompt.text == "实时提示"
    assert live_prompt.set_calls >= 1
    assert live_prompt.updated >= 1
    assert live_prompt in renpy_render_mod.redrawn
    assert lcc_calls[0] >= 1
    assert mock_iface_inp.force_redraw is True
    assert renpy_mod.restart_count == 0, "restart_interaction() must be deferred while Input.editable=True"
    assert renpy_agent._TRANS["deferred_restart_for_input"] is True

    # Still deferred when editable=False but edit_text is non-empty (IME composing)
    active_inp.editable = False
    active_inp.edit_text = "nihao"
    renpy_agent._do_live_refresh(renpy_mod, force_restart=True, allow_capture=False)
    assert renpy_mod.restart_count == 0, "restart_interaction() must be deferred while Input.edit_text is non-empty"

    # Once editable=False and edit_text=="", deferred restart flushes exactly once
    active_inp.editable = False
    active_inp.edit_text = ""
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert renpy_mod.restart_count == 1, "deferred restart_interaction() must flush once when Input becomes inactive"
    assert renpy_agent._TRANS["deferred_restart_for_input"] is False
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert renpy_mod.restart_count == 1, "deferred restart_interaction() must not fire a second time"

    # Also verify translation.setEntries(force_restart=True) defers restart and periodic pump flushes it
    active_inp.editable = True
    renpy_mod.restart_count = 0
    call_rpc("translation.setEntries", {"entries": {"Another Input Prompt": "另一个输入提示"}, "replace": False})
    assert renpy_mod.restart_count == 0
    assert renpy_agent._TRANS["deferred_restart_for_input"] is True
    active_inp.editable = False
    active_inp.edit_text = ""
    renpy_agent._TRANS["periodic_ticks"] = 4
    pump_fn()  # ticks -> 5, triggers periodic refresh & flush
    assert renpy_mod.restart_count == 1
    assert renpy_agent._TRANS["deferred_restart_for_input"] is False

    # Scenario 7: Order-independence, tuple scr.name, pre-styled console Text, live_texts console ref, and 600-cap priority
    class FlatContainer(object):
        def __init__(self, children):
            self.children = children
    class FlatSceneLists(object):
        def __init__(self, disps):
            self._disps = disps
            self.layers = {}
            self.transient_layers = {}
        def get_all_displayables(self):
            return self._disps
    class FlatCtx(object):
        def __init__(self, disps):
            self.scene_lists = FlatSceneLists(disps)

    # 7a) ScreenVariableInputValue survives when get_all_displayables() yields [container, input, screen]
    flat_sv_inp = MockInput("Start", editable=False, value=ScreenVariableInputValue("text"))
    flat_sv_box = FlatContainer([flat_sv_inp])
    flat_sv_scr = PreInputScreen([flat_sv_box])
    flat_sv_scr.screen_name = ("custom_input_order",)
    flat_sv_scr.scope = {"screen_name": "custom_input_order", "text": "Start", "_kwargs": {"text": "Start"}}
    renpy_mod.game.context = lambda: FlatCtx([flat_sv_box, flat_sv_inp, flat_sv_scr])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=True)
    assert flat_sv_scr.scope["text"] == "Start", "ScreenVariableInputValue must survive flat traversal order"
    assert flat_sv_scr.scope["_kwargs"]["text"] == "Start"

    # 7b) Console Text survives when get_all_displayables() yields [container, text, _console] AND when already in live_texts
    call_rpc("translation.pollCaptured", {"limit": 500})
    flat_c_txt = object.__new__(MockText)
    flat_c_txt.style = MockStyle()
    flat_c_txt.text = "store.gold = 999"
    flat_c_txt.set_calls = 0
    flat_c_txt.updated = 0
    renpy_agent._track_live_text(flat_c_txt)
    flat_c_box = FlatContainer([flat_c_txt])
    flat_c_scr = ConsoleScreenObj(("_console",), [flat_c_box])
    renpy_mod.game.context = lambda: FlatCtx([flat_c_box, flat_c_txt, flat_c_scr])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=True)
    assert flat_c_txt.text == "store.gold = 999", "Console Text must not translate even if yielded before _console or in live_texts"
    assert getattr(flat_c_txt, "_okm_skip_translate", False) is True
    assert call_rpc("translation.pollCaptured", {"limit": 100})["items"] == []

    # 7c) Nested screen boundary: inner ScreenVariableInputValue must NOT protect outer screen's same-named var
    inner_sv_inp = MockInput("Start", editable=False, value=ScreenVariableInputValue("text"))
    inner_sv_scr = PreInputScreen([inner_sv_inp])
    inner_sv_scr.screen_name = ("inner_input",)
    inner_sv_scr.scope = {"screen_name": "inner_input", "text": "Start"}
    outer_label_t = renpy_text_mod.Text("Start")
    outer_sv_scr = PreInputScreen([inner_sv_scr, outer_label_t])
    outer_sv_scr.screen_name = ("outer_display",)
    outer_sv_scr.scope = {"screen_name": "outer_display", "text": "Start"}
    renpy_mod.game.context = lambda: FlatCtx([inner_sv_inp, inner_sv_scr, outer_sv_scr, outer_label_t])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert inner_sv_scr.scope["text"] == "Start"
    assert outer_sv_scr.scope["text"] == "Start", "Non-say screen scope must never be mutated"
    assert outer_label_t.text == "开始", "Display Text widget still refreshes without mutating scope"

    # 7d) _is_console_screen_obj recognizes tuple scr.name == ("_console",)
    class _TupleNameScr(object):
        name = ("_console",)
    class _TupleNameWrap(object):
        screen = _TupleNameScr()
    assert renpy_agent._is_console_screen_obj(_TupleNameWrap()) is True

    # 7e) hooked_text_init respects _is_console_screen_obj(self) when style_prefix/screen already set
    pre_styled_ct = object.__new__(MockText)
    pre_styled_ct.style = MockStyle()
    pre_styled_ct.style_prefix = "_console"
    MockText.__init__(pre_styled_ct, "store.gold = 999")
    assert pre_styled_ct.text == "store.gold = 999"
    assert getattr(pre_styled_ct, "_okm_skip_translate", False) is True

    # 7f) get_screen("input") takes priority over >600 scene_lists displayables
    cap_inp = MockInput("Al", editable=True)
    cap_scr = PreInputScreen([cap_inp])
    cap_scr.scope = {"screen_name": "input"}
    renpy_mod.get_screen = lambda name: cap_scr if name == "input" else None
    renpy_mod.game.context = lambda: FlatCtx([FlatContainer([]) for _ in range(605)])
    renpy_mod.restart_count = 0
    renpy_agent._TRANS["deferred_restart_for_input"] = False
    renpy_agent._do_live_refresh(renpy_mod, force_restart=True, allow_capture=False)
    assert renpy_mod.restart_count == 0, "Active Input in get_screen('input') must not be starved by 600-node cap"
    assert renpy_agent._TRANS["deferred_restart_for_input"] is True

    # 8) Regression: renpy.input custom name persistence, predicting guard, balanced outer tag, NVLCharacter & Say.who
    call_rpc("translation.setEntries", {
        "entries": {
            "Mimikami": "耳神",
            "Mi": "米",
            "Mim": "米姆",
            "Camila": "卡米拉",
            "Predicted Line": "预测台词",
            "Unseen Predicted": "未见预测",
        },
        "replace": False,
        "silent": True,
    })
    call_rpc("translation.pollCaptured", {"limit": 500})

    # 8a) Hooked renpy.input records committed "Mimikami", while editable=True prefixes are NOT recorded
    renpy_agent._TRANS["custom_names"][:] = []
    renpy_agent._TRANS["custom_names_lower"].clear()
    renpy_agent._TRANS["reported_roster"].clear()
    renpy_exp_mod.input = lambda *a, **kw: "Mimikami"
    renpy_mod.input = renpy_exp_mod.input
    # Re-run input hook install on newly attached mock input
    renpy_agent._TRANS["hooked"] = False
    renpy_agent._install_translation_hooks()
    typing_inp = MockInput("Mi", editable=True)
    typing_inp.update_text("Mim", editable=True, edit_text="")
    renpy_mod.game.context = lambda: FlatCtx([PreInputScreen([typing_inp])])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert "mi" not in renpy_agent._TRANS["custom_names_lower"]
    assert "mim" not in renpy_agent._TRANS["custom_names_lower"]
    # Simulate renpy.input returning committed player name
    assert renpy_exp_mod.input("Name?") == "Mimikami"
    assert "mimikami" in renpy_agent._TRANS["custom_names_lower"]
    assert renpy_agent._translate_text("Mimikami", "renpy.who") == "Mimikami"
    assert renpy_agent._lookup_text_only("Mimikami") == "Mimikami"

    # VariableInputValue & FieldInputValue committed vs editable=True
    class VariableInputValue(object):
        def __init__(self, variable):
            self.variable = variable
    class FieldInputValue(object):
        def __init__(self, obj, field):
            self.object = obj
            self.field = field
    store_mod.player_custom_var = "KiraTmp"
    class _HeroObj(object):
        nick = "SoraNick"
    hero_obj = _HeroObj()
    viv_inp = MockInput("KiraTmp", editable=True, value=VariableInputValue("player_custom_var"))
    fiv_inp = MockInput("SoraNick", editable=False, value=FieldInputValue(hero_obj, "nick"))
    renpy_mod.game.context = lambda: FlatCtx([PreInputScreen([viv_inp, fiv_inp])])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert "kiratmp" not in renpy_agent._TRANS["custom_names_lower"], "editable=True VariableInputValue must not be recorded"
    assert "soranick" in renpy_agent._TRANS["custom_names_lower"], "committed FieldInputValue must be recorded"
    store_mod.player_custom_var = "KiraFinal"
    viv_inp.editable = False
    viv_inp.edit_text = ""
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert "kirafinal" in renpy_agent._TRANS["custom_names_lower"]

    # 8b) predict_screen("say") predicting=True race guard
    pred_mod = types.ModuleType("renpy.display.predict")
    pred_mod.predicting = True
    sys.modules["renpy.display.predict"] = pred_mod
    renpy_disp_pkg.predict = pred_mod
    try:
        pt = renpy_text_mod.Text("Predicted Line")
        assert pt.text == "Predicted Line", "predicting=True must skip translation in Text.__init__"
        pt.set_text("Unseen Predicted")
        assert pt.text == "Unseen Predicted", "predicting=True must skip translation in Text.set_text"
    finally:
        pred_mod.predicting = False
    polled_pred = call_rpc("translation.pollCaptured", {"limit": 100})
    assert not any(it["original"] in ("Predicted Line", "Unseen Predicted") for it in polled_pred["items"])
    assert "Mimikami" in polled_pred.get("customNames", [])
    assert "SoraNick" in polled_pred.get("customNames", [])

    # 8c) Balanced outer tag stripping must never corrupt sibling tagged segments
    bad_nested = "{color=#c55ffc}Camila{/color} [a]/{color=#c55ffc}[b]{/color}"
    assert renpy_agent._strip_balanced_outer_renpy_tag(bad_nested) is None
    assert renpy_agent._translate_renpy_text_arg(bad_nested, "renpy.text", True) == bad_nested
    good_outer = "{color=#c55ffc}Camila{/color}"
    assert renpy_agent._strip_balanced_outer_renpy_tag(good_outer) == ("{color=#c55ffc}", "Camila", "{/color}")
    assert renpy_agent._translate_renpy_text_arg(good_outer, "renpy.text", True) == "{color=#c55ffc}卡米拉{/color}"

    # 8d) Speaker Text detection via style="say_label", tuple style.name, active_say_who inside do_display, and set_text
    call_rpc("translation.pollCaptured", {"limit": 500})
    lbl_t = renpy_text_mod.Text("BrandNewSpeakerLabel", style="say_label")
    polled_lbl = call_rpc("translation.pollCaptured", {"limit": 100})
    lbl_hits = [it for it in polled_lbl["items"] if it["original"] == "BrandNewSpeakerLabel"]
    assert len(lbl_hits) == 1 and lbl_hits[0]["context"] == "renpy.who", lbl_hits
    # Tuple style.name = ("say_label",) and reused set_text must stay "renpy.who"
    lbl_t.set_text("ReusedWhoSpeaker")
    polled_reused = call_rpc("translation.pollCaptured", {"limit": 100})
    reused_hits = [it for it in polled_reused["items"] if it["original"] == "ReusedWhoSpeaker"]
    assert len(reused_hits) == 1 and reused_hits[0]["context"] == "renpy.who", reused_hits
    assert renpy_agent._is_say_label_style(("say_label",)) is True
    assert renpy_agent._is_say_label_style(("button_text",)) is False
    # active_say_who match inside ADVCharacter.do_display without id="who" / style="say_label"
    orig_adv_dd = ADVCharacter.do_display
    def _mock_dd_spawn_plain_who(self, who, what, *args, **kwargs):
        renpy_text_mod.Text(who)
        return None
    ADVCharacter.do_display = _mock_dd_spawn_plain_who
    renpy_agent._TRANS["hooked"] = False
    renpy_agent._install_translation_hooks()
    try:
        ADVCharacter().do_display("PlainDoDisplayWho", "Hello line")
    finally:
        ADVCharacter.do_display = orig_adv_dd
        renpy_agent._TRANS["hooked"] = True
    polled_dd = call_rpc("translation.pollCaptured", {"limit": 100})
    dd_hits = [it for it in polled_dd["items"] if it["original"] == "PlainDoDisplayWho"]
    assert len(dd_hits) == 1 and dd_hits[0]["context"] == "renpy.who", dd_hits

    # 8e) extractRuntime resolves AST Say.who and discovers both ADVCharacter & NVLCharacter
    class NVLCharacter(object):
        def __init__(self, name):
            self.name = name
        def do_display(self, who, what, *args, **kwargs):
            return None
    class _CustomSubChar(ADVCharacter):
        def __init__(self, name):
            self.name = name
    store_mod.nvl_char = NVLCharacter("Yui")
    store_mod.adv_sub = _CustomSubChar("Camila")
    class Say(object):
        filename = "script.rpy"
        who = "adv_sub"
        what = "Hello from runtime extract"
    orig_all_stmts = getattr(renpy_mod.game.script, "all_stmts", None)
    renpy_mod.game.script.all_stmts = [Say()]
    try:
        ext_res = call_rpc("translation.extractRuntime")
    finally:
        renpy_mod.game.script.all_stmts = orig_all_stmts
    assert any(it["original"] == "Yui" and it["context"] == "Character:nvl_char" for it in ext_res["items"])
    assert any(it["original"] == "Camila" and it["context"] == "script.rpy speaker" for it in ext_res["items"])
    polled_cast = call_rpc("translation.pollCaptured", {"limit": 100})
    assert "Yui" in polled_cast.get("castNames", [])
    assert "Camila" in polled_cast.get("castNames", [])
finally:
    renpy_mod.game.context = orig_ctx_for_inp
    renpy_scr_mod.current_screen = None
    renpy_disp_pkg.core = orig_core
    if orig_lcc is not None:
        renpy_text_mod.layout_cache_clear = orig_lcc
    elif hasattr(renpy_text_mod, "layout_cache_clear"):
        delattr(renpy_text_mod, "layout_cache_clear")
    if orig_get_screen is not None:
        renpy_mod.get_screen = orig_get_screen
    renpy_agent._TRANS["deferred_restart_for_input"] = False

# 9) Escaped double brackets [[ / {{, post_sub_dict, recent_escaped_pre_sub, and live refresh
# 9a) Markup safety: stray ] / } must not mask real EOF unclosed [ / { on [[...]/{{...} lines
assert renpy_agent._is_safe_renpy_translation(
    "[[We want you! {b}Yay!{/b}]", "[[我们要你！{b}耶！{/b}]"
) is True
assert renpy_agent._is_safe_renpy_translation("[[Hello]", "[[你好] [未闭合") is False
assert renpy_agent._is_safe_renpy_translation("{{ok}", "{{好} {未闭合") is False
# 9a-lit) Reject hallucinated standalone literal \n, \r, \t (Mode A / Mode B) while allowing \\n and equal counts
assert renpy_agent._count_renpy_literal_escapes("hello") == (0, 0, 0)
assert renpy_agent._count_renpy_literal_escapes("a\\nb") == (1, 0, 0)
assert renpy_agent._count_renpy_literal_escapes("a\\\\nb") == (0, 0, 0)
assert renpy_agent._count_renpy_literal_escapes("a\\\\\\nb") == (1, 0, 0)
assert renpy_agent._count_renpy_literal_escapes("\\n\\r\\t") == (1, 1, 1)
assert renpy_agent._count_renpy_literal_escapes("trailing\\") == (0, 0, 0)
assert renpy_agent._is_safe_renpy_translation(
    "Thank you, [player_name]-kun! You don't know how much this means to me!",
    u"谢谢你，\\n[player_name]君！你不知道这对我来说有多重要！",
) is False
assert renpy_agent._is_safe_renpy_translation("Line1\nLine2", u"第一行\\n第二行") is False
assert renpy_agent._is_safe_renpy_translation("Hello", u"你好\\r") is False
assert renpy_agent._is_safe_renpy_translation("Hello", u"你好\\t") is False
assert renpy_agent._is_safe_renpy_translation("a", u"甲\\\\n") is True
assert renpy_agent._is_safe_renpy_translation("a", u"甲\\\\\\n") is False
assert renpy_agent._is_safe_renpy_translation("a\\nb", u"甲\\n乙") is True
assert renpy_agent._is_safe_renpy_translation("a\\nb", u"甲\n乙") is True
assert renpy_agent._is_safe_renpy_translation("a\\nb", u"甲\\n乙\\n丙") is False

# 9b) Scanner-based pure interp/tags, file-time, and interp detection
assert renpy_agent._is_pure_renpy_interp_or_tags("[[We want you! {b}Yay!{/b}]") is False
assert renpy_agent._is_pure_renpy_interp_or_tags("[[beep]") is False
assert renpy_agent._is_pure_renpy_interp_or_tags("{{ok}") is False
assert renpy_agent._is_pure_renpy_interp_or_tags(r"\[CLICK!]") is False
assert renpy_agent._is_pure_renpy_interp_or_tags(r"\{bold}") is False
assert renpy_agent._is_pure_renpy_interp_or_tags("[a if b else c]") is True
assert renpy_agent._is_pure_renpy_interp_or_tags("[player_name]") is True
assert renpy_agent._is_pure_renpy_interp_or_tags("[[[player_name]]") is True
assert renpy_agent._is_pure_renpy_interp_or_tags("[items[0]]") is True

assert renpy_agent._is_renpy_file_time_text("%H:%M [[note]") is False
assert renpy_agent._is_renpy_file_time_text("%H:%M {{note}") is False
assert renpy_agent._is_renpy_file_time_text(r"%H:%M \[note]") is False
assert renpy_agent._is_renpy_file_time_text(r"%H:%M \{note}") is False
assert renpy_agent._is_renpy_file_time_text("%H:%M [note]") is True
assert renpy_agent._is_renpy_file_time_text("{#file_time}%H:%M") is True

assert renpy_agent._has_renpy_interp("[[[player_name]]") is True
assert renpy_agent._has_renpy_interp("[[We want you!]") is False
assert renpy_agent._has_renpy_interp("[[We want you! {b}Yay!{/b}]") is False
assert renpy_agent._has_renpy_interp(r"\[not_interp]") is False
assert renpy_agent._has_renpy_interp("[[Notice] [player_name]") is True

# 9c) Uncached capture dedup: translate_string -> do_display & AST lookahead -> do_display
call_rpc("translation.setEntries", {"replace": True, "entries": {}, "silent": True})
call_rpc("translation.pollCaptured", {"limit": 500})
tv_pre = "TV: [[HONEYBEE: Don't miss it!]"
tv_post = "TV: [HONEYBEE: Don't miss it!]"
mari_pre = "[[We want you! {b}Yay!{/b}]"
mari_post = "[We want you! {b}Yay!{/b}]"

assert renpy_tr_mod.translate_string(tv_pre) == tv_pre
assert tv_post in renpy_agent._TRANS["recent_escaped_pre_sub"]
assert renpy_agent._screen_text_needs_capture(tv_post) is False
assert renpy_agent._screen_text_needs_capture(mari_pre) is True
assert renpy_agent._screen_text_needs_capture(mari_post) is False

assert renpy_char_mod.ADVCharacter().do_display("Mari", tv_post).text == tv_post
assert renpy_tr_mod.translate_string(mari_pre) == mari_pre
assert renpy_char_mod.ADVCharacter().do_display("Mari", mari_post).text == mari_post

polled_esc = call_rpc("translation.pollCaptured", {"limit": 100})
esc_origs = [it["original"] for it in polled_esc["items"]]
assert tv_pre in esc_origs, esc_origs
assert tv_post not in esc_origs, esc_origs
assert mari_pre in esc_origs, esc_origs
assert mari_post not in esc_origs, esc_origs

# AST lookahead populates recent_escaped_pre_sub even without translate_string first
la_pre = "News: [[FLASH: Update soon!]"
la_post = "News: [FLASH: Update soon!]"
class Say(object):
    filename = "esc.rpy"
    name = "esc_say_1"
    who = None
    what = la_pre
    next = None
la_out = []
renpy_agent._walk_renpy_ast(Say(), None, renpy_mod, 5, 0, 0, 0, set(), [], [0], la_out, set())
assert any(it["original"] == la_pre for it in la_out), la_out
assert la_post in renpy_agent._TRANS["recent_escaped_pre_sub"]
assert renpy_agent._screen_text_needs_capture(la_post) is False
assert renpy_char_mod.ADVCharacter().do_display("TV", la_post).text == la_post
polled_la = call_rpc("translation.pollCaptured", {"limit": 100})
la_origs = [it["original"] for it in polled_la["items"]]
assert la_pre in la_origs, la_origs
assert la_post not in la_origs, la_origs

# 9d) recent_escaped_pre_sub bounded at 512
for _idx in range(600):
    renpy_agent._record_recent_escaped_pre_sub("Msg %d: [[TAG]" % _idx)
assert len(renpy_agent._TRANS["recent_escaped_pre_sub"]) == 512
assert len(renpy_agent._TRANS["recent_escaped_order"]) == 512
assert "Msg 0: [TAG]" not in renpy_agent._TRANS["recent_escaped_pre_sub"]
assert "Msg 599: [TAG]" in renpy_agent._TRANS["recent_escaped_pre_sub"]

# 9e) Uncached live-refresh ADVCharacter.__call__ simulation + staged setEntries + unsafe reject
mari_pre_tr = "[[我们要你！{b}耶！{/b}]"
mari_post_tr = "[我们要你！{b}耶！{/b}]"
tv_pre_tr = "电视：[[蜜蜂：别错过！]"
tv_post_tr = "电视：[蜜蜂：别错过！]"
unsafe_pre = "[[Bad test]"
unsafe_tr = "[[坏译文] [未闭合"

# Spawn uncached Text widget + say screen holding post-sub text (as Ren'Py does before translation finishes)
class _EscScreen(object):
    def __init__(self, what_txt, text_widget):
        self.screen = object()
        self.screen_name = "say"
        self.scope = {"screen_name": "say", "what": what_txt, "who": "Mari", "_kwargs": {"what": what_txt}, "_args": [what_txt]}
        self.widgets = {"what": text_widget}
        self.children = [text_widget]

uncached_what_widget = renpy_text_mod.Text(mari_post, id="what")
uncached_what_widget._okm_has_interp = True
uncached_what_widget._okm_orig_text = mari_post
esc_scr = _EscScreen(mari_post, uncached_what_widget)

orig_ctx_esc = renpy_mod.game.context
class _EscSceneLists(object):
    def __init__(self, screens):
        self.layers = {"screens": [MockSLE(d) for d in screens]}
    def get_all_displayables(self):
        return []
class _EscCtx(object):
    def __init__(self, screens):
        self.scene_lists = _EscSceneLists(screens)
renpy_mod.game.context = lambda: _EscCtx([esc_scr])
try:
    # Staged replace loads valid [[ entries and rejects unsafe [[ entry
    st_res = call_rpc("translation.setEntries", {
        "txId": "esc-tx-1",
        "staged": True,
        "replace": True,
        "commit": True,
        "silent": True,
        "entries": {
            "Mari": "Mari",
            "TV": "电视",
            mari_pre: mari_pre_tr,
            tv_pre: tv_pre_tr,
            unsafe_pre: unsafe_tr,
        },
    })
    assert st_res["rejectedUnsafe"] == 1
    assert mari_post in renpy_agent._TRANS["post_sub_dict"]
    assert renpy_agent._TRANS["post_sub_dict"][mari_post] == mari_post_tr
    assert "[Bad test]" not in renpy_agent._TRANS["post_sub_dict"]
    assert mari_post_tr in renpy_agent._TRANS["outputs"]
    assert renpy_agent._is_known_translated_output(mari_post_tr) is True
    assert renpy_agent._is_known_translated_output(tv_post_tr) is True
    # Literal [[...] must NOT turn into wildcard backflow regexes (regression for real TV: [[HONEYBEE: ...])
    assert renpy_agent._is_known_translated_output("电视：今晚有暴雨。") is False
    assert renpy_agent._is_known_translated_output("电视：[DIFFERENT UNTRANSLATED AD]") is False
    assert renpy_agent._is_known_translated_output("[[Anything else]") is False

    # Interp + escaped [[ registers safe post-sub regex without wildcarding literal [[...]
    renpy_agent._register_translated_output("[[通知] 欢迎来到班级 [player]")
    assert renpy_agent._is_known_translated_output("[通知] 欢迎来到班级 Alice") is True
    assert renpy_agent._is_known_translated_output("[别的东西] 欢迎来到班级 Alice") is False
    assert renpy_agent._is_known_translated_output("大家 欢迎来到班级 吧") is False
    # Outer-tagged post-sub widget is still refreshed even with _okm_has_interp=True
    wrapped_widget = renpy_text_mod.Text("{i}" + mari_post + "{/i}", id="note")
    wrapped_widget._okm_has_interp = True
    wrapped_widget._okm_orig_text = "{i}" + mari_post + "{/i}"
    esc_scr.children.append(wrapped_widget)

    # translate_string uses allow_post_sub=False (must NOT translate single-[ post-sub)
    assert renpy_tr_mod.translate_string(mari_post) == mari_post
    assert renpy_tr_mod.translate_string(mari_pre) == mari_pre_tr

    # Live refresh must NOT skip orig_t in post_sub_dict even with _okm_has_interp=True
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert uncached_what_widget.text == mari_post_tr, uncached_what_widget.text
    assert wrapped_widget.text == "{i}" + mari_post_tr + "{/i}", wrapped_widget.text
    assert esc_scr.scope["what"] == mari_post_tr, esc_scr.scope["what"]
    assert esc_scr.scope["_kwargs"]["what"] == mari_post, esc_scr.scope["_kwargs"]
    assert esc_scr.scope["_args"][0] == mari_post, esc_scr.scope["_args"]

    # Cached zero-backflow ADVCharacter.__call__ simulation (do_display -> display_say -> Text)
    call_rpc("translation.pollCaptured", {"limit": 500})
    hits_before = renpy_agent._TRANS["hits"]
    misses_before = renpy_agent._TRANS["misses"]
    cached_t = renpy_char_mod.ADVCharacter().do_display("Mari", mari_post)
    assert cached_t.text == mari_post_tr, cached_t.text
    assert renpy_agent._TRANS["hits"] >= hits_before + 1
    assert renpy_agent._TRANS["misses"] == misses_before
    # Post-sub TV hit as well (and backflow of translated output produces zero captures)
    cached_tv = renpy_char_mod.ADVCharacter().do_display("TV", tv_post)
    assert cached_tv.text == tv_post_tr, cached_tv.text
    assert renpy_char_mod.display_say("Mari", mari_post_tr).text == mari_post_tr
    assert renpy_agent._screen_text_needs_capture(mari_post_tr) is False
    assert renpy_agent._screen_text_needs_capture(tv_post_tr) is False
    polled_after = call_rpc("translation.pollCaptured", {"limit": 100})
    assert polled_after["items"] == [], polled_after["items"]

    # replace=True resets post_sub_dict and recent_escaped_pre_sub
    renpy_agent._record_recent_escaped_pre_sub("Reset check: [[X]")
    assert "Reset check: [X]" in renpy_agent._TRANS["recent_escaped_pre_sub"]
    call_rpc("translation.setEntries", {"replace": True, "entries": {}, "silent": True})
    assert renpy_agent._TRANS["post_sub_dict"] == {}
    assert renpy_agent._TRANS["recent_escaped_pre_sub"] == {}
finally:
    renpy_mod.game.context = orig_ctx_esc

# ---------------------------------------------------------------------------
# 10) Crash-prevention regressions: Headmaster, Being a DIK, My Daughter Forever,
#     hooked_translate_string triple guard, 21 internal screens, markup/printf safety
# ---------------------------------------------------------------------------
call_rpc("translation.setEntries", {
    "replace": True,
    "silent": True,
    "entries": {
        "Staff": "教职工",
        "Are you sure?": "你确定吗？",
        "Save Game": "保存游戏",
        "Hello": "你好世界，欢迎光临！",
        "Hello {w}world": "你好，{w}世界",
        "Hello {nw}": "你好{nw}",
        "Hello {p=1.0}world": "你好{p=1.0}世界",
        "Raw bracket [[test]": "原始括号 [[测试]",
        "Say line": "台词译文很长很长",
        "Internal error text": "不该被翻译的错误文本",
        "Accessibility label": "辅助功能标签",
    },
})

# 10a) Headmaster: profile_screen/confirm/file_slots scopes & items captions are never mutated
class _ItemObj(object):
    def __init__(self, caption):
        self.caption = caption

class _GameScreen(object):
    def __init__(self, screen_name, scope, children=None):
        self.screen = object()
        self.screen_name = screen_name
        self.scope = scope
        self.children = children or []

staff_label_t = renpy_text_mod.Text("Staff")
profile_scr = _GameScreen(
    "profile_screen",
    {
        "screen_name": "profile_screen",
        "cat": "Staff",
        "_kwargs": {"cat": "Staff"},
        "_args": ("Staff",),
        "items": [_ItemObj("Staff")],
    },
    children=[staff_label_t],
)
confirm_t = renpy_text_mod.Text("Are you sure?")
confirm_scr = _GameScreen(
    "confirm",
    {"screen_name": "confirm", "message": "Are you sure?"},
    children=[confirm_t],
)
slots_t = renpy_text_mod.Text("Save Game")
slots_scr = _GameScreen(
    "file_slots",
    {"screen_name": "file_slots", "title": "Save Game"},
    children=[slots_t],
)
orig_ctx_10 = renpy_mod.game.context
class _Ctx10(object):
    def __init__(self, screens):
        self.scene_lists = type("_SL10", (), {
            "layers": {"screens": [MockSLE(s) for s in screens]},
            "get_all_displayables": lambda self: [],
        })()
renpy_mod.game.context = lambda: _Ctx10([profile_scr, confirm_scr, slots_scr])
try:
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert profile_scr.scope["cat"] == "Staff"
    assert profile_scr.scope["_kwargs"]["cat"] == "Staff"
    assert profile_scr.scope["_args"] == ("Staff",)
    assert profile_scr.scope["items"][0].caption == "Staff"
    assert confirm_scr.scope["message"] == "Are you sure?"
    assert slots_scr.scope["title"] == "Save Game"
    assert staff_label_t.text == "教职工"
    assert confirm_t.text == "你确定吗？"
    assert slots_t.text == "保存游戏"

    # 10b) Being a DIK: say.scope["what"] skipped mid-{w}/{p}/{nw} pause or when widget is sliced
    pause_say_scr = _GameScreen(
        "say",
        {"screen_name": "say", "what": "Hello {w}world", "who": "Alice"},
    )
    pause_say_scr.widgets = {}
    nw_say_scr = _GameScreen(
        "say",
        {"screen_name": "say", "what": "Hello {nw}", "who": "Alice"},
    )
    p_say_scr = _GameScreen(
        "say",
        {"screen_name": "say", "what": "Hello {p=1.0}world", "who": "Alice"},
    )
    sliced_w = object.__new__(MockText)
    sliced_w.style = MockStyle()
    sliced_w.text = "Hello"
    sliced_w.start = 0
    sliced_w.end = 3
    sliced_w.set_calls = 0
    sliced_w.updated = 0
    sliced_w._okm_orig_text = "Hello"
    sliced_say_scr = _GameScreen(
        "say",
        {"screen_name": "say", "what": "Hello", "who": "Alice"},
        children=[sliced_w],
    )
    sliced_say_scr.widgets = {"what": sliced_w}
    full_end_w = object.__new__(MockText)
    full_end_w.style = MockStyle()
    full_end_w.text = "Hello"
    full_end_w.start = 0
    full_end_w.end = 5
    full_end_w.set_calls = 0
    full_end_w.updated = 0
    full_end_w._okm_orig_text = "Hello"
    full_end_scr = _GameScreen("hud", {"screen_name": "hud"}, children=[full_end_w])

    # substitute=False with pre-sub [[ in desired when orig had post-sub single [
    sub_false_w = object.__new__(MockText)
    sub_false_w.style = MockStyle()
    sub_false_w.substitute = False
    sub_false_w.text = "Raw bracket [test]"
    sub_false_w._okm_orig_text = "Raw bracket [test]"
    sub_false_w._okm_has_interp = True
    sub_false_w.set_calls = 0
    sub_false_w.updated = 0
    sub_false_scr = _GameScreen("hud2", {"screen_name": "hud2"}, children=[sub_false_w])

    renpy_mod.game.context = lambda: _Ctx10([pause_say_scr, nw_say_scr, p_say_scr, sliced_say_scr, full_end_scr, sub_false_scr])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert pause_say_scr.scope["what"] == "Hello {w}world"
    assert nw_say_scr.scope["what"] == "Hello {nw}"
    assert p_say_scr.scope["what"] == "Hello {p=1.0}world"
    assert sliced_say_scr.scope["what"] == "Hello"
    assert sliced_w.text == "Hello"
    assert sliced_w.set_calls == 0
    # Full-length end=5 must be cleared so longer translation isn't truncated
    assert full_end_w.text == "你好世界，欢迎光临！"
    assert full_end_w.end is None
    assert getattr(full_end_w, "_okm_orig_end", None) == 5
    assert sub_false_w.text == "原始括号 [测试]"
    # Disabling restores _okm_orig_end
    renpy_agent._TRANS["enabled"] = False
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert full_end_w.text == "Hello"
    assert full_end_w.end == 5
    assert not hasattr(full_end_w, "_okm_orig_end")
    renpy_agent._TRANS["enabled"] = True

    # Test direct _prepare_text_for_set_text unescapes [[ for post-sub / substitute=True widgets, keeps [[ for literal substitute=False, never touches {{
    assert renpy_agent._prepare_text_for_set_text(sub_false_w, "Single [x]", "[[甲] {{乙}") == "[甲] {{乙}"
    assert renpy_agent._prepare_text_for_set_text(sub_false_w, "Double [[x]", "[[甲] {{乙}") == "[[甲] {{乙}"
    sub_true_w = object.__new__(MockText)
    sub_true_w.style = MockStyle()
    sub_true_w.substitute = True
    sub_true_w.text = ["Raw bracket [test]"]
    sub_true_w._okm_orig_text = "Raw bracket [[test]"
    sub_true_w.set_calls = 0
    sub_true_w.updated = 0
    sub_true_scr = _GameScreen("hud3", {"screen_name": "hud3"}, children=[sub_true_w])
    renpy_mod.game.context = lambda: _Ctx10([sub_true_scr])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert sub_true_w.text == "原始括号 [测试]", sub_true_w.text
    renpy_agent._TRANS["enabled"] = False
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert sub_true_w.text == "Raw bracket [test]", sub_true_w.text
    renpy_agent._TRANS["enabled"] = True

    # Reused say screen updates orig_scope["what"] when a new untranslated line replaces the previous line (even after a {w} pause line)
    reused_say_scr = _GameScreen("say", {"screen_name": "say", "what": "Hello {w}world", "who": "Alice"})
    reused_say_scr.widgets = {}
    renpy_mod.game.context = lambda: _Ctx10([reused_say_scr])
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert reused_say_scr.scope["what"] == "Hello {w}world"
    reused_say_scr.scope["what"] = "Hello"
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert reused_say_scr.scope["what"] == "你好世界，欢迎光临！", reused_say_scr.scope["what"]
    reused_say_scr.scope["what"] = "Say line"
    renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
    assert reused_say_scr.scope["what"] == "台词译文很长很长", reused_say_scr.scope["what"]

    # 10c) hooked_display_say & hooked_do_display rebuild or clear kwargs["dtt"] (verified via spying originals)
    class _MockDTT(object):
        def __init__(self, s):
            self.s = s
    class _BadDTT(object):
        def __init__(self, s):
            if s != "Say line":
                raise ValueError("cannot rebuild")
            self.s = s
    old_dtt = _MockDTT("Say line")
    kw_ok = {"dtt": old_dtt}
    renpy_agent._rebuild_dtt_kwarg(kw_ok, "台词译文很长很长", renpy_char_mod)
    assert isinstance(kw_ok["dtt"], _MockDTT) and kw_ok["dtt"].s == "台词译文很长很长"
    kw_bad = {"dtt": _BadDTT("Say line")}
    renpy_agent._rebuild_dtt_kwarg(kw_bad, "台词译文很长很长", renpy_char_mod)
    assert "dtt" not in kw_bad

    spy_events = []
    saved_ds_fn = renpy_char_mod.display_say
    saved_dd_fn = renpy_char_mod.ADVCharacter.do_display
    saved_hooked_10c = renpy_agent._TRANS["hooked"]
    def _spy_ds(who, what, *args, **kwargs):
        spy_events.append(("ds", what, kwargs.get("dtt"), "dtt" in kwargs))
        return renpy_text_mod.Text(what)
    def _spy_dd(self, who, what, *args, **kwargs):
        spy_events.append(("dd", what, kwargs.get("dtt"), "dtt" in kwargs))
        return renpy_text_mod.Text(what)
    renpy_char_mod.display_say = _spy_ds
    renpy_char_mod.ADVCharacter.do_display = _spy_dd
    renpy_agent._TRANS["hooked"] = False
    try:
        renpy_agent._install_translation_hooks()
        ds_res = renpy_char_mod.display_say("Alice", "Say line", dtt=old_dtt)
        assert ds_res.text == "台词译文很长很长"
        assert spy_events[-1][0] == "ds" and spy_events[-1][1] == "台词译文很长很长"
        assert isinstance(spy_events[-1][2], _MockDTT) and spy_events[-1][2].s == "台词译文很长很长"
        renpy_char_mod.display_say("Alice", "Say line", dtt=_BadDTT("Say line"))
        assert spy_events[-1][0] == "ds" and spy_events[-1][3] is False
        adv_dtt_res = renpy_char_mod.ADVCharacter().do_display("Alice", "Say line", dtt=old_dtt)
        assert adv_dtt_res.text == "台词译文很长很长"
        assert spy_events[-1][0] == "dd" and spy_events[-1][1] == "台词译文很长很长"
        assert isinstance(spy_events[-1][2], _MockDTT) and spy_events[-1][2].s == "台词译文很长很长"
        renpy_char_mod.ADVCharacter().do_display("Alice", "Say line", dtt=_BadDTT("Say line"))
        assert spy_events[-1][0] == "dd" and spy_events[-1][3] is False
    finally:
        renpy_char_mod.display_say = saved_ds_fn
        renpy_char_mod.ADVCharacter.do_display = saved_dd_fn
        renpy_agent._TRANS["hooked"] = saved_hooked_10c

    # 10d) My Daughter Forever: hooked_text_init & hooked_set_text run orig with in_hook=True for id="what"
    inner_ts_results = []
    saved_orig_t_init = renpy_text_mod.Text.__init__
    saved_orig_set_text = renpy_text_mod.Text.set_text
    # Temporarily test via a fresh MockText subclass? Instead verify _TRANS["in_hook"] behavior directly
    # by checking translate_string called inside orig_t_init / orig_set_text returns untranslated!
    seen_what_in_hook = []
    orig_inner_init = MockText.__init__
    orig_inner_set = MockText.set_text
    def _spy_translate_in_init(self, text, *args, **kwargs):
        seen_what_in_hook.append(("init", kwargs.get("id"), renpy_agent._TRANS["in_hook"], renpy_tr_mod.translate_string("Staff")))
        return orig_inner_init(self, text, *args, **kwargs)
    # Re-verify using the installed hooked_text_init via closure? Check indirectly by translating inside style/mock
    class _SpyText(object):
        def __init__(self, text, *args, **kwargs):
            seen_what_in_hook.append(("init", kwargs.get("id"), renpy_agent._TRANS["in_hook"], renpy_tr_mod.translate_string("Staff")))
            self.text = text
            self.style = MockStyle()
        def set_text(self, text, *args, **kwargs):
            seen_what_in_hook.append(("set", getattr(self, "_okm_is_what", False), renpy_agent._TRANS["in_hook"], renpy_tr_mod.translate_string("Staff")))
            self.text = text
    # Verify via module re-hook on _SpyText
    saved_text_cls = renpy_text_mod.Text
    saved_hooked_flag = renpy_agent._TRANS["hooked"]
    renpy_text_mod.Text = _SpyText
    renpy_agent._TRANS["hooked"] = False
    try:
        renpy_agent._install_translation_hooks()
        wt = _SpyText("Staff", id="what")
        wt.set_text("Staff")
        assert seen_what_in_hook[0] == ("init", "what", True, "Staff"), seen_what_in_hook
        assert seen_what_in_hook[1] == ("set", True, True, "Staff"), seen_what_in_hook
        # Pre-hooked widget with self.id == "what" (no _okm_is_what stamped yet) and stale _okm_orig_end
        pre_wt = object.__new__(_SpyText)
        pre_wt.id = "what"
        pre_wt._okm_orig_end = 5
        pre_wt.set_text("Staff")
        assert seen_what_in_hook[2] == ("set", True, True, "Staff"), seen_what_in_hook
        assert not hasattr(pre_wt, "_okm_orig_end")
    finally:
        renpy_text_mod.Text = saved_text_cls
        renpy_agent._TRANS["hooked"] = saved_hooked_flag

    # 10e) hooked_translate_string triple guard & 21 internal screens
    assert len(renpy_agent._INTERNAL_SKIP_SCREENS) == 21
    for allow_name in ("_accessibility", "_accessibility_preferences", "_gamepad", "_progress", "_ctc"):
        assert allow_name not in renpy_agent._INTERNAL_SKIP_SCREENS
    for skip_name in (
        "_console", "_trace_screen", "_exception", "_exception_actions", "_parse_errors",
        "_developer", "_inspector", "_style_inspector", "_variable_viewer", "_image_attributes",
        "_missing_images", "_image_location_picker", "_image_location_picker_image",
        "_image_load_log", "_translation_identifier", "_filename_and_line", "_performance",
        "_bubble_editor", "_bubble_window_area_editor", "_translation_info", "_auto_voice",
    ):
        assert skip_name in renpy_agent._INTERNAL_SKIP_SCREENS

    # (i) explicit language=None (kwarg and positional)
    assert renpy_tr_mod.translate_string("Staff", language=None) == "Staff"
    assert renpy_tr_mod.translate_string("Staff", None) == "Staff"
    assert renpy_tr_mod.translate_string("Staff") == "教职工"

    # (ii) predicting=True guard
    import types as _types
    pred_mod = _types.ModuleType("renpy.display.predict")
    pred_mod.predicting = True
    sys.modules["renpy.display.predict"] = pred_mod
    renpy_mod.display.predict = pred_mod
    try:
        assert renpy_tr_mod.translate_string("Staff") == "Staff"
        pred_mod.predicting = False
        assert renpy_tr_mod.translate_string("Staff") == "教职工"
    finally:
        sys.modules.pop("renpy.display.predict", None)
        if hasattr(renpy_mod.display, "predict"):
            delattr(renpy_mod.display, "predict")

    # (iii) internal screen guard (_exception skipped, _accessibility allowed)
    scr_mod = _types.ModuleType("renpy.display.screen")
    active_scr_ref = [None]
    scr_mod.current_screen = lambda: active_scr_ref[0]
    sys.modules["renpy.display.screen"] = scr_mod
    renpy_mod.display.screen = scr_mod
    try:
        active_scr_ref[0] = _GameScreen("_exception", {"screen_name": "_exception"})
        assert renpy_tr_mod.translate_string("Staff") == "Staff"
        active_scr_ref[0] = _GameScreen("_developer", {"screen_name": "_developer"})
        assert renpy_tr_mod.translate_string("Staff") == "Staff"
        active_scr_ref[0] = _GameScreen("_accessibility", {"screen_name": "_accessibility"})
        assert renpy_tr_mod.translate_string("Accessibility label") == "辅助功能标签"
    finally:
        sys.modules.pop("renpy.display.screen", None)
        if hasattr(renpy_mod.display, "screen"):
            delattr(renpy_mod.display, "screen")

    # 10f) Python _parse_renpy_markup & _is_safe_renpy_translation hardening
    brs, tgs, ubr, utg, scb = renpy_agent._parse_renpy_markup(r"\[player] \{b}hi\{/b}")
    assert brs == ["[player]"]
    assert tgs == ["{b}", "{/b}"]
    assert not ubr and not utg and not scb
    # Multiset counts
    assert renpy_agent._is_safe_renpy_translation("[a] [a]", "[a]") is False
    assert renpy_agent._is_safe_renpy_translation("[a] [a]", "[a] [a]") is True
    assert renpy_agent._is_safe_renpy_translation("{b}x{/b}", "{b}x{/b}{b}y{/b}") is False
    # Stray } exact count and empty {}
    assert renpy_agent._parse_renpy_markup("{{ok}")[4] == 1
    assert renpy_agent._is_safe_renpy_translation("Hello", "你好}") is False
    assert renpy_agent._is_safe_renpy_translation("{{ok}", "{{好}") is True
    assert renpy_agent._is_safe_renpy_translation("{{ok}", "{{好}}") is False
    assert renpy_agent._is_safe_renpy_translation("Hello", "你好 {}") is False
    # Python % specs, %% consumption, and English % prose tolerance
    assert renpy_agent._is_safe_renpy_translation("Score: %s", "分数：") is False
    assert renpy_agent._is_safe_renpy_translation("Score: %s", "分数：%d") is False
    assert renpy_agent._is_safe_renpy_translation("Show %%s", "显示 %s") is False
    assert renpy_agent._is_safe_renpy_translation("Show %%s", "显示 %%s") is True
    assert renpy_agent._is_safe_renpy_translation("%(name)s %.2f %02d %i %u %x %X %r", "%(name)s %.2f %02d %i %u %x %X %r") is True
    assert renpy_agent._is_safe_renpy_translation("%(name)s", "%(姓名)s") is False
    assert renpy_agent._is_safe_renpy_translation("+10% score", "+10% 分数") is True
    assert renpy_agent._is_safe_renpy_translation("100% honest", "100% 诚实") is True
    assert renpy_agent._is_safe_renpy_translation("50%s", "百分之五十") is True
    assert renpy_agent._is_safe_renpy_translation("%score", "分数") is True
finally:
    renpy_mod.game.context = orig_ctx_10

# 11) Regression: identity entries ("Mod" -> "Mod") must not enter outputs or shadow exact tagged hits
call_rpc("translation.configure", {"enabled": True, "captureUntranslated": True})
call_rpc("translation.pollCaptured", {"limit": 500})
call_rpc("translation.setEntries", {
    "entries": {
        "{k=-1.2}Mod{/k}": "{k=-1.2}模组{/k}",
        "Mod": "Mod",
    },
    "replace": True,
    "silent": True,
})
assert "Mod" not in renpy_agent._TRANS["outputs"]
assert renpy_agent._translate_text("{k=-1.2}Mod{/k}") == "{k=-1.2}模组{/k}"
assert renpy_agent._lookup_text_only("{k=-1.2}Mod{/k}") == "{k=-1.2}模组{/k}"
assert renpy_agent._translate_text("Mod") == "Mod"
assert call_rpc("translation.pollCaptured", {"limit": 50})["items"] == []
# Even when "Mod" IS legitimately in outputs from a non-identity entry, exact non-identity dict hit still wins
call_rpc("translation.setEntries", {
    "entries": {
        "ModuleShort": "Mod",
        "{k=-1.2}Mod{/k}": "{k=-1.2}模组{/k}",
    },
    "replace": True,
    "silent": True,
})
assert "Mod" in renpy_agent._TRANS["outputs"]
assert renpy_agent._is_known_translated_output("{k=-1.2}Mod{/k}") is True
assert renpy_agent._translate_text("{k=-1.2}Mod{/k}") == "{k=-1.2}模组{/k}"
assert renpy_agent._lookup_text_only("{k=-1.2}Mod{/k}") == "{k=-1.2}模组{/k}"
mod_t = renpy_text_mod.Text("{k=-1.2}Mod{/k}")
assert mod_t.text == "{k=-1.2}模组{/k}"
assert getattr(mod_t, "_okm_orig_text", None) == "{k=-1.2}Mod{/k}"
# Staged setEntries also skips identity outputs
call_rpc("translation.setEntries", {
    "txId": "tx-id-mod",
    "staged": True,
    "replace": True,
    "entries": {"Mod": "Mod", "{k=-1.2}Mod{/k}": "{k=-1.2}模组{/k}"},
    "commit": True,
    "silent": True,
})
assert "Mod" not in renpy_agent._TRANS["outputs"]
assert renpy_agent._translate_text("{k=-1.2}Mod{/k}") == "{k=-1.2}模组{/k}"
# Pure tag-stripped output without exact dict entry is still blocked from capture & translation
call_rpc("translation.setEntries", {
    "entries": {"Hello": "你好"},
    "replace": True,
    "silent": True,
})
assert renpy_agent._translate_text("{b}你好{/b}") == "{b}你好{/b}"
assert call_rpc("translation.pollCaptured", {"limit": 50})["items"] == []

# 12) Smart font fallback: SFNT cmap parser, TextSegment.subsegment, safety items, and cache invalidation
import io as _io
import os as _os
import struct as _struct

def _build_cmap_f4(ranges, iro_glyph_map=None):
    """Build a valid OpenType cmap Format 4 subtable covering sorted (start, end, delta) tuples.
    iro_glyph_map: optional dict {codepoint: glyph_id} emitted as a single idRangeOffset!=0 segment."""
    segs = []
    for s, e, d in ranges:
        segs.append((s, e, d, 0, None))
    if iro_glyph_map:
        min_c = min(iro_glyph_map.keys())
        max_c = max(iro_glyph_map.keys())
        gids = [iro_glyph_map.get(c, 0) for c in range(min_c, max_c + 1)]
        segs.append((min_c, max_c, 0, 1, gids))
    segs.sort(key=lambda x: x[1])
    segs.append((0xFFFF, 0xFFFF, 1, 0, None))
    seg_count = len(segs)
    sc2 = seg_count * 2
    ends = [x[1] for x in segs]
    starts = [x[0] for x in segs]
    deltas = [x[2] for x in segs]
    iros = []
    glyph_array = []
    for idx, (_s, _e, _d, flag, gids) in enumerate(segs):
        if flag == 0:
            iros.append(0)
        else:
            # Byte offset from iros[idx] position to start of its glyph_array slice
            dist_entries = (seg_count - idx) + len(glyph_array)
            iros.append(dist_entries * 2)
            glyph_array.extend(gids)
    body = (
        _struct.pack(">%dH" % seg_count, *ends)
        + _struct.pack(">H", 0)
        + _struct.pack(">%dH" % seg_count, *starts)
        + _struct.pack(">%dh" % seg_count, *deltas)
        + _struct.pack(">%dH" % seg_count, *iros)
        + (_struct.pack(">%dH" % len(glyph_array), *glyph_array) if glyph_array else b"")
    )
    length = 14 + len(body)
    return _struct.pack(">HHHHHHH", 4, length, 0, sc2, 0, 0, 0) + body

def _build_cmap_f12(groups):
    """Build a valid OpenType cmap Format 12 subtable from (start, end, start_glyph_id) tuples."""
    ng = len(groups)
    length = 16 + 12 * ng
    out = [_struct.pack(">HHIII", 12, 0, length, 0, ng)]
    for sc, ec, sg in groups:
        out.append(_struct.pack(">III", sc, ec, sg))
    return b"".join(out)

def _build_sfnt(f4_sub=None, f12_sub=None, sfnt_ver=b"\x00\x01\x00\x00"):
    records = []
    subs = b""
    num_sub = (1 if f4_sub is not None else 0) + (1 if f12_sub is not None else 0)
    base_off = 4 + 8 * num_sub
    if f4_sub is not None:
        records.append(_struct.pack(">HHI", 3, 1, base_off + len(subs)))
        subs += f4_sub
    if f12_sub is not None:
        records.append(_struct.pack(">HHI", 3, 10, base_off + len(subs)))
        subs += f12_sub
    cmap_table = _struct.pack(">HH", 0, num_sub) + b"".join(records) + subs
    table_off = 12 + 16
    hdr = _struct.pack(">4sHHHH", sfnt_ver, 1, 16, 0, 0)
    tdir = _struct.pack(">4sIII", b"cmap", 0, table_off, len(cmap_table))
    return hdr + tdir + cmap_table

def _build_ttc(sfnts):
    nf = len(sfnts)
    header_len = 12 + 4 * nf
    offsets = []
    blobs = b""
    for blob in sfnts:
        sfnt_off = header_len + len(blobs)
        offsets.append(sfnt_off)
        # In TTC files, TableRecord offsets are from the start of the TTC file.
        tag, cs, t_off, t_len = _struct.unpack_from(">4sIII", blob, 12)
        patched = blob[:12] + _struct.pack(">4sIII", tag, cs, t_off + sfnt_off, t_len) + blob[28:]
        blobs += patched
    hdr = _struct.pack(">4sHHI", b"ttcf", 1, 0, nf)
    off_tbl = _struct.pack(">%dI" % nf, *offsets)
    return hdr + off_tbl + blobs

def _cps_to_f4_ranges(cps, base_gid=1):
    scps = sorted(set(cps))
    out = []
    i = 0
    while i < len(scps):
        s = scps[i]
        e = s
        while i + 1 < len(scps) and scps[i + 1] == e + 1:
            i += 1
            e = scps[i]
        # delta chosen so (s + delta) & 0xFFFF == base_gid (never 0)
        d = (base_gid - s)
        if d < -32768 or d > 32767:
            # Split into a safe delta around 100
            d = 0 if s >= 1 else 1
        out.append((s, e, d))
        i += 1
    return out

# 12a) SFNT cmap parsing: Format 4 (delta hole + iro!=0 gid==0 hole), Format 12 (sg==0 hole), TTC index@file, PUA exclusion
f4_hole = _build_cmap_f4(
    [(0x0041, 0x0045, -0x0043)],  # A->-2, B->-1, C(0x43)->0 (missing!), D->1, E->2
    iro_glyph_map={0x0050: 10, 0x0051: 0, 0x0052: 12},  # P present, Q missing(gid=0), R present
)
cm_f4 = renpy_agent._parse_sfnt_cmap_stream(_io.BytesIO(_build_sfnt(f4_sub=f4_hole)), font_index=0, exclude_pua=False)
assert cm_f4 is not None
assert cm_f4.has(0x0041) and cm_f4.has(0x0042) and (not cm_f4.has(0x0043)) and cm_f4.has(0x0044) and cm_f4.has(0x0045)
assert cm_f4.has(0x0050) and (not cm_f4.has(0x0051)) and cm_f4.has(0x0052)

f12_blob = _build_sfnt(f12_sub=_build_cmap_f12([
    (0x0020, 0x0022, 0),      # 0x0020 maps to gid 0 (missing!), 0x0021..0x0022 present
    (0xE000, 0xE005, 50),     # BMP PUA
    (0xF0000, 0xF0003, 60),   # Supp PUA-A
    (0x20BB7, 0x20BB7, 70),   # 𠮷 (Ext B)
]))
cm_f12_keep = renpy_agent._parse_sfnt_cmap_stream(_io.BytesIO(f12_blob), font_index=0, exclude_pua=False)
assert cm_f12_keep is not None
assert (not cm_f12_keep.has(0x0020)) and cm_f12_keep.has(0x0021) and cm_f12_keep.has(0x0022)
assert cm_f12_keep.has(0xE000) and cm_f12_keep.has(0xF0000) and cm_f12_keep.has(0x20BB7)
cm_f12_nopua = renpy_agent._parse_sfnt_cmap_stream(_io.BytesIO(f12_blob), font_index=0, exclude_pua=True)
assert (not cm_f12_nopua.has(0xE000)) and (not cm_f12_nopua.has(0xF0000)) and cm_f12_nopua.has(0x20BB7)

# TTC with 2 faces: face 0 has 'X', face 1 has 'Y'
ttc_bytes = _build_ttc([
    _build_sfnt(f4_sub=_build_cmap_f4([(0x0058, 0x0058, 1)])),
    _build_sfnt(f4_sub=_build_cmap_f4([(0x0059, 0x0059, 1)])),
])
cm_t0 = renpy_agent._parse_sfnt_cmap_stream(_io.BytesIO(ttc_bytes), font_index=0)
cm_t1 = renpy_agent._parse_sfnt_cmap_stream(_io.BytesIO(ttc_bytes), font_index=1)
assert cm_t0.has(0x0058) and not cm_t0.has(0x0059)
assert cm_t1.has(0x0059) and not cm_t1.has(0x0058)
assert renpy_agent._parse_sfnt_cmap_stream(_io.BytesIO(ttc_bytes), font_index=2) is None
assert renpy_agent._parse_sfnt_cmap_stream(_io.BytesIO(b"not a font"), font_index=0) is None

# Real Windows msyh.ttc check if present
if _os.path.isfile("C:/Windows/Fonts/msyh.ttc"):
    cm_msyh = renpy_agent._parse_sfnt_cmap_path("C:/Windows/Fonts/msyh.ttc", font_index=0, exclude_pua=True)
    assert cm_msyh is not None
    assert renpy_agent._font_is_sc_capable(cm_msyh) is True
    for icon_ch in u"\u27f2\u25ba\u25f0\u2798\u279a\u21f2\u25b8\u2665\u266a\u2713\U00020bb7\u3299\u3297":
        assert not cm_msyh.has(ord(icon_ch)), "Unexpected glyph in msyh.ttc: %r" % (icon_ch,)
    assert cm_msyh.has(0x2026)  # …
    assert cm_msyh.has(0xE000) is False

# 12b) Cluster iterator: Py2.7 UCS-2 surrogate pairs, combining marks, VS, and ZWJ sequences
sur_clusters = list(renpy_agent._iter_clusters(u"A\ud842\udfb7B"))
assert len(sur_clusters) == 3
assert sur_clusters[1][0] == u"\ud842\udfb7" and sur_clusters[1][1] == 0x20BB7
comb_clusters = list(renpy_agent._iter_clusters(u"e\u0301\u4e2d"))
assert len(comb_clusters) == 2 and comb_clusters[0][0] == u"e\u0301" and comb_clusters[1][0] == u"\u4e2d"
vs_clusters = list(renpy_agent._iter_clusters(u"\u2764\ufe0f\u2764\U000e0100x"))
assert len(vs_clusters) == 3 and vs_clusters[0][0] == u"\u2764\ufe0f" and vs_clusters[1][0] == u"\u2764\U000e0100"
zwj_clusters = list(renpy_agent._iter_clusters(u"\U0001f468\u200d\U0001f4bb\u4e2d"))
assert len(zwj_clusters) == 2 and zwj_clusters[0][0] == u"\U0001f468\u200d\U0001f4bb" and zwj_clusters[1][0] == u"\u4e2d"

# 12c) Full TextSegment.subsegment smart font fallback integration tests
# Build synthetic SFNT fonts served via unhooked loader
_synth_cjk_cps = (
    list(range(0x0020, 0x007F))
    + [0x2014, 0x201C, 0x201D, 0x2026, 0x3002, 0xFF0C, 0x4E2D, 0x597D, 0x611F, 0x6211, 0x4E0D, 0x80FD, 0x5C31, 0x505A, 0x7231, 0x4E48, 0x64A4, 0x9500, 0x6D4B, 0x8BD5, 0x6A21, 0x7EC4]
    + list(renpy_agent._SC_PROBE_CPS)
)
_synth_cjk_sfnt = _build_sfnt(
    f4_sub=_build_cmap_f4(_cps_to_f4_ranges([c for c in _synth_cjk_cps if c <= 0xFFFF])),
    f12_sub=_build_cmap_f12([(0xE000, 0xE002, 900)]),  # Include PUA in raw file to test exclusion on cjk_cmap!
)
_koga3_sfnt = _build_sfnt(
    f4_sub=_build_cmap_f4(_cps_to_f4_ranges(
        list(range(0x0020, 0x007F)) + [0x27F2, 0x25BA, 0x25F0, 0x2798, 0x279A, 0x21F2, 0x25B8, 0x2665, 0x266A, 0x2713, 0xE000]
    ))
)
_lato_sfnt = _build_sfnt(
    f4_sub=_build_cmap_f4(_cps_to_f4_ranges(list(range(0x0020, 0x007F))))  # No … (U+2026), no CJK
)
_sc_game_sfnt = _build_sfnt(
    f4_sub=_build_cmap_f4(_cps_to_f4_ranges(
        list(range(0x0020, 0x007F)) + list(renpy_agent._SC_PROBE_CPS) + [0x4E2D, 0x597D, 0x611F, 0x3002, 0xFF0C]
    ))
)
_jp_game_sfnt = _build_sfnt(
    f4_sub=_build_cmap_f4(_cps_to_f4_ranges(list(range(0x0020, 0x007F)) + [0x4E2D, 0x5B66, 0x3042]))  # fails SC probe
)
_fa_sfnt = _build_sfnt(
    f4_sub=_build_cmap_f4(_cps_to_f4_ranges(list(range(0x0020, 0x007F)) + [0xF000, 0xF001]))
)
_emoji_sfnt = _build_sfnt(
    f4_sub=_build_cmap_f4(_cps_to_f4_ranges([0x3299, 0x3297, 0x2764]))
)
_custom_ttc_sfnt = _build_ttc([
    _build_sfnt(f4_sub=_build_cmap_f4(_cps_to_f4_ranges(list(range(0x0020, 0x007F))))),  # index 0: non-SC
    _sc_game_sfnt,  # index 1: native SC!
])

_virtual_fonts = {
    "KoGa3.ttf": _koga3_sfnt,
    "Lato.ttf": _lato_sfnt,
    "NativeSC.ttf": _sc_game_sfnt,
    "JPOnly.ttf": _jp_game_sfnt,
    "FontAwesome.ttf": _fa_sfnt,
    "TwemojiCOLRv0.ttf": _emoji_sfnt,
    "CustomEmoji.ttf": _emoji_sfnt,
    "DualFace.ttc": _custom_ttc_sfnt,
}

class _MockFontGroup(object):
    def __init__(self, entries, default=None):
        self.map = list(entries)
        self.default = default
    def segment(self, s):
        out = []
        for ch in s:
            cp = ord(ch)
            found = None
            for st, en, fn in self.map:
                s0 = 0 if st is None else st
                e0 = 0x10FFFF if en is None else en
                if s0 <= cp <= e0:
                    found = fn
                    break
            if found is None:
                found = self.default
            if found is None:
                raise Exception("Character U+%04x not found in FontGroup" % cp)
            if out and out[-1][0] == found:
                out[-1] = (found, out[-1][1] + ch)
            else:
                out.append((found, ch))
        return out
_MockFontGroup.__name__ = "FontGroup"

class _MockImageFont(object):
    def __init__(self, chars):
        self.widths = dict((c, 10) for c in chars)

class _MockTextSegment(object):
    def __init__(self, font="Lato.ttf", size=24, bold=False, italic=False, axis=None, instance=None, features=None):
        self.font = font
        self.size = size
        self.bold = bold
        self.italic = italic
        self.axis = axis
        self.instance = instance
        self.features = features
    def subsegment(self, s):
        if type(self.font).__name__ == "FontGroup":
            # Mimic Ren'Py FontGroup validation raising on unmapped chars
            self.font.segment(s)
        img_fonts = getattr(renpy_font_mod, "image_fonts", {})
        if (self.font, self.size, self.bold, self.italic) in img_fonts:
            imf = img_fonts[(self.font, self.size, self.bold, self.italic)]
            for ch in s:
                if ch not in imf.widths:
                    raise Exception("Character %r not found in image-based font." % ch)
        return [(self, s)]

# Save global state and install TextSegment + virtual font loader
saved_font_state = {
    "cjk_font_path": renpy_agent._TRANS["cjk_font_path"],
    "cjk_font_token": renpy_agent._TRANS["cjk_font_token"],
    "cjk_cmap": renpy_agent._TRANS["cjk_cmap"],
    "cjk_cmap_path": renpy_agent._TRANS["cjk_cmap_path"],
    "orig_cmap_cache": dict(renpy_agent._TRANS["orig_cmap_cache"]),
    "orig_cmap_order": list(renpy_agent._TRANS["orig_cmap_order"]),
    "orig_loader_load": renpy_agent._TRANS["orig_loader_load"],
    "font_hooked": renpy_agent._TRANS["font_hooked"],
    "subsegment_hooked": renpy_agent._TRANS["subsegment_hooked"],
    "get_font": renpy_font_mod.get_font,
    "text_get_font": renpy_text_mod.get_font,
    "orig_get_font": renpy_agent._TRANS["orig_get_font"],
    "hooked": renpy_agent._TRANS["hooked"],
    "text_cls": renpy_text_mod.Text,
    "fnm": dict(config_mod.font_name_map),
}
saved_store_style = getattr(store_mod, "style", None)
_tmp_cjk_path = _os.path.join(_os.path.dirname(_os.path.abspath(__file__)), "_tmp_okm_synth_cjk.ttf")
with open(_tmp_cjk_path, "wb") as _tf:
    _tf.write(_synth_cjk_sfnt)

def _virt_loader_load(name, directory=None):
    if name in _virtual_fonts:
        return _io.BytesIO(_virtual_fonts[name])
    raise IOError("missing virtual font: " + str(name))

try:
    config_mod.font_name_map.clear()
    renpy_text_mod.TextSegment = _MockTextSegment
    renpy_font_mod.font_replacement_map = {("aliasedsc.ttf", False, False): ("1@DualFace.ttc", False, False)}
    renpy_font_mod.image_fonts = {("ScoreBitmap.png", 24, False, False): _MockImageFont("0123456789:")}
    store_mod.style = types.SimpleNamespace(emoji_font="CustomEmoji.ttf")
    renpy_agent._TRANS["orig_loader_load"] = _virt_loader_load
    renpy_agent._TRANS["orig_cmap_cache"] = {}
    renpy_agent._TRANS["orig_cmap_order"] = []
    renpy_agent._TRANS["cjk_font_path"] = _tmp_cjk_path
    renpy_agent._TRANS["cjk_font_token"] = "__okm_cjk_font__.ttf"
    renpy_agent._TRANS["cjk_cmap_path"] = None
    renpy_agent._TRANS["cjk_cmap"] = None
    renpy_agent._TRANS["subsegment_hooked"] = False

    call_rpc("translation.configure", {"enabled": True})
    assert renpy_agent._ensure_cjk_font(renpy_mod) == "__okm_cjk_font__.ttf"
    assert renpy_agent._TRANS["subsegment_hooked"] is True
    # Safety item 1: fnm[token] = token MUST NOT be added
    assert "__okm_cjk_font__.ttf" not in config_mod.font_name_map
    # Legacy get_font hook must be uninstalled when TextSegment.subsegment is present
    assert renpy_agent._TRANS["font_hooked"] is False
    assert renpy_font_mod.get_font("Lato.ttf", 24) == "Lato.ttf"

    # hooked_text_init & _apply_cjk_font_to_text must NOT clobber font when subsegment is hooked
    renpy_agent._TRANS["hooked"] = False
    class _NoClobberText(object):
        def __init__(self, text, *args, **kwargs):
            self.style = MockStyle()
            self.style.font = kwargs.get("font") or "KoGa3.ttf"
            self.font_kwarg = kwargs.get("font")
            self.text = text
        def set_text(self, text, *args, **kwargs):
            self.text = text
    renpy_text_mod.Text = _NoClobberText
    renpy_agent._install_translation_hooks()
    nc_t = renpy_text_mod.Text("Hello", font="KoGa3.ttf")
    assert nc_t.font_kwarg == "KoGa3.ttf"
    assert nc_t.style.font == "KoGa3.ttf"
    nc_t._okm_orig_font = "KoGa3.ttf"
    nc_t.style.font = "__okm_cjk_font__.ttf"
    renpy_agent._apply_cjk_font_to_text(nc_t, u"中文", renpy_mod)
    assert nc_t.style.font == "KoGa3.ttf"

    cjk_tok = "__okm_cjk_font__.ttf"

    # KoGa3 Mod icons stay in KoGa3.ttf
    for icon_str in (u"\u27f2", u"\u25ba\u25ba", u"\u25ba", u"\u2798\u25f0", u"\u25f0\u279a", u"\u2798Q", u"Q\u279a", u"\u21f2", u"\u25b8"):
        seg_k = _MockTextSegment(font="KoGa3.ttf")
        res_k = list(seg_k.subsegment(icon_str))
        assert len(res_k) == 1 and res_k[0][0].font == "KoGa3.ttf" and res_k[0][1] == icon_str, (icon_str, res_k)

    # PUA glyph in KoGa3 stays in KoGa3 even though _synth_cjk_sfnt raw cmap had E000..E002
    seg_pua = _MockTextSegment(font="KoGa3.ttf")
    res_pua = list(seg_pua.subsegment(u"\ue000 \u64a4\u9500"))
    assert [(ts.font, tx) for ts, tx in res_pua] == [("KoGa3.ttf", u"\ue000 "), (cjk_tok, u"\u64a4\u9500")], res_pua

    # Mixed non-SC CJK segment gets uniform cjk_tok typography
    seg_mix = _MockTextSegment(font="Lato.ttf")
    res_mix = list(seg_mix.subsegment(u"Maddy\uff0c\u6211\u4e0d\u80fd\u5c31\u505a\u7231\u3002"))
    assert len(res_mix) == 1 and res_mix[0][0].font == cjk_tok
    assert seg_mix.font == "Lato.ttf"  # self.font never mutated!

    # B2: rescue standalone missing non-CJK punctuation via orig_cmap
    seg_b2 = _MockTextSegment(font="Lato.ttf")
    res_b2 = list(seg_b2.subsegment(u"Wait\u2026"))
    assert [(ts.font, tx) for ts, tx in res_b2] == [("Lato.ttf", "Wait"), (cjk_tok, u"\u2026")], res_b2

    # B3: preserve native SC game font passing SC probe (direct + font_replacement_map with index@ttc!)
    seg_sc = _MockTextSegment(font="NativeSC.ttf")
    res_sc = list(seg_sc.subsegment(u"\u597d\u611f\uff0c\u4e2d\u6587\u3002"))
    assert [(ts.font, tx) for ts, tx in res_sc] == [("NativeSC.ttf", u"\u597d\u611f\uff0c\u4e2d\u6587\u3002")]
    seg_sc_alias = _MockTextSegment(font="AliasedSC.ttf")
    res_sc_alias = list(seg_sc_alias.subsegment(u"\u597d\u611f\uff0c\u4e2d\u6587\u3002"))
    assert [(ts.font, tx) for ts, tx in res_sc_alias] == [("AliasedSC.ttf", u"\u597d\u611f\uff0c\u4e2d\u6587\u3002")]
    # JP-only font fails SC probe and falls back for CJK
    seg_jp = _MockTextSegment(font="JPOnly.ttf")
    res_jp = list(seg_jp.subsegment(u"\u597d\u611f"))
    assert [(ts.font, tx) for ts, tx in res_jp] == [(cjk_tok, u"\u597d\u611f")]

    # Safety item 2: closed FontGroup (no default) must NOT raise; open FontGroup routes smartly
    closed_fg = _MockFontGroup([(0x2700, 0x27FF, "KoGa3.ttf")], default=None)
    seg_cfg = _MockTextSegment(font=closed_fg)
    res_cfg = list(seg_cfg.subsegment(u"\u27f2 \u64a4\u9500"))
    assert res_cfg[0][0].font is closed_fg and res_cfg[0][1] == u"\u27f2"
    assert res_cfg[1][0].font == cjk_tok and res_cfg[1][1] == u" \u64a4\u9500"
    open_fg = _MockFontGroup([(0x2700, 0x27FF, "KoGa3.ttf")], default="Lato.ttf")
    seg_ofg = _MockTextSegment(font=open_fg)
    res_ofg = list(seg_ofg.subsegment(u"\u27f2 \u64a4\u9500"))
    assert res_ofg[0][0].font is open_fg and res_ofg[0][1] == u"\u27f2 "
    assert res_ofg[1][0].font == cjk_tok and res_ofg[1][1] == u"\u64a4\u9500"

    # Safety item 3: registered ImageFont must NOT raise on CJK or unmapped space
    seg_img = _MockTextSegment(font="ScoreBitmap.png", size=24)
    res_img = list(seg_img.subsegment(u"12 \u597d\u611f"))
    assert res_img[0][0].font == "ScoreBitmap.png" and res_img[0][1] == "12"
    assert res_img[1][0].font == cjk_tok and res_img[1][1] == u" \u597d\u611f"

    # Safety item 4: Variable font attrs cleared on cjk_tok clone, self unchanged
    seg_vf = _MockTextSegment(font="Lato.ttf", axis={"wght": 700}, instance="Bold", features={"liga": 1})
    res_vf = list(seg_vf.subsegment(u"\u597d\u611f"))
    assert len(res_vf) == 1 and res_vf[0][0] is not seg_vf
    assert res_vf[0][0].font == cjk_tok
    assert res_vf[0][0].axis is None and res_vf[0][0].instance is None and res_vf[0][0].features is None
    assert seg_vf.font == "Lato.ttf" and seg_vf.axis == {"wght": 700} and seg_vf.instance == "Bold" and seg_vf.features == {"liga": 1}

    # Safety item 5: Py2.7 surrogate pair + combining mark missing from cjk_cmap kept intact in orig_font
    seg_sur = _MockTextSegment(font="Lato.ttf")
    res_sur = list(seg_sur.subsegment(u"\u597d\ud842\udfb7"))
    assert [(ts.font, tx) for ts, tx in res_sur] == [(cjk_tok, u"\u597d"), ("Lato.ttf", u"\ud842\udfb7")], res_sur

    # Safety item 6: icon font ("A 好感") & emoji fonts (TwemojiCOLRv0.ttf, style.emoji_font, real seguiemj.ttf)
    seg_fa = _MockTextSegment(font="FontAwesome.ttf")
    res_fa = list(seg_fa.subsegment(u"A \u597d\u611f"))
    assert [(ts.font, tx) for ts, tx in res_fa] == [("FontAwesome.ttf", "A "), (cjk_tok, u"\u597d\u611f")], res_fa
    for ef_name in ("TwemojiCOLRv0.ttf", "CustomEmoji.ttf"):
        seg_em = _MockTextSegment(font=ef_name)
        res_em = list(seg_em.subsegment(u"\u3299\u3297 \u6d4b\u8bd5"))
        assert [(ts.font, tx) for ts, tx in res_em] == [(ef_name, u"\u3299\u3297 "), (cjk_tok, u"\u6d4b\u8bd5")], (ef_name, res_em)
    if _os.path.isfile("C:/Windows/Fonts/seguiemj.ttf"):
        seg_se = _MockTextSegment(font="seguiemj.ttf")
        res_se = list(seg_se.subsegment(u"\u3299 \u6d4b\u8bd5"))
        assert res_se[0][0].font == "seguiemj.ttf" and res_se[0][1] == u"\u3299 "
        assert res_se[1][0].font == cjk_tok and res_se[1][1] == u"\u6d4b\u8bd5"

    # When translation is disabled, subsegment passes straight through
    call_rpc("translation.configure", {"enabled": False})
    assert list(_MockTextSegment(font="Lato.ttf").subsegment(u"\u597d\u611f"))[0][0].font == "Lato.ttf"
    call_rpc("translation.configure", {"enabled": True})

    # Safety item 7: force_restart=True invalidates/redraws ALL combined_texts & live_inputs, calls layout_cache_clear, free_memory, force_redraw, restart_interaction (never kill_cache)
    _inval_log = []
    _redraw_log = []
    _kill_layout_log = []
    _cache_log = []
    class _SpyWidget(object):
        def __init__(self, txt):
            self.text = txt
        def kill_layout(self):
            _kill_layout_log.append(self)
    _unchanged_t = _SpyWidget("Unchanged")
    _spy_inp = _SpyWidget("Typed")
    _spy_inp.editable = True
    _orig_collect = renpy_agent._collect_live_tree_state
    _orig_inv = getattr(renpy_render_mod, "invalidate", None)
    _orig_red = getattr(renpy_render_mod, "redraw", None)
    _orig_fm = getattr(renpy_render_mod, "free_memory", None)
    _orig_lcc = getattr(renpy_text_mod, "layout_cache_clear", None)
    _orig_iface = getattr(getattr(renpy_mod, "game", None), "interface", None)
    class _SpyIface(object):
        force_redraw = False
    _spy_iface = _SpyIface()
    try:
        renpy_agent._collect_live_tree_state = lambda _r: ([], [_unchanged_t], [_spy_inp], {}, set())
        renpy_render_mod.invalidate = lambda d: _inval_log.append(d)
        renpy_render_mod.redraw = lambda d, delay: _redraw_log.append((d, delay))
        renpy_render_mod.free_memory = lambda: _cache_log.append("free_memory")
        renpy_text_mod.layout_cache_clear = lambda: _cache_log.append("layout_cache_clear")
        renpy_mod.game.interface = _spy_iface
        assert not hasattr(renpy_render_mod, "kill_cache")
        prev_rs = renpy_mod.restart_count
        _spy_inp.editable = False
        renpy_agent._do_live_refresh(renpy_mod, force_restart=True, allow_capture=False)
        assert _unchanged_t in _inval_log and _spy_inp in _inval_log
        assert any(d is _unchanged_t for d, _ in _redraw_log) and any(d is _spy_inp for d, _ in _redraw_log)
        assert _unchanged_t in _kill_layout_log and _spy_inp in _kill_layout_log
        assert "layout_cache_clear" in _cache_log and "free_memory" in _cache_log
        assert _spy_iface.force_redraw is True
        assert renpy_mod.restart_count > prev_rs
        # Periodic tick (force_restart=False) must NOT call free_memory
        _cache_log[:] = []
        renpy_agent._do_live_refresh(renpy_mod, force_restart=False, allow_capture=False)
        assert "free_memory" not in _cache_log
    finally:
        renpy_agent._collect_live_tree_state = _orig_collect
        if _orig_inv is None:
            if hasattr(renpy_render_mod, "invalidate"):
                delattr(renpy_render_mod, "invalidate")
        else:
            renpy_render_mod.invalidate = _orig_inv
        renpy_render_mod.redraw = _orig_red
        if _orig_fm is None:
            if hasattr(renpy_render_mod, "free_memory"):
                delattr(renpy_render_mod, "free_memory")
        else:
            renpy_render_mod.free_memory = _orig_fm
        if _orig_lcc is None:
            if hasattr(renpy_text_mod, "layout_cache_clear"):
                delattr(renpy_text_mod, "layout_cache_clear")
        else:
            renpy_text_mod.layout_cache_clear = _orig_lcc
        if _orig_iface is None:
            if hasattr(renpy_mod.game, "interface"):
                delattr(renpy_mod.game, "interface")
        else:
            renpy_mod.game.interface = _orig_iface

    # 12d) Regressions matching real Ren'Py 7/8 internals:
    # Real FontGroup uses dict `map` with `None` as default (no `.default` attr) and optional `char_map`
    class _RealRenpyFontGroup(object):
        def __init__(self, mapping, char_map=None):
            self.map = dict(mapping)
            self.char_map = dict(char_map) if char_map else {}
        def segment(self, s):
            out = []
            for ch in s:
                cp = self.char_map.get(ord(ch), ord(ch))
                found = self.map.get(cp)
                if found is None:
                    found = self.map.get(None)
                if found is None:
                    raise Exception("Character U+%04x not found in FontGroup" % cp)
                if out and out[-1][0] == found:
                    out[-1] = (found, out[-1][1] + ch)
                else:
                    out.append((found, ch))
            return out
    _RealRenpyFontGroup.__name__ = "FontGroup"

    # Open real FontGroup (None -> Lato.ttf): ASCII/icon stay in FontGroup, CJK falls back
    real_open_fg = _RealRenpyFontGroup({0x27F2: "KoGa3.ttf", None: "Lato.ttf"})
    res_rofg = list(_MockTextSegment(font=real_open_fg).subsegment(u"\u27f2 A \u64a4\u9500"))
    assert res_rofg[0][0].font is real_open_fg and res_rofg[0][1] == u"\u27f2 "
    assert res_rofg[1][0].font == cjk_tok and res_rofg[1][1] == u"A \u64a4\u9500", res_rofg
    # Closed real FontGroup (no None key) must NOT crash
    real_closed_fg = _RealRenpyFontGroup({0x27F2: "KoGa3.ttf"})
    res_rcfg = list(_MockTextSegment(font=real_closed_fg).subsegment(u"\u27f2 \u64a4\u9500"))
    assert res_rcfg[0][0].font is real_closed_fg and res_rcfg[0][1] == u"\u27f2"
    assert res_rcfg[1][0].font == cjk_tok and res_rcfg[1][1] == u" \u64a4\u9500", res_rcfg
    # Real FontGroup with char_map remapping and nested FontGroup
    inner_closed_fg = _RealRenpyFontGroup({0x27F2: "KoGa3.ttf"})
    nested_fg = _RealRenpyFontGroup({0x0041: inner_closed_fg, None: "Lato.ttf"}, char_map={0x0041: 0x27F2})
    res_nfg = list(_MockTextSegment(font=nested_fg).subsegment(u"A \u64a4\u9500"))
    assert res_nfg[0][0].font is nested_fg and res_nfg[0][1] == u"A "
    assert res_nfg[1][0].font == cjk_tok and res_nfg[1][1] == u"\u64a4\u9500", res_nfg
    # Pure ASCII on real open FontGroup with None -> Lato.ttf MUST stay in FontGroup (previously broken!)
    res_rofg_ascii = list(_MockTextSegment(font=real_open_fg).subsegment(u"\u27f2 OK"))
    assert len(res_rofg_ascii) == 1 and res_rofg_ascii[0][0].font is real_open_fg, res_rofg_ascii

    # Accessibility preferences.font_transform returning a closed FontGroup from a plain string font
    saved_prefs = getattr(renpy_mod.game, "preferences", None)
    saved_ft = getattr(config_mod, "font_transforms", None)
    try:
        renpy_mod.game.preferences = types.SimpleNamespace(font_transform="mock_closed")
        config_mod.font_transforms = {"mock_closed": lambda _f: real_closed_fg}
        seg_ft = _MockTextSegment(font="Lato.ttf")
        res_ft = list(seg_ft.subsegment(u"\u27f2 \u64a4\u9500"))
        assert res_ft[0][0].font == "Lato.ttf" and res_ft[0][1] == u"\u27f2"
        assert res_ft[1][0].font == cjk_tok and res_ft[1][1] == u" \u64a4\u9500", res_ft
    finally:
        if saved_prefs is None:
            if hasattr(renpy_mod.game, "preferences"):
                delattr(renpy_mod.game, "preferences")
        else:
            renpy_mod.game.preferences = saved_prefs
        if saved_ft is None:
            if hasattr(config_mod, "font_transforms"):
                delattr(config_mod, "font_transforms")
        else:
            config_mod.font_transforms = saved_ft

    # config.font_name_map pointing to a FontGroup & cycle protection (a -> b -> a)
    config_mod.font_name_map["fg_alias"] = real_open_fg
    config_mod.font_name_map["cyc_a"] = "cyc_b"
    config_mod.font_name_map["cyc_b"] = "cyc_a"
    assert renpy_agent._resolve_effective_font("fg_alias", renpy_mod) is real_open_fg
    assert renpy_agent._resolve_font_spec("cyc_a", None, renpy_mod) in ((0, "cyc_a"), (0, "cyc_b"))
    config_mod.font_name_map.pop("fg_alias", None)
    config_mod.font_name_map.pop("cyc_a", None)
    config_mod.font_name_map.pop("cyc_b", None)

    # Real Ren'Py config.font_replacement_map (not just renpy.text.font.font_replacement_map)
    saved_cfg_frm = getattr(config_mod, "font_replacement_map", None)
    try:
        config_mod.font_replacement_map = {("CfgAliasedSC.ttf", True, False): ("1@DualFace.ttc", False, False)}
        seg_cfg_sc = _MockTextSegment(font="CfgAliasedSC.ttf", bold=True)
        res_cfg_sc = list(seg_cfg_sc.subsegment(u"\u597d\u611f\uff0c\u4e2d\u6587\u3002"))
        assert [(ts.font, tx) for ts, tx in res_cfg_sc] == [("CfgAliasedSC.ttf", u"\u597d\u611f\uff0c\u4e2d\u6587\u3002")], res_cfg_sc
    finally:
        if saved_cfg_frm is None:
            if hasattr(config_mod, "font_replacement_map"):
                delattr(config_mod, "font_replacement_map")
        else:
            config_mod.font_replacement_map = saved_cfg_frm

    # Real Ren'Py ImageFont uses singular `width` (not `widths`) and must redirect unmapped non-CJK chars too (e.g. ' ' or '♥')
    class _RealRenpyImageFont(object):
        def __init__(self, chars):
            self.width = dict((c, 10) for c in chars)
            self.offsets = dict((c, (0, 0)) for c in chars)
    renpy_font_mod.image_fonts[("RealBitmap.png", 24, False, False)] = _RealRenpyImageFont("0123456789:")
    def _real_imf_sub(self, s):
        if type(self.font).__name__ == "FontGroup":
            self.font.segment(s)
        imf = getattr(renpy_font_mod, "image_fonts", {}).get((self.font, self.size, self.bold, self.italic))
        if imf is not None:
            tbl = getattr(imf, "width", None) or getattr(imf, "widths", {})
            for ch in s:
                if ch not in tbl:
                    raise Exception("Character %r not found in image-based font." % ch)
        return [(self, s)]
    seg_rimf = _MockTextSegment(font="RealBitmap.png", size=24)
    res_rimf = renpy_agent._smart_subsegment(seg_rimf, u"12 \u2665 \u597d", _real_imf_sub, renpy_mod)
    assert res_rimf[0][0].font == "RealBitmap.png" and res_rimf[0][1] == "12"
    assert res_rimf[1][0].font == cjk_tok and res_rimf[1][1] == u" \u2665 \u597d", res_rimf

    # Non-seekable stream that defines .seek() (like Python 3 ZipExtFile)
    class _NonSeekableStream(object):
        def __init__(self, data):
            self._data = data
        def seekable(self):
            return False
        def seek(self, *_args):
            raise IOError("not seekable")
        def read(self, n=-1):
            return self._data
    cm_ns = renpy_agent._parse_sfnt_cmap_stream(_NonSeekableStream(_lato_sfnt), font_index=0)
    assert cm_ns is not None and cm_ns.has(0x0041)

    # Space + VS16 must NOT be classified as plain whitespace
    sp_vs_clusters = list(renpy_agent._iter_clusters(u" \ufe0fA"))
    assert len(sp_vs_clusters) == 2 and sp_vs_clusters[0][3] is False

    # orig_cmap_cache 64-entry FIFO eviction
    renpy_agent._TRANS["orig_cmap_cache"].clear()
    renpy_agent._TRANS["orig_cmap_order"][:] = []
    for _ci in range(70):
        _fn_ev = "MissingFont_%02d.ttf" % _ci
        renpy_agent._get_orig_font_cmap(_fn_ev, None, renpy_mod)
    assert len(renpy_agent._TRANS["orig_cmap_cache"]) == renpy_agent._ORIG_CMAP_CACHE_MAX
    assert ("MissingFont_00.ttf", 0) not in renpy_agent._TRANS["orig_cmap_cache"]
    assert ("MissingFont_69.ttf", 0) in renpy_agent._TRANS["orig_cmap_cache"]

    # Local fallback Windows SC fonts probe (if installed)
    for _wf in ("Deng.ttf", "simhei.ttf", "simsun.ttc"):
        _wp = "C:/Windows/Fonts/" + _wf
        if _os.path.isfile(_wp):
            _wcm = renpy_agent._parse_sfnt_cmap_path(_wp, font_index=0, exclude_pua=True)
            assert _wcm is not None and renpy_agent._font_is_sc_capable(_wcm) is True, _wf
            assert _wcm.has(0xE000) is False, _wf
finally:
    if _os.path.isfile(_tmp_cjk_path):
        _os.remove(_tmp_cjk_path)
    config_mod.font_name_map.clear()
    config_mod.font_name_map.update(saved_font_state["fnm"])
    if hasattr(renpy_text_mod, "TextSegment"):
        delattr(renpy_text_mod, "TextSegment")
    if hasattr(renpy_font_mod, "font_replacement_map"):
        delattr(renpy_font_mod, "font_replacement_map")
    if hasattr(renpy_font_mod, "image_fonts"):
        delattr(renpy_font_mod, "image_fonts")
    if saved_store_style is None:
        if hasattr(store_mod, "style"):
            delattr(store_mod, "style")
    else:
        store_mod.style = saved_store_style
    renpy_text_mod.Text = saved_font_state["text_cls"]
    renpy_font_mod.get_font = saved_font_state["get_font"]
    renpy_text_mod.get_font = saved_font_state["text_get_font"]
    renpy_agent._TRANS["orig_get_font"] = saved_font_state["orig_get_font"]
    renpy_agent._TRANS["cjk_font_path"] = saved_font_state["cjk_font_path"]
    renpy_agent._TRANS["cjk_font_token"] = saved_font_state["cjk_font_token"]
    renpy_agent._TRANS["cjk_cmap"] = saved_font_state["cjk_cmap"]
    renpy_agent._TRANS["cjk_cmap_path"] = saved_font_state["cjk_cmap_path"]
    renpy_agent._TRANS["orig_cmap_cache"] = saved_font_state["orig_cmap_cache"]
    renpy_agent._TRANS["orig_cmap_order"] = saved_font_state["orig_cmap_order"]
    renpy_agent._TRANS["orig_loader_load"] = saved_font_state["orig_loader_load"]
    renpy_agent._TRANS["font_hooked"] = saved_font_state["font_hooked"]
    renpy_agent._TRANS["subsegment_hooked"] = saved_font_state["subsegment_hooked"]
    renpy_agent._TRANS["hooked"] = saved_font_state["hooked"]

# ---------------------------------------------------------------------------
# 11) Real Ren'Py 8.5.3 contract regressions (HSTutor crash & P0/P1/P2 audit)
# ---------------------------------------------------------------------------
def _test_renpy_853_contracts():
    import os
    import tempfile
    import types as _types

    # 11a) P0: StyleManager.__getattr__ raises Exception; must inspect renpy.style.styles
    class StyleManager(object):
        def __init__(self):
            self.accessed = []
        def __getattr__(self, name):
            self.accessed.append(name)
            raise Exception("Style '%s' does not exist." % name)

    class _StyleObj(object):
        def __init__(self, props):
            self.properties = props

    sm = StyleManager()
    fake_style_mod = _types.ModuleType("renpy.style")
    fake_style_mod.styles = {
        "default": _StyleObj([{"font": "Lato.ttf", "emoji_font": "TwemojiReal.ttf"}, {"hover_emoji_font": None}]),
        "alt": _StyleObj([{"insensitive_emoji_font": "AltEmoji.ttf"}]),
    }
    fake_r_style = _types.SimpleNamespace(store=_types.SimpleNamespace(style=sm), style=fake_style_mod)
    assert renpy_agent._get_style_emoji_font(fake_r_style) == "TwemojiReal.ttf"
    assert renpy_agent._is_emoji_font_name("TwemojiReal.ttf", fake_r_style) is True
    assert renpy_agent._is_emoji_font_name("AltEmoji.ttf", fake_r_style) is True
    assert renpy_agent._is_emoji_font_name("Lato.ttf", fake_r_style) is False
    assert sm.accessed == [], sm.accessed

    # 11b) P0: hooked_subsegment is a fail-open generator (catches call-time & iteration-time exceptions)
    class _FailSeg(object):
        def __init__(self, font="Lato.ttf"):
            self.font = font
        def subsegment(self, s):
            yield (self, s)
    fake_text_mod_gen = _types.ModuleType("renpy.text.text")
    fake_text_mod_gen.TextSegment = _FailSeg
    fake_r_gen = _types.SimpleNamespace(text=_types.SimpleNamespace(text=fake_text_mod_gen, font=_types.ModuleType("renpy.text.font")))
    saved_sub_hooked = renpy_agent._TRANS["subsegment_hooked"]
    saved_smart_sub = renpy_agent._smart_subsegment
    try:
        renpy_agent._TRANS["subsegment_hooked"] = False
        assert renpy_agent._install_text_segment_hook(fake_r_gen) is True
        fs = _FailSeg("Lato.ttf")
        # Returns generator object
        gen_obj = fs.subsegment("hello")
        assert isinstance(gen_obj, _types.GeneratorType)
        assert list(gen_obj) == [(fs, "hello")]
        # Call-time exception in _smart_subsegment falls back to orig_subsegment
        def _boom_call(*_a, **_kw):
            raise Exception("Style 'emoji_font' does not exist.")
        renpy_agent._smart_subsegment = _boom_call
        assert list(fs.subsegment("fallback1")) == [(fs, "fallback1")]
        # Iteration-time exception in generator returned by _smart_subsegment falls back cleanly
        def _boom_iter(seg, s, *_a, **_kw):
            yield (seg, "partial")
            raise Exception("mid-iteration crash")
        renpy_agent._smart_subsegment = _boom_iter
        assert list(fs.subsegment("fallback2")) == [(fs, "fallback2")]
    finally:
        renpy_agent._smart_subsegment = saved_smart_sub
        renpy_agent._TRANS["subsegment_hooked"] = saved_sub_hooked

    # 11c) P1: _safe_hasattr / _safe_getattr & _store_delete on StyleManager, _Config, Persistent
    class _Config(object):
        def __init__(self):
            self.name = "HSTutor"
        def __getattr__(self, name):
            raise Exception("Config '%s' does not exist." % name)

    class Persistent(object):
        def __init__(self):
            self.real_flag = 1
            self.save_calls = 0
        def __getattr__(self, attr):
            if attr.startswith("__") and attr.endswith("__"):
                raise AttributeError(attr)
            return None
        def _hasattr(self, field_name):
            return field_name in self.__dict__
        def save(self):
            self.save_calls += 1

    pers_obj = Persistent()
    cfg_obj = _Config()
    store_obj = _types.SimpleNamespace(style=sm, cfg_ref=cfg_obj, pers_ref=pers_obj, gold=42)
    saved_renpy_mod = sys.modules["renpy"]
    try:
        mock_r_safe = _types.SimpleNamespace(
            store=store_obj,
            config=cfg_obj,
            persistent=pers_obj,
            game=_types.SimpleNamespace(persistent=pers_obj),
        )
        sys.modules["renpy"] = mock_r_safe
        assert renpy_agent._safe_hasattr(sm, "emoji_font") is False
        assert renpy_agent._safe_getattr(sm, "emoji_font", "D") == "D"
        assert renpy_agent._safe_hasattr(cfg_obj, "missing_cfg") is False
        assert renpy_agent._safe_getattr(cfg_obj, "missing_cfg", "D") == "D"
        assert renpy_agent._safe_hasattr(pers_obj, "missing_flag") is False
        assert renpy_agent._safe_hasattr(pers_obj, "real_flag") is True
        assert renpy_agent._safe_hasattr(pers_obj, "__dict__") is True
        pers_items = renpy_agent._children_items(pers_obj)
        assert any(k == "real_flag" and v == 1 for k, v in pers_items), pers_items
        assert renpy_agent._is_expandable(pers_obj) is True
        assert renpy_agent._preview_value(pers_obj) == "{Persistent}", renpy_agent._preview_value(pers_obj)
        pers_ins = renpy_agent._data_inspect({"path": "renpy.game.persistent"})
        assert any(e["key"] == "real_flag" for e in pers_ins["entries"]), pers_ins
        pers_list = renpy_agent._store_list({"scope": "persistent"})
        assert any(e["key"] == "real_flag" for e in pers_list["entries"]), pers_list
        pers_snap = renpy_agent._serialize_tree(pers_obj)
        assert pers_snap.get("real_flag") == 1, pers_snap
        ins = renpy_agent._data_inspect({"path": "renpy.store"})
        assert any(e["key"] == "gold" for e in ins["entries"]), ins
        assert renpy_agent._resolve_scope_path("store", "style.missing") is None
        assert renpy_agent._resolve_path("renpy.store.style.emoji_font") is None
        assert renpy_agent._get_child(sm, "emoji_font") is None
        sm_items = renpy_agent._children_items(sm)
        assert len(sm_items) == 1 and sm_items[0][0] == "accessed", sm_items
        class _SlottedSM(object):
            __slots__ = ()
            def __getattr__(self, name):
                raise Exception("Style '%s' does not exist." % name)
        slotted_sm = _SlottedSM()
        assert renpy_agent._safe_hasattr(slotted_sm, "__dict__") is False
        assert isinstance(renpy_agent._serialize_tree(slotted_sm), str)
        class _RaisingDictSM(object):
            @property
            def __dict__(self):
                raise Exception("Style '__dict__' does not exist.")
            def __getattr__(self, name):
                raise Exception("Style '%s' does not exist." % name)
        rdsm = _RaisingDictSM()
        assert renpy_agent._children_items(rdsm) == []
        assert renpy_agent._is_expandable(rdsm) is False
        assert renpy_agent._safe_hasattr(rdsm, "__dict__") is False
        assert isinstance(renpy_agent._preview_value(rdsm), str)
        # _store_set on Persistent instance whose __getattr__ returns None for missing 'save' must not crash
        class _PersNoSave(object):
            def __getattr__(self, attr):
                if attr.startswith("__") and attr.endswith("__"):
                    raise AttributeError(attr)
                return None
        _PersNoSave.__name__ = "Persistent"
        pns = _PersNoSave()
        mock_r_pns = _types.SimpleNamespace(store=store_obj, config=cfg_obj, persistent=pns, game=_types.SimpleNamespace(persistent=pns))
        sys.modules["renpy"] = mock_r_pns
        assert renpy_agent._store_set({"scope": "persistent", "key": "ok_flag", "value": "1"})["ok"] is True
        sys.modules["renpy"] = mock_r_safe
        # _store_delete on missing Persistent attr must NOT crash and must call persistent.save()
        renpy_agent._store_delete({"scope": "persistent", "key": "missing_flag"})
        assert pers_obj.save_calls == 1
        renpy_agent._store_delete({"scope": "persistent", "key": "real_flag"})
        assert "real_flag" not in pers_obj.__dict__
        assert pers_obj.save_calls == 2
    finally:
        sys.modules["renpy"] = saved_renpy_mod

    # 11d) P1: renpy.exports routing + _adv_control dispatch + toggleSkip + window caption
    exp_log = []
    class _ExportsOnlyRenpy(object):
        pass
    exp_only_exports = _types.ModuleType("renpy.exports")
    exp_only_exports.version_string = "Ren'Py 8.5.3"
    exp_only_exports.version = lambda tuple=False: (8, 5, 3) if tuple else "Ren'Py 8.5.3"
    exp_only_exports.invoke_in_main_thread = lambda fn, *a, **kw: exp_log.append(("invoke", fn.__name__, a, kw))
    exp_only_exports.restart_interaction = lambda: exp_log.append(("restart",))
    exp_only_exports.get_screen = lambda name: exp_log.append(("get_screen", name)) or None
    def _exp_jump(label): exp_log.append(("direct_jump", label))
    def _exp_call(label): exp_log.append(("direct_call", label))
    def _exp_rb(force=False): exp_log.append(("direct_rb", force))
    def _exp_save(slot, name): exp_log.append(("direct_save", slot, name))
    def _exp_load(slot): exp_log.append(("direct_load", slot))
    exp_only_exports.jump = _exp_jump
    exp_only_exports.call = _exp_call
    exp_only_exports.rollback = _exp_rb
    exp_only_exports.save = _exp_save
    exp_only_exports.load = _exp_load

    cap_log = []
    class _CapIface(object):
        def set_window_caption(self, force=False):
            cap_log.append(("cap", exp_only_r.config.window_title, force))
    exp_only_r = _ExportsOnlyRenpy()
    exp_only_r.exports = exp_only_exports
    exp_only_r.config = _types.SimpleNamespace(window_title=None, name="HSTutor", developer=False, console=False, skipping=None, rollback_enabled=True)
    exp_only_r.game = _types.SimpleNamespace(interface=_CapIface(), preferences=_types.SimpleNamespace(afm_enable=False))
    assert renpy_agent._get_renpy_version_str(exp_only_r) == "Ren'Py 8.5.3"
    saved_r2 = sys.modules["renpy"]
    saved_orig_wt = renpy_agent._TRANS["orig_window_title"]
    try:
        sys.modules["renpy"] = exp_only_r
        ri_payload = json.loads(renpy_agent.__okm_renpy_ready_info())
        assert ri_payload["engineVersion"] == "Ren'Py 8.5.3", ri_payload
        assert renpy_agent._status()["version"] == "Ren'Py 8.5.3"
        # jump/call/rollback/quickload MUST go through invoke_in_main_thread (never direct)
        for act, kw in (("jump", {"label": "start"}), ("call", {"label": "sub"}), ("rollback", {}), ("quickload", {})):
            renpy_agent._adv_control(dict(kw, action=act))
        assert [x[0] for x in exp_log] == ["invoke", "invoke", "invoke", "invoke"], exp_log
        assert exp_log[0][1] == "_exp_jump" and exp_log[1][1] == "_exp_call" and exp_log[2][1] == "_exp_rb" and exp_log[3][1] == "_exp_load", exp_log
        # toggleSkip must use "slow"/"fast"/None (never bool)
        renpy_agent._adv_control({"action": "toggleSkip"})
        assert exp_only_r.config.skipping == "slow"
        renpy_agent._adv_control({"action": "toggleSkip", "value": "fast"})
        assert exp_only_r.config.skipping == "fast"
        renpy_agent._adv_control({"action": "toggleSkip", "value": True})
        assert exp_only_r.config.skipping == "slow"
        renpy_agent._adv_control({"action": "toggleSkip", "value": False})
        assert exp_only_r.config.skipping is None
        # Window caption uses cfg.window_title + iface.set_window_caption(force=True)
        renpy_agent._TRANS["orig_window_title"] = "HSTutor"
        renpy_agent._apply_title_on_main_thread(exp_only_r, "HSTutor")
        assert exp_only_r.config.window_title is None  # preserved when untranslated!
        assert cap_log[-1] == ("cap", "HSTutor", True), cap_log
        renpy_agent._apply_title_on_main_thread(exp_only_r, u"\u5bb6\u6559")
        assert exp_only_r.config.window_title == u"\u5bb6\u6559"
        assert cap_log[-1] == ("cap", u"\u5bb6\u6559", True), cap_log
        # Fallback to renpy.pygame.display.set_caption with UTF-8 bytes
        pg_caps = []
        pg_r = _types.SimpleNamespace(
            config=_types.SimpleNamespace(window_title="Old"),
            game=_types.SimpleNamespace(interface=_types.SimpleNamespace()),
            pygame=_types.SimpleNamespace(display=_types.SimpleNamespace(set_caption=lambda b: pg_caps.append(b))),
        )
        renpy_agent._apply_title_on_main_thread(pg_r, u"\u4e2d\u6587\u6807\u9898")
        assert pg_caps == [u"\u4e2d\u6587\u6807\u9898".encode("utf-8")], pg_caps
    finally:
        sys.modules["renpy"] = saved_r2
        renpy_agent._TRANS["orig_window_title"] = saved_orig_wt

    # 11e) P1: Text.locked anti-storm in _do_live_refresh (and set_text returning False)
    restart_hits = []
    class _LockedText(object):
        def __init__(self, txt, locked=False, reject=False):
            self.text = [txt]
            self._okm_orig_text = txt
            self.locked = locked
            self._reject = reject
            self.set_calls = 0
        def set_text(self, val):
            self.set_calls += 1
            if self.locked or self._reject:
                return False
            self.text = [val]
            return True
    lt_locked = _LockedText("Hello", locked=True)
    lt_reject = _LockedText("Hello", locked=False, reject=True)
    lt_revert_reject = _LockedText("Hello", locked=False, reject=True)
    lt_revert_reject._okm_applied_tr = u"\u4f60\u597d"
    fake_scr_disp = _types.SimpleNamespace(scope={}, child=None)
    fake_r_lock = _types.SimpleNamespace(
        exports=_types.SimpleNamespace(
            get_screen=lambda name: _types.SimpleNamespace(scope={}, children=[lt_locked, lt_reject, lt_revert_reject]) if name == "say" else None,
            restart_interaction=lambda: restart_hits.append(1),
        ),
        display=_types.SimpleNamespace(render=_types.SimpleNamespace(redraw=lambda *a: None, invalidate=lambda *a: None)),
        text=_types.SimpleNamespace(text=_types.SimpleNamespace(Text=_LockedText)),
        game=_types.SimpleNamespace(interface=None),
    )
    saved_live = list(renpy_agent._TRANS["live_texts"])
    saved_en = renpy_agent._TRANS["enabled"]
    saved_dict = dict(renpy_agent._TRANS["dict"])
    try:
        renpy_agent._TRANS["live_texts"] = []
        renpy_agent._TRANS["dict"] = {"Hello": u"\u4f60\u597d"}
        renpy_agent._TRANS["enabled"] = True
        renpy_agent._do_live_refresh(fake_r_lock, force_restart=False)
        assert lt_locked.set_calls == 0
        assert lt_reject.set_calls == 1
        assert restart_hits == [], restart_hits
        renpy_agent._TRANS["enabled"] = False
        renpy_agent._do_live_refresh(fake_r_lock, force_restart=False)
        assert lt_revert_reject._okm_applied_tr == u"\u4f60\u597d"
        assert restart_hits == [], restart_hits
    finally:
        renpy_agent._TRANS["live_texts"] = saved_live
        renpy_agent._TRANS["enabled"] = saved_en
        renpy_agent._TRANS["dict"] = saved_dict

    # 11f) P1: Real Text.__init__ -> self.set_text([text]) re-entrancy, SLDisplayable id=None, positional substitute
    class _RealContractText(object):
        def __init__(self, text, slow=None, scope=None, substitute=None, **kwargs):
            if not isinstance(text, list):
                text = [text]
            self.id = None
            self.text = None
            self.substitute = substitute
            self.style = _types.SimpleNamespace(name="default")
            self.set_text(text, scope, substitute)
        def set_text(self, text, scope=None, substitute=False, update=True):
            if not isinstance(text, list):
                text = [text]
            self.text = text
            self.last_sub = substitute
            return True
    sub_resolve_calls = []
    def _spy_orig_ts(s, *a, **kw):
        sub_resolve_calls.append(s)
        return {"RuSrc": "EnSrc"}.get(s, s)
    fake_char_mod_11 = _types.SimpleNamespace(display_say=lambda who, what, *a, **kw: _RealContractText(what))
    fake_tr_mod_11 = _types.SimpleNamespace(translate_string=lambda s, *a, **kw: s)
    fake_exp_mod_11 = _types.SimpleNamespace(
        translate_string=lambda s, *a, **kw: "EXP_TS:" + s,
        display_say=lambda who, what, *a, **kw: _RealContractText(what),
        menu=lambda items, *a, **kw: items,
    )
    fake_nvl_cls_11_called = []
    class _NVLChar11(object):
        def do_display(self, who, what, *a, **kw):
            fake_nvl_cls_11_called.append((who, what))
            return fake_exp_mod_11.display_say(who, what)
    _NVLChar11.__name__ = "NVLCharacter"
    fake_store_11 = _types.SimpleNamespace(NVLCharacter=_NVLChar11)
    fake_text_mod_11 = _types.SimpleNamespace(Text=_RealContractText)
    fake_r_11 = _types.SimpleNamespace(
        translation=fake_tr_mod_11,
        character=fake_char_mod_11,
        exports=fake_exp_mod_11,
        store=fake_store_11,
        text=_types.SimpleNamespace(text=fake_text_mod_11, font=_types.ModuleType("renpy.text.font")),
        config=_types.SimpleNamespace(periodic_callbacks=[], searchpath=[]),
        game=_types.SimpleNamespace(preferences=_types.SimpleNamespace(language="english")),
    )
    orig_exp_menu_ref = fake_exp_mod_11.menu
    saved_r11 = sys.modules["renpy"]
    saved_h11 = renpy_agent._TRANS["hooked"]
    saved_ts11 = renpy_agent._TRANS["orig_translate_string"]
    saved_en11 = renpy_agent._TRANS["enabled"]
    saved_d11 = dict(renpy_agent._TRANS["dict"])
    saved_out11 = set(renpy_agent._TRANS["outputs"])
    try:
        sys.modules["renpy"] = fake_r_11
        renpy_agent._TRANS["hooked"] = False
        renpy_agent._TRANS["orig_translate_string"] = None
        renpy_agent._TRANS["enabled"] = True
        renpy_agent._TRANS["dict"] = {"Hello": u"\u4f60\u597d", "SayLine": u"\u53f0\u8bcd"}
        renpy_agent._register_translated_output(u"\u4f60\u597d", orig="Hello")
        renpy_agent._register_translated_output(u"\u53f0\u8bcd", orig="SayLine")
        renpy_agent._install_translation_hooks()
        # Early-binding hooks patched on exports AND orig modules; exp.menu NOT hooked; store has NO hook funcs
        assert getattr(fake_tr_mod_11.translate_string, "_okm_ts_hooked", False) is True
        assert getattr(fake_exp_mod_11.translate_string, "_okm_ts_hooked", False) is True
        assert getattr(fake_char_mod_11.display_say, "_okm_ds_hooked", False) is True
        assert getattr(fake_exp_mod_11.display_say, "_okm_ds_hooked", False) is True
        assert getattr(_NVLChar11.do_display, "_okm_nvl_hooked", False) is True
        assert fake_exp_mod_11.menu is orig_exp_menu_ref
        for sk, sv in fake_store_11.__dict__.items():
            assert not callable(sv) or sk == "NVLCharacter", (sk, sv)
        # Re-entrancy: Text("Hello") preserves _okm_orig_text="Hello" & _okm_applied_tr=u"你好"
        t_re = _RealContractText("Hello")
        assert t_re.text == [u"\u4f60\u597d"], t_re.text
        assert t_re._okm_orig_text == "Hello", t_re._okm_orig_text
        assert t_re._okm_applied_tr == u"\u4f60\u597d", t_re._okm_applied_tr
        # SLDisplayable id=None during Text.__init__ inside display_say -> detected as is_what_widget
        t_what = fake_exp_mod_11.display_say("Hero", "SayLine")
        assert t_what.text == [u"\u53f0\u8bcd"], t_what.text
        assert t_what._okm_is_what is True
        assert not hasattr(t_what, "_okm_orig_text")
        # NVLCharacter.do_display hooked on class
        t_nvl = _NVLChar11().do_display("Hero", "SayLine")
        assert fake_nvl_cls_11_called[-1][1] == u"\u53f0\u8bcd", fake_nvl_cls_11_called
        assert t_nvl._okm_is_what is True
        # Text.set_text defaults substitute=False and accepts it positionally (args[1])
        renpy_agent._TRANS["orig_translate_string"] = _spy_orig_ts
        sub_resolve_calls[:] = []
        t_re.set_text("RuSrc")
        assert sub_resolve_calls == [], sub_resolve_calls
        t_re.set_text("RuSrc", None, False)
        assert sub_resolve_calls == [], sub_resolve_calls
        t_re.set_text("RuSrc", None, True)
        assert "RuSrc" in sub_resolve_calls, sub_resolve_calls
    finally:
        sys.modules["renpy"] = saved_r11
        renpy_agent._TRANS["hooked"] = saved_h11
        renpy_agent._TRANS["orig_translate_string"] = saved_ts11
        renpy_agent._TRANS["enabled"] = saved_en11
        renpy_agent._TRANS["dict"] = saved_d11
        renpy_agent._TRANS["outputs"] = saved_out11

    # 11g) P2: predicting skips caching None; _resolve_effective_font sets tf=cur; char_map remaps cjk; ImageFont ZW & empty; basedir join
    saved_pred_mod = sys.modules.get("renpy.display.predict")
    saved_cache11 = dict(renpy_agent._TRANS["orig_cmap_cache"])
    saved_order11 = list(renpy_agent._TRANS["orig_cmap_order"])
    try:
        pred_mod = _types.SimpleNamespace(predicting=True)
        sys.modules["renpy.display.predict"] = pred_mod
        renpy_agent._TRANS["orig_cmap_cache"].clear()
        renpy_agent._TRANS["orig_cmap_order"][:] = []
        assert renpy_agent._get_orig_font_cmap("PredMissing.ttf", None, renpy_mod) is None
        assert ("PredMissing.ttf", 0) not in renpy_agent._TRANS["orig_cmap_cache"]
        pred_mod.predicting = False
        assert renpy_agent._get_orig_font_cmap("PredMissing.ttf", None, renpy_mod) is None
        assert ("PredMissing.ttf", 0) in renpy_agent._TRANS["orig_cmap_cache"]
    finally:
        if saved_pred_mod is None:
            sys.modules.pop("renpy.display.predict", None)
        else:
            sys.modules["renpy.display.predict"] = saved_pred_mod
        renpy_agent._TRANS["orig_cmap_cache"] = saved_cache11
        renpy_agent._TRANS["orig_cmap_order"] = saved_order11

    ft_seen = []
    fake_r_ft = _types.SimpleNamespace(
        config=_types.SimpleNamespace(
            font_name_map={"alias_font": "real_font.ttf"},
            font_transforms={"cap": lambda f: ft_seen.append(f) or f},
        ),
        game=_types.SimpleNamespace(preferences=_types.SimpleNamespace(font_transform="cap")),
    )
    assert renpy_agent._resolve_effective_font("alias_font", fake_r_ft) == "real_font.ttf"
    assert ft_seen == ["real_font.ttf"], ft_seen

    # char_map remapping emitted on cjk run (including non-BMP > 0xFFFF)
    for non_bmp_cp in (0x1F600, 0x20000):
        nb_txt = renpy_agent._cp_to_text(non_bmp_cp)
        nb_txt.encode("utf-8")
        if sys.maxunicode > 0xFFFF:
            assert len(nb_txt) == 1, repr(nb_txt)
    class _RemapFG(object):
        def __init__(self, cmap_dict):
            self.map = {}
            self.char_map = cmap_dict
            self.default = None
    _RemapFG.__name__ = "FontGroup"
    res_remap = renpy_agent._plan_font_group_subsegments(
        _MockTextSegment(font=_RemapFG({0x0058: 0x597D})), u"X", _RemapFG({0x0058: 0x597D}), lambda seg, s: [(seg, s)], "__okm_cjk_font__.ttf", None, renpy_mod
    )
    assert res_remap[0][0].font == "__okm_cjk_font__.ttf" and res_remap[0][1] == u"\u597d", res_remap
    res_remap_nb = renpy_agent._plan_font_group_subsegments(
        _MockTextSegment(font=_RemapFG({0x0058: 0x20000})), u"X", _RemapFG({0x0058: 0x20000}), lambda seg, s: [(seg, s)], "__okm_cjk_font__.ttf", None, renpy_mod
    )
    assert res_remap_nb[0][0].font == "__okm_cjk_font__.ttf" and res_remap_nb[0][1].encode("utf-8") == renpy_agent._cp_to_text(0x20000).encode("utf-8"), res_remap_nb

    # _resolve_font_spec & _resolve_effective_font tolerate raising _Config
    class _RaisingCfg(object):
        def __getattr__(self, name):
            raise Exception("config.%s is not a known configuration variable." % name)
    fake_r_rcfg = _types.SimpleNamespace(
        config=_RaisingCfg(),
        game=_types.SimpleNamespace(preferences=_types.SimpleNamespace(font_transform="cap")),
    )
    assert renpy_agent._resolve_font_spec("Lato.ttf", None, fake_r_rcfg) == (0, "Lato.ttf")
    assert renpy_agent._resolve_effective_font("Lato.ttf", fake_r_rcfg) == "Lato.ttf"

    # _is_in_console_screen routes current_screen via renpy.exports
    fake_r_cscr = _types.SimpleNamespace(
        display=None,
        exports=_types.SimpleNamespace(current_screen=lambda: _types.SimpleNamespace(screen_name="_console")),
    )
    saved_scr_mod = sys.modules.get("renpy.display.screen")
    try:
        sys.modules.pop("renpy.display.screen", None)
        assert renpy_agent._is_in_console_screen(fake_r_cscr) is True
    finally:
        if saved_scr_mod is not None:
            sys.modules["renpy.display.screen"] = saved_scr_mod

    # ImageFont zero-width chars & empty unloaded dict
    for zw_cp in (0x200B, 0x200C, 0x200D, 0x2060, 0xFEFF):
        assert renpy_agent._image_font_supports_char(_types.SimpleNamespace(width={"A": 8}), unichr(zw_cp) if sys.version_info[0] < 3 else chr(zw_cp), zw_cp) is True
    assert renpy_agent._image_font_supports_char(_types.SimpleNamespace(width={}, offsets={}, chars={}), "A", 0x0041) is None

    # _open_font_unhooked joins relative config.searchpath against config.basedir
    tmp_base = tempfile.mkdtemp(prefix="okm_basedir_")
    try:
        rel_dir = os.path.join(tmp_base, "game", "fonts")
        os.makedirs(rel_dir)
        tmp_font = os.path.join(rel_dir, "RelTest.ttf")
        with open(tmp_font, "wb") as _ff:
            _ff.write(b"OKMF")
        fake_r_sp = _types.SimpleNamespace(
            config=_types.SimpleNamespace(basedir=tmp_base, searchpath=["game"]),
            loader=_types.SimpleNamespace(load=lambda *a, **kw: None, transfn=lambda *a, **kw: None),
        )
        saved_ol = renpy_agent._TRANS.get("orig_loader_load")
        saved_ot = renpy_agent._TRANS.get("orig_loader_transfn")
        try:
            renpy_agent._TRANS["orig_loader_load"] = None
            renpy_agent._TRANS["orig_loader_transfn"] = None
            fh = renpy_agent._open_font_unhooked("RelTest.ttf", fake_r_sp)
            assert fh is not None
            try:
                assert fh.read() == b"OKMF"
            finally:
                fh.close()
        finally:
            renpy_agent._TRANS["orig_loader_load"] = saved_ol
            renpy_agent._TRANS["orig_loader_transfn"] = saved_ot
    finally:
        for root, dirs, files in os.walk(tmp_base, topdown=False):
            for fn_rm in files:
                os.remove(os.path.join(root, fn_rm))
            for dn_rm in dirs:
                os.rmdir(os.path.join(root, dn_rm))
        os.rmdir(tmp_base)

_test_renpy_853_contracts()


def _test_string_translator_and_pure_interp():
    import collections as _collections
    import types as _types

    # Save globals we mutate so tests stay completely isolated.
    saved_trans = dict(renpy_agent._TRANS)
    saved_sys_tr = sys.modules.get("renpy.translation")
    saved_sys_pred = sys.modules.get("renpy.display.predict")
    saved_sys_scr = sys.modules.get("renpy.display.screen")
    saved_sys_text = sys.modules.get("renpy.text.text")
    saved_get_renpy = renpy_agent._get_renpy
    saved_render = getattr(renpy_agent, "_get_renpy", None)
    del saved_render

    try:
        # 1. StringTranslator.translate hook intercepts pre-bound __(), avoids double-fire,
        #    uses defaultdict.get(None) without inserting None, respects predicting/console/
        #    explicit-None/default_stl/None-return guards, and guards AST _resolve_renpy_active_lang.
        stl_calls = []

        class _FakeStringTranslator(object):
            def __init__(self):
                self.translations = {}

            def translate(self, old):
                stl_calls.append(old)
                if old is None:
                    return None
                return self.translations.get(old, old)

        # Notice: do NOT pre-insert None key so we prove defaultdict.get(None) doesn't insert it!
        tr_strings = _collections.defaultdict(_FakeStringTranslator)
        ru_stl = tr_strings["russian"]
        ru_stl.translations["Position: Bent over your desk"] = "RU: Position"
        ru_stl.translations["Hover label"] = "RU: Hover"
        ru_stl.translations["Raw speaker"] = "RU: Speaker"
        ru_stl.translations["Menu option"] = "RU: Menu"
        ru_stl.translations["Untranslated Menu"] = "RU: Untranslated Menu"
        assert None not in tr_strings

        fake_prefs = _types.SimpleNamespace(language="russian")
        fake_translator = _types.SimpleNamespace(strings=tr_strings, language_translates={})
        fake_script = _types.SimpleNamespace(translator=fake_translator, namemap={}, all_stmts=[])
        fake_pred_mod = _types.SimpleNamespace(predicting=False)
        fake_scr_mod = _types.SimpleNamespace(_current_screen=None)
        def _fake_current_screen():
            return fake_scr_mod._current_screen
        fake_scr_mod.current_screen = _fake_current_screen

        redraw_log = []
        fake_render_mod = _types.SimpleNamespace(
            redraw=lambda w, d: redraw_log.append((w, d)),
            invalidate=lambda w: None,
            free_memory=lambda: None,
        )

        class _PureText(object):
            def __init__(self, text, slow=None, scope=None, substitute=None, **kwargs):
                self.substitute = True if substitute is None else substitute
                self.tokenized = kwargs.get("tokenized", False)
                self.locked = kwargs.get("locked", False)
                self.style = _types.SimpleNamespace(name="", font="DejaVuSans.ttf")
                self.text = None
                self.dirty = False
                self.update_calls = 0
                self.kill_calls = 0
                self.set_text_calls = 0
                self._cached_size = None
                self.set_text(text, scope=scope, substitute=self.substitute, update=True)

            def _eval_text(self, text, scope, substitute):
                if substitute and isinstance(text, renpy_agent._TEXT_TYPE) and text.startswith("[") and text.endswith("]"):
                    expr = text[1:-1]
                    if scope and expr in scope:
                        return [scope[expr]]
                    if expr == "tt.value" and scope and "tt" in scope:
                        return [scope["tt"].value]
                    if expr == "message!tq" and scope and "message" in scope:
                        val = scope["message"].replace("{", "{{")
                        return [val]
                if isinstance(text, (list, tuple)):
                    return list(text)
                return [text]

            def set_text(self, text, scope=None, substitute=False, update=True):
                self.set_text_calls += 1
                if self.locked:
                    return False
                new_t = self._eval_text(text, scope, substitute)
                if new_t == self.text:
                    return False
                if not update:
                    return True
                self.text = new_t
                self.dirty = True
                self.update()
                return True

            def kill_layout(self):
                self.kill_calls += 1
                self._cached_size = None

            def update(self):
                self.update_calls += 1
                s = self.text[0] if isinstance(self.text, list) and self.text else renpy_agent._safe_text(self.text)
                self._cached_size = (len(s) * 10 if isinstance(s, renpy_agent._TEXT_TYPE) else 0, 20)

            def get_size(self):
                if self._cached_size is None:
                    self.update()
                return self._cached_size

        def _orig_translate_string(s, language=None, _sentinel=object()):
            lang = fake_prefs.language if language is _sentinel else language
            # Simulate Ren'Py minstore binding directly to original translate_string.
            if lang is None and fake_prefs.language is not None:
                return tr_strings[None].translate(s) if None in tr_strings else s
            return tr_strings[lang].translate(s)

        # Wrap with Ren'Py-like default sentinel so explicit language=None differs from omitted language.
        _DEFAULT_SENTINEL = object()
        def _renpy_translate_string(s, language=_DEFAULT_SENTINEL):
            lang = fake_prefs.language if language is _DEFAULT_SENTINEL else language
            return tr_strings[lang].translate(s)

        prebound_dunder = _renpy_translate_string  # sim: from renpy.translation import translate_string as __

        fake_tr_mod = _types.SimpleNamespace(
            translate_string=_renpy_translate_string,
            StringTranslator=_FakeStringTranslator,
        )
        fake_text_mod = _types.SimpleNamespace(Text=_PureText)
        fake_exports = _types.SimpleNamespace(
            translate_string=_renpy_translate_string,
            current_screen=_fake_current_screen,
        )
        fake_r = _types.SimpleNamespace(
            game=_types.SimpleNamespace(preferences=fake_prefs, script=fake_script, context=lambda: _types.SimpleNamespace(current=None)),
            translation=fake_tr_mod,
            exports=fake_exports,
            display=_types.SimpleNamespace(predict=fake_pred_mod, screen=fake_scr_mod, render=fake_render_mod),
            text=_types.SimpleNamespace(text=fake_text_mod),
            store=_types.SimpleNamespace(),
            config=_types.SimpleNamespace(),
        )
        sys.modules["renpy.translation"] = fake_tr_mod
        sys.modules["renpy.display.predict"] = fake_pred_mod
        sys.modules["renpy.display.screen"] = fake_scr_mod
        sys.modules["renpy.text.text"] = fake_text_mod
        renpy_agent._get_renpy = lambda: fake_r

        # Reset hook state & install hooks
        renpy_agent._TRANS["hooked"] = False
        renpy_agent._TRANS["in_hook"] = False
        renpy_agent._TRANS["orig_translate_string"] = None
        renpy_agent._TRANS["enabled"] = True
        renpy_agent._TRANS["capture"] = True
        renpy_agent._TRANS["captured"] = []
        renpy_agent._TRANS["captured_set"] = set()
        renpy_agent._TRANS["live_texts"] = []
        renpy_agent._TRANS["custom_names_lower"] = set()
        renpy_agent._TRANS["cast_names_lower"] = set()
        renpy_agent._install_translation_hooks()

        # Verify defaultdict.get(None) did NOT insert None key during hook install
        assert None not in tr_strings

        # Load a Chinese-targeting English-source dictionary
        call_rpc("translation.setEntries", {
            "replace": True,
            "silent": True,
            "entries": {
                "RU: Position": u"姿势：趴在桌子上",
                "Position: Bent over your desk": u"姿势：趴在你的书桌上",
                "Position: Kneeling": u"姿势：跪着",
                "RU: Hover": u"悬停标签",
                "RU: Speaker": u"说话人",
                "RU: Menu": u"菜单选项",
                "Open Inventory": u"打开物品栏",
                "Close Menu": u"关闭菜单",
                "{{b}Alert!{{/b}": u"{{b}警告！{{/b}",
            },
        })
        assert renpy_agent._TRANS["dict_targets_zh"] is True
        assert renpy_agent._TRANS["dict_src_is_jp"] is False

        # Pre-bound __() bypasses translate_string monkey-patch, caught by StringTranslator.translate!
        # Must return the translation of orig_stl_tr's output ("RU: Position"), NOT raw old.
        assert prebound_dunder("Position: Bent over your desk") == u"姿势：趴在桌子上"
        assert prebound_dunder("Hover label") == u"悬停标签"
        assert None not in tr_strings

        # translate_string() itself does NOT double-fire StringTranslator.translate translation/capture
        renpy_agent._TRANS["captured"] = []
        renpy_agent._TRANS["captured_set"] = set()
        caps_before = len(renpy_agent._TRANS["captured"])
        assert fake_tr_mod.translate_string("Untranslated TS Once") == "Untranslated TS Once"
        ts_matches = [it for it in renpy_agent._TRANS["captured"] if it["original"] == "Untranslated TS Once"]
        assert len(ts_matches) == 1
        assert len(renpy_agent._TRANS["captured"]) == caps_before + 1

        # Explicit language=None bypasses translation in both translate_string and StringTranslator.translate
        default_stl = tr_strings[None]
        default_stl.translations["Hover label"] = "Hover label"
        assert fake_tr_mod.translate_string("Hover label", language=None) == "Hover label"
        assert fake_tr_mod.translate_string("Hover label", None) == "Hover label"
        assert default_stl.translate("Hover label") == "Hover label"
        # But active language translator still translates!
        assert ru_stl.translate("Hover label") == u"悬停标签"

        # Non-string None return from StringTranslator.translate is safe
        assert ru_stl.translate(None) is None

        # Predicting guard skips StringTranslator.translate
        fake_pred_mod.predicting = True
        try:
            assert prebound_dunder("Hover label") == "RU: Hover"
        finally:
            fake_pred_mod.predicting = False

        # Console screen guard skips StringTranslator.translate
        fake_scr_mod._current_screen = _types.SimpleNamespace(screen_name="_console")
        try:
            assert prebound_dunder("Hover label") == "RU: Hover"
        finally:
            fake_scr_mod._current_screen = None

        # AST _resolve_renpy_active_lang sets in_hook=True so StringTranslator.translate does NOT translate/capture
        renpy_agent._TRANS["captured"] = []
        renpy_agent._TRANS["captured_set"] = set()
        assert renpy_agent._resolve_ast_speaker('"Raw speaker"', fake_r) == "RU: Speaker"
        class _AstSay(object):
            def __init__(self, what, who):
                self.what = what
                self.who = who
                self.identifier = None
                self.next = None
        _AstSay.__name__ = "Say"
        class _AstMenu(object):
            def __init__(self, items):
                self.items = items
                self.next = None
        _AstMenu.__name__ = "Menu"
        fake_say_node = _AstSay("Hover label", '"Raw speaker"')
        assert renpy_agent._resolve_ast_say_what(fake_say_node, fake_script, fake_r) == "RU: Hover"
        fake_menu_node = _AstMenu([("Untranslated Menu", None, None)])
        la_out = []
        renpy_agent._walk_renpy_ast(fake_menu_node, fake_script, fake_r, 5, 0, 0, 1, set(), [], [0], la_out, set(), None)
        assert any(it["original"] == "RU: Untranslated Menu" for it in la_out)
        assert len(renpy_agent._TRANS["captured"]) == 0

        # 2. Pure-interpolation Text: init + get_size
        tt = _types.SimpleNamespace(value="Position: Bent over your desk")
        t_tip = _PureText("[tt.value]", scope={"tt": tt}, substitute=True)
        assert t_tip.text == [u"姿势：趴在你的书桌上"]
        assert t_tip._okm_is_pure_interp is True
        assert t_tip._okm_post_sub_orig == ["Position: Bent over your desk"]
        assert t_tip.get_size() == (len(u"姿势：趴在你的书桌上") * 10, 20)

        # SL2 update=False probe (unchanged): returns False, keeps translated text, zero redraw/update
        upd0 = t_tip.update_calls
        rd0 = len(redraw_log)
        assert t_tip.set_text("[tt.value]", scope={"tt": tt}, substitute=True, update=False) is False
        assert t_tip.text == [u"姿势：趴在你的书桌上"]
        assert t_tip.update_calls == upd0
        assert len(redraw_log) == rd0

        # SL2 update=True (unchanged): returns False, keeps translated text, zero redraw/update
        assert t_tip.set_text("[tt.value]", scope={"tt": tt}, substitute=True, update=True) is False
        assert t_tip.text == [u"姿势：趴在你的书桌上"]
        assert t_tip.update_calls == upd0
        assert len(redraw_log) == rd0

        # SL2 update=False probe (changed): returns True, keeps previous translated text during probe
        tt.value = "Position: Kneeling"
        assert t_tip.set_text("[tt.value]", scope={"tt": tt}, substitute=True, update=False) is True
        assert t_tip.text == [u"姿势：趴在你的书桌上"]
        assert t_tip.update_calls == upd0

        # SL2 update=True (changed): translates new text and updates/redraws
        assert t_tip.set_text("[tt.value]", scope={"tt": tt}, substitute=True, update=True) is True
        assert t_tip.text == [u"姿势：跪着"]
        assert t_tip._okm_post_sub_orig == ["Position: Kneeling"]
        assert t_tip.update_calls > upd0
        assert len(redraw_log) > rd0

        # locked=True skips mutation in hooked_set_text AND preserves pure-interp metadata
        t_tip.locked = True
        tt.value = "Open Inventory"
        assert t_tip.set_text("[tt.value]", scope={"tt": tt}, substitute=True, update=True) is False
        assert t_tip.text == [u"姿势：跪着"]
        assert t_tip._okm_is_pure_interp is True
        assert t_tip._okm_post_sub_orig == ["Position: Kneeling"]
        assert t_tip._okm_post_sub_tr == [u"姿势：跪着"]
        t_tip.locked = False

        # Non-restored update=False probe (previous value untranslated, orig_set_text returns True
        # without mutating self.text) must NOT mutate self.text or capture the stale text.
        renpy_agent._TRANS["captured"] = []
        renpy_agent._TRANS["captured_set"] = set()
        tt_probe = _types.SimpleNamespace(value="Probe Untranslated")
        t_probe = _PureText("[tt.value]", scope={"tt": tt_probe}, substitute=True)
        assert t_probe.text == ["Probe Untranslated"]
        assert t_probe._okm_post_sub_tr is None
        renpy_agent._TRANS["dict"]["Probe Untranslated"] = u"不应该在探针中替换"
        try:
            tt_probe.value = "Position: Kneeling"
            assert t_probe.set_text("[tt.value]", scope={"tt": tt_probe}, substitute=True, update=False) is True
            assert t_probe.text == ["Probe Untranslated"]
            assert t_probe._okm_post_sub_tr is None
        finally:
            renpy_agent._TRANS["dict"].pop("Probe Untranslated", None)

        # update=False when orig_set_text DOES mutate self.text translates & invalidates layout without calling update()
        class _MutatingProbeText(object):
            def __init__(self, text, slow=None, scope=None, substitute=None, **kwargs):
                self.substitute = True if substitute is None else substitute
                self.tokenized = kwargs.get("tokenized", False)
                self.locked = kwargs.get("locked", False)
                self.style = _types.SimpleNamespace(name="", font="DejaVuSans.ttf")
                self.text = None
                self.dirty = False
                self.update_calls = 0
                self.kill_calls = 0
                self.set_text_calls = 0
                self.set_text(text, scope=scope, substitute=self.substitute, update=True)
            def set_text(self, text, scope=None, substitute=False, update=True):
                self.set_text_calls += 1
                if self.locked:
                    return False
                val = scope["tt"].value if (substitute and text == "[tt.value]" and scope and "tt" in scope) else text
                new_t = [val]
                if new_t == self.text:
                    return False
                self.text = new_t
                if update:
                    self.dirty = True
                    self.update()
                return True
            def kill_layout(self):
                self.kill_calls += 1
            def update(self):
                self.update_calls += 1
        saved_hooked_mp = renpy_agent._TRANS["hooked"]
        fake_text_mod.Text = _MutatingProbeText
        renpy_agent._TRANS["hooked"] = False
        renpy_agent._install_translation_hooks()
        tt_mp = _types.SimpleNamespace(value="Open Inventory")
        t_mp = _MutatingProbeText("[tt.value]", scope={"tt": tt_mp}, substitute=True)
        assert t_mp.text == [u"打开物品栏"]
        t_mp.dirty = False
        mp_u0 = t_mp.update_calls
        mp_k0 = t_mp.kill_calls
        tt_mp.value = "Close Menu"
        assert t_mp.set_text("[tt.value]", scope={"tt": tt_mp}, substitute=True, update=False) is True
        assert t_mp.text == [u"关闭菜单"]
        assert t_mp.dirty is True
        assert t_mp.kill_calls > mp_k0
        assert t_mp.update_calls == mp_u0
        fake_text_mod.Text = _PureText
        renpy_agent._TRANS["hooked"] = saved_hooked_mp

        # Transition from translated string to non-string clears _okm_post_sub_* so toggle-OFF won't restore stale text
        tt_none = _types.SimpleNamespace(value="Open Inventory")
        t_none = _PureText("[tt.value]", scope={"tt": tt_none}, substitute=True)
        assert t_none.text == [u"打开物品栏"]
        tt_none.value = None
        assert t_none.set_text("[tt.value]", scope={"tt": tt_none}, substitute=True, update=True) is True
        assert t_none.text == [None]
        assert t_none._okm_post_sub_tr is None
        renpy_agent._TRANS["enabled"] = False
        renpy_agent._do_live_refresh(fake_r, force_restart=False, allow_capture=False)
        assert t_none.text == [None]
        renpy_agent._TRANS["enabled"] = True

        # locked=True kwarg on __init__ does not mark _okm_is_pure_interp
        t_init_locked = _PureText("[tt.value]", scope={"tt": tt}, substitute=True, locked=True)
        assert t_init_locked._okm_is_pure_interp is False

        # Py7 set_text returning None (unchanged and changed)
        class _Py7Text(_PureText):
            def set_text(self, text, scope=None, substitute=False, update=True):
                self.set_text_calls += 1
                if self.locked:
                    return None
                new_t = self._eval_text(text, scope, substitute)
                if new_t == self.text:
                    return None
                if not update:
                    return None
                self.text = new_t
                self.dirty = True
                self.update()
                return None

        _Py7Text.__init__ = _PureText.__init__
        _Py7Text.set_text = fake_text_mod.Text.set_text.__func__ if hasattr(fake_text_mod.Text.set_text, "__func__") else fake_text_mod.Text.set_text
        # Wrap a Py7-style Text using the hooked set_text
        tt7 = _types.SimpleNamespace(value="Open Inventory")
        t_py7 = _PureText("[tt.value]", scope={"tt": tt7}, substitute=True)
        orig_st_method = _PureText.set_text
        def _py7_orig_behavior(self, text, scope=None, substitute=False, update=True):
            ret = orig_st_method(self, text, scope=scope, substitute=substitute, update=update)
            del ret
            return None
        assert t_py7.text == [u"打开物品栏"]
        py7_u0 = t_py7.update_calls
        assert t_py7.set_text("[tt.value]", scope={"tt": tt7}, substitute=True, update=True) is False
        assert t_py7.text == [u"打开物品栏"]
        assert t_py7.update_calls == py7_u0

        # Also directly verify Ren'Py 7 None return path with a fresh class hooked via _install_translation_hooks
        saved_hooked = renpy_agent._TRANS["hooked"]
        class _Py7Base(object):
            def __init__(self, text, slow=None, scope=None, substitute=None, **kwargs):
                self.substitute = True if substitute is None else substitute
                self.tokenized = kwargs.get("tokenized", False)
                self.locked = kwargs.get("locked", False)
                self.style = _types.SimpleNamespace(name="", font="DejaVuSans.ttf")
                self.text = None
                self.dirty = False
                self.update_calls = 0
                self.set_text(text, scope=scope, substitute=self.substitute, update=True)
            def set_text(self, text, scope=None, substitute=False, update=True):
                if self.locked:
                    return None
                val = scope[text[1:-1]] if (substitute and isinstance(text, renpy_agent._TEXT_TYPE) and text.startswith("[") and text.endswith("]") and scope and text[1:-1] in scope) else text
                new_t = [val]
                if new_t == self.text:
                    return None
                if not update:
                    return None
                self.text = new_t
                self.update()
                return None
            def kill_layout(self):
                pass
            def update(self):
                self.update_calls += 1
        fake_text_mod.Text = _Py7Base
        renpy_agent._TRANS["hooked"] = False
        renpy_agent._install_translation_hooks()
        sc7 = {"x": "Open Inventory"}
        w7 = _Py7Base("[x]", scope=sc7, substitute=True)
        assert w7.text == [u"打开物品栏"]
        u7_0 = w7.update_calls
        assert w7.set_text("[x]", scope=sc7, substitute=True, update=True) is None
        assert w7.text == [u"打开物品栏"]
        assert w7.update_calls == u7_0
        sc7["x"] = "Close Menu"
        assert w7.set_text("[x]", scope=sc7, substitute=True, update=True) is None
        assert w7.text == [u"关闭菜单"]
        assert w7.update_calls > u7_0
        fake_text_mod.Text = _PureText
        renpy_agent._TRANS["hooked"] = saved_hooked

        # tokenized=True, substitute=False, is_what_widget skipped
        t_tok = _PureText("[tt.value]", scope={"tt": tt}, substitute=True, tokenized=True)
        assert t_tok._okm_is_pure_interp is False
        assert t_tok.text == ["Open Inventory"]
        t_nosub = _PureText("[tt.value]", scope={"tt": tt}, substitute=False)
        assert t_nosub._okm_is_pure_interp is False
        assert t_nosub.text == ["[tt.value]"]
        t_what = _PureText("[tt.value]", scope={"tt": tt}, substitute=True, id="what")
        assert t_what._okm_is_pure_interp is False
        assert t_what.text == ["Open Inventory"]

        # [message!tq] preserves '{{' (never unescaped!)
        msg_scope = {"message": "{b}Alert!{/b}"}
        t_notify = _PureText("[message!tq]", scope=msg_scope, substitute=True)
        assert t_notify.text == [u"{{b}警告！{{/b}"]
        msg_scope["message"] = "{i}Unseen!{/i}"
        t_notify.set_text("[message!tq]", scope=msg_scope, substitute=True, update=True)
        assert t_notify.text == ["{{i}Unseen!{{/i}"]

        # _do_live_refresh in-place update & toggle-OFF restore WITHOUT calling set_text
        renpy_agent._TRANS["dict"].pop("Dynamic Tip", None)
        tt_live = _types.SimpleNamespace(value="Dynamic Tip")
        t_live = _PureText("[tt.value]", scope={"tt": tt_live}, substitute=True)
        assert t_live.text == ["Dynamic Tip"]
        st_before = t_live.set_text_calls
        call_rpc("translation.setEntries", {
            "entries": {"Dynamic Tip": u"动态提示"},
            "silent": True,
        })
        renpy_agent._do_live_refresh(fake_r, force_restart=False, allow_capture=False)
        assert t_live.text == [u"动态提示"]
        assert t_live.set_text_calls == st_before
        renpy_agent._TRANS["enabled"] = False
        renpy_agent._do_live_refresh(fake_r, force_restart=False, allow_capture=False)
        assert t_live.text == ["Dynamic Tip"]
        assert t_live.set_text_calls == st_before
        renpy_agent._TRANS["enabled"] = True

        # _do_live_refresh rolls back stale translation when entry is removed while enabled=True
        renpy_agent._do_live_refresh(fake_r, force_restart=False, allow_capture=False)
        assert t_live.text == [u"动态提示"]
        renpy_agent._TRANS["dict"].pop("Dynamic Tip", None)
        renpy_agent._do_live_refresh(fake_r, force_restart=False, allow_capture=False)
        assert t_live.text == ["Dynamic Tip"]
        assert t_live._okm_post_sub_tr is None
        assert t_live.set_text_calls == st_before

        # _is_untranslated_lookahead_candidate skips URLs (including tag-wrapped URLs)
        assert renpy_agent._is_untranslated_lookahead_candidate("https://example.com/a") is False
        assert renpy_agent._is_untranslated_lookahead_candidate("{a=https://example.com}https://example.com{/a}") is False
        assert renpy_agent._is_untranslated_lookahead_candidate("Hello lookahead") is True

        # URL filtering & cast_names / custom_names / "Mary & Louise" filtering
        renpy_agent._TRANS["cast_names_lower"].update(["mary", "louise"])
        renpy_agent._TRANS["custom_names_lower"].update(["playername"])
        renpy_agent._TRANS["captured"] = []
        renpy_agent._TRANS["captured_set"] = set()
        for skip_val in (
            "https://example.com/page",
            "http://example.com",
            "file:///C:/foo",
            "mailto:test@example.com",
            "{a=https://example.com}https://example.com{/a}",
            "{a=[archive_url]}[archive_url]{/a}",
            "Mary",
            "Mary & Louise",
            "PlayerName",
        ):
            _PureText("[v]", scope={"v": skip_val}, substitute=True)
        assert len(renpy_agent._TRANS["captured"]) == 0, "unexpected captures: %r" % (renpy_agent._TRANS["captured"],)

        # Concatenated-Chinese _queue_capture suppression
        renpy_agent._TRANS["captured"] = []
        renpy_agent._TRANS["captured_set"] = set()
        renpy_agent._queue_capture(u"好感度\n90", "renpy.string")
        renpy_agent._queue_capture(u"AP: 10\n行动力", "renpy.string")
        renpy_agent._queue_capture(u"体力\n{color=#fff}100{/color}", "renpy.string")
        assert len(renpy_agent._TRANS["captured"]) == 0
        # >= 2 Latin words, kana, Hangul, Cyrillic are NOT suppressed
        renpy_agent._queue_capture(u"姿势 Open Menu", "renpy.string")
        renpy_agent._queue_capture(u"世界 こんにちは", "renpy.string")
        renpy_agent._queue_capture(u"世界 안녕", "renpy.string")
        renpy_agent._queue_capture(u"世界 Привет", "renpy.string")
        caps = [it["original"] for it in renpy_agent._TRANS["captured"]]
        assert len(caps) == 4, "expected 4 non-Chinese captures, got %r" % (caps,)

        # JP-source dictionary does NOT suppress kanji-only capture
        call_rpc("translation.setEntries", {
            "replace": True,
            "silent": True,
            "entries": {
                u"こんにちは": u"你好",
                u"ありがとう": u"谢谢",
                u"さようなら": u"再见",
            },
        })
        assert renpy_agent._TRANS["dict_targets_zh"] is True
        assert renpy_agent._TRANS["dict_src_is_jp"] is True
        renpy_agent._TRANS["captured"] = []
        renpy_agent._TRANS["captured_set"] = set()
        renpy_agent._queue_capture(u"冒険者", "renpy.text")
        assert len(renpy_agent._TRANS["captured"]) == 1
    finally:
        renpy_agent._TRANS.clear()
        renpy_agent._TRANS.update(saved_trans)
        renpy_agent._get_renpy = saved_get_renpy
        if saved_sys_tr is not None:
            sys.modules["renpy.translation"] = saved_sys_tr
        else:
            sys.modules.pop("renpy.translation", None)
        if saved_sys_pred is not None:
            sys.modules["renpy.display.predict"] = saved_sys_pred
        else:
            sys.modules.pop("renpy.display.predict", None)
        if saved_sys_scr is not None:
            sys.modules["renpy.display.screen"] = saved_sys_scr
        else:
            sys.modules.pop("renpy.display.screen", None)
        if saved_sys_text is not None:
            sys.modules["renpy.text.text"] = saved_sys_text
        else:
            sys.modules.pop("renpy.text.text", None)


_test_string_translator_and_pure_interp()

print("renpy_agent.test.py: ALL TESTS PASSED")
