# -*- coding: utf-8 -*-
from __future__ import print_function, unicode_literals

import json
import os
import re
import sys
import time
import weakref

_STARTED_AT = time.time()
_LOCKS = []
_PY2 = sys.version_info[0] < 3
_MAX_SAFE_FRAME_BYTES = 12 * 1024 * 1024
_SNAPSHOT_MAX_STRING = 512
_PLACEHOLDER_RE = re.compile(
    r"^(?:\[\.\.\. \+\d+ (?:items|keys)\]|\[(?:Binary|Buffer|DOM|Object|[A-Za-z0-9_]+Array)\b.*\])$"
)
_TRUNCATED_STR_RE = re.compile(r"\.\.\. \[Truncated \d+ chars\]$")
_TRANS = {
    "enabled": False,
    "capture": False,
    "max_captured": 2000,
    "dict": {},
    "num_tpl": {},
    "outputs": set(),
    "captured": [],
    "captured_set": set(),
    "live_texts": [],
    "orig_window_title": None,
    "cjk_font": None,
    "cjk_font_path": None,
    "cjk_font_token": None,
    "cjk_font_checked": False,
    "loader_hooked": False,
    "font_hooked": False,
    "hits": 0,
    "misses": 0,
    "hooked": False,
    "in_hook": False,
    "in_do_display": 0,
}
_NUM_RE = re.compile(r"\d+")
_PURE_INTERP_RE = re.compile(r"^\s*(?:\[[^\]]+\]\s*)+$")
_OUTER_TAG_RE = re.compile(r"^((?:\{[^}/][^}]*\})+)(.*?)((?:\{/[^}]+\})+)$", re.DOTALL)

try:
    _TEXT_TYPE = unicode  # Python 2
except NameError:
    _TEXT_TYPE = str      # Python 3

try:
    _INT_TYPES = (int, long)  # Python 2
except NameError:
    _INT_TYPES = (int,)       # Python 3

_ENGINE_DEFAULTSTORE_KEYS = set([
    "renpy", "gui", "build", "config", "style", "preferences", "persistent",
    "store", "narrator", "extend", "centered", "vcentered", "menu", "pause",
    "quick_menu", "main_menu", "tooltip", "mouse_visible", "suppress_overlay",
    "adv", "nvl_list", "nvl_variant", "say_attribute_dip", "theme", "ui",
    "im", "anim", "audio", "music", "sound", "voice", "movie", "renpy_version",
    "default_mouse", "predict_say", "say", "input", "call_screen", "show_screen",
    "hide_screen", "define", "default", "python", "eval", "exec", "reload",
])


def _to_wire(s):
    if _PY2 and isinstance(s, _TEXT_TYPE):
        return s.encode("utf-8")
    return s


def _register_num_template(orig, tr):
    if not _NUM_RE.search(orig) or orig.strip().isdigit():
        return
    onums = _NUM_RE.findall(orig)
    tnums = _NUM_RE.findall(tr)
    if not onums or len(onums) != len(tnums):
        return
    okey = _NUM_RE.sub("\x00N\x00", orig)
    tval = _NUM_RE.sub("\x00N\x00", tr)
    _TRANS["num_tpl"][okey] = tval


def _translate_text(raw, ctx="renpy"):
    if not _TRANS["enabled"]:
        return raw
    txt = _safe_text(raw)
    stripped = txt.strip()
    if not stripped or stripped.isdigit() or txt in _TRANS["outputs"] or _PURE_INTERP_RE.match(stripped):
        return raw
    if len(stripped) == 1 and ord(stripped) < 128:
        return raw
    if "{a=edit:" in stripped or ('File "' in stripped and ("Exception:" in stripped or "line " in stripped)):
        return raw
    hit = _TRANS["dict"].get(txt)
    if hit:
        _TRANS["hits"] += 1
        return hit
    if _NUM_RE.search(txt):
        okey = _NUM_RE.sub("\x00N\x00", txt)
        tpl = _TRANS["num_tpl"].get(okey)
        if tpl:
            nums = _NUM_RE.findall(txt)
            it = iter(nums)
            out = _TEXT_TYPE(tpl)
            while "\x00N\x00" in out:
                out = out.replace("\x00N\x00", next(it, ""), 1)
            _TRANS["outputs"].add(out)
            _TRANS["hits"] += 1
            return out
    _TRANS["misses"] += 1
    if _TRANS["capture"] and len(_TRANS["captured"]) < _TRANS["max_captured"] and txt not in _TRANS["captured_set"]:
        _TRANS["captured_set"].add(txt)
        _TRANS["captured"].append({"original": txt, "context": ctx})
    return raw


def _has_cjk(s):
    if not s:
        return False
    txt = _safe_text(s)
    for ch in txt:
        cp = ord(ch)
        if (0x3000 <= cp <= 0x9FFF) or (0xFF00 <= cp <= 0xFFEF):
            return True
    return False


def _has_cjk_any(val):
    if isinstance(val, (list, tuple)):
        for it in val:
            if _has_cjk_any(it):
                return True
        return False
    return _has_cjk(val)


def _has_renpy_interp(val):
    if isinstance(val, (list, tuple)):
        for it in val:
            if _has_renpy_interp(it):
                return True
        return False
    if not isinstance(val, (_TEXT_TYPE, bytes)):
        return False
    txt = _safe_text(val).replace("[[", "")
    l_idx = txt.find("[")
    return l_idx != -1 and txt.find("]", l_idx + 1) != -1


def _is_okm_font_name(name):
    token = _TRANS["cjk_font_token"]
    if not token or not name:
        return False
    norm = _safe_text(name).replace("\\", "/")
    return norm == token or norm.endswith("/" + token)


def _install_font_loader_hooks(r):
    if _TRANS["loader_hooked"] or r is None:
        return
    loader = getattr(r, "loader", None)
    if loader is None:
        return
    _TRANS["loader_hooked"] = True
    if hasattr(loader, "load"):
        orig_load = loader.load
        def hooked_load(name, *args, **kwargs):
            if _is_okm_font_name(name) and _TRANS["cjk_font_path"]:
                return open(_TRANS["cjk_font_path"], "rb")
            return orig_load(name, *args, **kwargs)
        loader.load = hooked_load
    if hasattr(loader, "load_core"):
        orig_load_core = loader.load_core
        def hooked_load_core(name, *args, **kwargs):
            if _is_okm_font_name(name) and _TRANS["cjk_font_path"]:
                return open(_TRANS["cjk_font_path"], "rb")
            return orig_load_core(name, *args, **kwargs)
        loader.load_core = hooked_load_core
    if hasattr(loader, "loadable"):
        orig_loadable = loader.loadable
        def hooked_loadable(name, *args, **kwargs):
            if _is_okm_font_name(name) and _TRANS["cjk_font_path"]:
                return True
            return orig_loadable(name, *args, **kwargs)
        loader.loadable = hooked_loadable
    if hasattr(loader, "transfn"):
        orig_transfn = loader.transfn
        def hooked_transfn(filename, *args, **kwargs):
            if _is_okm_font_name(filename) and _TRANS["cjk_font_path"]:
                return _TRANS["cjk_font_path"]
            return orig_transfn(filename, *args, **kwargs)
        loader.transfn = hooked_transfn


