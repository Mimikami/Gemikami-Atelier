# -*- coding: utf-8 -*-
from __future__ import print_function, unicode_literals

import json
import re
import sys
import time

_STARTED_AT = time.time()
_LOCKS = []
_PY2 = sys.version_info[0] < 3
_TRANS = {
    "enabled": False,
    "capture": False,
    "max_captured": 2000,
    "dict": {},
    "num_tpl": {},
    "outputs": set(),
    "captured": [],
    "captured_set": set(),
    "hits": 0,
    "misses": 0,
    "hooked": False,
    "in_hook": False,
}
_NUM_RE = re.compile(r"\d+")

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
    if not stripped or stripped.isdigit() or txt in _TRANS["outputs"]:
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


def _install_translation_hooks():
    if _TRANS["hooked"]:
        return
    _TRANS["hooked"] = True
    r = _get_renpy()
    if r is None:
        return
    tr_mod = getattr(r, "translation", None)
    if tr_mod is not None and hasattr(tr_mod, "translate_string"):
        orig_ts = tr_mod.translate_string
        def hooked_translate_string(s, *args, **kwargs):
            res = orig_ts(s, *args, **kwargs)
            if _TRANS["enabled"] and not _TRANS["in_hook"]:
                _TRANS["in_hook"] = True
                try:
                    return _translate_text(res, "renpy.string")
                finally:
                    _TRANS["in_hook"] = False
            return res
        tr_mod.translate_string = hooked_translate_string
    char_mod = getattr(r, "character", None)
    adv_cls = getattr(char_mod, "ADVCharacter", None) if char_mod is not None else None
    if adv_cls is not None and hasattr(adv_cls, "do_display"):
        orig_disp = adv_cls.do_display
        def hooked_do_display(self, who, what, *args, **kwargs):
            if _TRANS["enabled"] and not _TRANS["in_hook"]:
                _TRANS["in_hook"] = True
                try:
                    if who is not None:
                        who = _translate_text(who, "renpy.who")
                    if what is not None:
                        what = _translate_text(what, "renpy.say")
                finally:
                    _TRANS["in_hook"] = False
            return orig_disp(self, who, what, *args, **kwargs)
        adv_cls.do_display = hooked_do_display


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


def _serialize_tree(obj, depth=0, max_depth=4, max_items=150, ancestors=None, at_root=False):
    if obj is None or isinstance(obj, bool):
        return obj
    if isinstance(obj, _INT_TYPES) or isinstance(obj, float):
        return obj
    if isinstance(obj, _TEXT_TYPE):
        return obj
    if isinstance(obj, bytes):
        try:
            return obj.decode("utf-8", "replace")
        except Exception:
            return repr(obj)
    if depth >= max_depth:
        return _preview_value(obj)

    if ancestors is None:
        ancestors = set()
    oid = id(obj)
    if oid in ancestors:
        return "<Circular>"
    ancestors.add(oid)
    try:
        if isinstance(obj, (list, tuple)) or type(obj).__name__ == "RevertableList":
            out_list = []
            for i in range(min(len(obj), max_items)):
                v = obj[i]
                if _is_skip_object(v):
                    continue
                out_list.append(_serialize_tree(v, depth + 1, max_depth, max_items, ancestors, False))
            return out_list

        if isinstance(obj, dict) or type(obj).__name__ == "RevertableDict" or hasattr(obj, "__dict__"):
            out_dict = {}
            count = 0
            for k, v in _children_items(obj, include_private=False):
                if _is_skip_object(v):
                    continue
                if _is_engine_object(k, v, at_root):
                    continue
                out_dict[k] = _serialize_tree(v, depth + 1, max_depth, max_items, ancestors, False)
                count += 1
                if count >= max_items:
                    break
            return out_dict

        return _safe_text(obj)
    finally:
        ancestors.discard(oid)


def _data_snapshot():
    snap = {}
    store_obj = _get_scope_obj("store")
    if store_obj is not None:
        snap["store"] = _serialize_tree(store_obj, 0, 4, 150, None, True)
    pers_obj = _get_scope_obj("persistent")
    if pers_obj is not None:
        snap["persistent"] = _serialize_tree(pers_obj, 0, 4, 150, None, False)
    cfg_obj = _get_scope_obj("config")
    if cfg_obj is not None:
        cfg_dict = {}
        for k, v in _children_items(cfg_obj, include_private=False):
            if _is_scalar(v):
                cfg_dict[k] = _serialize_tree(v, 0, 2, 100, None, False)
                if len(cfg_dict) >= 120:
                    break
        snap["config"] = cfg_dict
    return snap


def _data_apply_patch(params):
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
            if "enabled" in params:
                _TRANS["enabled"] = bool(params["enabled"])
            if "captureUntranslated" in params:
                _TRANS["capture"] = bool(params["captureUntranslated"])
            if "maxCaptured" in params:
                _TRANS["max_captured"] = max(100, int(params["maxCaptured"] or 2000))
            if _TRANS["enabled"]:
                _install_translation_hooks()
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
        return _to_wire(json.dumps({"ok": True, "result": res}, ensure_ascii=False))
    except Exception as exc:
        return _to_wire(json.dumps({"ok": False, "code": -32000, "message": _safe_text(exc)}, ensure_ascii=False))