def _is_icon_font_name(fn):
    if not isinstance(fn, (_TEXT_TYPE, bytes)) or not fn:
        return False
    low = _safe_text(fn).lower()
    for pat in ("fontawesome", "icon", "symbol", "emoji", "wingding", "glyph"):
        if pat in low:
            return True
    return False


def _install_font_get_hooks(r):
    if _TRANS["font_hooked"] or r is None:
        return
    text_pkg = getattr(r, "text", None)
    font_mod = (getattr(text_pkg, "font", None) if text_pkg is not None else None) or sys.modules.get("renpy.text.font")
    text_mod = (getattr(text_pkg, "text", None) if text_pkg is not None else None) or sys.modules.get("renpy.text.text")
    if font_mod is None or not hasattr(font_mod, "get_font"):
        return
    _TRANS["font_hooked"] = True
    orig_get_font = font_mod.get_font
    def hooked_get_font(fn, *args, **kwargs):
        if _TRANS["enabled"] and _TRANS["cjk_font_token"]:
            if isinstance(fn, (_TEXT_TYPE, bytes)):
                if not _is_icon_font_name(fn):
                    fn = _TRANS["cjk_font_token"]
            elif type(fn).__name__ == "FontGroup":
                fn = _TRANS["cjk_font_token"]
        return orig_get_font(fn, *args, **kwargs)
    font_mod.get_font = hooked_get_font
    if text_mod is not None and getattr(text_mod, "get_font", None) is orig_get_font:
        text_mod.get_font = hooked_get_font


def _ensure_cjk_font(r):
    if not _TRANS["cjk_font_checked"]:
        _TRANS["cjk_font_checked"] = True
        for name in ("msyh.ttf", "msyh.ttc", "Deng.ttf", "simhei.ttf", "simsun.ttc", "msgothic.ttc"):
            full = "C:/Windows/Fonts/" + name
            if os.path.isfile(full):
                ext = os.path.splitext(name)[1].lower() or ".ttf"
                token = "__okm_cjk_font__" + ext
                _TRANS["cjk_font_path"] = full
                _TRANS["cjk_font_token"] = token
                _TRANS["cjk_font"] = token
                break
    token = _TRANS["cjk_font_token"]
    if token and r is not None:
        _install_font_loader_hooks(r)
        _install_font_get_hooks(r)
        cfg = getattr(r, "config", None)
        if cfg is not None:
            sp = getattr(cfg, "searchpath", None)
            if isinstance(sp, list) and "C:/Windows/Fonts" not in sp:
                sp.append("C:/Windows/Fonts")
            fnm = getattr(cfg, "font_name_map", None)
            if isinstance(fnm, dict) and token not in fnm:
                fnm[token] = token
    return token


def _apply_cjk_font_to_text(text_obj, rendered, r):
    style = getattr(text_obj, "style", None)
    if style is None:
        return
    txt = ""
    if isinstance(rendered, (list, tuple)):
        txt = "".join([_safe_text(x) for x in rendered if x is not None])
    elif rendered is not None:
        txt = _safe_text(rendered)
    if _TRANS["enabled"] and _has_cjk(txt):
        cjk_font = _ensure_cjk_font(r)
        if cjk_font:
            try:
                if not hasattr(text_obj, "_okm_orig_font"):
                    text_obj._okm_orig_font = getattr(style, "font", None)
                style.font = cjk_font
            except Exception:
                pass
    elif hasattr(text_obj, "_okm_orig_font"):
        try:
            style.font = text_obj._okm_orig_font
        except Exception:
            pass


def _track_live_text(text_obj):
    try:
        ref = weakref.ref(text_obj)
    except Exception:
        return
    live = _TRANS["live_texts"]
    for existing in live:
        if existing is ref or existing() is text_obj:
            return
    if len(live) >= 400:
        live[:] = [r for r in live if r() is not None][-300:]
    live.append(ref)


def _translate_renpy_text_arg(text_arg, ctx="renpy.text"):
    if isinstance(text_arg, (list, tuple)):
        changed = False
        out_list = []
        for item in text_arg:
            if isinstance(item, (_TEXT_TYPE, bytes)):
                tr_item = _translate_renpy_text_arg(item, ctx)
                if tr_item != item:
                    changed = True
                out_list.append(tr_item)
            else:
                out_list.append(item)
        if not changed:
            return text_arg
        return tuple(out_list) if isinstance(text_arg, tuple) else out_list
    if not isinstance(text_arg, (_TEXT_TYPE, bytes)):
        return text_arg
    tr = _translate_text(text_arg, ctx)
    if tr != text_arg:
        return tr
    txt = _safe_text(text_arg)
    m = _OUTER_TAG_RE.match(txt)
    if m:
        inner = m.group(2)
        tr_inner = _translate_text(inner, ctx)
        if tr_inner != inner:
            wrapped = m.group(1) + _safe_text(tr_inner) + m.group(3)
            _TRANS["outputs"].add(wrapped)
            return wrapped
    return text_arg


def _refresh_live_renpy_texts():
    r = _get_renpy()
    if r is None:
        return

    def _do_refresh():
        # 1. Update active screen scopes (say / choice screens)
        try:
            game = getattr(r, "game", None)
            ctx_fn = getattr(game, "context", None) if game is not None else None
            ctx_obj = ctx_fn() if callable(ctx_fn) else None
            scene_lists = getattr(ctx_obj, "scene_lists", None) if ctx_obj is not None else None
            disps = []
            if scene_lists is not None and hasattr(scene_lists, "get_all_displayables"):
                disps = scene_lists.get_all_displayables() or []
            for d in disps:
                scr = getattr(d, "screen", d)
                scope = getattr(scr, "scope", None)
                if not isinstance(scope, dict):
                    continue
                orig_scope = getattr(scr, "_okm_orig_scope", None)
                if orig_scope is None:
                    orig_scope = {}
                    try:
                        scr._okm_orig_scope = orig_scope
                    except Exception:
                        pass
                for k in ("what", "who"):
                    if k not in scope or not isinstance(scope[k], (_TEXT_TYPE, bytes)):
                        continue
                    cur_v = scope[k]
                    if k not in orig_scope and cur_v not in _TRANS["outputs"]:
                        orig_scope[k] = cur_v
                    base_v = orig_scope.get(k, cur_v)
                    if _TRANS["enabled"]:
                        tr_v = _translate_renpy_text_arg(base_v, "renpy." + k)
                        if tr_v != cur_v:
                            scope[k] = tr_v
                    elif k in orig_scope and cur_v != base_v:
                        scope[k] = base_v
        except Exception:
            pass

        # 2. Update live Text displayables (skip interpolated templates, only update changed items)
        live = _TRANS["live_texts"]
        alive = []
        render_mod = getattr(getattr(r, "display", None), "render", None)
        redraw_fn = getattr(render_mod, "redraw", None) if render_mod is not None else None
        for ref in live:
            t_obj = ref()
            if t_obj is None:
                continue
            alive.append(ref)
            orig_t = getattr(t_obj, "_okm_orig_text", None)
            if orig_t is None or getattr(t_obj, "_okm_has_interp", False) or _has_renpy_interp(orig_t):
                continue
            if _TRANS["enabled"]:
                desired = _translate_renpy_text_arg(orig_t, "renpy.text")
                if desired == orig_t or getattr(t_obj, "_okm_applied_tr", None) == desired:
                    continue
                t_obj._okm_applied_tr = desired
            else:
                if getattr(t_obj, "_okm_applied_tr", None) is None:
                    continue
                desired = orig_t
                t_obj._okm_applied_tr = None
            if hasattr(t_obj, "set_text"):
                prev_hook = _TRANS["in_hook"]
                _TRANS["in_hook"] = True
                try:
                    t_obj.set_text(desired)
                except Exception:
                    pass
                finally:
                    _TRANS["in_hook"] = prev_hook
            if hasattr(t_obj, "kill_layout") and callable(t_obj.kill_layout):
                try:
                    t_obj.kill_layout()
                except Exception:
                    pass
            if hasattr(t_obj, "update") and callable(t_obj.update):
                try:
                    t_obj.update()
                except Exception:
                    pass
            if callable(redraw_fn):
                try:
                    redraw_fn(t_obj, 0)
                except Exception:
                    pass
        _TRANS["live_texts"] = alive

        # 3. Clear text layout cache & trigger interaction restart so screens re-evaluate immediately
        try:
            t_cls_mod = getattr(getattr(r, "text", None), "text", None)
            lcc = getattr(t_cls_mod, "layout_cache_clear", None) if t_cls_mod is not None else None
            if callable(lcc):
                lcc()
        except Exception:
            pass
        restart_fn = getattr(r, "restart_interaction", None)
        if callable(restart_fn):
            try:
                restart_fn()
            except Exception:
                pass

    try:
        if _TRANS["enabled"]:
            _ensure_cjk_font(r)
        _run_main_thread(_do_refresh)
    except Exception:
        pass


def _sync_window_title():
    r = _get_renpy()
    if r is None:
        return
    cfg = getattr(r, "config", None)
    if cfg is not None:
        raw_wt = _safe_text(getattr(cfg, "window_title", None)).strip()
        if raw_wt and raw_wt not in _TRANS["outputs"] and raw_wt != _TRANS["orig_window_title"]:
            _TRANS["orig_window_title"] = raw_wt
        elif _TRANS["orig_window_title"] is None:
            raw_nm = _safe_text(getattr(cfg, "name", None)).strip()
            if raw_nm:
                _TRANS["orig_window_title"] = raw_nm
    orig = _TRANS["orig_window_title"]
    if not orig:
        return
    desired = _translate_text(orig, "renpy.title") if _TRANS["enabled"] else orig
    if not desired:
        return
    if cfg is not None:
        try:
            if getattr(cfg, "window_title", None) != desired:
                cfg.window_title = desired
        except Exception:
            pass
    try:
        disp = getattr(r, "display", None)
        core = getattr(disp, "core", None) if disp is not None else None
        iface = getattr(core, "interface", None) if core is not None else None
        if iface is not None and hasattr(iface, "set_title"):
            iface.set_title(desired)
    except Exception:
        pass
    try:
        import pygame_sdl2
        if hasattr(pygame_sdl2, "display") and hasattr(pygame_sdl2.display, "set_caption"):
            pygame_sdl2.display.set_caption(desired)
    except Exception:
        pass


def _install_translation_hooks():
    if _TRANS["hooked"]:
        return
    _TRANS["hooked"] = True
    r = _get_renpy()
    if r is None:
        return
    _ensure_cjk_font(r)
    tr_mod = getattr(r, "translation", None) or sys.modules.get("renpy.translation")
    if tr_mod is not None and hasattr(tr_mod, "translate_string"):
        orig_ts = tr_mod.translate_string
        def hooked_translate_string(s, *args, **kwargs):
            res = orig_ts(s, *args, **kwargs)
            if _TRANS["enabled"] and not _TRANS["in_hook"]:
                _TRANS["in_hook"] = True
                try:
                    return _translate_renpy_text_arg(res, "renpy.string")
                finally:
                    _TRANS["in_hook"] = False
            return res
        tr_mod.translate_string = hooked_translate_string
    char_mod = getattr(r, "character", None) or sys.modules.get("renpy.character")
    adv_cls = getattr(char_mod, "ADVCharacter", None) if char_mod is not None else None
    if adv_cls is not None and hasattr(adv_cls, "do_display"):
        orig_disp = adv_cls.do_display
        def hooked_do_display(self, who, what, *args, **kwargs):
            if _TRANS["enabled"] and not _TRANS["in_hook"]:
                _TRANS["in_hook"] = True
                try:
                    if who is not None:
                        who = _translate_renpy_text_arg(who, "renpy.who")
                    if what is not None:
                        what = _translate_renpy_text_arg(what, "renpy.say")
                finally:
                    _TRANS["in_hook"] = False
            _TRANS["in_do_display"] += 1
            try:
                return orig_disp(self, who, what, *args, **kwargs)
            finally:
                _TRANS["in_do_display"] -= 1
        adv_cls.do_display = hooked_do_display
    text_pkg = getattr(r, "text", None)
    text_mod = (getattr(text_pkg, "text", None) if text_pkg is not None else None) or sys.modules.get("renpy.text.text")
    text_cls = getattr(text_mod, "Text", None) if text_mod is not None else None
    if text_cls is not None:
        if hasattr(text_cls, "__init__"):
            orig_t_init = text_cls.__init__
            def hooked_text_init(self, text, *args, **kwargs):
                raw_text = text
                has_interp = False
                if not _TRANS["in_hook"]:
                    has_interp = _has_renpy_interp(raw_text)
                    try:
                        self._okm_has_interp = has_interp
                        if not isinstance(raw_text, _TEXT_TYPE) or raw_text not in _TRANS["outputs"]:
                            self._okm_orig_text = raw_text
                    except Exception:
                        pass
                    if _TRANS["enabled"] and _TRANS["in_do_display"] == 0 and kwargs.get("id") != "what":
                        _TRANS["in_hook"] = True
                        try:
                            text = _translate_renpy_text_arg(text, "renpy.text")
                        finally:
                            _TRANS["in_hook"] = False
                    try:
                        self._okm_applied_tr = text if text != raw_text else None
                    except Exception:
                        pass
                if _TRANS["enabled"]:
                    cjk_tok = _ensure_cjk_font(r)
                    if cjk_tok and not _is_icon_font_name(kwargs.get("font")):
                        kwargs["font"] = cjk_tok
                res = orig_t_init(self, text, *args, **kwargs)
                if not has_interp:
                    _track_live_text(self)
                return res
            text_cls.__init__ = hooked_text_init
        if hasattr(text_cls, "set_text"):
            orig_set_text = text_cls.set_text
            def hooked_set_text(self, text, *args, **kwargs):
                raw_text = text
                has_interp = False
                if not _TRANS["in_hook"]:
                    has_interp = _has_renpy_interp(raw_text)
                    try:
                        self._okm_has_interp = has_interp
                        if not isinstance(text, _TEXT_TYPE) or text not in _TRANS["outputs"]:
                            self._okm_orig_text = text
                    except Exception:
                        pass
                    if _TRANS["enabled"] and _TRANS["in_do_display"] == 0:
                        _TRANS["in_hook"] = True
                        try:
                            text = _translate_renpy_text_arg(text, "renpy.text")
                        finally:
                            _TRANS["in_hook"] = False
                    try:
                        self._okm_applied_tr = text if text != raw_text else None
                    except Exception:
                        pass
                res = orig_set_text(self, text, *args, **kwargs)
                if not has_interp:
                    _track_live_text(self)
                return res
            text_cls.set_text = hooked_set_text
    exp_mod = getattr(r, "exports", None) or sys.modules.get("renpy.exports")
    menu_host = exp_mod if (exp_mod is not None and hasattr(exp_mod, "display_menu")) else (r if hasattr(r, "display_menu") else None)
    if menu_host is not None:
        orig_menu = menu_host.display_menu
        def hooked_display_menu(items, *args, **kwargs):
            if _TRANS["enabled"] and not _TRANS["in_hook"] and isinstance(items, (list, tuple)):
                _TRANS["in_hook"] = True
                try:
                    new_items = []
                    for it in items:
                        if isinstance(it, tuple) and len(it) >= 2 and isinstance(it[0], (_TEXT_TYPE, bytes)):
                            new_items.append((_translate_renpy_text_arg(it[0], "renpy.menu"),) + it[1:])
                        elif isinstance(it, list) and len(it) >= 2 and isinstance(it[0], (_TEXT_TYPE, bytes)):
                            new_items.append([_translate_renpy_text_arg(it[0], "renpy.menu")] + it[1:])
                        else:
                            new_items.append(it)
                    items = new_items
                finally:
                    _TRANS["in_hook"] = False
            return orig_menu(items, *args, **kwargs)
        menu_host.display_menu = hooked_display_menu


def _safe_text(v):
    if isinstance(v, _TEXT_TYPE):
        return v
    if isinstance(v, bytes):
        try:
            return v.decode("utf-8", "replace")
        except Exception:
            return repr(v)
    try:
        return _TEXT_TYPE(v)
    except Exception:
        return repr(v)


def _get_renpy():
    return sys.modules.get("renpy")


def __okm_renpy_is_ready():
    renpy = _get_renpy()
    if renpy is None:
        return _to_wire("0")
    store = getattr(renpy, "store", None)
    cfg = getattr(renpy, "config", None)
    if store is None or cfg is None:
        return _to_wire("0")
    if not getattr(cfg, "name", None) and len(getattr(store, "__dict__", {})) <= 20:
        return _to_wire("0")
    return _to_wire("1")


def _get_scope_obj(scope):
    renpy = _get_renpy()
    if renpy is None:
        return None
    if scope == "store":
        return getattr(renpy, "store", None)
    if scope == "persistent":
        game = getattr(renpy, "game", None)
        pers = getattr(game, "persistent", None) if game is not None else None
        if pers is None:
            pers = getattr(renpy, "persistent", None)
        return pers
    if scope == "config":
        return getattr(renpy, "config", None)
    return None


def _is_scalar(val):
    return val is None or isinstance(val, (bool, float) + _INT_TYPES + (_TEXT_TYPE, bytes))


def _is_skip_object(val):
    tname = type(val).__name__
    return callable(val) or tname in ("module", "type", "classobj", "function", "builtin_function_or_method")


def _is_engine_object(key, val, at_root):
    if at_root and key in _ENGINE_DEFAULTSTORE_KEYS:
        return True
    mod = getattr(type(val), "__module__", "") or ""
    tname = type(val).__name__
    if mod.startswith("renpy."):
        # Keep Revertable* data containers (user variables in Ren'Py!)
        if tname in ("RevertableDict", "RevertableList", "RevertableSet", "RevertableObject"):
            return False
        return True
    return False


def _infer_type(val):
    if val is None:
        return "null"
    if isinstance(val, bool):
        return "boolean"
    if isinstance(val, _INT_TYPES) or isinstance(val, float):
        return "number"
    if isinstance(val, _TEXT_TYPE):
        return "string"
    if isinstance(val, bytes):
        return "string"
    if isinstance(val, list) or type(val).__name__ == "RevertableList":
        return "array"
    if isinstance(val, dict) or type(val).__name__ == "RevertableDict":
        return "object"
    return _safe_text(type(val).__name__)


def _children_items(obj, include_private=False):
    if obj is None:
        return []
    if isinstance(obj, dict) or type(obj).__name__ == "RevertableDict":
        items = []
        for k in obj.keys():
            ks = _safe_text(k)
            if not include_private and ks.startswith("_"):
                continue
            items.append((ks, obj[k]))
        items.sort(key=lambda pair: pair[0].lower())
        return items
    if isinstance(obj, (list, tuple)) or type(obj).__name__ == "RevertableList":
        return [(_TEXT_TYPE(i), obj[i]) for i in range(len(obj))]
    if hasattr(obj, "__dict__"):
        d = obj.__dict__
        items = []
        for k in d.keys():
            ks = _safe_text(k)
            if not include_private and ks.startswith("_"):
                continue
            items.append((ks, d[k]))
        items.sort(key=lambda pair: pair[0].lower())
        return items
    return []


def _is_expandable(val):
    if _is_scalar(val) or _is_skip_object(val):
        return False
    if isinstance(val, (dict, list, tuple)) or type(val).__name__ in ("RevertableDict", "RevertableList", "RevertableObject"):
        return True
    return hasattr(val, "__dict__")


def _preview_value(val):
    if isinstance(val, bool):
        return val
    if isinstance(val, _INT_TYPES) or isinstance(val, float):
        return val
    if val is None:
        return None
    if isinstance(val, _TEXT_TYPE):
        return val
    if isinstance(val, bytes):
        try:
            return val.decode("utf-8", "replace")
        except Exception:
            return repr(val)
    if isinstance(val, (list, tuple)) or type(val).__name__ == "RevertableList":
        return "[Array(%d)]" % len(val)
    if isinstance(val, dict) or type(val).__name__ == "RevertableDict":
        return "{Dict(%d)}" % len(val)
    if hasattr(val, "__dict__"):
        return "{%s}" % _safe_text(type(val).__name__)
    try:
        return json.dumps(val, ensure_ascii=False)
    except Exception:
        return _safe_text(val)


def _parse_value(raw, hint_type=None):
    if not isinstance(raw, (_TEXT_TYPE, bytes)):
        return raw
    s = _safe_text(raw).strip()
    if hint_type == "string":
        return _safe_text(raw)
    low = s.lower()
    if low == "true":
        return True
    if low == "false":
        return False
    if low in ("null", "none"):
        return None
    try:
        if "." not in s and "e" not in low:
            return int(s)
        return float(s)
    except Exception:
        pass
    if (s.startswith("{") and s.endswith("}")) or (s.startswith("[") and s.endswith("]")):
        try:
            return json.loads(s)
        except Exception:
            pass
    return _safe_text(raw)


def _resolve_scope_path(scope, path):
    cur = _get_scope_obj(scope)
    if cur is None or not path:
        return cur
    parts = [p for p in _safe_text(path).split(".") if p != ""]
    for p in parts:
        if cur is None:
            return None
        if isinstance(cur, dict) or type(cur).__name__ == "RevertableDict":
            if p in cur:
                cur = cur[p]
            else:
                return None
        elif isinstance(cur, (list, tuple)) or type(cur).__name__ == "RevertableList":
            try:
                cur = cur[int(p)]
            except Exception:
                return None
        elif hasattr(cur, p):
            cur = getattr(cur, p)
        else:
            return None
    return cur


def _split_parent_key(scope, full_key):
    parts = [p for p in _safe_text(full_key).split(".") if p != ""]
    if not parts:
        return None, ""
    leaf = parts.pop()
    parent = _resolve_scope_path(scope, ".".join(parts)) if parts else _get_scope_obj(scope)
    return parent, leaf


def _get_child(parent, leaf):
    if parent is None:
        return None
    if isinstance(parent, dict) or type(parent).__name__ == "RevertableDict":
        return parent.get(leaf)
    if isinstance(parent, (list, tuple)) or type(parent).__name__ == "RevertableList":
        try:
            return parent[int(leaf)]
        except Exception:
            return None
    return getattr(parent, leaf, None)


def _set_child(parent, leaf, value):
    if isinstance(parent, dict) or type(parent).__name__ == "RevertableDict":
        parent[leaf] = value
    elif isinstance(parent, list) or type(parent).__name__ == "RevertableList":
        parent[int(leaf)] = value
    else:
        setattr(parent, leaf, value)


def _run_main_thread(fn, *args, **kwargs):
    renpy = _get_renpy()
    invoker = getattr(renpy, "invoke_in_main_thread", None) if renpy is not None else None
    if callable(invoker):
        return invoker(fn, *args, **kwargs)
    return fn(*args, **kwargs)


def __okm_renpy_ready_info():
    renpy = _get_renpy()
    version_str = "Ren'Py"
    title_str = "Ren'Py Game"
    if renpy is not None:
        v = getattr(renpy, "version_string", None) or getattr(renpy, "version", None)
        if v is not None:
            try:
                version_str = _safe_text(v() if callable(v) else v)
            except Exception:
                pass
        cfg = getattr(renpy, "config", None)
        if cfg is not None:
            name = getattr(cfg, "name", None) or getattr(cfg, "window_title", None)
            if name:
                title_str = _safe_text(name)
    payload = {
        "engineId": "renpy",
        "engineVersion": version_str,
        "gameTitle": title_str,
        "capabilities": [
            "renpy.panel",
            "store.kv",
            "adv.control",
            "scripts.custom",
            "data.inspector",
            "locks",
            "translation.runtime",
        ],
    }
    return _to_wire(json.dumps(payload, ensure_ascii=False))


def _status():
    renpy = _get_renpy()
    cfg = getattr(renpy, "config", None) if renpy is not None else None
    game = getattr(renpy, "game", None) if renpy is not None else None
    ctx = None
    if game is not None and hasattr(game, "context"):
        try:
            ctx = game.context()
        except Exception:
            ctx = None
    cur_node = getattr(ctx, "current", "") if ctx is not None else ""
    skipping = False
    auto_forward = False
    if cfg is not None:
        skipping = bool(getattr(cfg, "skipping", False))
        pref = getattr(game, "preferences", None) if game is not None else None
        if pref is not None:
            auto_forward = bool(getattr(pref, "afm_enable", False))
    return {
        "version": _safe_text(getattr(renpy, "version_string", "Ren'Py")) if renpy is not None else "Unavailable",
        "title": _safe_text(getattr(cfg, "name", "Ren'Py Game")) if cfg is not None else "Ren'Py Game",
        "currentLabel": _safe_text(cur_node or ""),
        "developer": bool(getattr(cfg, "developer", False)) if cfg is not None else False,
        "console": bool(getattr(cfg, "console", False)) if cfg is not None else False,
        "skipping": skipping,
        "autoForward": auto_forward,
        "rollbackEnabled": bool(getattr(cfg, "rollback_enabled", True)) if cfg is not None else True,
        "activeLockCount": len([l for l in _LOCKS if l.get("enabled")]),
        "uptimeMs": int((time.time() - _STARTED_AT) * 1000),
    }


def _store_list(params):
    scope = params.get("scope", "store")
    path = _safe_text(params.get("path", "") or "").strip(".")
    query = _safe_text(params.get("query", "") or "").lower()
    value_filter = _safe_text(params.get("valueFilter", "") or "").strip().lower()
    keys_filter = params.get("keys")
    include_private = bool(params.get("includePrivate", False))
    show_engine = bool(params.get("showEngineObjects", False))
    offset = max(0, int(params.get("offset", 0) or 0))
    limit = max(1, min(500, int(params.get("limit", 200) or 200)))

    container = _resolve_scope_path(scope, path)
    if container is None:
        return {"scope": scope, "path": path, "total": 0, "entries": []}

    at_root = (scope == "store" and path == "")
    scalars = []
    expandables = []

    for ks, val in _children_items(container, include_private=include_private):
        if _is_skip_object(val):
            continue
        if not show_engine and _is_engine_object(ks, val, at_root):
            continue
        full_path = ("%s.%s" % (path, ks)) if path else ks
        if keys_filter is not None and full_path not in keys_filter and ks not in keys_filter:
            continue
        if query and query not in ks.lower():
            continue
        preview = _preview_value(val)
        if value_filter and value_filter not in _safe_text(preview).lower():
            continue
        exp = _is_expandable(val)
        child_cnt = len(_children_items(val)) if exp else 0
        row = {
            "key": ks,
            "path": full_path,
            "value": preview,
            "type": _infer_type(val),
            "expandable": exp,
            "childCount": child_cnt,
        }
        if exp:
            expandables.append(row)
        else:
            scalars.append(row)

    entries = scalars + expandables
    return {
        "scope": scope,
        "path": path,
        "total": len(entries),
        "entries": entries[offset:offset + limit],
    }


def _store_set(params):
    scope = params.get("scope", "store")
    path = _safe_text(params.get("path", "") or "").strip(".")
    key = _safe_text(params.get("key", "") or "")
    if not key:
        raise ValueError("missing key")
    full_key = key if ("." in key or not path) else ("%s.%s" % (path, key))
    parent, leaf = _split_parent_key(scope, full_key)
    if parent is None:
        raise RuntimeError("target parent unavailable: %s.%s" % (scope, full_key))
    parsed = _parse_value(params.get("value"), params.get("valueType"))
    _set_child(parent, leaf, parsed)
    if scope == "persistent":
        renpy = _get_renpy()
        pers = getattr(renpy, "persistent", None) if renpy is not None else None
        if pers is not None and hasattr(pers, "save"):
            try:
                pers.save()
            except Exception:
                pass
    return {"ok": True, "scope": scope, "key": full_key, "value": _preview_value(parsed)}


def _store_delete(params):
    scope = params.get("scope", "store")
    path = _safe_text(params.get("path", "") or "").strip(".")
    key = _safe_text(params.get("key", "") or "")
    if not key:
        raise ValueError("missing key")
    full_key = key if ("." in key or not path) else ("%s.%s" % (path, key))
    parent, leaf = _split_parent_key(scope, full_key)
    if parent is None:
        raise RuntimeError("target parent unavailable: %s.%s" % (scope, full_key))
    if isinstance(parent, dict) or type(parent).__name__ == "RevertableDict":
        if leaf in parent:
            del parent[leaf]
    elif hasattr(parent, leaf):
        delattr(parent, leaf)
    return {"ok": True, "scope": scope, "key": full_key}


def _adv_labels(params):
    renpy = _get_renpy()
    query = _safe_text(params.get("query", "") or "").lower()
    game = getattr(renpy, "game", None) if renpy is not None else None
    script = getattr(game, "script", None) if game is not None else None
    namemap = getattr(script, "namemap", None) if script is not None else None
    if not isinstance(namemap, dict):
        return {"total": 0, "entries": []}
    labels = []
    for k in sorted(namemap.keys(), key=lambda x: _safe_text(x)):
        if isinstance(k, (_TEXT_TYPE, bytes)):
            ks = _safe_text(k)
            if ks.startswith("_"):
                continue
            if query and query not in ks.lower():
                continue
            labels.append({"label": ks})
    return {"total": len(labels), "entries": labels[:300]}


def _adv_control(params):
    renpy = _get_renpy()
    if renpy is None:
        raise RuntimeError("renpy module not loaded")
    action = params.get("action", "")
    cfg = getattr(renpy, "config", None)
    game = getattr(renpy, "game", None)

    if action == "jump":
        label = params.get("label", "")
        if not label:
            raise ValueError("missing label")
        _run_main_thread(renpy.jump, label)
        return {"ok": True, "action": action, "label": label}
    if action == "call":
        label = params.get("label", "")
        if not label:
            raise ValueError("missing label")
        _run_main_thread(renpy.call, label)
        return {"ok": True, "action": action, "label": label}
    if action == "rollback":
        _run_main_thread(renpy.rollback, force=True)
        return {"ok": True, "action": action}
    if action == "toggleDeveloper":
        if cfg is not None:
            cfg.developer = params.get("value", not bool(getattr(cfg, "developer", False)))
        return {"ok": True, "developer": bool(getattr(cfg, "developer", False))}
    if action == "toggleConsole":
        if cfg is not None:
            cfg.console = params.get("value", not bool(getattr(cfg, "console", False)))
        return {"ok": True, "console": bool(getattr(cfg, "console", False))}
    if action == "toggleSkip":
        if cfg is not None:
            cfg.skipping = params.get("value", not bool(getattr(cfg, "skipping", False)))
        return {"ok": True, "skipping": bool(getattr(cfg, "skipping", False))}
    if action == "toggleAuto":
        pref = getattr(game, "preferences", None) if game is not None else None
        if pref is not None:
            pref.afm_enable = params.get("value", not bool(getattr(pref, "afm_enable", False)))
        return {"ok": True, "autoForward": bool(getattr(pref, "afm_enable", False)) if pref is not None else False}
    if action == "quicksave":
        _run_main_thread(renpy.save, "quick-1", "OKM QuickSave")
        return {"ok": True, "action": action}
    if action == "quickload":
        _run_main_thread(renpy.load, "quick-1")
        return {"ok": True, "action": action}
    if action == "restartInteraction":
        _run_main_thread(renpy.restart_interaction)
        return {"ok": True, "action": action}
    raise ValueError("Unsupported adv.control action: %s" % action)


def _script_eval(params):
    code = _safe_text(params.get("code", "") or "")
    store_obj = _get_scope_obj("store")
    ns = getattr(store_obj, "__dict__", None) if store_obj is not None else None
    if ns is None:
        ns = {}
    try:
        res = eval(code, ns, ns)
        return {"ok": True, "result": _preview_value(res), "resultType": _infer_type(res)}
    except SyntaxError:
        exec(code, ns, ns)
        return {"ok": True, "result": None, "resultType": "statement"}


def _resolve_path(path):
    renpy = _get_renpy()
    if renpy is None:
        return None
    if not path or path == "renpy":
        return renpy
    parts = _safe_text(path).split(".")
    if parts[0] == "renpy":
        parts = parts[1:]
    cur = renpy
    for p in parts:
        if cur is None:
            return None
        if isinstance(cur, dict):
            cur = cur.get(p)
        else:
            cur = getattr(cur, p, None)
    return cur


def _data_inspect(params):
    path = params.get("path", "renpy.store")
    obj = _resolve_path(path)
    if obj is None:
        return {"path": path, "type": "null", "entries": []}
    items = _children_items(obj, include_private=False)[:200]
    if not items and not isinstance(obj, (dict, list, tuple)) and not hasattr(obj, "__dict__"):
        return {"path": path, "type": _infer_type(obj), "value": _preview_value(obj), "entries": []}
    entries = []
    for k, v in items:
        if _is_skip_object(v):
            continue
        entries.append({
            "key": k,
            "type": _infer_type(v),
            "expandable": _is_expandable(v),
            "preview": _safe_text(_preview_value(v)),
        })
    return {"path": path, "type": _infer_type(obj), "entries": entries}


def _is_snapshot_placeholder(val):
    if not isinstance(val, _TEXT_TYPE):
        return False
    if val in ("[MaxDepth]", "[Circular]", "<Circular>", "[Truncated:SizeLimit]", "[Unreadable]"):
        return True
    return bool(_PLACEHOLDER_RE.match(val) or _TRUNCATED_STR_RE.search(val))


def _serialize_tree(obj, depth=0, max_depth=4, max_items=150, ancestors=None, at_root=False, budget=None):
    if budget is None:
        budget = {"nodes": 0, "max_nodes": 2500, "chars": 0, "max_chars": 300000}
    if obj is None or isinstance(obj, bool):
        budget["chars"] += 5
        return obj
    if isinstance(obj, _INT_TYPES) or isinstance(obj, float):
        budget["chars"] += 8
        return obj
    if isinstance(obj, _TEXT_TYPE):
        if len(obj) > _SNAPSHOT_MAX_STRING:
            out_s = obj[:_SNAPSHOT_MAX_STRING] + ("... [Truncated %d chars]" % len(obj))
            budget["chars"] += len(out_s)
            return out_s
        budget["chars"] += len(obj)
        return obj
    if isinstance(obj, (bytes, bytearray)):
        if len(obj) > 256:
            summary = "[Binary(%d bytes)]" % len(obj)
            budget["chars"] += len(summary)
            return summary
        try:
            decoded = bytes(obj).decode("utf-8", "replace")
            budget["chars"] += len(decoded)
            return decoded
        except Exception:
            rep = repr(obj)
            budget["chars"] += len(rep)
            return rep
    if depth >= max_depth:
        pv = _preview_value(obj)
        if isinstance(pv, _TEXT_TYPE) and len(pv) > _SNAPSHOT_MAX_STRING:
            pv = pv[:_SNAPSHOT_MAX_STRING] + ("... [Truncated %d chars]" % len(pv))
        budget["chars"] += len(_safe_text(pv))
        return pv

    if budget["nodes"] >= budget["max_nodes"] or budget["chars"] >= budget["max_chars"]:
        return "[Truncated:SizeLimit]"
    budget["nodes"] += 1

    if ancestors is None:
        ancestors = set()
    oid = id(obj)
    if oid in ancestors:
        return "<Circular>"
    ancestors.add(oid)
    try:
        if isinstance(obj, (list, tuple)) or type(obj).__name__ == "RevertableList":
            out_list = []
            total_len = len(obj)
            limit = min(total_len, max_items)
            for i in range(limit):
                if budget["nodes"] >= budget["max_nodes"] or budget["chars"] >= budget["max_chars"]:
                    out_list.append("[... +%d items]" % (total_len - i))
                    break
                v = obj[i]
                if _is_skip_object(v):
                    continue
                out_list.append(_serialize_tree(v, depth + 1, max_depth, max_items, ancestors, False, budget))
            return out_list

        if isinstance(obj, dict) or type(obj).__name__ == "RevertableDict" or hasattr(obj, "__dict__"):
            out_dict = {}
            count = 0
            items_list = _children_items(obj, include_private=False)
            total_items = len(items_list)
            for idx, (k, v) in enumerate(items_list):
                if budget["nodes"] >= budget["max_nodes"] or budget["chars"] >= budget["max_chars"]:
                    out_dict["__truncated__"] = "[... +%d keys]" % (total_items - idx)
                    break
                if _is_skip_object(v):
                    continue
                if _is_engine_object(k, v, at_root):
                    continue
                budget["chars"] += len(_safe_text(k)) + 4
                out_dict[k] = _serialize_tree(v, depth + 1, max_depth, max_items, ancestors, False, budget)
                count += 1
                if count >= max_items:
                    break
            return out_dict

        txt = _safe_text(obj)
        if len(txt) > _SNAPSHOT_MAX_STRING:
            txt = txt[:_SNAPSHOT_MAX_STRING] + ("... [Truncated %d chars]" % len(txt))
        budget["chars"] += len(txt)
        return txt
    finally:
        ancestors.discard(oid)


def _data_snapshot():
    snap = {}
    store_obj = _get_scope_obj("store")
    if store_obj is not None:
        snap["store"] = _serialize_tree(
            store_obj, 0, 4, 150, None, True, {"nodes": 0, "max_nodes": 2500, "chars": 0, "max_chars": 300000}
        )
    pers_obj = _get_scope_obj("persistent")
    if pers_obj is not None:
        snap["persistent"] = _serialize_tree(
            pers_obj, 0, 4, 150, None, False, {"nodes": 0, "max_nodes": 2500, "chars": 0, "max_chars": 300000}
        )
    cfg_obj = _get_scope_obj("config")
    if cfg_obj is not None:
        cfg_dict = {}
        cfg_budget = {"nodes": 0, "max_nodes": 1000, "chars": 0, "max_chars": 120000}
        for k, v in _children_items(cfg_obj, include_private=False):
            if _is_scalar(v):
                cfg_dict[k] = _serialize_tree(v, 0, 2, 100, None, False, cfg_budget)
                if len(cfg_dict) >= 120:
                    break
        snap["config"] = cfg_dict
    return snap


def _data_apply_patch(params):
    if _is_snapshot_placeholder(params.get("value")):
        raise ValueError("cannot patch read-only truncated/summary placeholder")
    path = _safe_text(params.get("path", "") or "").strip(".")
    if "." not in path:
        raise ValueError("invalid patch path: %s" % path)
    scope, rest = path.split(".", 1)
    if scope not in ("store", "persistent", "config"):
        raise ValueError("unsupported snapshot scope: %s" % scope)
    return _store_set({"scope": scope, "key": rest, "value": params.get("value")})


def _data_set(params):
    path = _safe_text(params.get("path", "") or "")
    parts = path.split(".")
    if not parts or not parts[-1]:
        raise ValueError("invalid path")
    key = parts.pop()
    parent = _resolve_path(".".join(parts))
    if parent is None:
        raise ValueError("invalid parent path: %s" % path)
    parsed = _parse_value(params.get("value"), params.get("valueType"))
    _set_child(parent, key, parsed)
    return {"ok": True, "path": path, "value": _preview_value(parsed)}


def __okm_renpy_tick_locks():
    for rule in _LOCKS:
        if not rule.get("enabled"):
            continue
        if rule.get("targetKind") != "storeKey":
            continue
        tp = rule.get("targetPath") or {}
        scope = tp.get("scope", "store")
        key = tp.get("key")
        if not key:
            continue
        parent, leaf = _split_parent_key(scope, key)
        if parent is None:
            continue
        cur = _get_child(parent, leaf)
        mode = rule.get("mode", "exact")
        target = rule.get("value")
        new_val = cur
        if isinstance(cur, _INT_TYPES + (float,)) and not isinstance(cur, bool) and isinstance(target, _INT_TYPES + (float,)):
            if mode == "min" and cur < target:
                new_val = target
            elif mode == "max" and cur > target:
                new_val = target
            elif mode == "exact":
                new_val = target
        elif mode == "exact":
            new_val = target
        if new_val != cur:
            _set_child(parent, leaf, new_val)
    return len(_LOCKS)


def __okm_renpy_dispatch(method, params_json):
    try:
        params = json.loads(params_json) if params_json else {}
        if method == "session.ping":
            res = {"uptimeMs": int((time.time() - _STARTED_AT) * 1000), "inBattle": False}
        elif method == "renpy.status":
            res = _status()
        elif method == "store.list":
            res = _store_list(params)
        elif method == "store.set":
            res = _store_set(params)
        elif method == "store.delete":
            res = _store_delete(params)
        elif method == "adv.labels":
            res = _adv_labels(params)
        elif method == "adv.control":
            res = _adv_control(params)
        elif method == "script.eval":
            res = _script_eval(params)
        elif method == "data.snapshot":
            res = _data_snapshot()
        elif method == "data.applyPatch":
            res = _data_apply_patch(params)
        elif method == "data.inspect":
            res = _data_inspect(params)
        elif method == "data.set":
            res = _data_set(params)
        elif method == "lock.list":
            res = list(_LOCKS)
        elif method == "lock.set":
            rule = params.get("rule")
            if not rule or not rule.get("id"):
                raise ValueError("missing rule.id")
            replaced = False
            for i, item in enumerate(_LOCKS):
                if item.get("id") == rule.get("id"):
                    _LOCKS[i] = rule
                    replaced = True
                    break
            if not replaced:
                _LOCKS.append(rule)
            __okm_renpy_tick_locks()
            res = rule
        elif method == "lock.remove":
            rid = params.get("id")
            _LOCKS[:] = [x for x in _LOCKS if x.get("id") != rid]
            res = {"removed": True}
        elif method == "translation.configure":
            prev_enabled = _TRANS["enabled"]
            if "enabled" in params:
                _TRANS["enabled"] = bool(params["enabled"])
            if "captureUntranslated" in params:
                _TRANS["capture"] = bool(params["captureUntranslated"])
            if "maxCaptured" in params:
                _TRANS["max_captured"] = max(100, int(params["maxCaptured"] or 2000))
            if _TRANS["enabled"]:
                _install_translation_hooks()
            _sync_window_title()
            if prev_enabled != _TRANS["enabled"]:
                _refresh_live_renpy_texts()
            res = {
                "enabled": _TRANS["enabled"],
                "captureUntranslated": _TRANS["capture"],
                "dictSize": len(_TRANS["dict"]),
                "hitCount": _TRANS["hits"],
                "missCount": _TRANS["misses"],
                "capturedCount": len(_TRANS["captured"]),
                "hooksInstalled": _TRANS["hooked"],
            }
        elif method == "translation.setEntries":
            if params.get("replace"):
                _TRANS["dict"].clear()
                _TRANS["num_tpl"].clear()
                _TRANS["outputs"].clear()
            incoming = params.get("entries") or {}
            added = 0
            for k, v in incoming.items():
                tk = _safe_text(k)
                tv = _safe_text(v)
                if tk and tv:
                    _TRANS["dict"][tk] = tv
                    _register_num_template(tk, tv)
                    _TRANS["outputs"].add(tv)
                    added += 1
            if added > 0 and _TRANS["enabled"]:
                _sync_window_title()
                _refresh_live_renpy_texts()
            res = {"ok": True, "added": added, "dictSize": len(_TRANS["dict"])}
        elif method == "translation.pollCaptured":
            lim = max(1, min(500, int(params.get("limit") or 100)))
            batch = _TRANS["captured"][:lim]
            del _TRANS["captured"][:lim]
            for it in batch:
                _TRANS["captured_set"].discard(it["original"])
            res = {
                "items": batch,
                "remaining": len(_TRANS["captured"]),
                "hitCount": _TRANS["hits"],
                "missCount": _TRANS["misses"],
                "dictSize": len(_TRANS["dict"]),
            }
        elif method == "translation.extractRuntime":
            ext_items = []
            ext_seen = set()
            def _add_rp(s, ctx):
                if s is None or len(ext_items) >= 15000:
                    return
                txt = _safe_text(s)
                tr = txt.strip()
                if not tr or tr.isdigit():
                    return
                if txt not in ext_seen:
                    ext_seen.add(txt)
                    ext_items.append({"original": txt, "context": ctx})
            r = _get_renpy()
            if r is not None:
                game_mod = getattr(r, "game", None)
                script_obj = getattr(game_mod, "script", None) if game_mod is not None else None
                stmts = getattr(script_obj, "all_stmts", None) if script_obj is not None else None
                if stmts is not None:
                    for node in stmts:
                        if len(ext_items) >= 15000:
                            break
                        cls_name = node.__class__.__name__
                        fname = _safe_text(getattr(node, "filename", "renpy"))
                        if cls_name == "Say":
                            who = getattr(node, "who", None)
                            what = getattr(node, "what", None)
                            if who:
                                _add_rp(who, fname + " speaker")
                            if what:
                                _add_rp(what, fname)
                        elif cls_name == "Menu":
                            for item in (getattr(node, "items", None) or []):
                                if isinstance(item, (list, tuple)) and len(item) >= 1 and item[0]:
                                    _add_rp(item[0], fname + " menu")
                store_obj = getattr(r, "store", None)
                if store_obj is not None:
                    for sk in dir(store_obj):
                        if sk.startswith("_"):
                            continue
                        try:
                            sv = getattr(store_obj, sk)
                            if getattr(sv, "__class__", None).__name__ == "ADVCharacter":
                                nm = getattr(sv, "name", None)
                                if nm:
                                    _add_rp(nm, "Character:" + sk)
                        except Exception:
                            pass
            for cap in _TRANS["captured"]:
                _add_rp(cap.get("original"), cap.get("context", "captured"))
            res = {"items": ext_items}
        else:
            return _to_wire(json.dumps({"ok": False, "code": -32601, "message": "Method not found: %s" % method}))
        out_wire = _to_wire(json.dumps({"ok": True, "result": res}, ensure_ascii=False))
        byte_len = len(out_wire) if isinstance(out_wire, bytes) else len(out_wire.encode("utf-8"))
        if byte_len > _MAX_SAFE_FRAME_BYTES:
            return _to_wire(json.dumps({"ok": False, "code": -32010, "message": "RPC response too large (%d bytes)" % byte_len}, ensure_ascii=False))
        return out_wire
    except Exception as exc:
        return _to_wire(json.dumps({"ok": False, "code": -32000, "message": _safe_text(exc)}, ensure_ascii=False))
