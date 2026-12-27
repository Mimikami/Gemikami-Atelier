# -*- coding: utf-8 -*-
from __future__ import print_function, unicode_literals

import bisect
import copy
import io
import json
import os
import re
import struct
import sys
import threading
import time
import unicodedata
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
    "post_sub_dict": {},
    "num_tpl": {},
    "outputs": set(),
    "interp_output_res": [],
    "interp_output_seen": set(),
    "recent_escaped_pre_sub": {},
    "recent_escaped_order": [],
    "staged": None,
    "captured": [],
    "captured_set": set(),
    "live_texts": [],
    "orig_window_title": None,
    "last_applied_title": None,
    "refresh_queued": False,
    "refresh_queued_at": 0.0,
    "refresh_force_restart": False,
    "deferred_restart_for_input": False,
    "periodic_installed": False,
    "periodic_ticks": 0,
    "pending_refresh": False,
    "pending_title": None,
    "refresh_runs": 0,
    "refresh_scopes_hit": 0,
    "refresh_widgets_hit": 0,
    "refresh_last_screens": [],
    "refresh_last_err": "",
    "cjk_font": None,
    "cjk_font_path": None,
    "cjk_font_token": None,
    "cjk_font_checked": False,
    "cjk_cmap": None,
    "cjk_cmap_path": None,
    "orig_cmap_cache": {},
    "orig_cmap_order": [],
    "orig_loader_load": None,
    "orig_loader_load_core": None,
    "orig_loader_loadable": None,
    "orig_loader_transfn": None,
    "orig_get_font": None,
    "loader_hooked": False,
    "font_hooked": False,
    "subsegment_hooked": False,
    "hits": 0,
    "misses": 0,
    "hooked": False,
    "in_hook": False,
    "in_do_display": 0,
    "orig_translate_string": None,
    "lookahead_preset": "balanced",
    "lookahead_depth": 12,
    "lookahead_branch_peek": 2,
    "preload_scene": False,
    "lookahead_queue": [],
    "lookahead_dirty": False,
    "preload_queue": [],
    "preload_reset_pending": False,
    "last_preloaded_scene": "",
    "current_label": "",
    "recent_shown": [],
    "custom_names": [],
    "custom_names_lower": set(),
    "cast_names": [],
    "cast_names_lower": set(),
    "reported_roster": set(),
    "active_say_who": None,
    "active_say_what": None,
    "input_editable_state": {},
    "orig_input": None,
    "dict_targets_zh": False,
    "dict_src_is_jp": False,
}
_NUM_RE = re.compile(r"\d+")
_HAS_LETTER_OR_CJK_RE = re.compile(u"[A-Za-z\u00C0-\u024F\u0400-\u04FF\u3040-\u30FF\u3400-\u9FFF\uAC00-\uD7AF]")
_STRFTIME_SPEC_RE = re.compile(r"%[-#_0^]?([aAbBcdHIjmMpSwWxXyYZ])")
_RENPY_TAG_ONLY_RE = re.compile(r"\{[^{}]*\}")
_URL_PREFIXES = ("http://", "https://", "file://", "mailto:")

try:
    _TEXT_TYPE = unicode  # Python 2
except NameError:
    _TEXT_TYPE = str      # Python 3

try:
    _INT_TYPES = (int, long)  # Python 2
except NameError:
    _INT_TYPES = (int,)       # Python 3

try:
    _UNICH = unichr  # Python 2
except NameError:
    _UNICH = chr     # Python 3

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


def _register_num_template(orig, tr, target_tpl=None):
    if not _NUM_RE.search(orig) or orig.strip().isdigit():
        return
    onums = _NUM_RE.findall(orig)
    tnums = _NUM_RE.findall(tr)
    if not onums or len(onums) != len(tnums):
        return
    okey = _NUM_RE.sub("\x00N\x00", orig)
    tval = _NUM_RE.sub("\x00N\x00", tr)
    (target_tpl if target_tpl is not None else _TRANS["num_tpl"])[okey] = tval


def _unescape_renpy_double_brackets(s):
    return _safe_text(s).replace("[[", "[")


def _record_recent_escaped_pre_sub(raw):
    if isinstance(raw, (list, tuple)):
        for it in raw:
            _record_recent_escaped_pre_sub(it)
        return
    if not isinstance(raw, (_TEXT_TYPE, bytes)):
        return
    txt = _safe_text(raw)
    if "[[" not in txt:
        return
    pk = _unescape_renpy_double_brackets(txt)
    if not pk or pk == txt:
        return
    rec = _TRANS["recent_escaped_pre_sub"]
    order = _TRANS["recent_escaped_order"]
    if pk in rec:
        rec[pk] = txt
        return
    rec[pk] = txt
    order.append(pk)
    while len(order) > 512:
        old = order.pop(0)
        rec.pop(old, None)


def _strip_renpy_real_tags_and_interps(txt, keep_escaped=True):
    if not txt:
        return ""
    n = len(txt)
    i = 0
    out = []
    while i < n:
        ch = txt[i]
        if ch == "\\" and i + 1 < n and txt[i + 1] in ("[", "]", "{", "}", "\\"):
            if keep_escaped:
                out.append(txt[i + 1])
            i += 2
            continue
        if i + 1 < n and ((ch == "[" and txt[i + 1] == "[") or (ch == "{" and txt[i + 1] == "{")):
            if keep_escaped:
                out.append(ch)
            i += 2
            continue
        if ch == "[":
            depth = 1
            j = i + 1
            while j < n and depth > 0:
                c2 = txt[j]
                if c2 == "[":
                    depth += 1
                elif c2 == "]":
                    depth -= 1
                j += 1
            if depth == 0:
                i = j
                continue
        if ch == "{":
            depth = 1
            j = i + 1
            while j < n and depth > 0:
                c2 = txt[j]
                if c2 == "{":
                    depth += 1
                elif c2 == "}":
                    depth -= 1
                j += 1
            if depth == 0:
                i = j
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def _is_pure_renpy_interp_or_tags(txt):
    s = _safe_text(txt)
    if not s or not s.strip():
        return False
    stripped = _strip_renpy_real_tags_and_interps(s, keep_escaped=True)
    return not _HAS_LETTER_OR_CJK_RE.search(stripped)


def _split_renpy_interps(txt):
    parts = []
    cur = []
    n = len(txt)
    i = 0
    found = False
    while i < n:
        ch = txt[i]
        if ch == "\\" and i + 1 < n and txt[i + 1] in ("[", "]", "\\"):
            cur.append(ch)
            cur.append(txt[i + 1])
            i += 2
            continue
        if ch == "[" and i + 1 < n and txt[i + 1] == "[":
            cur.append("[[")
            i += 2
            continue
        if ch == "[":
            depth = 1
            j = i + 1
            while j < n and depth > 0:
                c2 = txt[j]
                if c2 == "[":
                    depth += 1
                elif c2 == "]":
                    depth -= 1
                j += 1
            if depth == 0 and j > i + 2:
                found = True
                parts.append("".join(cur))
                cur = []
                i = j
                continue
        cur.append(ch)
        i += 1
    if not found:
        return None
    parts.append("".join(cur))
    return parts


def _is_renpy_file_time_text(raw):
    txt = _safe_text(raw)
    if not txt:
        return False
    if "{#file_time}" in txt:
        return True
    stripped = _strip_renpy_real_tags_and_interps(txt, keep_escaped=True)
    specs = _STRFTIME_SPEC_RE.findall(stripped)
    if not specs:
        return False
    if len(specs) < 2 and not any(sp != "d" for sp in specs):
        return False
    rest = _STRFTIME_SPEC_RE.sub("", stripped)
    for ch in rest:
        if ch.isalpha():
            return False
    return True


def _parse_renpy_markup(txt):
    brackets = []
    tags = []
    unclosed_br = False
    unclosed_tg = False
    stray_close_braces = 0
    n = len(txt)
    i = 0
    br_depth = 0
    br_start = 0
    tg_depth = 0
    tg_start = 0
    while i < n:
        ch = txt[i]
        if br_depth == 0 and tg_depth == 0 and i + 1 < n:
            if (ch == "[" and txt[i + 1] == "[") or (ch == "{" and txt[i + 1] == "{"):
                i += 2
                continue
        if tg_depth == 0:
            if ch == "[":
                if br_depth == 0:
                    br_start = i
                br_depth += 1
                i += 1
                continue
            if ch == "]":
                if br_depth > 0:
                    br_depth -= 1
                    if br_depth == 0:
                        brackets.append(txt[br_start:i + 1])
                i += 1
                continue
        if br_depth == 0:
            if ch == "{":
                if tg_depth == 0:
                    tg_start = i
                tg_depth += 1
                i += 1
                continue
            if ch == "}":
                if tg_depth > 0:
                    tg_depth -= 1
                    if tg_depth == 0:
                        tags.append(txt[tg_start:i + 1])
                else:
                    stray_close_braces += 1
                i += 1
                continue
        i += 1
    if br_depth > 0:
        unclosed_br = True
    if tg_depth > 0:
        unclosed_tg = True
    return brackets, tags, unclosed_br, unclosed_tg, stray_close_braces


_PY_FMT_FLAGS = set(["#", "0", "-", "+"])
_PY_FMT_LENGTHS = set(["h", "l", "L"])
_PY_FMT_CONVS = set(["d", "i", "o", "u", "x", "X", "e", "E", "f", "F", "g", "G", "c", "r", "s"])


def _extract_python_format_specs(txt):
    specs = []
    n = len(txt)
    i = 0
    while i < n:
        if txt[i] != "%":
            i += 1
            continue
        if i + 1 >= n:
            break
        if txt[i + 1] == "%":
            i += 2
            continue
        if txt[i + 1] == "(":
            close_idx = txt.find(")", i + 2)
            if close_idx > i + 2:
                key_part = txt[i + 2:close_idx]
                if "\n" not in key_part and "\r" not in key_part:
                    j = close_idx + 1
                    while j < n and txt[j] in _PY_FMT_FLAGS:
                        j += 1
                    while j < n and "0" <= txt[j] <= "9":
                        j += 1
                    if j < n and txt[j] == ".":
                        j += 1
                        while j < n and "0" <= txt[j] <= "9":
                            j += 1
                    if j < n and txt[j] in _PY_FMT_LENGTHS:
                        j += 1
                    if j < n and txt[j] in _PY_FMT_CONVS:
                        specs.append(txt[i:j + 1])
                        i = j + 1
                        continue
            i += 1
            continue
        prev_is_digit = (i > 0 and "0" <= txt[i - 1] <= "9")
        j = i + 1
        while j < n and txt[j] in _PY_FMT_FLAGS:
            j += 1
        while j < n and "0" <= txt[j] <= "9":
            j += 1
        if j < n and txt[j] == ".":
            j += 1
            while j < n and "0" <= txt[j] <= "9":
                j += 1
        if j < n and txt[j] in _PY_FMT_LENGTHS:
            j += 1
        if j < n and txt[j] in _PY_FMT_CONVS:
            nxt_c = txt[j + 1] if j + 1 < n else ""
            next_is_alpha = bool(nxt_c and (("a" <= nxt_c <= "z") or ("A" <= nxt_c <= "Z")))
            if not prev_is_digit and not next_is_alpha:
                specs.append(txt[i:j + 1])
                i = j + 1
                continue
        i += 1
    return specs


def _count_tokens(items):
    counts = {}
    for tok in items:
        counts[tok] = counts.get(tok, 0) + 1
    return counts


def _has_renpy_pause_tag(val):
    if isinstance(val, (list, tuple)):
        for it in val:
            if _has_renpy_pause_tag(it):
                return True
        return False
    if not isinstance(val, (_TEXT_TYPE, bytes)):
        return False
    txt = _safe_text(val)
    if "{" not in txt:
        return False
    _, tags, _, _, _ = _parse_renpy_markup(txt)
    for tok in tags:
        parsed = _parse_renpy_tag_name(tok)
        if parsed is not None:
            is_close, name = parsed
            if not is_close and name in ("w", "p", "nw"):
                return True
    return False


def _parse_renpy_tag_name(tok):
    if len(tok) < 3 or tok[0] != "{" or tok[-1] != "}":
        return None
    inner = tok[1:-1].strip()
    if not inner or inner.startswith("#"):
        return None
    if inner.startswith("/"):
        is_close = True
        rest = inner[1:].strip()
    else:
        is_close = False
        rest = inner
    name = rest.split("=", 1)[0].strip()
    if not name:
        return None
    for ch in name:
        if not (ch.isalnum() or ch == "_"):
            return None
    return (is_close, name.lower())


def _paired_renpy_tag_names(tags):
    opens = set()
    closes = set()
    stack = []
    for tok in tags:
        parsed = _parse_renpy_tag_name(tok)
        if parsed is None:
            continue
        is_close, name = parsed
        if is_close:
            closes.add(name)
            if stack and stack[-1] == name:
                stack.pop()
            else:
                return set()
        else:
            opens.add(name)
            stack.append(name)
    if stack:
        return set()
    return opens.intersection(closes)


def _count_renpy_literal_escapes(txt):
    n = len(txt)
    i = 0
    lit_n = 0
    lit_r = 0
    lit_t = 0
    while i < n:
        ch = txt[i]
        if ch == "\\" and i + 1 < n:
            nxt = txt[i + 1]
            if nxt == "\\":
                i += 2
                continue
            if nxt == "n":
                lit_n += 1
                i += 2
                continue
            if nxt == "r":
                lit_r += 1
                i += 2
                continue
            if nxt == "t":
                lit_t += 1
                i += 2
                continue
        i += 1
    return (lit_n, lit_r, lit_t)


def _is_safe_renpy_translation(orig, tr):
    o_txt = _safe_text(orig)
    t_txt = _safe_text(tr)
    if not t_txt:
        return True
    o_n, o_r, o_t = _count_renpy_literal_escapes(o_txt)
    t_n, t_r, t_t = _count_renpy_literal_escapes(t_txt)
    if t_n > o_n or t_r > o_r or t_t > o_t:
        return False
    o_br, o_tg, o_ubr, o_utg, o_scb = _parse_renpy_markup(o_txt)
    t_br, t_tg, t_ubr, t_utg, t_scb = _parse_renpy_markup(t_txt)
    if (t_ubr and not o_ubr) or (t_utg and not o_utg) or (t_scb > o_scb):
        return False
    if _count_tokens(t_br) != _count_tokens(o_br):
        return False
    if _count_tokens(t_tg) != _count_tokens(o_tg):
        return False
    o_pct = _extract_python_format_specs(o_txt)
    t_pct = _extract_python_format_specs(t_txt)
    if _count_tokens(t_pct) != _count_tokens(o_pct):
        return False
    paired = _paired_renpy_tag_names(o_tg)
    if paired:
        stack = []
        for tok in t_tg:
            parsed = _parse_renpy_tag_name(tok)
            if parsed is None:
                continue
            is_close, name = parsed
            if name not in paired:
                continue
            if is_close:
                if stack and stack[-1] == name:
                    stack.pop()
                else:
                    return False
            else:
                stack.append(name)
        if stack:
            return False
    return True


def _register_interp_output_parts(parts, st):
    if not parts or len(parts) < 2:
        return
    non_ws = sum(len(p.strip()) for p in parts)
    if non_ws < 3:
        return
    anchor = max(parts, key=lambda p: len(p.strip()))
    anchor_s = anchor.strip()
    if len(anchor_s) < 2:
        return
    if not _HAS_LETTER_OR_CJK_RE.search(anchor_s) and not any(ch.isdigit() for ch in anchor_s):
        return
    key = tuple(parts)
    if key not in st["interp_output_seen"] and len(st["interp_output_res"]) < 4000:
        st["interp_output_seen"].add(key)
        rx = re.compile("^" + ".*?".join([re.escape(p) for p in parts]) + "$", re.DOTALL)
        st["interp_output_res"].append((anchor, rx))


def _register_translated_output(tv, state=None, orig=None):
    st = state if state is not None else _TRANS
    txt = _safe_text(tv)
    if not txt:
        return
    if orig is not None and _safe_text(orig) == txt:
        return
    exact_variants = [txt]
    if "[[" in txt:
        unesc = _unescape_renpy_double_brackets(txt)
        if unesc and unesc != txt:
            exact_variants.append(unesc)
    for v_txt in exact_variants:
        st["outputs"].add(v_txt)
        plain_v = _RENPY_TAG_ONLY_RE.sub("", v_txt.replace("{{", "\x00LB\x00")).replace("\x00LB\x00", "{{")
        if plain_v and plain_v != v_txt:
            st["outputs"].add(plain_v)
    # Split real interpolations ONLY on the pre-unescape text so literal
    # [[...] spans never become wildcard interpolation regexes.
    plain = _RENPY_TAG_ONLY_RE.sub("", txt.replace("{{", "\x00LB\x00")).replace("\x00LB\x00", "{{")
    seen_cand = set()
    for cand in (txt, plain):
        if not cand or cand in seen_cand:
            continue
        seen_cand.add(cand)
        if "[" in cand:
            parts = _split_renpy_interps(cand)
            if not parts or len(parts) < 2:
                continue
            _register_interp_output_parts(parts, st)
            if any("[[" in p for p in parts):
                u_parts = [_unescape_renpy_double_brackets(p) for p in parts]
                _register_interp_output_parts(u_parts, st)


def _is_known_translated_output(val):
    if not isinstance(val, (_TEXT_TYPE, bytes)) or not val:
        return False
    txt = _safe_text(val)
    if not txt:
        return False
    if txt in _TRANS["outputs"]:
        return True
    plain = _RENPY_TAG_ONLY_RE.sub("", txt.replace("{{", "\x00LB\x00")).replace("\x00LB\x00", "{{")
    if plain != txt and plain in _TRANS["outputs"]:
        return True
    for anchor, rx in _TRANS["interp_output_res"]:
        if anchor in txt and rx.match(txt):
            return True
        if plain != txt and anchor in plain and rx.match(plain):
            return True
    return False


def _has_exact_dict_override(val):
    if not isinstance(val, (_TEXT_TYPE, bytes)) or not val:
        return False
    txt = _safe_text(val)
    if not txt or txt in _TRANS["outputs"]:
        return False
    hit = _TRANS["dict"].get(txt)
    return bool(hit and hit != txt and _is_safe_renpy_translation(txt, hit))


def _record_custom_name(val):
    try:
        if not isinstance(val, (_TEXT_TYPE, bytes)):
            return False
        s = _safe_text(val).strip()
        if len(s) < 2 or len(s) > 40:
            return False
        if "\n" in s or "\r" in s:
            return False
        if not _HAS_LETTER_OR_CJK_RE.search(s):
            return False
        if _is_pure_renpy_interp_or_tags(s):
            return False
        low = s.lower()
        if low not in _TRANS["custom_names_lower"]:
            _TRANS["custom_names_lower"].add(low)
            _TRANS["custom_names"].append(s)
        return True
    except Exception:
        return False


def _record_cast_name(val):
    try:
        if not isinstance(val, (_TEXT_TYPE, bytes)):
            return False
        s = _safe_text(val).strip()
        if not s or len(s) > 48 or s.isdigit():
            return False
        if "\n" in s or "\r" in s:
            return False
        if not _HAS_LETTER_OR_CJK_RE.search(s):
            return False
        if _is_pure_renpy_interp_or_tags(s):
            return False
        low = s.lower()
        if low not in _TRANS["cast_names_lower"]:
            _TRANS["cast_names_lower"].add(low)
            _TRANS["cast_names"].append(s)
        return True
    except Exception:
        return False


def _is_say_label_style(style_val):
    if isinstance(style_val, (_TEXT_TYPE, bytes)):
        return _safe_text(style_val) == "say_label"
    if isinstance(style_val, (tuple, list)):
        for part in style_val:
            if isinstance(part, (_TEXT_TYPE, bytes)) and _safe_text(part) == "say_label":
                return True
    return False


def _is_renpy_predicting(r):
    try:
        disp = getattr(r, "display", None) if r is not None else None
        pred_mod = (getattr(disp, "predict", None) if disp is not None else None) or sys.modules.get("renpy.display.predict")
        if pred_mod is not None and bool(getattr(pred_mod, "predicting", False)):
            return True
    except Exception:
        pass
    return False


def _strip_balanced_outer_renpy_tag(txt):
    s = _safe_text(txt)
    if not s or not s.startswith("{"):
        return None
    n = len(s)
    prefix_parts = []
    suffix_parts = []
    start = 0
    end = n
    while start < end and s[start] == "{":
        close_idx = s.find("}", start + 1, end)
        if close_idx <= start + 1:
            break
        open_tok = s[start:close_idx + 1]
        inner_tok = open_tok[1:-1].strip()
        if not inner_tok or inner_tok.startswith("/") or inner_tok.startswith("{"):
            break
        # Extract tag name before '=' or ':' or whitespace
        m_name = re.match(r"^([A-Za-z_][A-Za-z0-9_]*)", inner_tok)
        if not m_name:
            break
        tag_name = m_name.group(1)
        close_tok = "{/" + tag_name + "}"
        # Scan balanced occurrences of tag_name inside [close_idx+1, end)
        pos = close_idx + 1
        depth = 1
        matched_close_start = -1
        while pos < end:
            next_open = s.find("{", pos, end)
            if next_open == -1:
                break
            next_close = s.find("}", next_open + 1, end)
            if next_close == -1:
                break
            tok_body = s[next_open + 1:next_close].strip()
            if tok_body == "/" + tag_name:
                depth -= 1
                if depth == 0:
                    matched_close_start = next_open
                    matched_close_end = next_close + 1
                    break
            elif re.match(r"^" + re.escape(tag_name) + r"(?:[=:\s]|$)", tok_body):
                depth += 1
            pos = next_close + 1
        if matched_close_start == -1 or matched_close_end != end:
            break
        prefix_parts.append(open_tok)
        suffix_parts.insert(0, close_tok)
        start = close_idx + 1
        end = matched_close_start
    if not prefix_parts:
        return None
    return ("".join(prefix_parts), s[start:end], "".join(suffix_parts))


def _strip_renpy_tags_keep_escaped(txt):
    if not txt:
        return ""
    s = _safe_text(txt)
    if "{" not in s:
        return s
    n = len(s)
    i = 0
    out = []
    while i < n:
        ch = s[i]
        if ch == "\\" and i + 1 < n and s[i + 1] in ("{", "}", "\\"):
            out.append(s[i:i + 2])
            i += 2
            continue
        if ch == "{" and i + 1 < n and s[i + 1] == "{":
            out.append("{{")
            i += 2
            continue
        if ch == "{":
            depth = 1
            j = i + 1
            while j < n and depth > 0:
                c2 = s[j]
                if c2 == "{":
                    depth += 1
                elif c2 == "}":
                    depth -= 1
                j += 1
            if depth == 0:
                i = j
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def _is_url_text(raw):
    low = _strip_renpy_tags_keep_escaped(raw).strip().lower()
    if not low:
        return False
    for pref in _URL_PREFIXES:
        if low.startswith(pref):
            return True
    return False


def _is_known_standalone_name(raw):
    low = _safe_text(raw).strip().lower()
    if not low:
        return False
    custom = _TRANS["custom_names_lower"]
    cast = _TRANS["cast_names_lower"]
    if not custom and not cast:
        return False
    if low in custom or low in cast:
        return True
    if "&" in low:
        parts = [p.strip() for p in low.split("&")]
        if len(parts) >= 2 and all(p and (p in custom or p in cast) for p in parts):
            return True
    return False


def _is_known_post_sub_literal(raw):
    ps = _TRANS["post_sub_dict"]
    if not ps:
        return False
    s = _safe_text(raw)
    if s in ps:
        return True
    if "[" in s:
        peeled = _strip_balanced_outer_renpy_tag(s)
        if peeled and peeled[1] in ps:
            return True
    return False


def _has_braces_in_bracket_span(s):
    n = len(s)
    i = 0
    while i < n:
        ch = s[i]
        if ch == "\\" and i + 1 < n and s[i + 1] in ("[", "]", "\\"):
            i += 2
            continue
        if ch == "[" and i + 1 < n and s[i + 1] == "[":
            i += 2
            continue
        if ch == "[":
            depth = 1
            j = i + 1
            saw_brace = False
            while j < n and depth > 0:
                c2 = s[j]
                if c2 == "[":
                    depth += 1
                elif c2 == "]":
                    depth -= 1
                elif c2 in ("{", "}"):
                    saw_brace = True
                j += 1
            if depth == 0 and saw_brace:
                return True
            i = j if depth == 0 else i + 1
            continue
        i += 1
    return False


def _is_pure_interp_text_arg(raw_text):
    s = None
    if isinstance(raw_text, (_TEXT_TYPE, bytes)):
        s = _safe_text(raw_text)
    elif isinstance(raw_text, (list, tuple)) and len(raw_text) == 1 and isinstance(raw_text[0], (_TEXT_TYPE, bytes)):
        s = _safe_text(raw_text[0])
    if s is None:
        return False
    if _is_known_post_sub_literal(s) or _has_braces_in_bracket_span(s):
        return False
    return _has_renpy_interp(s) and _is_pure_renpy_interp_or_tags(s)


def _should_skip_pure_interp_text(raw):
    txt = _safe_text(raw)
    stripped = txt.strip()
    if not stripped or stripped.isdigit():
        return True
    if _is_renpy_file_time_text(txt):
        return True
    if len(stripped) == 1 and ord(stripped) < 128:
        return True
    if "{a=edit:" in stripped or ('File "' in stripped and ("Exception:" in stripped or "line " in stripped)):
        return True
    tag_stripped = _strip_renpy_tags_keep_escaped(txt).strip()
    if not tag_stripped or tag_stripped.isdigit():
        return True
    if len(tag_stripped) == 1 and ord(tag_stripped) < 128:
        return True
    low = tag_stripped.lower()
    for pref in _URL_PREFIXES:
        if low.startswith(pref):
            return True
    if not _is_known_post_sub_literal(txt) and _is_pure_renpy_interp_or_tags(txt):
        return True
    if _is_known_standalone_name(tag_stripped):
        return True
    if not _HAS_LETTER_OR_CJK_RE.search(tag_stripped):
        return True
    return False


def _extract_single_text_str(val):
    if isinstance(val, (_TEXT_TYPE, bytes)):
        return (_safe_text(val), "str")
    if isinstance(val, list) and len(val) == 1 and isinstance(val[0], (_TEXT_TYPE, bytes)):
        return (_safe_text(val[0]), "list")
    if isinstance(val, tuple) and len(val) == 1 and isinstance(val[0], (_TEXT_TYPE, bytes)):
        return (_safe_text(val[0]), "tuple")
    return (None, None)


def _wrap_single_text_str(s, kind):
    if kind == "list":
        return [s]
    if kind == "tuple":
        return (s,)
    return s


def _has_hanzi(s):
    if not s:
        return False
    for ch in _safe_text(s):
        cp = ord(ch)
        if (0x4E00 <= cp <= 0x9FFF) or (0x3400 <= cp <= 0x4DBF):
            return True
    return False


def _has_kana(s):
    if not s:
        return False
    for ch in _safe_text(s):
        cp = ord(ch)
        if 0x3040 <= cp <= 0x30FF:
            return True
    return False


def _has_kana_hangul_cyrillic(s):
    if not s:
        return False
    for ch in _safe_text(s):
        cp = ord(ch)
        if (0x3040 <= cp <= 0x30FF) or (0xAC00 <= cp <= 0xD7AF) or (0x0400 <= cp <= 0x04FF):
            return True
    return False


def _recompute_dict_lang_hints(dict_obj=None):
    d = dict_obj if dict_obj is not None else _TRANS["dict"]
    zh_tr = 0
    kana_src = 0
    total = len(d)
    for k, v in d.items():
        if zh_tr < 3 and v != k and _has_hanzi(v) and not _has_kana(v):
            zh_tr += 1
        if kana_src < 3 and _has_kana(k):
            kana_src += 1
        if zh_tr >= 3 and kana_src >= 3:
            break
    _TRANS["dict_targets_zh"] = (zh_tr >= 3 or (total < 20 and zh_tr >= 1))
    _TRANS["dict_src_is_jp"] = (kana_src >= 3 or (total < 20 and kana_src >= 1))


def _is_pure_target_chinese(raw):
    if not _TRANS.get("dict_targets_zh", False) or _TRANS.get("dict_src_is_jp", False):
        return False
    txt = _safe_text(raw)
    stripped = _strip_renpy_real_tags_and_interps(txt, keep_escaped=True).strip()
    if not stripped or not _has_hanzi(stripped):
        return False
    if _has_kana_hangul_cyrillic(stripped):
        return False
    if len(_LATIN_WORD_RE.findall(stripped)) >= 2:
        return False
    return True


def _apply_pure_interp_post_sub(t_obj, r, capture=True):
    cur_val = getattr(t_obj, "text", None)
    cur_str, kind = _extract_single_text_str(cur_val)
    if cur_str is None:
        try:
            t_obj._okm_post_sub_orig = cur_val
            t_obj._okm_post_sub_tr = None
            t_obj._okm_applied_tr = None
        except Exception:
            pass
        return False
    if _should_skip_pure_interp_text(cur_str):
        try:
            t_obj._okm_post_sub_orig = cur_val
            t_obj._okm_post_sub_tr = None
            t_obj._okm_applied_tr = None
        except Exception:
            pass
        return False
    tr_str = (
        _translate_renpy_text_arg(cur_str, "renpy.text", True, True)
        if capture
        else _lookup_renpy_text_arg(cur_str, allow_post_sub=True)
    )
    if tr_str != cur_str:
        tr_val = _wrap_single_text_str(tr_str, kind)
        try:
            t_obj._okm_post_sub_orig = cur_val
            t_obj._okm_post_sub_tr = tr_val
            t_obj._okm_applied_tr = tr_val
            t_obj.text = tr_val
        except Exception:
            return False
        _apply_cjk_font_to_text(t_obj, tr_val, r)
        return True
    try:
        t_obj._okm_post_sub_orig = cur_val
        t_obj._okm_post_sub_tr = None
        t_obj._okm_applied_tr = None
    except Exception:
        pass
    return False


def _queue_capture(txt, ctx):
    if _is_pure_target_chinese(txt):
        return
    if _TRANS["capture"] and len(_TRANS["captured"]) < _TRANS["max_captured"] and txt not in _TRANS["captured_set"]:
        _TRANS["captured_set"].add(txt)
        _TRANS["captured"].append({"original": txt, "context": ctx})


def _lookup_text_only(raw, allow_post_sub=False):
    if not _TRANS["enabled"]:
        return raw
    txt = _safe_text(raw)
    stripped = txt.strip()
    if not stripped or stripped.isdigit() or txt in _TRANS["outputs"]:
        return raw
    if stripped.lower() in _TRANS["custom_names_lower"]:
        return raw
    if _is_renpy_file_time_text(txt):
        return raw
    if len(stripped) == 1 and ord(stripped) < 128:
        return raw
    if "{a=edit:" in stripped or ('File "' in stripped and ("Exception:" in stripped or "line " in stripped)):
        return raw
    if allow_post_sub:
        ps_hit = _TRANS["post_sub_dict"].get(txt)
        if ps_hit is not None:
            return ps_hit
    if _is_pure_renpy_interp_or_tags(stripped):
        return raw
    hit = _TRANS["dict"].get(txt)
    if hit and hit != txt and _is_safe_renpy_translation(txt, hit):
        return hit
    if _is_known_translated_output(txt):
        return raw
    if hit and _is_safe_renpy_translation(txt, hit):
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
            if _is_safe_renpy_translation(txt, out):
                _register_translated_output(out, orig=txt)
                return out
    return raw


def _translate_text(raw, ctx="renpy", allow_post_sub=False):
    if not _TRANS["enabled"]:
        return raw
    txt = _safe_text(raw)
    stripped = txt.strip()
    if not stripped or stripped.isdigit() or txt in _TRANS["outputs"]:
        return raw
    if stripped.lower() in _TRANS["custom_names_lower"]:
        return raw
    if _is_renpy_file_time_text(txt):
        return raw
    if len(stripped) == 1 and ord(stripped) < 128:
        return raw
    if "{a=edit:" in stripped or ('File "' in stripped and ("Exception:" in stripped or "line " in stripped)):
        return raw
    if allow_post_sub:
        ps_hit = _TRANS["post_sub_dict"].get(txt)
        if ps_hit is not None:
            _TRANS["hits"] += 1
            if ctx == "renpy.say":
                pre_orig = _TRANS["recent_escaped_pre_sub"].get(txt, txt)
                _record_recent_shown(pre_orig, ps_hit)
            return ps_hit
    if _is_pure_renpy_interp_or_tags(stripped):
        return raw
    hit = _TRANS["dict"].get(txt)
    if hit and hit != txt and _is_safe_renpy_translation(txt, hit):
        _TRANS["hits"] += 1
        if ctx == "renpy.say":
            _record_recent_shown(txt, hit)
        return hit
    if _is_known_translated_output(txt):
        return raw
    if hit and _is_safe_renpy_translation(txt, hit):
        _TRANS["hits"] += 1
        if ctx == "renpy.say":
            _record_recent_shown(txt, hit)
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
            if _is_safe_renpy_translation(txt, out):
                _register_translated_output(out, orig=txt)
                _TRANS["hits"] += 1
                if ctx == "renpy.say":
                    _record_recent_shown(txt, out)
                return out
    _TRANS["misses"] += 1
    if allow_post_sub and txt in _TRANS["recent_escaped_pre_sub"]:
        pre_orig = _TRANS["recent_escaped_pre_sub"][txt]
        if pre_orig not in _TRANS["dict"]:
            _queue_capture(pre_orig, ctx)
        return raw
    _queue_capture(txt, ctx)
    return raw


def _record_recent_shown(orig, translated):
    try:
        o = _safe_text(orig).strip()
        t = _safe_text(translated).strip()
        if not o or not t or o == t:
            return
        rs = _TRANS["recent_shown"]
        if rs and rs[-1]["original"] == orig:
            rs[-1]["translated"] = translated
            return
        rs.append({"original": orig, "translated": translated})
        if len(rs) > 3:
            del rs[:-3]
    except Exception:
        pass


def _is_untranslated_lookahead_candidate(raw):
    if raw is None:
        return False
    txt = _safe_text(raw)
    stripped = txt.strip()
    if (
        not stripped
        or stripped.isdigit()
        or _is_known_translated_output(txt)
        or _is_pure_renpy_interp_or_tags(stripped)
        or _is_renpy_file_time_text(txt)
        or _is_url_text(txt)
    ):
        return False
    if len(stripped) == 1 and ord(stripped) < 128:
        return False
    if "{a=edit:" in stripped or ('File "' in stripped and ("Exception:" in stripped or "line " in stripped)):
        return False
    hit = _TRANS["dict"].get(txt)
    if hit and _is_safe_renpy_translation(txt, hit):
        return False
    if _NUM_RE.search(txt):
        okey = _NUM_RE.sub("\x00N\x00", txt)
        if _TRANS["num_tpl"].get(okey):
            return False
    return True


def _apply_lookahead_config(params, prev_enabled, prev_capture):
    was_la_active = bool(prev_enabled) and bool(prev_capture) and _TRANS["lookahead_depth"] > 0
    was_pre_active = bool(prev_enabled) and bool(prev_capture) and bool(_TRANS["preload_scene"])
    preset = params.get("lookaheadPreset")
    if isinstance(preset, (_TEXT_TYPE, bytes)):
        p = _safe_text(preset).strip()
        if p in ("off", "light", "balanced", "aggressive"):
            _TRANS["lookahead_preset"] = p
            _TRANS["lookahead_depth"] = 0 if p == "off" else (5 if p == "light" else (25 if p == "aggressive" else 12))
            _TRANS["lookahead_branch_peek"] = 2 if p == "balanced" else (3 if p == "aggressive" else 0)
    if "lookaheadDepth" in params and params.get("lookaheadDepth") is not None:
        _TRANS["lookahead_depth"] = max(0, min(50, int(params.get("lookaheadDepth") or 0)))
    if "lookaheadBranchPeek" in params and params.get("lookaheadBranchPeek") is not None:
        _TRANS["lookahead_branch_peek"] = max(0, min(10, int(params.get("lookaheadBranchPeek") or 0)))
    prev_preload = _TRANS["preload_scene"]
    if "preloadScene" in params:
        _TRANS["preload_scene"] = bool(params.get("preloadScene"))
    if not _TRANS["enabled"] or not _TRANS["capture"] or _TRANS["lookahead_depth"] <= 0:
        if was_la_active or _TRANS["lookahead_queue"]:
            _TRANS["lookahead_queue"] = []
            _TRANS["lookahead_dirty"] = True
    if not _TRANS["enabled"] or not _TRANS["capture"] or not _TRANS["preload_scene"]:
        if was_pre_active or _TRANS["preload_queue"]:
            _TRANS["preload_queue"] = []
            _TRANS["preload_reset_pending"] = True
        _TRANS["last_preloaded_scene"] = ""
    elif not prev_preload and _TRANS["preload_scene"]:
        _maybe_preload_current_scene(force=True)


def _resolve_ast_speaker(who_expr, r):
    if who_expr is None:
        return None
    w = _safe_text(who_expr).strip()
    if not w:
        return None
    if (len(w) >= 2 and w[0] == '"' and w[-1] == '"') or (len(w) >= 2 and w[0] == "'" and w[-1] == "'"):
        return _resolve_renpy_active_lang(w[1:-1])
    store_obj = getattr(r, "store", None) if r is not None else None
    if store_obj is not None and re.match(r"^[A-Za-z_][A-Za-z0-9_]*$", w):
        try:
            ch = getattr(store_obj, w, None)
            nm = getattr(ch, "name", None) if ch is not None else None
            if isinstance(nm, (_TEXT_TYPE, bytes)) and nm:
                return _resolve_renpy_active_lang(_safe_text(nm))
        except Exception:
            pass
    return None


def _resolve_ast_say_what(node, script_obj, r):
    what = getattr(node, "what", None)
    if what is None:
        return None
    try:
        game_mod = getattr(r, "game", None) if r is not None else None
        prefs = getattr(game_mod, "preferences", None) if game_mod is not None else None
        lang = getattr(prefs, "language", None) if prefs is not None else None
        if lang and script_obj is not None:
            translator = getattr(script_obj, "translator", None)
            ident = getattr(node, "identifier", None)
            lang_map = getattr(translator, "language_translates", None) if translator is not None else None
            if ident and isinstance(lang_map, dict):
                tr_node = lang_map.get((ident, lang))
                if tr_node is not None:
                    blk = getattr(tr_node, "block", None)
                    if blk:
                        for sub in blk:
                            if sub.__class__.__name__ in ("Say", "TranslateSay") and getattr(sub, "what", None):
                                return _safe_text(sub.what)
                    elif getattr(tr_node, "what", None):
                        return _safe_text(tr_node.what)
    except Exception:
        pass
    return _resolve_renpy_active_lang(_safe_text(what))


def _renpy_block_has_narrative_or_flow(stmts):
    if not stmts:
        return False
    for st in stmts[:40]:
        cn = st.__class__.__name__
        if cn in ("Say", "TranslateSay", "Translate", "Menu", "Jump", "Call", "Return", "If", "While"):
            return True
    return False


def _walk_renpy_ast(start_node, script_obj, r, max_lines, base_dist, branch_peek, hops_left, visited, ret_stack, steps, out, out_seen, stop_filename=None):
    if start_node is None or max_lines <= 0:
        return 0
    namemap = getattr(script_obj, "namemap", None) if script_obj is not None else None
    if not isinstance(namemap, dict):
        namemap = {}
    active_lang = None
    try:
        game_mod = getattr(r, "game", None) if r is not None else None
        prefs = getattr(game_mod, "preferences", None) if game_mod is not None else None
        active_lang = getattr(prefs, "language", None) if prefs is not None else None
    except Exception:
        active_lang = None

    def _push(raw, ctx, dist):
        if raw is None:
            return
        txt = _safe_text(raw)
        if "[[" in txt:
            _record_recent_escaped_pre_sub(txt)
        if not _is_untranslated_lookahead_candidate(txt) or txt in out_seen:
            return
        out_seen.add(txt)
        out.append({"original": txt, "context": ctx, "distance": dist})

    lines_collected = 0
    node = start_node
    while node is not None and lines_collected < max_lines:
        steps[0] += 1
        if steps[0] > 600:
            break
        if stop_filename is not None:
            n_file = getattr(node, "filename", None)
            if n_file is not None and _safe_text(n_file) != stop_filename:
                break
        nid = getattr(node, "name", None)
        vkey = nid if nid is not None else id(node)
        if vkey in visited:
            break
        visited.add(vkey)

        cls_name = node.__class__.__name__
        if cls_name in ("Say", "TranslateSay"):
            node_lang = getattr(node, "language", None) if cls_name == "TranslateSay" else None
            if node_lang is not None and node_lang != active_lang:
                nxt = getattr(node, "next", None)
                node = nxt if nxt is not None else (ret_stack.pop() if ret_stack else None)
                continue
            who_str = _resolve_ast_speaker(getattr(node, "who", None), r)
            if who_str:
                _push(who_str, "renpy.who", base_dist + lines_collected + 1)
            what_str = _resolve_ast_say_what(node, script_obj, r)
            if what_str:
                lines_collected += 1
                _push(what_str, "renpy.say", base_dist + lines_collected)
            nxt = getattr(node, "next", None)
            node = nxt if nxt is not None else (ret_stack.pop() if ret_stack else None)
            continue

        if cls_name in ("Translate", "Label"):
            nxt = getattr(node, "next", None)
            if cls_name == "Translate":
                tr_lang = getattr(node, "language", None)
                if tr_lang != active_lang:
                    node = nxt if nxt is not None else (ret_stack.pop() if ret_stack else None)
                    continue
            blk = getattr(node, "block", None)
            if blk:
                if nxt is not None and getattr(blk[-1], "next", None) is None:
                    ret_stack.append(nxt)
                node = blk[0]
            else:
                node = nxt if nxt is not None else (ret_stack.pop() if ret_stack else None)
            continue

        if cls_name == "Menu":
            items = getattr(node, "items", None) or []
            choice_dist = base_dist + lines_collected + 1
            for item in items:
                if isinstance(item, (list, tuple)) and len(item) >= 1 and item[0]:
                    lbl = _resolve_renpy_active_lang(_safe_text(item[0]))
                    _push(lbl, "renpy.menu", choice_dist)
            if items:
                lines_collected += 1
            if branch_peek > 0 and hops_left > 0:
                for item in items:
                    if isinstance(item, (list, tuple)) and len(item) >= 3 and item[2]:
                        _walk_renpy_ast(
                            item[2][0], script_obj, r, branch_peek, base_dist + lines_collected,
                            0, hops_left - 1, set(visited), [], steps, out, out_seen, stop_filename
                        )
            break

        if cls_name == "If":
            entries = getattr(node, "entries", None) or []
            has_flow = False
            for ent in entries:
                if isinstance(ent, (list, tuple)) and len(ent) >= 2 and _renpy_block_has_narrative_or_flow(ent[1]):
                    has_flow = True
                    break
            if not has_flow:
                nxt = getattr(node, "next", None)
                node = nxt if nxt is not None else (ret_stack.pop() if ret_stack else None)
                continue
            if branch_peek > 0 and hops_left > 0:
                has_else = False
                for ent in entries:
                    if isinstance(ent, (list, tuple)) and len(ent) >= 2:
                        cond_s = _safe_text(ent[0]).strip() if ent[0] is not None else ""
                        if cond_s == "True":
                            has_else = True
                        if ent[1]:
                            _walk_renpy_ast(
                                ent[1][0], script_obj, r, branch_peek, base_dist + lines_collected,
                                0, hops_left - 1, set(visited), [], steps, out, out_seen, stop_filename
                            )
                nxt = getattr(node, "next", None)
                if not has_else and nxt is not None:
                    _walk_renpy_ast(
                        nxt, script_obj, r, branch_peek, base_dist + lines_collected,
                        0, hops_left - 1, set(visited), [], steps, out, out_seen, stop_filename
                    )
            break

        if cls_name == "While":
            if branch_peek > 0 and hops_left > 0:
                blk = getattr(node, "block", None)
                if blk:
                    _walk_renpy_ast(
                        blk[0], script_obj, r, branch_peek, base_dist + lines_collected,
                        0, hops_left - 1, set(visited), [], steps, out, out_seen, stop_filename
                    )
                nxt = getattr(node, "next", None)
                if nxt is not None:
                    _walk_renpy_ast(
                        nxt, script_obj, r, branch_peek, base_dist + lines_collected,
                        0, hops_left - 1, set(visited), [], steps, out, out_seen, stop_filename
                    )
            break

        if cls_name == "Jump":
            if getattr(node, "expression", False) or hops_left <= 0:
                break
            tgt = getattr(node, "target", None)
            tgt_node = namemap.get(tgt) if isinstance(tgt, (_TEXT_TYPE, bytes)) else None
            if tgt_node is None:
                break
            hops_left -= 1
            node = tgt_node
            continue

        if cls_name == "Call":
            if getattr(node, "expression", False) or hops_left <= 0:
                break
            lbl = getattr(node, "label", None)
            tgt_node = namemap.get(lbl) if isinstance(lbl, (_TEXT_TYPE, bytes)) else None
            if tgt_node is None:
                break
            nxt = getattr(node, "next", None)
            if nxt is not None:
                ret_stack.append(nxt)
            hops_left -= 1
            node = tgt_node
            continue

        if cls_name == "Return":
            if ret_stack:
                node = ret_stack.pop()
                continue
            break

        nxt = getattr(node, "next", None)
        node = nxt if nxt is not None else (ret_stack.pop() if ret_stack else None)

    return lines_collected


def _current_renpy_ast_node(r):
    if r is None:
        return None, None, None
    game_mod = getattr(r, "game", None)
    if game_mod is None:
        return None, None, None
    script_obj = getattr(game_mod, "script", None)
    namemap = getattr(script_obj, "namemap", None) if script_obj is not None else None
    if not isinstance(namemap, dict):
        return None, script_obj, None
    ctx_fn = getattr(game_mod, "context", None)
    ctx = ctx_fn() if callable(ctx_fn) else None
    cur_name = getattr(ctx, "current", None) if ctx is not None else None
    if cur_name is None:
        return None, script_obj, None
    node = namemap.get(cur_name)
    if isinstance(cur_name, (_TEXT_TYPE, bytes)):
        _TRANS["current_label"] = _safe_text(cur_name)
    elif node is not None and node.__class__.__name__ == "Label":
        _TRANS["current_label"] = _safe_text(getattr(node, "name", ""))
    return node, script_obj, cur_name


def _capture_renpy_lookahead(start_at_current=False):
    try:
        if not _TRANS["enabled"] or not _TRANS["capture"] or _TRANS["lookahead_depth"] <= 0:
            return
        r = _get_renpy()
        cur_node, script_obj, _ = _current_renpy_ast_node(r)
        if cur_node is None:
            return
        start_node = cur_node if start_at_current else getattr(cur_node, "next", None)
        if start_node is None:
            _TRANS["lookahead_queue"] = []
            _TRANS["lookahead_dirty"] = True
            return
        out = []
        out_seen = set()
        _walk_renpy_ast(
            start_node,
            script_obj,
            r,
            _TRANS["lookahead_depth"],
            0,
            _TRANS["lookahead_branch_peek"],
            8,
            set(),
            [],
            [0],
            out,
            out_seen,
            None,
        )
        _TRANS["lookahead_queue"] = out
        _TRANS["lookahead_dirty"] = True
    except Exception:
        pass


def _maybe_preload_current_scene(force=False):
    try:
        if not _TRANS["enabled"] or not _TRANS["capture"] or not _TRANS["preload_scene"]:
            return
        r = _get_renpy()
        cur_node, script_obj, _ = _current_renpy_ast_node(r)
        if cur_node is None:
            return
        cur_file = _safe_text(getattr(cur_node, "filename", ""))
        scene_key = "%s::%s" % (cur_file, _TRANS["current_label"])
        prev_scene = _TRANS["last_preloaded_scene"]
        if not force and scene_key == prev_scene:
            return
        _TRANS["last_preloaded_scene"] = scene_key
        if not force and prev_scene and prev_scene != scene_key:
            _TRANS["recent_shown"] = []
        out = []
        out_seen = set()
        _walk_renpy_ast(
            cur_node,
            script_obj,
            r,
            120,
            0,
            6,
            12,
            set(),
            [],
            [0],
            out,
            out_seen,
            cur_file if cur_file else None,
        )
        _TRANS["preload_queue"] = [
            {"original": it["original"], "context": it["context"]} for it in out
        ]
        _TRANS["preload_reset_pending"] = True
    except Exception:
        pass


_LATIN_WORD_RE = re.compile(r"[A-Za-z]{2,}")


def _screen_text_needs_capture(raw):
    if not raw:
        return False
    txt = _safe_text(raw)
    stripped = txt.strip()
    if (
        not stripped
        or stripped.isdigit()
        or _is_known_translated_output(txt)
        or txt in _TRANS["dict"]
        or txt in _TRANS["post_sub_dict"]
        or txt in _TRANS["recent_escaped_pre_sub"]
        or txt in _TRANS["captured_set"]
        or _is_pure_renpy_interp_or_tags(stripped)
        or _is_renpy_file_time_text(txt)
        or _is_url_text(txt)
    ):
        return False
    if len(stripped) == 1 and ord(stripped) < 128:
        return False
    if "{a=edit:" in stripped or ('File "' in stripped and ("Exception:" in stripped or "line " in stripped)):
        return False
    if _LATIN_WORD_RE.search(stripped):
        return True
    for ch in stripped:
        cp = ord(ch)
        if (0x3040 <= cp <= 0x30FF) or (0x0400 <= cp <= 0x04FF) or (0xAC00 <= cp <= 0xD7AF):
            return True
    return False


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
    txt = _safe_text(val)
    if "[" not in txt:
        return False
    return _split_renpy_interps(txt) is not None


_PUA_RANGES = (
    (0xE000, 0xF8FF),
    (0xF0000, 0xFFFFD),
    (0x100000, 0x10FFFD),
)

_SC_PROBE_CPS = (
    0x4EEC,  # 们
    0x8BF4,  # 说
    0x8FD9,  # 这
    0x4E3A,  # 为
    0x4E2A,  # 个
    0x8FC7,  # 过
    0x8FD8,  # 还
    0x7ECF,  # 经
    0x7ED9,  # 给
    0x8BA9,  # 让
    0x8C22,  # 谢
    0x6837,  # 样
    0x5173,  # 关
    0x5B9E,  # 实
    0x53D1,  # 发
    0x65F6,  # 时
    0x7535,  # 电
    0x6C49,  # 汉
    0x8BED,  # 语
    0x6B22,  # 欢
)

_RESCUE_PUNCT_CPS = set([
    0x00B7,  # ·
    0x2013,  # –
    0x2014,  # —
    0x2015,  # ―
    0x2018,  # ‘
    0x2019,  # ’
    0x201C,  # “
    0x201D,  # ”
    0x2022,  # •
    0x2026,  # …
    0x2032,  # ′
    0x2033,  # ″
    0x301C,  # 〜
])

_ORIG_CMAP_CACHE_MAX = 64
_VARIABLE_FONT_ATTRS = ("axis", "instance", "features", "font_features")
_EMOJI_FONT_PATTERNS = (
    "seguiemj",
    "twemoji",
    "emoji",
    "notocoloremoji",
    "noto color emoji",
    "applecoloremoji",
    "apple color emoji",
    "openmoji",
    "joypixels",
    "blobmoji",
)
_VALID_SFNT_VERSIONS = (b"\x00\x01\x00\x00", b"OTTO", b"true", b"typ1")


def _subtract_ranges(intervals, excludes):
    if not intervals or not excludes:
        return intervals
    out = []
    for s, e in intervals:
        cur_s = s
        for ex_s, ex_e in excludes:
            if ex_e < cur_s:
                continue
            if ex_s > e:
                break
            if ex_s > cur_s:
                out.append((cur_s, ex_s - 1))
            cur_s = ex_e + 1
            if cur_s > e:
                break
        if cur_s <= e:
            out.append((cur_s, e))
    return out


class _FontCmap(object):
    def __init__(self, intervals):
        self.intervals = intervals
        self.starts = [iv[0] for iv in intervals]

    def has(self, cp):
        idx = bisect.bisect_right(self.starts, cp) - 1
        return idx >= 0 and cp <= self.intervals[idx][1]


def _merge_intervals(intervals):
    if not intervals:
        return []
    intervals.sort()
    merged = [intervals[0]]
    for s, e in intervals[1:]:
        ls, le = merged[-1]
        if s <= le + 1:
            if e > le:
                merged[-1] = (ls, e)
        else:
            merged.append((s, e))
    return merged


def _parse_cmap_format12(data, so, intervals):
    if so + 16 > len(data):
        return False
    length, _lang, num_groups = struct.unpack_from(">III", data, so + 4)
    end_off = min(len(data), so + length) if length >= 16 else len(data)
    max_groups = (end_off - (so + 16)) // 12
    if num_groups > max_groups:
        num_groups = max_groups
    added = False
    pos = so + 16
    for _g in range(num_groups):
        sc, ec, sg = struct.unpack_from(">III", data, pos)
        pos += 12
        if sg == 0:
            sc += 1
        if sc <= ec:
            intervals.append((sc, ec))
            added = True
    return added


def _parse_cmap_format4(data, so, intervals):
    if so + 16 > len(data):
        return False
    length, _lang, seg_count_x2 = struct.unpack_from(">HHH", data, so + 2)
    if seg_count_x2 <= 0 or (seg_count_x2 & 1):
        return False
    seg_count = seg_count_x2 // 2
    sub_end = min(len(data), so + length) if length >= 16 else len(data)
    header_end = so + 16 + 4 * seg_count_x2
    if header_end > sub_end:
        return False
    fmt_arr = ">%dH" % seg_count
    fmt_sarr = ">%dh" % seg_count
    ends = struct.unpack_from(fmt_arr, data, so + 14)
    starts = struct.unpack_from(fmt_arr, data, so + 16 + seg_count_x2)
    deltas = struct.unpack_from(fmt_sarr, data, so + 16 + 2 * seg_count_x2)
    iro_base = so + 16 + 3 * seg_count_x2
    iros = struct.unpack_from(fmt_arr, data, iro_base)
    added = False
    for j in range(seg_count):
        s = starts[j]
        e = ends[j]
        d = deltas[j]
        ir = iros[j]
        if s > e:
            continue
        if ir == 0:
            miss = (-d) & 0xFFFF
            if s <= miss <= e:
                if s < miss:
                    intervals.append((s, miss - 1))
                    added = True
                if miss < e:
                    intervals.append((miss + 1, e))
                    added = True
            else:
                intervals.append((s, e))
                added = True
        else:
            iro_pos = iro_base + 2 * j
            run_start = None
            for c in range(s, e + 1):
                gp = iro_pos + ir + 2 * (c - s)
                if gp < 0 or gp + 2 > sub_end:
                    if run_start is not None:
                        intervals.append((run_start, c - 1))
                        added = True
                        run_start = None
                    break
                gid = struct.unpack_from(">H", data, gp)[0]
                if gid != 0 and ((gid + d) & 0xFFFF) != 0:
                    if run_start is None:
                        run_start = c
                else:
                    if run_start is not None:
                        intervals.append((run_start, c - 1))
                        added = True
                        run_start = None
            if run_start is not None:
                intervals.append((run_start, e))
                added = True
    return added


def _parse_sfnt_cmap_stream(fh, font_index=0, exclude_pua=False):
    if fh is None:
        return None
    can_seek = hasattr(fh, "seek") and hasattr(fh, "read")
    if can_seek and hasattr(fh, "seekable") and callable(fh.seekable):
        try:
            can_seek = bool(fh.seekable())
        except Exception:
            can_seek = False
    if not can_seek:
        raw = fh.read()
        if not raw:
            return None
        fh = io.BytesIO(raw)
    try:
        try:
            fh.seek(0)
        except Exception:
            raw = fh.read()
            if not raw:
                return None
            fh = io.BytesIO(raw)
            fh.seek(0)
        hdr = fh.read(12)
        if not hdr or len(hdr) < 12:
            return None
        sfnt_offset = 0
        if hdr[:4] == b"ttcf":
            _tag, _maj, _minv, num_fonts = struct.unpack(">4sHHI", hdr)
            if num_fonts <= 0 or font_index < 0 or font_index >= num_fonts:
                return None
            fh.seek(12 + 4 * font_index)
            off_raw = fh.read(4)
            if len(off_raw) < 4:
                return None
            sfnt_offset = struct.unpack(">I", off_raw)[0]
        elif font_index != 0:
            return None
        fh.seek(sfnt_offset)
        sfnt_hdr = fh.read(12)
        if len(sfnt_hdr) < 12:
            return None
        sfnt_ver, num_tables, _sr, _es, _rs = struct.unpack(">4sHHHH", sfnt_hdr)
        if sfnt_ver not in _VALID_SFNT_VERSIONS or num_tables <= 0 or num_tables > 256:
            return None
        dir_raw = fh.read(num_tables * 16)
        if len(dir_raw) < num_tables * 16:
            return None
        cmap_off = 0
        cmap_len = 0
        for i in range(num_tables):
            tag, _cs, off, length = struct.unpack_from(">4sIII", dir_raw, i * 16)
            if tag == b"cmap":
                cmap_off = off
                cmap_len = length
                break
        if cmap_len < 4:
            return None
        fh.seek(cmap_off)
        data = fh.read(cmap_len)
        if not data or len(data) < 4:
            return None
        _cver, nsub = struct.unpack_from(">HH", data, 0)
        if 4 + 8 * nsub > len(data):
            nsub = (len(data) - 4) // 8
        f12_offsets = []
        f4_offsets = []
        for i in range(nsub):
            pid, eid, so = struct.unpack_from(">HHI", data, 4 + 8 * i)
            if so + 2 > len(data):
                continue
            fmt = struct.unpack_from(">H", data, so)[0]
            if fmt == 12 and (pid, eid) in ((3, 10), (0, 4), (0, 6)):
                f12_offsets.append(so)
            elif fmt == 4 and (pid, eid) in ((3, 1), (0, 3), (0, 2), (0, 1), (0, 0)):
                f4_offsets.append(so)
        intervals = []
        for so in f12_offsets:
            _parse_cmap_format12(data, so, intervals)
        for so in f4_offsets:
            _parse_cmap_format4(data, so, intervals)
        if not intervals:
            return None
        merged = _merge_intervals(intervals)
        if exclude_pua:
            merged = _subtract_ranges(merged, _PUA_RANGES)
        if not merged:
            return None
        return _FontCmap(merged)
    except Exception:
        return None


def _parse_sfnt_cmap_path(path, font_index=0, exclude_pua=False):
    if not path or not os.path.isfile(path):
        return None
    fh = None
    try:
        fh = open(path, "rb")
        return _parse_sfnt_cmap_stream(fh, font_index=font_index, exclude_pua=exclude_pua)
    except Exception:
        return None
    finally:
        if fh is not None:
            try:
                fh.close()
            except Exception:
                pass


def _split_font_index(fn):
    txt = _safe_text(fn)
    at = txt.find("@")
    if at > 0:
        prefix = txt[:at]
        if prefix.isdigit():
            return int(prefix), txt[at + 1:]
    return 0, txt


def _font_is_sc_capable(cmap):
    if cmap is None:
        return False
    for cp in _SC_PROBE_CPS:
        if not cmap.has(cp):
            return False
    return True


def _is_cjk_cp(cp):
    return (
        (0x2E80 <= cp <= 0x2FDF)
        or (0x3000 <= cp <= 0x33FF)
        or (0x3400 <= cp <= 0x4DBF)
        or (0x4E00 <= cp <= 0x9FFF)
        or (0xF900 <= cp <= 0xFAFF)
        or (0xFE30 <= cp <= 0xFE4F)
        or (0xFF00 <= cp <= 0xFFEF)
        or (0x20000 <= cp <= 0x2CEAF)
        or (0x2CEB0 <= cp <= 0x2EBEF)
        or (0x2F800 <= cp <= 0x2FA1F)
        or (0x30000 <= cp <= 0x323AF)
    )


def _is_rescue_punctuation_cp(cp):
    if cp in _RESCUE_PUNCT_CPS:
        return True
    if cp <= 0xFFFF:
        try:
            cat = unicodedata.category(_UNICH(cp))
            if cat and cat[0] == "P":
                return True
        except Exception:
            pass
    return False


def _is_cluster_extender_cp(cp):
    if 0xFE00 <= cp <= 0xFE0F:
        return True
    if 0xE0100 <= cp <= 0xE01EF:
        return True
    if 0x1F3FB <= cp <= 0x1F3FF:
        return True
    if cp <= 0xFFFF:
        try:
            cat = unicodedata.category(_UNICH(cp))
            if cat in ("Mn", "Mc", "Me"):
                return True
        except Exception:
            pass
    return False


def _decode_codepoint(s, i, n):
    cp = ord(s[i])
    if 0xD800 <= cp <= 0xDBFF and i + 1 < n:
        low = ord(s[i + 1])
        if 0xDC00 <= low <= 0xDFFF:
            return 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00), i + 2
    return cp, i + 1


def _iter_clusters(s):
    """Yield (cluster_str, base_cp, render_cps, is_ws) keeping Py2.7 surrogate pairs,
    combining marks, variation selectors, skin tones, and ZWJ sequences intact."""
    n = len(s)
    i = 0
    while i < n:
        start = i
        base_cp, i = _decode_codepoint(s, i, n)
        render_cps = [base_cp]
        while i < n:
            next_cp, next_i = _decode_codepoint(s, i, n)
            if next_cp == 0x200D:
                i = next_i
                if i < n:
                    join_cp, i = _decode_codepoint(s, i, n)
                    render_cps.append(join_cp)
                    continue
                break
            if _is_cluster_extender_cp(next_cp):
                i = next_i
                if not (0xFE00 <= next_cp <= 0xFE0F) and not (0xE0100 <= next_cp <= 0xE01EF):
                    render_cps.append(next_cp)
                continue
            break
        cl_str = s[start:i]
        is_ws = (
            len(cl_str) == 1
            and len(render_cps) == 1
            and base_cp <= 0xFFFF
            and _UNICH(base_cp).isspace()
        )
        yield cl_str, base_cp, render_cps, is_ws


def _cmap_has_cluster(cmap, base_cp, render_cps):
    if cmap is None:
        return False
    for cp in render_cps:
        if not cmap.has(cp):
            return False
    return True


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
        _TRANS["orig_loader_load"] = orig_load
        def hooked_load(name, *args, **kwargs):
            if _is_okm_font_name(name) and _TRANS["cjk_font_path"]:
                return open(_TRANS["cjk_font_path"], "rb")
            return orig_load(name, *args, **kwargs)
        loader.load = hooked_load
    if hasattr(loader, "load_core"):
        orig_load_core = loader.load_core
        _TRANS["orig_loader_load_core"] = orig_load_core
        def hooked_load_core(name, *args, **kwargs):
            if _is_okm_font_name(name) and _TRANS["cjk_font_path"]:
                return open(_TRANS["cjk_font_path"], "rb")
            return orig_load_core(name, *args, **kwargs)
        loader.load_core = hooked_load_core
    if hasattr(loader, "loadable"):
        orig_loadable = loader.loadable
        _TRANS["orig_loader_loadable"] = orig_loadable
        def hooked_loadable(name, *args, **kwargs):
            if _is_okm_font_name(name) and _TRANS["cjk_font_path"]:
                return True
            return orig_loadable(name, *args, **kwargs)
        loader.loadable = hooked_loadable
    if hasattr(loader, "transfn"):
        orig_transfn = loader.transfn
        _TRANS["orig_loader_transfn"] = orig_transfn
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


def _get_renpy_font_mod(r):
    text_pkg = getattr(r, "text", None) if r is not None else None
    return (getattr(text_pkg, "font", None) if text_pkg is not None else None) or sys.modules.get("renpy.text.font")


def _get_renpy_text_mod(r):
    text_pkg = getattr(r, "text", None) if r is not None else None
    return (getattr(text_pkg, "text", None) if text_pkg is not None else None) or sys.modules.get("renpy.text.text")


def _safe_getattr(obj, name, default=None):
    if obj is None:
        return default
    try:
        return getattr(obj, name)
    except Exception:
        return default


def _safe_hasattr(obj, name):
    if obj is None:
        return False
    name_txt = _safe_text(name) if isinstance(name, (_TEXT_TYPE, bytes)) else ""
    is_dunder = len(name_txt) >= 4 and name_txt.startswith("__") and name_txt.endswith("__")
    if not is_dunder:
        if type(obj).__name__ == "Persistent":
            try:
                d = _safe_getattr(obj, "__dict__", None)
                if isinstance(d, dict):
                    return name in d
            except Exception:
                return False
        try:
            cls_hasattr = _safe_getattr(type(obj), "_hasattr", None)
            if callable(cls_hasattr):
                return bool(cls_hasattr(obj, name))
        except Exception:
            pass
    try:
        getattr(obj, name)
        return True
    except Exception:
        return False


def _get_renpy_export(r, name, default=None):
    if r is None:
        return default
    exp_mod = _safe_getattr(r, "exports", None) or sys.modules.get("renpy.exports")
    if exp_mod is not None:
        val = _safe_getattr(exp_mod, name, None)
        if val is not None:
            return val
    val = _safe_getattr(r, name, None)
    if val is not None:
        return val
    return default


def _get_renpy_version_str(r):
    if r is None:
        return "Unavailable"
    v = _get_renpy_export(r, "version_string", None)
    if v is None:
        v = _get_renpy_export(r, "version", None)
    if v is None:
        return "Ren'Py"
    try:
        return _safe_text(v() if callable(v) else v)
    except Exception:
        return "Ren'Py"


def _cp_to_text(cp):
    if cp <= 0xFFFF or sys.maxunicode > 0xFFFF:
        return _UNICH(cp)
    cp -= 0x10000
    return _UNICH(0xD800 + (cp >> 10)) + _UNICH(0xDC00 + (cp & 0x3FF))


def _get_style_emoji_fonts(r):
    fonts = []
    if r is None:
        return fonts
    try:
        style_mod = _safe_getattr(r, "style", None) or sys.modules.get("renpy.style")
        styles_dict = _safe_getattr(style_mod, "styles", None) if style_mod is not None else None
        if isinstance(styles_dict, dict):
            ordered_styles = []
            if "default" in styles_dict:
                ordered_styles.append(styles_dict["default"])
            for s_name, s_obj in list(styles_dict.items()):
                if s_name != "default":
                    ordered_styles.append(s_obj)
            for s_obj in ordered_styles:
                props = _safe_getattr(s_obj, "properties", None)
                if not isinstance(props, (list, tuple)):
                    continue
                for p in props:
                    if not isinstance(p, dict):
                        continue
                    for k, v in p.items():
                        if isinstance(k, (_TEXT_TYPE, bytes)) and _safe_text(k).endswith("emoji_font"):
                            if isinstance(v, (_TEXT_TYPE, bytes)) and v:
                                vt = _safe_text(v)
                                if vt not in fonts:
                                    fonts.append(vt)
    except Exception:
        pass
    if not fonts:
        for holder in (_safe_getattr(r, "store", None), r):
            if holder is None:
                continue
            style_obj = _safe_getattr(holder, "style", None)
            if style_obj is None or type(style_obj).__name__ == "StyleManager":
                continue
            try:
                st_dict = _safe_getattr(style_obj, "__dict__", None)
                if isinstance(st_dict, dict) and "emoji_font" in st_dict:
                    ef = st_dict["emoji_font"]
                    if isinstance(ef, (_TEXT_TYPE, bytes)) and ef:
                        ef_t = _safe_text(ef)
                        if ef_t not in fonts:
                            fonts.append(ef_t)
            except Exception:
                pass
    return fonts


def _get_style_emoji_font(r):
    fonts = _get_style_emoji_fonts(r)
    return fonts[0] if fonts else None


def _is_emoji_font_name(fn, r=None):
    if not isinstance(fn, (_TEXT_TYPE, bytes)) or not fn:
        return False
    txt = _safe_text(fn).replace("\\", "/")
    low = txt.lower()
    for pat in _EMOJI_FONT_PATTERNS:
        if pat in low:
            return True
    for style_ef in _get_style_emoji_fonts(r):
        ef_norm = style_ef.replace("\\", "/").lower()
        if low == ef_norm or os.path.basename(low) == os.path.basename(ef_norm):
            return True
    return False


def _resolve_font_spec(fn, seg, r):
    txt = _safe_text(fn)
    bold = bool(getattr(seg, "bold", False)) if seg is not None else False
    italic = bool(getattr(seg, "italic", False)) if seg is not None else False
    cfg = _safe_getattr(r, "config", None) if r is not None else None
    fnm = _safe_getattr(cfg, "font_name_map", None) if cfg is not None else None
    if isinstance(fnm, dict):
        seen = set([txt])
        for _hop in range(8):
            if txt in fnm and isinstance(fnm[txt], (_TEXT_TYPE, bytes)):
                nxt = _safe_text(fnm[txt])
                if nxt in seen:
                    break
                seen.add(nxt)
                txt = nxt
            else:
                break
    font_mod = _get_renpy_font_mod(r)
    frm_sources = (
        _safe_getattr(cfg, "font_replacement_map", None) if cfg is not None else None,
        _safe_getattr(font_mod, "font_replacement_map", None) if font_mod is not None else None,
    )
    for frm in frm_sources:
        if not isinstance(frm, dict):
            continue
        repl = frm.get((txt, bold, italic))
        if repl is None:
            repl = frm.get((txt.lower(), bold, italic))
        if isinstance(repl, (tuple, list)) and len(repl) >= 1 and isinstance(repl[0], (_TEXT_TYPE, bytes)):
            txt = _safe_text(repl[0])
            break
        elif isinstance(repl, (_TEXT_TYPE, bytes)) and repl:
            txt = _safe_text(repl)
            break
    return _split_font_index(txt)


def _open_font_unhooked(font_name, r):
    if not font_name:
        return None
    if _is_okm_font_name(font_name) and _TRANS["cjk_font_path"]:
        if os.path.isfile(_TRANS["cjk_font_path"]):
            return open(_TRANS["cjk_font_path"], "rb")
        return None
    loader = getattr(r, "loader", None) if r is not None else None
    orig_load = _TRANS.get("orig_loader_load") or (getattr(loader, "load", None) if loader is not None else None)
    orig_transfn = _TRANS.get("orig_loader_transfn") or (getattr(loader, "transfn", None) if loader is not None else None)
    if callable(orig_load):
        try:
            fh = orig_load(font_name, directory="fonts")
            if fh is not None:
                return fh
        except TypeError:
            try:
                fh = orig_load(font_name)
                if fh is not None:
                    return fh
            except Exception:
                pass
        except Exception:
            pass
        try:
            fh = orig_load(font_name)
            if fh is not None:
                return fh
        except Exception:
            pass
    if callable(orig_transfn):
        try:
            p = orig_transfn(font_name)
            if p and isinstance(p, (_TEXT_TYPE, bytes)):
                p_txt = _safe_text(p)
                if os.path.isfile(p_txt):
                    return open(p_txt, "rb")
        except Exception:
            pass
    if os.path.isfile(font_name):
        try:
            return open(font_name, "rb")
        except Exception:
            pass
    cfg = _safe_getattr(r, "config", None) if r is not None else None
    searchpath = _safe_getattr(cfg, "searchpath", None) if cfg is not None else None
    basedir = _safe_getattr(cfg, "basedir", None) if cfg is not None else None
    basedir_txt = _safe_text(basedir) if isinstance(basedir, (_TEXT_TYPE, bytes)) and basedir else ""
    if isinstance(searchpath, (list, tuple)):
        for base in searchpath:
            if not isinstance(base, (_TEXT_TYPE, bytes)):
                continue
            b_txt = _safe_text(base)
            bases = [b_txt]
            if basedir_txt and b_txt and not os.path.isabs(b_txt):
                bases.insert(0, os.path.join(basedir_txt, b_txt))
            for b_eff in bases:
                for cand in (os.path.join(b_eff, font_name), os.path.join(b_eff, "fonts", font_name)):
                    if os.path.isfile(cand):
                        try:
                            return open(cand, "rb")
                        except Exception:
                            pass
    win_cand = os.path.join("C:/Windows/Fonts", font_name)
    if os.path.isfile(win_cand):
        try:
            return open(win_cand, "rb")
        except Exception:
            pass
    return None


def _get_cjk_cmap():
    cjk_path = _TRANS.get("cjk_font_path")
    if not cjk_path:
        return None
    if _TRANS.get("cjk_cmap_path") != cjk_path:
        _TRANS["cjk_cmap"] = _parse_sfnt_cmap_path(cjk_path, font_index=0, exclude_pua=True)
        _TRANS["cjk_cmap_path"] = cjk_path
    return _TRANS.get("cjk_cmap")


def _get_orig_font_cmap(fn, seg, r):
    if not isinstance(fn, (_TEXT_TYPE, bytes)) or not fn:
        return None
    font_index, font_name = _resolve_font_spec(fn, seg, r)
    cache_key = (font_name.replace("\\", "/"), font_index)
    cache = _TRANS["orig_cmap_cache"]
    if cache_key in cache:
        return cache[cache_key]
    cmap = None
    fh = _open_font_unhooked(font_name, r)
    if fh is not None:
        try:
            cmap = _parse_sfnt_cmap_stream(fh, font_index=font_index, exclude_pua=False)
        finally:
            try:
                fh.close()
            except Exception:
                pass
    if cmap is None and _is_renpy_predicting(r):
        return None
    order = _TRANS["orig_cmap_order"]
    if len(cache) >= _ORIG_CMAP_CACHE_MAX and order:
        evict_key = order.pop(0)
        cache.pop(evict_key, None)
    cache[cache_key] = cmap
    order.append(cache_key)
    return cmap


def _lookup_registered_image_font(fn, seg, r):
    if not isinstance(fn, (_TEXT_TYPE, bytes)) or not fn:
        return False, None
    font_mod = _get_renpy_font_mod(r)
    img_fonts = getattr(font_mod, "image_fonts", None) if font_mod is not None else None
    if not isinstance(img_fonts, dict) or not img_fonts:
        return False, None
    _idx, resolved_name = _resolve_font_spec(fn, seg, r)
    raw_name = _safe_text(fn)
    size = getattr(seg, "size", None) if seg is not None else None
    bold = bool(getattr(seg, "bold", False)) if seg is not None else False
    italic = bool(getattr(seg, "italic", False)) if seg is not None else False
    for cand_fn in (resolved_name, resolved_name.lower(), raw_name, raw_name.lower()):
        key = (cand_fn, size, bold, italic)
        if key in img_fonts:
            return True, img_fonts[key]
    low_targets = (resolved_name.lower(), raw_name.lower())
    for k, val in img_fonts.items():
        if isinstance(k, tuple) and len(k) >= 1 and isinstance(k[0], (_TEXT_TYPE, bytes)):
            if _safe_text(k[0]).lower() in low_targets:
                return True, val
        elif isinstance(k, (_TEXT_TYPE, bytes)):
            if _safe_text(k).lower() in low_targets:
                return True, val
    return False, None


_IMAGE_FONT_ZERO_WIDTH_CPS = set([0x200B, 0x200C, 0x200D, 0x2060, 0xFEFF])


def _image_font_supports_char(img_font_obj, cl_str, base_cp):
    if base_cp in _IMAGE_FONT_ZERO_WIDTH_CPS:
        return True
    if img_font_obj is None:
        return None
    saw_non_empty = False
    for attr in ("width", "offsets", "advance", "chars", "glyphs", "widths", "characters"):
        table = _safe_getattr(img_font_obj, attr, None)
        if isinstance(table, (dict, set, frozenset)):
            if not table:
                continue
            saw_non_empty = True
            if cl_str in table or base_cp in table:
                return True
            if base_cp <= 0xFFFF and _UNICH(base_cp) in table:
                return True
            return False
        if attr in ("chars", "characters") and isinstance(table, (_TEXT_TYPE, list, tuple)):
            if not table:
                continue
            saw_non_empty = True
            if cl_str in table or base_cp in table:
                return True
            if base_cp <= 0xFFFF and _UNICH(base_cp) in table:
                return True
            return False
    return None if not saw_non_empty else False


def _is_font_group_obj(obj):
    return obj is not None and type(obj).__name__ == "FontGroup"


def _resolve_effective_font(orig_font, r):
    tf = orig_font
    cfg = _safe_getattr(r, "config", None) if r is not None else None
    fnm = _safe_getattr(cfg, "font_name_map", None) if cfg is not None else None
    if isinstance(tf, (_TEXT_TYPE, bytes)) and isinstance(fnm, dict):
        cur = _safe_text(tf)
        seen = set([cur])
        for _hop in range(8):
            if cur not in fnm:
                break
            nxt = fnm[cur]
            if _is_font_group_obj(nxt):
                tf = nxt
                break
            if isinstance(nxt, (_TEXT_TYPE, bytes)):
                nxt_txt = _safe_text(nxt)
                if nxt_txt in seen:
                    break
                seen.add(nxt_txt)
                cur = nxt_txt
            else:
                break
        if not _is_font_group_obj(tf):
            tf = cur
    if r is not None:
        game = _safe_getattr(r, "game", None)
        prefs = _safe_getattr(game, "preferences", None) if game is not None else None
        ft_name = _safe_getattr(prefs, "font_transform", None) if prefs is not None else None
        ft_map = _safe_getattr(cfg, "font_transforms", None) if cfg is not None else None
        if ft_name is not None and isinstance(ft_map, dict):
            ft_func = ft_map.get(ft_name)
            if callable(ft_func):
                try:
                    new_tf = ft_func(tf)
                    if new_tf is not None:
                        tf = new_tf
                except Exception:
                    pass
    return tf


def _resolve_font_group_leaf(fg, cp, depth=0):
    if fg is None or depth >= 4:
        return None, cp
    fg_char_map = getattr(fg, "char_map", None)
    if isinstance(fg_char_map, dict) and cp in fg_char_map:
        try:
            cp = int(fg_char_map[cp])
        except Exception:
            pass
    subfn = None
    fg_map = getattr(fg, "map", None)
    if isinstance(fg_map, dict):
        if cp in fg_map:
            subfn = fg_map[cp]
        elif None in fg_map:
            subfn = fg_map[None]
    elif isinstance(fg_map, (list, tuple)):
        for entry in fg_map:
            if not isinstance(entry, (list, tuple)) or len(entry) < 3:
                continue
            st, en, cand_fn = entry[0], entry[1], entry[2]
            if st is None:
                st = 0
            if en is None:
                en = 0x10FFFF
            if st <= cp <= en:
                subfn = cand_fn
                break
    if subfn is None:
        fg_default = getattr(fg, "default", None)
        if fg_default is not None:
            subfn = fg_default
    if _is_font_group_obj(subfn):
        return _resolve_font_group_leaf(subfn, cp, depth + 1)
    return subfn, cp


def _lookup_font_group_font(fg, cp):
    subfn, _mapped_cp = _resolve_font_group_leaf(fg, cp, 0)
    return subfn


def _make_cjk_segment_clone(seg, cjk_tok):
    clone = copy.copy(seg)
    clone.font = cjk_tok
    for vf_attr in _VARIABLE_FONT_ATTRS:
        if hasattr(clone, vf_attr):
            setattr(clone, vf_attr, None)
    return clone


def _classify_font_profile(fn, seg, r):
    _idx, resolved_name = _resolve_font_spec(fn, seg, r)
    is_img, img_obj = _lookup_registered_image_font(fn, seg, r)
    is_emoji = _is_emoji_font_name(resolved_name, r) or _is_emoji_font_name(fn, r)
    is_icon = (not is_emoji) and (_is_icon_font_name(resolved_name) or _is_icon_font_name(fn))
    orig_cmap = None if is_img else _get_orig_font_cmap(fn, seg, r)
    is_sc = (not is_img and not is_emoji and not is_icon and _font_is_sc_capable(orig_cmap))
    return {
        "name": fn,
        "is_img": is_img,
        "img_obj": img_obj,
        "is_emoji": is_emoji,
        "is_icon": is_icon,
        "is_sc": is_sc,
        "orig_cmap": orig_cmap,
    }


def _choose_run_target(profile, cl_str, base_cp, render_cps, cjk_cmap, has_cjk_run):
    if profile["is_img"]:
        sup = _image_font_supports_char(profile["img_obj"], cl_str, base_cp)
        if sup is True:
            return "orig"
        if sup is False:
            return "cjk"
        if _is_cjk_cp(base_cp) and (cjk_cmap is None or _cmap_has_cluster(cjk_cmap, base_cp, render_cps)):
            return "cjk"
        return "orig"
    if profile["is_emoji"]:
        orig_cmap = profile["orig_cmap"]
        if orig_cmap is None:
            return "orig"
        if orig_cmap.has(base_cp):
            return "orig"
        if _is_cjk_cp(base_cp) and _cmap_has_cluster(cjk_cmap, base_cp, render_cps):
            return "cjk"
        return "orig"
    if profile["is_icon"]:
        orig_cmap = profile["orig_cmap"]
        if _is_cjk_cp(base_cp) and (orig_cmap is None or not orig_cmap.has(base_cp)):
            if cjk_cmap is None or _cmap_has_cluster(cjk_cmap, base_cp, render_cps):
                return "cjk"
        return "orig"
    if profile["is_sc"]:
        orig_cmap = profile["orig_cmap"]
        if not orig_cmap.has(base_cp) and _is_cjk_cp(base_cp) and _cmap_has_cluster(cjk_cmap, base_cp, render_cps):
            return "cjk"
        return "orig"
    orig_cmap = profile["orig_cmap"]
    if has_cjk_run:
        if cjk_cmap is None:
            return "cjk" if _is_cjk_cp(base_cp) else "orig"
        if _cmap_has_cluster(cjk_cmap, base_cp, render_cps):
            return "cjk"
        return "orig"
    if orig_cmap is not None and not orig_cmap.has(base_cp):
        if _is_rescue_punctuation_cp(base_cp) and _cmap_has_cluster(cjk_cmap, base_cp, render_cps):
            return "cjk"
    return "orig"


def _emit_subsegment_runs(seg, orig_subsegment, cjk_tok, runs):
    out = []
    for target, text_part in runs:
        if not text_part:
            continue
        if target == "cjk":
            out.append((_make_cjk_segment_clone(seg, cjk_tok), text_part))
        else:
            out.extend(orig_subsegment(seg, text_part))
    return out


def _plan_font_group_subsegments(seg, s, fg, orig_subsegment, cjk_tok, cjk_cmap, r):
    clusters = list(_iter_clusters(s))
    if not clusters:
        return orig_subsegment(seg, s)
    sub_profiles = {}
    mapped_list = []
    sub_has_cjk = {}
    for cl_str, base_cp, render_cps, is_ws in clusters:
        subfn, mapped_cp = _resolve_font_group_leaf(fg, base_cp, 0)
        mapped_list.append((subfn, mapped_cp))
        if subfn is None:
            continue
        if not isinstance(subfn, (_TEXT_TYPE, bytes)):
            continue
        prof = sub_profiles.get(subfn)
        if prof is None:
            prof = _classify_font_profile(subfn, seg, r)
            sub_profiles[subfn] = prof
        if not prof["is_img"] and not prof["is_emoji"] and not prof["is_icon"] and not prof["is_sc"]:
            if _is_cjk_cp(mapped_cp) and (cjk_cmap is None or _cmap_has_cluster(cjk_cmap, mapped_cp, [mapped_cp] if mapped_cp != base_cp else render_cps)):
                sub_has_cjk[subfn] = True
    runs = []
    for idx, (cl_str, base_cp, render_cps, is_ws) in enumerate(clusters):
        subfn, mapped_cp = mapped_list[idx]
        if subfn is None:
            target = "cjk"
        elif _is_okm_font_name(subfn):
            target = "cjk"
        elif not isinstance(subfn, (_TEXT_TYPE, bytes)):
            target = "orig"
        else:
            prof = sub_profiles[subfn]
            if is_ws and runs and not prof["is_img"]:
                prev_target = runs[-1][0]
                target = prev_target
            else:
                eff_cl = _cp_to_text(mapped_cp) if mapped_cp != base_cp else cl_str
                eff_render = [mapped_cp] if mapped_cp != base_cp else render_cps
                target = _choose_run_target(
                    prof, eff_cl, mapped_cp, eff_render, cjk_cmap, bool(sub_has_cjk.get(subfn))
                )
        emit_str = _cp_to_text(mapped_cp) if (target == "cjk" and mapped_cp != base_cp) else cl_str
        if runs and runs[-1][0] == target:
            runs[-1] = (target, runs[-1][1] + emit_str)
        else:
            runs.append((target, emit_str))
    if len(runs) == 1 and runs[0][0] == "orig":
        return orig_subsegment(seg, s)
    return _emit_subsegment_runs(seg, orig_subsegment, cjk_tok, runs)


def _smart_subsegment(seg, s, orig_subsegment, r):
    if not _TRANS["enabled"] or not s or not isinstance(s, (_TEXT_TYPE, bytes)):
        return orig_subsegment(seg, s)
    if isinstance(s, bytes):
        try:
            s_u = s.decode("utf-8")
        except Exception:
            return orig_subsegment(seg, s)
    else:
        s_u = s
    if not s_u:
        return orig_subsegment(seg, s)
    cjk_tok = _TRANS.get("cjk_font_token")
    if not cjk_tok:
        return orig_subsegment(seg, s)
    orig_font = getattr(seg, "font", None)
    if not orig_font or _is_okm_font_name(orig_font):
        return orig_subsegment(seg, s)
    cjk_cmap = _get_cjk_cmap()
    effective_font = _resolve_effective_font(orig_font, r)
    if _is_font_group_obj(effective_font):
        return _plan_font_group_subsegments(seg, s_u, effective_font, orig_subsegment, cjk_tok, cjk_cmap, r)
    if not isinstance(effective_font, (_TEXT_TYPE, bytes)):
        return orig_subsegment(seg, s)
    if _is_okm_font_name(effective_font):
        return orig_subsegment(seg, s)
    clusters = list(_iter_clusters(s_u))
    if not clusters:
        return orig_subsegment(seg, s)
    profile = _classify_font_profile(effective_font, seg, r)
    has_cjk_run = False
    if not profile["is_img"] and not profile["is_emoji"] and not profile["is_icon"] and not profile["is_sc"]:
        for _cl_str, base_cp, render_cps, _is_ws in clusters:
            if _is_cjk_cp(base_cp) and (cjk_cmap is None or _cmap_has_cluster(cjk_cmap, base_cp, render_cps)):
                has_cjk_run = True
                break
    runs = []
    for cl_str, base_cp, render_cps, is_ws in clusters:
        if is_ws and runs and not profile["is_img"]:
            target = runs[-1][0]
        elif is_ws and has_cjk_run and not profile["is_img"] and (cjk_cmap is None or _cmap_has_cluster(cjk_cmap, base_cp, render_cps)):
            target = "cjk"
        else:
            target = _choose_run_target(profile, cl_str, base_cp, render_cps, cjk_cmap, has_cjk_run)
        if runs and runs[-1][0] == target:
            runs[-1] = (target, runs[-1][1] + cl_str)
        else:
            runs.append((target, cl_str))
    if len(runs) == 1 and runs[0][0] == "orig":
        return orig_subsegment(seg, s)
    return _emit_subsegment_runs(seg, orig_subsegment, cjk_tok, runs)


def _uninstall_legacy_font_get_hooks(r):
    if not _TRANS["font_hooked"]:
        return
    orig_get_font = _TRANS.get("orig_get_font")
    if orig_get_font is None:
        return
    font_mod = _get_renpy_font_mod(r)
    text_mod = _get_renpy_text_mod(r)
    if font_mod is not None:
        font_mod.get_font = orig_get_font
    if text_mod is not None:
        cur_t_gf = getattr(text_mod, "get_font", None)
        if cur_t_gf is not None and getattr(cur_t_gf, "__name__", "") == "hooked_get_font":
            text_mod.get_font = orig_get_font
    _TRANS["font_hooked"] = False


def _install_text_segment_hook(r):
    if _TRANS["subsegment_hooked"] or r is None:
        return _TRANS["subsegment_hooked"]
    text_mod = _get_renpy_text_mod(r)
    ts_cls = getattr(text_mod, "TextSegment", None) if text_mod is not None else None
    if ts_cls is None or not hasattr(ts_cls, "subsegment"):
        return False
    orig_subsegment = ts_cls.subsegment
    def hooked_subsegment(self, s):
        try:
            items = list(_smart_subsegment(self, s, orig_subsegment, r))
        except Exception:
            items = orig_subsegment(self, s)
        for item in items:
            yield item
    ts_cls.subsegment = hooked_subsegment
    _TRANS["subsegment_hooked"] = True
    _uninstall_legacy_font_get_hooks(r)
    return True


def _install_font_get_hooks(r):
    if _TRANS["font_hooked"] or _TRANS["subsegment_hooked"] or r is None:
        return
    font_mod = _get_renpy_font_mod(r)
    text_mod = _get_renpy_text_mod(r)
    if font_mod is None or not hasattr(font_mod, "get_font"):
        return
    _TRANS["font_hooked"] = True
    orig_get_font = font_mod.get_font
    _TRANS["orig_get_font"] = orig_get_font
    def hooked_get_font(fn, *args, **kwargs):
        if _TRANS["enabled"] and _TRANS["cjk_font_token"]:
            if isinstance(fn, (_TEXT_TYPE, bytes)):
                if not _is_icon_font_name(fn) and not _is_emoji_font_name(fn, r):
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
        if not _install_text_segment_hook(r):
            _install_font_get_hooks(r)
        cfg = getattr(r, "config", None)
        if cfg is not None:
            sp = getattr(cfg, "searchpath", None)
            if isinstance(sp, list) and "C:/Windows/Fonts" not in sp:
                sp.append("C:/Windows/Fonts")
    return token


def _apply_cjk_font_to_text(text_obj, rendered, r):
    style = getattr(text_obj, "style", None)
    if style is None:
        return
    if _TRANS["subsegment_hooked"]:
        if hasattr(text_obj, "_okm_orig_font"):
            try:
                style.font = text_obj._okm_orig_font
                delattr(text_obj, "_okm_orig_font")
            except Exception:
                pass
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
                    text_obj._okm_orig_font = _safe_getattr(style, "font", None)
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


def _translate_renpy_text_arg(text_arg, ctx="renpy.text", capture=True, allow_post_sub=False):
    if isinstance(text_arg, (list, tuple)):
        changed = False
        out_list = []
        for item in text_arg:
            if isinstance(item, (_TEXT_TYPE, bytes)):
                tr_item = _translate_renpy_text_arg(item, ctx, capture, allow_post_sub)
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
    if _is_renpy_file_time_text(text_arg):
        return text_arg
    tr = _translate_text(text_arg, ctx, allow_post_sub) if capture else _lookup_text_only(text_arg, allow_post_sub)
    if tr != text_arg:
        return tr
    txt = _safe_text(text_arg)
    peeled = _strip_balanced_outer_renpy_tag(txt)
    if peeled:
        prefix, inner, suffix = peeled
        tr_inner = _translate_text(inner, ctx, allow_post_sub) if capture else _lookup_text_only(inner, allow_post_sub)
        if tr_inner != inner:
            wrapped = prefix + _safe_text(tr_inner) + suffix
            _register_translated_output(wrapped, orig=txt)
            return wrapped
    return text_arg


def _lookup_renpy_text_arg(text_arg, allow_post_sub=False):
    return _translate_renpy_text_arg(text_arg, "renpy.lookup", False, allow_post_sub)


def _is_main_thread():
    try:
        if hasattr(threading, "main_thread"):
            return threading.current_thread() is threading.main_thread()
        return isinstance(threading.current_thread(), threading._MainThread)
    except Exception:
        return False


def _get_renpy_interface(r):
    if r is None:
        return None
    game = getattr(r, "game", None)
    iface = getattr(game, "interface", None) if game is not None else None
    if iface is not None:
        return iface
    disp = getattr(r, "display", None)
    core = getattr(disp, "core", None) if disp is not None else None
    return getattr(core, "interface", None) if core is not None else None


def _run_main_thread_only(fn, *args, **kwargs):
    if _is_main_thread():
        fn(*args, **kwargs)
        return True
    renpy = _get_renpy()
    invoker = _get_renpy_export(renpy, "invoke_in_main_thread", None) if renpy is not None else None
    iface = _get_renpy_interface(renpy)
    if callable(invoker) and iface is not None:
        invoker(fn, *args, **kwargs)
        return True
    return False


_MAIN_RPC_LOCK = threading.Lock()
_MAIN_RPC_QUEUE = []


def _drain_main_rpc_queue():
    while True:
        with _MAIN_RPC_LOCK:
            if not _MAIN_RPC_QUEUE:
                return
            task = _MAIN_RPC_QUEUE.pop(0)
            if task["cancelled"]:
                continue
            task["running"] = True
        try:
            task["res"] = task["fn"]()
        except Exception as exc:
            task["err"] = exc
        finally:
            with _MAIN_RPC_LOCK:
                task["done"] = True
                task["ev"].set()


def _call_on_renpy_main_thread(fn, timeout=3.0):
    if _is_main_thread():
        return fn()
    r = _get_renpy()
    pump_ok = _install_periodic_pump(r)
    iface = _get_renpy_interface(r)
    invoker = _get_renpy_export(r, "invoke_in_main_thread", None) if r is not None else None
    if not (pump_ok or (callable(invoker) and iface is not None)):
        return fn()

    task = {
        "fn": fn,
        "ev": threading.Event(),
        "done": False,
        "running": False,
        "cancelled": False,
        "res": None,
        "err": None,
    }
    with _MAIN_RPC_LOCK:
        _MAIN_RPC_QUEUE.append(task)
    try:
        _run_main_thread_only(_drain_main_rpc_queue)
    except Exception:
        pass
    task["ev"].wait(timeout)
    with _MAIN_RPC_LOCK:
        if not task["done"]:
            if not task["running"]:
                task["cancelled"] = True
                raise RuntimeError("Ren'Py main thread timed out")
            need_extra_wait = True
        else:
            need_extra_wait = False
    if need_extra_wait:
        task["ev"].wait(2.0)
        with _MAIN_RPC_LOCK:
            if not task["done"]:
                raise RuntimeError("Ren'Py main thread timed out")
    if task["err"] is not None:
        raise task["err"]
    return task["res"]


def _install_periodic_pump(r):
    if r is None:
        return False
    cfg = getattr(r, "config", None)
    cbs = getattr(cfg, "periodic_callbacks", None) if cfg is not None else None
    if isinstance(cbs, list):
        if _okm_periodic_pump not in cbs:
            cbs.append(_okm_periodic_pump)
        _TRANS["periodic_installed"] = True
        return True
    return False


def _text_equals(cur_val, desired_val):
    if cur_val == desired_val:
        return True
    if isinstance(cur_val, (list, tuple)) and len(cur_val) == 1 and cur_val[0] == desired_val:
        return True
    return False


def _extract_strings_from_text_val(val):
    if isinstance(val, (_TEXT_TYPE, bytes)):
        return [_safe_text(val)]
    if isinstance(val, (list, tuple)):
        out = []
        for item in val:
            if isinstance(item, (_TEXT_TYPE, bytes)):
                out.append(_safe_text(item))
        return out
    return []


_INTERNAL_SKIP_SCREENS = set([
    "_console",
    "_trace_screen",
    "_exception",
    "_exception_actions",
    "_parse_errors",
    "_developer",
    "_inspector",
    "_style_inspector",
    "_variable_viewer",
    "_image_attributes",
    "_missing_images",
    "_image_location_picker",
    "_image_location_picker_image",
    "_image_load_log",
    "_translation_identifier",
    "_filename_and_line",
    "_performance",
    "_bubble_editor",
    "_bubble_window_area_editor",
    "_translation_info",
    "_auto_voice",
])
_CONSOLE_SCREEN_NAMES = _INTERNAL_SKIP_SCREENS


def _get_renpy_input_cls(r=None):
    if r is None:
        r = _get_renpy()
    disp = getattr(r, "display", None) if r is not None else None
    beh = (getattr(disp, "behavior", None) if disp is not None else None) or sys.modules.get("renpy.display.behavior")
    return getattr(beh, "Input", None) if beh is not None else None


def _is_renpy_input_widget(obj, r=None):
    if obj is None:
        return False
    input_cls = _get_renpy_input_cls(r)
    if input_cls is not None:
        try:
            if isinstance(obj, input_cls):
                return True
        except Exception:
            pass
    try:
        mro = getattr(type(obj), "__mro__", ())
        for base in mro:
            if getattr(base, "__name__", "") == "Input":
                mod = getattr(base, "__module__", "") or ""
                if mod.endswith(".behavior") or mod == "behavior" or callable(getattr(obj, "update_text", None)):
                    return True
    except Exception:
        pass
    return False


def _normalize_screen_name(sn):
    if isinstance(sn, (list, tuple)):
        if not sn:
            return ""
        sn = sn[0]
    if sn is None:
        return ""
    return _safe_text(sn)


def _is_console_screen_obj(node):
    if node is None:
        return False
    try:
        sn = _normalize_screen_name(getattr(node, "screen_name", None))
        if sn in _CONSOLE_SCREEN_NAMES:
            return True
    except Exception:
        pass
    try:
        scr = getattr(node, "screen", None)
        if scr is not None:
            sn2 = _normalize_screen_name(getattr(scr, "screen_name", None))
            if sn2 in _CONSOLE_SCREEN_NAMES:
                return True
            if _normalize_screen_name(getattr(scr, "name", None)) in _CONSOLE_SCREEN_NAMES:
                return True
    except Exception:
        pass
    try:
        scope = getattr(node, "scope", None)
        if isinstance(scope, dict):
            sn3 = _normalize_screen_name(scope.get("screen_name"))
            if sn3 in _CONSOLE_SCREEN_NAMES:
                return True
            sp = scope.get("style_prefix")
            if sp is not None and _safe_text(sp) in _CONSOLE_SCREEN_NAMES:
                return True
    except Exception:
        pass
    try:
        scr = getattr(node, "screen", None)
        s_scope = getattr(scr, "scope", None) if scr is not None else None
        if isinstance(s_scope, dict):
            sn4 = _normalize_screen_name(s_scope.get("screen_name"))
            if sn4 in _CONSOLE_SCREEN_NAMES:
                return True
            sp2 = s_scope.get("style_prefix")
            if sp2 is not None and _safe_text(sp2) in _CONSOLE_SCREEN_NAMES:
                return True
    except Exception:
        pass
    try:
        sp_attr = getattr(node, "style_prefix", None)
        if sp_attr is not None and _safe_text(sp_attr) in _CONSOLE_SCREEN_NAMES:
            return True
    except Exception:
        pass
    try:
        style_obj = getattr(node, "style", None)
        sp_style = getattr(style_obj, "prefix", None) if style_obj is not None else None
        if sp_style is not None and _safe_text(sp_style) in _CONSOLE_SCREEN_NAMES:
            return True
    except Exception:
        pass
    return False


def _is_in_console_screen(r):
    if r is None:
        return False
    try:
        disp_pkg = getattr(r, "display", None)
        scr_mod = (getattr(disp_pkg, "screen", None) if disp_pkg is not None else None) or sys.modules.get("renpy.display.screen")
        cur_scr = getattr(scr_mod, "current_screen", None) if scr_mod is not None else None
        if callable(cur_scr):
            cur_scr = cur_scr()
        if cur_scr is not None and _is_console_screen_obj(cur_scr):
            return True
    except Exception:
        pass
    try:
        cur_fn = _get_renpy_export(r, "current_screen", None)
        if callable(cur_fn):
            cs = cur_fn()
            if cs is not None and _is_console_screen_obj(cs):
                return True
    except Exception:
        pass
    return False


def _extract_input_bound_vars(obj, scope=None, dict_only=False):
    bound = set()
    if obj is None:
        return bound
    try:
        cls_names = [getattr(b, "__name__", "") for b in getattr(type(obj), "__mro__", ())]
    except Exception:
        cls_names = [getattr(type(obj), "__name__", "")]
    if not dict_only:
        try:
            if "ScreenVariableInputValue" in cls_names or "VariableInputValue" in cls_names:
                var_name = getattr(obj, "variable", None)
                if isinstance(var_name, (_TEXT_TYPE, bytes)):
                    vn = _safe_text(var_name)
                    if vn:
                        bound.add(vn)
        except Exception:
            pass
        try:
            if "FieldInputValue" in cls_names:
                field_name = getattr(obj, "field", None)
                if isinstance(field_name, (_TEXT_TYPE, bytes)):
                    fn = _safe_text(field_name)
                    if fn:
                        bound.add(fn)
        except Exception:
            pass
    try:
        if "DictInputValue" in cls_names:
            target_dict = getattr(obj, "dict", None)
            key_name = getattr(obj, "key", None)
            if scope is not None and target_dict is scope and isinstance(key_name, (_TEXT_TYPE, bytes)):
                kn = _safe_text(key_name)
                if kn:
                    bound.add(kn)
    except Exception:
        pass
    return bound


def _read_input_value_text(inp, r=None):
    try:
        val_obj = getattr(inp, "value", None)
        if val_obj is not None:
            cls_names = [getattr(b, "__name__", "") for b in getattr(type(val_obj), "__mro__", ())]
            if "VariableInputValue" in cls_names:
                var_name = getattr(val_obj, "variable", None)
                store_obj = getattr(r, "store", None) if r is not None else None
                if store_obj is not None and isinstance(var_name, (_TEXT_TYPE, bytes)):
                    v = getattr(store_obj, _safe_text(var_name), None)
                    if isinstance(v, (_TEXT_TYPE, bytes)):
                        return v
            elif "FieldInputValue" in cls_names:
                target_obj = getattr(val_obj, "object", None)
                field_name = getattr(val_obj, "field", None)
                if target_obj is not None and isinstance(field_name, (_TEXT_TYPE, bytes)):
                    v = getattr(target_obj, _safe_text(field_name), None)
                    if isinstance(v, (_TEXT_TYPE, bytes)):
                        return v
            if hasattr(val_obj, "get_text") and callable(val_obj.get_text):
                gt = val_obj.get_text()
                if isinstance(gt, (_TEXT_TYPE, bytes)):
                    return gt
    except Exception:
        pass
    try:
        content = getattr(inp, "content", None)
        if isinstance(content, (_TEXT_TYPE, bytes)):
            return content
    except Exception:
        pass
    return None


def _track_committed_inputs(live_inputs, r):
    state_map = _TRANS["input_editable_state"]
    live_ids = set()
    for inp in (live_inputs or []):
        try:
            if getattr(inp, "mask", None):
                continue
            iid = id(inp)
            live_ids.add(iid)
            editable = bool(getattr(inp, "editable", False))
            edit_text = _safe_text(getattr(inp, "edit_text", "") or "")
            was_editable = state_map.get(iid, False)
            state_map[iid] = editable
            if editable or edit_text:
                # Never record half-typed intermediate prefixes while actively editing or composing IME.
                continue
            val_obj = getattr(inp, "value", None)
            cls_names = [getattr(b, "__name__", "") for b in getattr(type(val_obj), "__mro__", ())] if val_obj is not None else []
            is_persistent_val = ("VariableInputValue" in cls_names) or ("FieldInputValue" in cls_names)
            if was_editable or is_persistent_val:
                committed = _read_input_value_text(inp, r)
                if committed is not None:
                    _record_custom_name(committed)
        except Exception:
            pass
    if len(state_map) > 128:
        for k in list(state_map.keys()):
            if k not in live_ids:
                state_map.pop(k, None)


def _has_active_input(live_inputs):
    for inp in (live_inputs or []):
        try:
            if bool(getattr(inp, "editable", False)):
                return True
        except Exception:
            pass
        try:
            if bool(getattr(inp, "edit_text", "")):
                return True
        except Exception:
            pass
    return False


def _iter_displayable_children(node):
    out = []
    try:
        child = getattr(node, "child", None)
        if child is not None:
            out.append(child)
    except Exception:
        pass
    try:
        disp_child = getattr(node, "displayable", None)
        if disp_child is not None:
            out.append(disp_child)
    except Exception:
        pass
    for seq_attr in ("children", "contents"):
        try:
            seq = getattr(node, seq_attr, None)
            if isinstance(seq, (list, tuple)):
                out.extend(seq)
        except Exception:
            pass
    try:
        widgets = getattr(node, "widgets", None)
        if isinstance(widgets, dict):
            out.extend(widgets.values())
    except Exception:
        pass
    return out


def _collect_live_tree_state(r):
    live_screens = []
    tree_texts = []
    live_inputs = []
    screen_bound_vars = {}
    screen_scopes = {}
    screen_roots = []
    screen_node_owner = {}
    input_nodes = {}
    child_edges = {}
    console_excluded_ids = set()
    unresolved_input_vals = []
    seen_ids = set()
    queue = []

    def _add_bound_var_map(owner_id, bound_set):
        if owner_id is None or not bound_set:
            return
        cur = screen_bound_vars.get(owner_id)
        if cur is None:
            cur = set()
            screen_bound_vars[owner_id] = cur
        cur.update(bound_set)

    def _mark_console_subtree(root_node, edge_map=None):
        if root_node is None:
            return
        c_queue = [root_node]
        c_idx = 0
        while c_idx < len(c_queue) and len(console_excluded_ids) < 2000:
            c_node = c_queue[c_idx]
            c_idx += 1
            if c_node is None:
                continue
            cid = id(c_node)
            if cid in console_excluded_ids:
                continue
            console_excluded_ids.add(cid)
            if hasattr(c_node, "set_text") and callable(getattr(c_node, "set_text", None)):
                try:
                    c_node._okm_skip_translate = True
                except Exception:
                    pass
            for ch in _iter_displayable_children(c_node):
                if ch is None:
                    continue
                if id(ch) not in console_excluded_ids:
                    if id(ch) in screen_node_owner and not _is_console_screen_obj(ch):
                        continue
                    c_queue.append(ch)
            if edge_map is not None:
                for ch in (edge_map.get(cid) or ()):
                    if ch is None:
                        continue
                    if id(ch) not in console_excluded_ids:
                        if id(ch) in screen_node_owner and not _is_console_screen_obj(ch):
                            continue
                        c_queue.append(ch)

    def _push(obj, depth, owner_screen_id=None):
        if obj is None or depth > 24 or len(seen_ids) >= 600:
            return
        oid = id(obj)
        if oid in console_excluded_ids or oid in seen_ids:
            return
        seen_ids.add(oid)
        queue.append((obj, depth, owner_screen_id))

    get_screen_fn = _get_renpy_export(r, "get_screen", None)
    if callable(get_screen_fn):
        for cname in _CONSOLE_SCREEN_NAMES:
            try:
                cs = get_screen_fn(cname)
                if cs is not None:
                    _mark_console_subtree(cs)
            except Exception:
                pass

    disp_pkg = getattr(r, "display", None)
    scr_mod = (getattr(disp_pkg, "screen", None) if disp_pkg is not None else None) or sys.modules.get("renpy.display.screen")
    cur_scr = getattr(scr_mod, "current_screen", None) if scr_mod is not None else None
    if callable(cur_scr):
        try:
            cur_scr = cur_scr()
        except Exception:
            cur_scr = None
    if cur_scr is not None:
        if _is_console_screen_obj(cur_scr):
            _mark_console_subtree(cur_scr)
        else:
            _push(cur_scr, 0, None)

    if callable(get_screen_fn):
        for sname in (
            "input",
            "say",
            "choice",
            "confirm",
            "notify",
            "load",
            "save",
            "navigation",
            "preferences",
            "main_menu",
            "game_menu",
            "quick_menu",
            "nvl",
        ):
            try:
                _push(get_screen_fn(sname), 0, None)
            except Exception:
                pass

    text_pkg = getattr(r, "text", None)
    text_mod = (getattr(text_pkg, "text", None) if text_pkg is not None else None) or sys.modules.get("renpy.text.text")
    text_cls = getattr(text_mod, "Text", None) if text_mod is not None else None

    def _drain_queue():
        q_idx = 0
        while q_idx < len(queue):
            node, depth, owner_screen_id = queue[q_idx]
            q_idx += 1
            nid = id(node)
            if nid in console_excluded_ids or _is_console_screen_obj(node):
                if _is_console_screen_obj(node):
                    _mark_console_subtree(node, child_edges)
                continue
            cur_owner_id = owner_screen_id
            try:
                node_scope = getattr(node, "scope", None)
                if isinstance(node_scope, dict):
                    scr_obj = node
                    scr_scope = node_scope
                else:
                    scr_candidate = getattr(node, "screen", None)
                    cand_scope = getattr(scr_candidate, "scope", None) if scr_candidate is not None else None
                    if isinstance(cand_scope, dict):
                        scr_obj = scr_candidate
                        scr_scope = cand_scope
                    else:
                        scr_obj = None
                        scr_scope = None
                if scr_obj is not None and scr_scope is not None:
                    live_screens.append(node)
                    cur_owner_id = id(scr_obj)
                    screen_scopes[cur_owner_id] = scr_scope
                    screen_roots.append((cur_owner_id, node))
                    screen_node_owner[nid] = cur_owner_id
                    screen_node_owner[id(scr_obj)] = cur_owner_id
                    for sv in scr_scope.values():
                        _add_bound_var_map(cur_owner_id, _extract_input_bound_vars(sv, scr_scope))
                    kw_val = scr_scope.get("_kwargs")
                    if isinstance(kw_val, dict):
                        for kv in kw_val.values():
                            _add_bound_var_map(cur_owner_id, _extract_input_bound_vars(kv, scr_scope))
            except Exception:
                pass
            if _is_renpy_input_widget(node, r):
                live_inputs.append(node)
                input_nodes[nid] = node
                try:
                    val_obj = getattr(node, "value", None)
                    if val_obj is not None:
                        owner_scope = screen_scopes.get(cur_owner_id) if cur_owner_id is not None else None
                        bound = _extract_input_bound_vars(val_obj, owner_scope)
                        if bound and cur_owner_id is not None:
                            _add_bound_var_map(cur_owner_id, bound)
                        elif owner_scope is None:
                            unresolved_input_vals.append(val_obj)
                except Exception:
                    pass
                continue
            try:
                is_text = (text_cls is not None and isinstance(node, text_cls)) or (
                    hasattr(node, "text") and callable(getattr(node, "set_text", None))
                )
                if is_text:
                    tree_texts.append(node)
            except Exception:
                pass
            children = _iter_displayable_children(node)
            if children:
                child_edges[nid] = children
            if depth >= 24 or len(seen_ids) >= 600:
                continue
            for ch in children:
                _push(ch, depth + 1, cur_owner_id)
        del queue[:]

    # Drain active screens and their descendants first so scene_lists cannot starve them at the 600-node cap
    _drain_queue()

    game = getattr(r, "game", None)
    contexts = []
    ctx_list = getattr(game, "contexts", None) if game is not None else None
    if isinstance(ctx_list, (list, tuple)):
        contexts.extend(ctx_list)
    ctx_fn = getattr(game, "context", None) if game is not None else None
    cur_ctx = ctx_fn() if callable(ctx_fn) else None
    if cur_ctx is not None and cur_ctx not in contexts:
        contexts.append(cur_ctx)

    for ctx_obj in contexts:
        scene_lists = getattr(ctx_obj, "scene_lists", None)
        if scene_lists is None:
            continue
        if hasattr(scene_lists, "get_all_displayables"):
            try:
                for d in (scene_lists.get_all_displayables() or []):
                    _push(d, 0, None)
            except Exception:
                pass
        for layer_attr in ("layers", "transient_layers"):
            layers = getattr(scene_lists, layer_attr, None)
            if isinstance(layers, dict):
                for layer_items in layers.values():
                    if not isinstance(layer_items, (list, tuple)):
                        continue
                    for sle in layer_items:
                        _push(getattr(sle, "displayable", sle), 0, None)

    _drain_queue()

    if console_excluded_ids:
        live_screens = [n for n in live_screens if id(n) not in console_excluded_ids]
        tree_texts = [n for n in tree_texts if id(n) not in console_excluded_ids]
        live_inputs = [n for n in live_inputs if id(n) not in console_excluded_ids]
        screen_roots = [pair for pair in screen_roots if id(pair[1]) not in console_excluded_ids and pair[0] not in console_excluded_ids]

    if screen_roots and input_nodes:
        for sid, snode in screen_roots:
            s_scope = screen_scopes.get(sid)
            if s_scope is None:
                continue
            p_seen = set([id(snode)])
            p_queue = list(child_edges.get(id(snode)) or _iter_displayable_children(snode))
            p_idx = 0
            while p_idx < len(p_queue) and len(p_seen) < 600:
                ch = p_queue[p_idx]
                p_idx += 1
                if ch is None:
                    continue
                cid = id(ch)
                if cid in p_seen or cid in console_excluded_ids:
                    continue
                if cid in screen_node_owner and screen_node_owner[cid] != sid:
                    continue
                p_seen.add(cid)
                inp = input_nodes.get(cid)
                if inp is not None:
                    try:
                        val_obj = getattr(inp, "value", None)
                        if val_obj is not None:
                            _add_bound_var_map(sid, _extract_input_bound_vars(val_obj, s_scope))
                    except Exception:
                        pass
                    continue
                for gch in (child_edges.get(cid) or ()):
                    if id(gch) not in p_seen:
                        p_queue.append(gch)

    if unresolved_input_vals and screen_scopes:
        for val_obj in unresolved_input_vals:
            for sid, sc in screen_scopes.items():
                if sid in console_excluded_ids:
                    continue
                fb = _extract_input_bound_vars(val_obj, sc, dict_only=True)
                if fb:
                    _add_bound_var_map(sid, fb)

    return live_screens, tree_texts, live_inputs, screen_bound_vars, console_excluded_ids


def _collect_live_tree_ex(r):
    live_screens, tree_texts, live_inputs, screen_bound_vars, _ = _collect_live_tree_state(r)
    return live_screens, tree_texts, live_inputs, screen_bound_vars


def _collect_live_tree(r):
    live_screens, tree_texts, _, _ = _collect_live_tree_ex(r)
    return live_screens, tree_texts


def _is_text_widget_sliced(t_obj, cur_t):
    t_start = getattr(t_obj, "start", None)
    t_end = getattr(t_obj, "end", None)
    if t_start is not None and t_start != 0:
        return True
    if t_end is not None:
        cur_strs = _extract_strings_from_text_val(cur_t)
        if not cur_strs:
            return True
        if len(cur_strs) == 1:
            if t_end < len(cur_strs[0]):
                return True
        else:
            if t_end < sum(len(s) for s in cur_strs):
                return True
    return False


def _prepare_text_for_set_text(t_obj, orig_t, desired):
    # Ren'Py's Text.set_text defaults substitute=False, so passing pre-sub '[['
    # into a widget holding post-sub single '[' would render literal '[['.
    # Never unescape '{{' here because Text.tokenize() parses single '{' as a tag
    # even when substitute=False.
    orig_strs = _extract_strings_from_text_val(orig_t)
    orig_has_dbl = any("[[" in s for s in orig_strs)
    cur_strs = _extract_strings_from_text_val(getattr(t_obj, "text", None))
    cur_has_dbl = any("[[" in s for s in cur_strs)
    sub_attr = getattr(t_obj, "substitute", True)
    keep_dbl = orig_has_dbl and (sub_attr is False or cur_has_dbl)
    if keep_dbl:
        return desired
    if isinstance(desired, (_TEXT_TYPE, bytes)):
        ds = _safe_text(desired)
        if "[[" in ds:
            return _unescape_renpy_double_brackets(ds)
    elif isinstance(desired, (list, tuple)):
        changed = False
        out_items = []
        for item in desired:
            if isinstance(item, (_TEXT_TYPE, bytes)) and "[[" in _safe_text(item):
                out_items.append(_unescape_renpy_double_brackets(item))
                changed = True
            else:
                out_items.append(item)
        if changed:
            return tuple(out_items) if isinstance(desired, tuple) else out_items
    return desired


def _rebuild_dtt_kwarg(kwargs, new_what, char_mod=None):
    if "dtt" not in kwargs:
        return
    old_dtt = kwargs.get("dtt")
    if old_dtt is None:
        return
    if not isinstance(new_what, (_TEXT_TYPE, bytes)):
        kwargs.pop("dtt", None)
        return
    try:
        kwargs["dtt"] = type(old_dtt)(new_what)
        return
    except Exception:
        pass
    dtt_cls = getattr(char_mod, "DialogueTextTags", None) if char_mod is not None else None
    if dtt_cls is not None:
        try:
            kwargs["dtt"] = dtt_cls(new_what)
            return
        except Exception:
            pass
    kwargs.pop("dtt", None)


def _do_live_refresh(r, force_restart=False, allow_capture=False):
    if r is None:
        return
    _TRANS["refresh_queued"] = False
    _TRANS["refresh_queued_at"] = 0.0
    _TRANS["refresh_runs"] += 1
    _TRANS["refresh_last_err"] = ""
    any_changed = False
    scopes_hit = 0
    widgets_hit = 0

    render_mod = getattr(getattr(r, "display", None), "render", None)
    redraw_fn = getattr(render_mod, "redraw", None) if render_mod is not None else None
    invalidate_fn = getattr(render_mod, "invalidate", None) if render_mod is not None else None
    free_memory_fn = getattr(render_mod, "free_memory", None) if render_mod is not None else None
    invalidated_ids = set()

    live_screens, tree_texts, live_inputs, screen_bound_vars, console_excluded_ids = _collect_live_tree_state(r)
    _track_committed_inputs(live_inputs, r)

    def _record_err(exc):
        if not _TRANS["refresh_last_err"]:
            _TRANS["refresh_last_err"] = _safe_text(exc)

    # 1. Minimal safe transient whitelist: ONLY say.scope["what"] when not mid-{w}/{p}/{nw} pause.
    # Never mutate non-say screen scopes, _kwargs, _args, items[i].caption, or local state vars.
    screen_names = []
    for d in live_screens:
        try:
            if _is_console_screen_obj(d):
                continue
            scr = d if isinstance(getattr(d, "scope", None), dict) else getattr(d, "screen", d)
            if _is_console_screen_obj(scr):
                continue
            scope = getattr(scr, "scope", None)
            if not isinstance(scope, dict):
                continue
            sn = scope.get("screen_name") or getattr(scr, "screen_name", None)
            sn_txt = _normalize_screen_name(sn)
            scr_bp_name = _normalize_screen_name(getattr(getattr(d, "screen", None), "name", None))
            if sn_txt and len(screen_names) < 12 and sn_txt not in screen_names:
                screen_names.append(sn_txt)
            elif scr_bp_name and len(screen_names) < 12 and scr_bp_name not in screen_names:
                screen_names.append(scr_bp_name)
            is_say_screen = (sn_txt == "say" or (not sn_txt and scr_bp_name == "say"))
            if not is_say_screen:
                continue
            orig_scope = getattr(scr, "_okm_orig_scope", None)
            if orig_scope is None:
                orig_scope = {}
                try:
                    scr._okm_orig_scope = orig_scope
                except Exception:
                    pass
            bound_vars = screen_bound_vars.get(id(scr))
            if bound_vars and "what" in bound_vars:
                orig_scope.pop("what", None)
                continue
            cur_what = scope.get("what")
            if not isinstance(cur_what, (_TEXT_TYPE, bytes)):
                continue
            if not _is_known_translated_output(cur_what) or _has_exact_dict_override(cur_what):
                if orig_scope.get("what") != cur_what:
                    orig_scope["what"] = cur_what
            base_what = orig_scope.get("what", cur_what)
            if _has_renpy_pause_tag(cur_what) or _has_renpy_pause_tag(base_what):
                continue
            widgets_map = getattr(scr, "widgets", None) or getattr(d, "widgets", None)
            if isinstance(widgets_map, dict):
                what_widget = widgets_map.get("what")
                if what_widget is not None and _is_text_widget_sliced(what_widget, getattr(what_widget, "text", None)):
                    continue
            scr_changed = False
            if _TRANS["enabled"]:
                tr_what = _lookup_renpy_text_arg(base_what, allow_post_sub=True)
                if tr_what != cur_what:
                    scope["what"] = tr_what
                    scr_changed = True
            elif "what" in orig_scope and cur_what != base_what:
                scope["what"] = base_what
                scr_changed = True
            if scr_changed:
                scopes_hit += 1
                any_changed = True
                if callable(redraw_fn):
                    try:
                        redraw_fn(d, 0)
                    except Exception:
                        pass
        except Exception as exc:
            _record_err(exc)
    _TRANS["refresh_last_screens"] = screen_names

    # 2. Update live Text displayables (tree_texts from current screen + live_texts weakrefs)
    seen_text_ids = set()
    combined_texts = []
    for t_obj in tree_texts:
        tid = id(t_obj)
        if tid not in seen_text_ids:
            seen_text_ids.add(tid)
            combined_texts.append((t_obj, True))

    live = _TRANS["live_texts"]
    alive = []
    for ref in live:
        t_obj = ref()
        if t_obj is None:
            continue
        alive.append(ref)
        tid = id(t_obj)
        if tid not in seen_text_ids:
            seen_text_ids.add(tid)
            combined_texts.append((t_obj, False))
    _TRANS["live_texts"] = alive

    for t_obj, from_tree in combined_texts:
        try:
            if (
                getattr(t_obj, "_okm_skip_translate", False)
                or getattr(t_obj, "locked", False)
                or id(t_obj) in console_excluded_ids
                or _is_renpy_input_widget(t_obj, r)
                or _is_console_screen_obj(t_obj)
            ):
                continue
            cur_t = getattr(t_obj, "text", None)
            if getattr(t_obj, "_okm_is_pure_interp", False):
                if (
                    getattr(t_obj, "tokenized", False)
                    or getattr(t_obj, "substitute", True) is False
                    or getattr(t_obj, "_okm_is_what", False)
                ):
                    continue
                ps_orig = getattr(t_obj, "_okm_post_sub_orig", None)
                ps_tr = getattr(t_obj, "_okm_post_sub_tr", None)
                if _TRANS["enabled"]:
                    if ps_orig is None:
                        base_val = cur_t
                    elif ps_tr is None and cur_t is not None and not _text_equals(cur_t, ps_orig):
                        base_val = cur_t
                    else:
                        base_val = ps_orig
                    base_str, base_kind = _extract_single_text_str(base_val)
                    if base_str is None:
                        continue
                    if _should_skip_pure_interp_text(base_str):
                        continue
                    desired_str = _lookup_renpy_text_arg(base_str, allow_post_sub=True)
                    if desired_str != base_str:
                        desired_val = _wrap_single_text_str(desired_str, base_kind)
                        if not _text_equals(cur_t, desired_val):
                            try:
                                t_obj._okm_post_sub_orig = base_val
                                t_obj._okm_post_sub_tr = desired_val
                                t_obj._okm_applied_tr = desired_val
                                t_obj.text = desired_val
                            except Exception:
                                continue
                            _apply_cjk_font_to_text(t_obj, desired_val, r)
                            try:
                                t_obj.dirty = True
                            except Exception:
                                pass
                            prev_hook = _TRANS["in_hook"]
                            _TRANS["in_hook"] = True
                            try:
                                if hasattr(t_obj, "kill_layout") and callable(t_obj.kill_layout):
                                    t_obj.kill_layout()
                                if hasattr(t_obj, "update") and callable(t_obj.update):
                                    t_obj.update()
                            finally:
                                _TRANS["in_hook"] = prev_hook
                            if callable(invalidate_fn):
                                invalidate_fn(t_obj)
                            if callable(redraw_fn):
                                redraw_fn(t_obj, 0)
                            any_changed = True
                            widgets_hit += 1
                            invalidated_ids.add(id(t_obj))
                    elif ps_tr is not None and ps_orig is not None and _text_equals(cur_t, ps_tr):
                        try:
                            t_obj.text = ps_orig
                            t_obj._okm_post_sub_tr = None
                            t_obj._okm_applied_tr = None
                        except Exception:
                            continue
                        try:
                            t_obj.dirty = True
                        except Exception:
                            pass
                        prev_hook = _TRANS["in_hook"]
                        _TRANS["in_hook"] = True
                        try:
                            if hasattr(t_obj, "kill_layout") and callable(t_obj.kill_layout):
                                t_obj.kill_layout()
                            if hasattr(t_obj, "update") and callable(t_obj.update):
                                t_obj.update()
                        finally:
                            _TRANS["in_hook"] = prev_hook
                        if callable(invalidate_fn):
                            invalidate_fn(t_obj)
                        if callable(redraw_fn):
                            redraw_fn(t_obj, 0)
                        any_changed = True
                        widgets_hit += 1
                        invalidated_ids.add(id(t_obj))
                        if allow_capture and from_tree:
                            if _screen_text_needs_capture(base_str) and not _is_pure_target_chinese(base_str):
                                if len(_TRANS["captured"]) < _TRANS["max_captured"]:
                                    _TRANS["captured_set"].add(base_str)
                                    _TRANS["captured"].append({"original": base_str, "context": "renpy.screen"})
                    elif allow_capture and from_tree:
                        if _screen_text_needs_capture(base_str) and not _is_pure_target_chinese(base_str):
                            if len(_TRANS["captured"]) < _TRANS["max_captured"]:
                                _TRANS["captured_set"].add(base_str)
                                _TRANS["captured"].append({"original": base_str, "context": "renpy.screen"})
                else:
                    if ps_tr is None or ps_orig is None:
                        continue
                    try:
                        t_obj.text = ps_orig
                        t_obj._okm_post_sub_tr = None
                        t_obj._okm_applied_tr = None
                    except Exception:
                        continue
                    try:
                        t_obj.dirty = True
                    except Exception:
                        pass
                    prev_hook = _TRANS["in_hook"]
                    _TRANS["in_hook"] = True
                    try:
                        if hasattr(t_obj, "kill_layout") and callable(t_obj.kill_layout):
                            t_obj.kill_layout()
                        if hasattr(t_obj, "update") and callable(t_obj.update):
                            t_obj.update()
                    finally:
                        _TRANS["in_hook"] = prev_hook
                    if callable(invalidate_fn):
                        invalidate_fn(t_obj)
                    if callable(redraw_fn):
                        redraw_fn(t_obj, 0)
                    any_changed = True
                    widgets_hit += 1
                    invalidated_ids.add(id(t_obj))
                continue
            orig_t = getattr(t_obj, "_okm_orig_text", None)
            if orig_t is None and cur_t is not None:
                if isinstance(cur_t, (_TEXT_TYPE, bytes)):
                    if not _is_known_translated_output(cur_t) or _has_exact_dict_override(cur_t):
                        orig_t = cur_t
                        try:
                            t_obj._okm_orig_text = orig_t
                        except Exception:
                            pass
                elif isinstance(cur_t, (list, tuple)) and len(cur_t) == 1 and isinstance(cur_t[0], (_TEXT_TYPE, bytes)):
                    if not _is_known_translated_output(cur_t[0]) or _has_exact_dict_override(cur_t[0]):
                        orig_t = cur_t[0]
                        try:
                            t_obj._okm_orig_text = orig_t
                        except Exception:
                            pass
            has_ps_hit = False
            if isinstance(orig_t, (_TEXT_TYPE, bytes)) and _TRANS["post_sub_dict"]:
                ot_s = _safe_text(orig_t)
                if ot_s in _TRANS["post_sub_dict"]:
                    has_ps_hit = True
                elif "[" in ot_s:
                    peeled_ps = _strip_balanced_outer_renpy_tag(ot_s)
                    if peeled_ps and peeled_ps[1] in _TRANS["post_sub_dict"]:
                        has_ps_hit = True
            if orig_t is None or (not has_ps_hit and (getattr(t_obj, "_okm_has_interp", False) or _has_renpy_interp(orig_t))):
                continue
            if _is_text_widget_sliced(t_obj, cur_t) or _has_renpy_pause_tag(orig_t):
                continue
            if _TRANS["enabled"]:
                desired = _lookup_renpy_text_arg(orig_t, allow_post_sub=True)
                if desired != orig_t:
                    render_desired = _prepare_text_for_set_text(t_obj, orig_t, desired)
                    if not _text_equals(cur_t, render_desired):
                        prev_hook = _TRANS["in_hook"]
                        _TRANS["in_hook"] = True
                        st_ret = None
                        try:
                            if hasattr(t_obj, "set_text"):
                                st_ret = t_obj.set_text(render_desired)
                        finally:
                            _TRANS["in_hook"] = prev_hook
                        if st_ret is False:
                            continue
                        try:
                            t_obj._okm_applied_tr = render_desired
                        except Exception:
                            pass
                        _apply_cjk_font_to_text(t_obj, render_desired, r)
                        any_changed = True
                        widgets_hit += 1
                        t_end = getattr(t_obj, "end", None)
                        if t_end is not None:
                            if not hasattr(t_obj, "_okm_orig_end"):
                                try:
                                    t_obj._okm_orig_end = t_end
                                except Exception:
                                    pass
                            try:
                                t_obj.end = None
                            except Exception:
                                pass
                        prev_hook = _TRANS["in_hook"]
                        _TRANS["in_hook"] = True
                        try:
                            if hasattr(t_obj, "kill_layout") and callable(t_obj.kill_layout):
                                t_obj.kill_layout()
                            if hasattr(t_obj, "update") and callable(t_obj.update):
                                t_obj.update()
                        finally:
                            _TRANS["in_hook"] = prev_hook
                        if callable(invalidate_fn):
                            invalidate_fn(t_obj)
                        if callable(redraw_fn):
                            redraw_fn(t_obj, 0)
                        invalidated_ids.add(id(t_obj))
                elif allow_capture and from_tree:
                    for s in _extract_strings_from_text_val(cur_t):
                        if _screen_text_needs_capture(s) and not _is_pure_target_chinese(s) and len(_TRANS["captured"]) < _TRANS["max_captured"]:
                            _TRANS["captured_set"].add(s)
                            _TRANS["captured"].append({"original": s, "context": "renpy.screen"})
            else:
                if getattr(t_obj, "_okm_applied_tr", None) is None:
                    continue
                desired = _prepare_text_for_set_text(t_obj, orig_t, orig_t)
                prev_hook = _TRANS["in_hook"]
                _TRANS["in_hook"] = True
                st_ret = None
                try:
                    if hasattr(t_obj, "set_text"):
                        st_ret = t_obj.set_text(desired)
                finally:
                    _TRANS["in_hook"] = prev_hook
                if st_ret is False:
                    continue
                try:
                    t_obj._okm_applied_tr = None
                except Exception:
                    pass
                any_changed = True
                widgets_hit += 1
                if hasattr(t_obj, "_okm_orig_end"):
                    try:
                        t_obj.end = t_obj._okm_orig_end
                        delattr(t_obj, "_okm_orig_end")
                    except Exception:
                        pass
                prev_hook = _TRANS["in_hook"]
                _TRANS["in_hook"] = True
                try:
                    if hasattr(t_obj, "kill_layout") and callable(t_obj.kill_layout):
                        t_obj.kill_layout()
                    if hasattr(t_obj, "update") and callable(t_obj.update):
                        t_obj.update()
                finally:
                    _TRANS["in_hook"] = prev_hook
                if callable(invalidate_fn):
                    invalidate_fn(t_obj)
                if callable(redraw_fn):
                    redraw_fn(t_obj, 0)
                invalidated_ids.add(id(t_obj))
        except Exception as exc:
            _record_err(exc)

    _TRANS["refresh_scopes_hit"] += scopes_hit
    _TRANS["refresh_widgets_hit"] += widgets_hit

    # 3. Clear text layout cache & trigger interaction restart when needed
    if force_restart:
        for t_obj, _from_tree in combined_texts:
            if id(t_obj) in invalidated_ids:
                continue
            try:
                if hasattr(t_obj, "kill_layout") and callable(t_obj.kill_layout):
                    t_obj.kill_layout()
            except Exception:
                pass
            if callable(invalidate_fn):
                try:
                    invalidate_fn(t_obj)
                except Exception:
                    pass
            if callable(redraw_fn):
                try:
                    redraw_fn(t_obj, 0)
                except Exception:
                    pass
            invalidated_ids.add(id(t_obj))
        for inp_obj in live_inputs:
            if id(inp_obj) in invalidated_ids:
                continue
            try:
                if hasattr(inp_obj, "kill_layout") and callable(inp_obj.kill_layout):
                    inp_obj.kill_layout()
            except Exception:
                pass
            if callable(invalidate_fn):
                try:
                    invalidate_fn(inp_obj)
                except Exception:
                    pass
            if callable(redraw_fn):
                try:
                    redraw_fn(inp_obj, 0)
                except Exception:
                    pass
            invalidated_ids.add(id(inp_obj))
    if any_changed or force_restart:
        try:
            t_cls_mod = getattr(getattr(r, "text", None), "text", None)
            lcc = getattr(t_cls_mod, "layout_cache_clear", None) if t_cls_mod is not None else None
            if callable(lcc):
                lcc()
        except Exception as exc:
            _record_err(exc)
        if force_restart and callable(free_memory_fn):
            try:
                free_memory_fn()
            except Exception as exc:
                _record_err(exc)
        try:
            iface = _get_renpy_interface(r)
            if iface is not None and hasattr(iface, "force_redraw"):
                iface.force_redraw = True
        except Exception as exc:
            _record_err(exc)

    has_active_input = _has_active_input(live_inputs)
    should_restart = any_changed or force_restart or bool(_TRANS.get("deferred_restart_for_input"))
    if should_restart:
        if has_active_input:
            _TRANS["deferred_restart_for_input"] = True
        else:
            _TRANS["deferred_restart_for_input"] = False
            restart_fn = _get_renpy_export(r, "restart_interaction", None)
            if callable(restart_fn):
                try:
                    restart_fn()
                except Exception as exc:
                    _record_err(exc)


def _apply_title_on_main_thread(r, desired):
    applied = False
    cfg = _safe_getattr(r, "config", None) if r is not None else None
    orig = _TRANS.get("orig_window_title")
    raw_wt = _safe_getattr(cfg, "window_title", None) if cfg is not None else None
    should_persist_wt = (cfg is not None) and (desired != orig or raw_wt is not None)
    if should_persist_wt:
        try:
            cfg.window_title = desired
        except Exception:
            pass
    try:
        iface = _get_renpy_interface(r)
        if iface is not None and callable(_safe_getattr(iface, "set_window_caption", None)):
            if cfg is not None and not should_persist_wt:
                try:
                    cfg.window_title = desired
                    iface.set_window_caption(force=True)
                finally:
                    try:
                        cfg.window_title = raw_wt
                    except Exception:
                        pass
            else:
                iface.set_window_caption(force=True)
            applied = True
        elif iface is not None and callable(_safe_getattr(iface, "set_title", None)):
            iface.set_title(desired)
            applied = True
    except Exception:
        pass
    if not applied:
        try:
            pg_mod = _safe_getattr(r, "pygame", None) or sys.modules.get("renpy.pygame")
            pg_disp = _safe_getattr(pg_mod, "display", None) if pg_mod is not None else None
            set_cap = _safe_getattr(pg_disp, "set_caption", None) if pg_disp is not None else None
            if callable(set_cap):
                set_cap(_safe_text(desired).encode("utf-8"))
                applied = True
        except Exception:
            pass
    if not applied:
        try:
            import pygame_sdl2
            if hasattr(pygame_sdl2, "display") and hasattr(pygame_sdl2.display, "set_caption"):
                try:
                    pygame_sdl2.display.set_caption(desired)
                except TypeError:
                    pygame_sdl2.display.set_caption(_safe_text(desired).encode("utf-8"))
                applied = True
        except Exception:
            pass
    if applied:
        _TRANS["last_applied_title"] = desired


def _okm_periodic_pump():
    _drain_main_rpc_queue()
    _TRANS["periodic_ticks"] += 1
    if _LOCKS and (_TRANS["periodic_ticks"] % 5 == 0):
        try:
            __okm_renpy_tick_locks()
        except Exception:
            pass
    r = _get_renpy()
    if r is None:
        return
    pending_title = _TRANS["pending_title"]
    if pending_title is not None and pending_title != _TRANS["last_applied_title"]:
        _apply_title_on_main_thread(r, pending_title)
    if _TRANS["pending_refresh"]:
        _TRANS["pending_refresh"] = False
        force = _TRANS["refresh_force_restart"]
        _TRANS["refresh_force_restart"] = False
        _do_live_refresh(r, force_restart=force, allow_capture=_TRANS["capture"])
    elif (_TRANS["enabled"] or _TRANS.get("deferred_restart_for_input")) and (_TRANS["periodic_ticks"] % 5 == 0):
        _do_live_refresh(r, force_restart=False, allow_capture=_TRANS["capture"])


def _refresh_live_renpy_texts(force_restart=False):
    r = _get_renpy()
    if r is None:
        return
    _install_periodic_pump(r)
    if _TRANS["enabled"]:
        _ensure_cjk_font(r)
    _TRANS["pending_refresh"] = True
    if force_restart:
        _TRANS["refresh_force_restart"] = True
    if _is_main_thread():
        _okm_periodic_pump()
    else:
        try:
            _run_main_thread_only(_okm_periodic_pump)
        except Exception:
            pass


def _sync_window_title():
    r = _get_renpy()
    if r is None:
        return
    cfg = getattr(r, "config", None)
    raw_wt_obj = getattr(cfg, "window_title", None) if cfg is not None else None
    if cfg is not None:
        raw_wt = _safe_text(raw_wt_obj).strip() if raw_wt_obj is not None else ""
        if raw_wt and raw_wt != "None" and not _is_known_translated_output(raw_wt) and raw_wt != _TRANS["orig_window_title"]:
            _TRANS["orig_window_title"] = raw_wt
        elif _TRANS["orig_window_title"] is None:
            raw_nm_obj = getattr(cfg, "name", None)
            raw_nm = _safe_text(raw_nm_obj).strip() if raw_nm_obj is not None else ""
            if raw_nm and raw_nm != "None":
                _TRANS["orig_window_title"] = raw_nm
    orig = _TRANS["orig_window_title"]
    if not orig:
        return
    desired = _translate_text(orig, "renpy.title") if _TRANS["enabled"] else orig
    if not desired:
        return
    if cfg is not None:
        try:
            if desired != orig or (raw_wt_obj is not None and raw_wt_obj != desired):
                cfg.window_title = desired
        except Exception:
            pass
    if desired == _TRANS["last_applied_title"]:
        return
    _TRANS["pending_title"] = desired
    if _is_main_thread():
        _apply_title_on_main_thread(r, desired)
    else:
        _install_periodic_pump(r)
        try:
            _run_main_thread_only(_okm_periodic_pump)
        except Exception:
            pass


def _resolve_renpy_active_lang(text_arg):
    """Resolve text into Ren'Py's active translation language before capture/AI lookup.
    Falls back to the original string if the active language pack has no entry."""
    orig_ts = _TRANS.get("orig_translate_string")
    if orig_ts is None or text_arg is None:
        return text_arg
    r = _get_renpy()
    game_obj = getattr(r, "game", None) if r is not None else None
    prefs = getattr(game_obj, "preferences", None) if game_obj is not None else None
    lang = getattr(prefs, "language", None) if prefs is not None else None
    if not lang:
        return text_arg
    if isinstance(text_arg, list):
        return [_resolve_renpy_active_lang(x) for x in text_arg]
    if isinstance(text_arg, tuple):
        return tuple(_resolve_renpy_active_lang(x) for x in text_arg)
    if isinstance(text_arg, (_TEXT_TYPE, bytes)):
        s = text_arg
        if not isinstance(s, _TEXT_TYPE):
            try:
                s = s.decode("utf-8")
            except Exception:
                return text_arg
        if not s or _is_known_translated_output(s):
            return text_arg
        prev_hook = _TRANS["in_hook"]
        _TRANS["in_hook"] = True
        try:
            resolved = orig_ts(s, lang)
            if isinstance(resolved, _TEXT_TYPE) and resolved:
                return resolved
        except Exception:
            try:
                resolved = orig_ts(s)
                if isinstance(resolved, _TEXT_TYPE) and resolved:
                    return resolved
            except Exception:
                pass
        finally:
            _TRANS["in_hook"] = prev_hook
    return text_arg


def _install_translation_hooks():
    if _TRANS["hooked"]:
        return
    _TRANS["hooked"] = True
    r = _get_renpy()
    if r is None:
        return
    _ensure_cjk_font(r)
    _install_periodic_pump(r)
    exp_mod = _safe_getattr(r, "exports", None) or sys.modules.get("renpy.exports")
    tr_mod = _safe_getattr(r, "translation", None) or sys.modules.get("renpy.translation")
    def _make_hooked_translate_string(orig_fn):
        def hooked_translate_string(s, *args, **kwargs):
            explicit_none_lang = (
                ("language" in kwargs and kwargs.get("language") is None)
                or (len(args) >= 1 and args[0] is None)
            )
            if _TRANS["in_hook"]:
                return orig_fn(s, *args, **kwargs)
            _TRANS["in_hook"] = True
            try:
                res = orig_fn(s, *args, **kwargs)
                if (
                    _TRANS["enabled"]
                    and not explicit_none_lang
                    and not _is_renpy_predicting(r)
                    and not _is_in_console_screen(r)
                ):
                    _record_recent_escaped_pre_sub(res)
                    return _translate_renpy_text_arg(res, "renpy.string", True, False)
                return res
            finally:
                _TRANS["in_hook"] = False
        try:
            hooked_translate_string._okm_ts_hooked = True
        except Exception:
            pass
        return hooked_translate_string
    ts_wrappers = {}
    for ts_host in (tr_mod, exp_mod):
        if ts_host is None or not _safe_hasattr(ts_host, "translate_string"):
            continue
        cur_ts = _safe_getattr(ts_host, "translate_string", None)
        if cur_ts is None or getattr(cur_ts, "_okm_ts_hooked", False):
            continue
        if _TRANS["orig_translate_string"] is None:
            _TRANS["orig_translate_string"] = cur_ts
        ts_key = id(cur_ts)
        wrapped_ts = ts_wrappers.get(ts_key)
        if wrapped_ts is None:
            wrapped_ts = _make_hooked_translate_string(cur_ts)
            ts_wrappers[ts_key] = wrapped_ts
        ts_host.translate_string = wrapped_ts
    # Hook StringTranslator.translate so pre-bound __() (from minstore.py / stores) is intercepted.
    stl_cls = _safe_getattr(tr_mod, "StringTranslator", None) if tr_mod is not None else None
    if stl_cls is None:
        _g_init = _safe_getattr(r, "game", None)
        _sc_init = _safe_getattr(_g_init, "script", None) if _g_init is not None else None
        _tr_init = _safe_getattr(_sc_init, "translator", None) if _sc_init is not None else None
        _st_init = _safe_getattr(_tr_init, "strings", None) if _tr_init is not None else None
        if isinstance(_st_init, dict):
            _def_init = _st_init.get(None)
            if _def_init is not None and _safe_hasattr(_def_init, "translate"):
                stl_cls = type(_def_init)
    if stl_cls is not None and _safe_hasattr(stl_cls, "translate"):
        orig_stl_tr = _safe_getattr(stl_cls, "translate", None)
        if orig_stl_tr is not None and not getattr(orig_stl_tr, "_okm_stl_hooked", False):
            def hooked_stl_translate(self, old, *args, **kwargs):
                res = orig_stl_tr(self, old, *args, **kwargs)
                if (
                    _TRANS["enabled"]
                    and not _TRANS["in_hook"]
                    and isinstance(res, (_TEXT_TYPE, bytes))
                    and res
                    and not _is_renpy_predicting(r)
                    and not _is_in_console_screen(r)
                ):
                    game_mod = _safe_getattr(r, "game", None)
                    prefs = _safe_getattr(game_mod, "preferences", None) if game_mod is not None else None
                    prefs_lang = _safe_getattr(prefs, "language", None) if prefs is not None else None
                    if prefs_lang is not None:
                        script_obj = _safe_getattr(game_mod, "script", None) if game_mod is not None else None
                        translator = _safe_getattr(script_obj, "translator", None) if script_obj is not None else None
                        tr_strings = _safe_getattr(translator, "strings", None) if translator is not None else None
                        if isinstance(tr_strings, dict):
                            default_stl = tr_strings.get(None)
                            if default_stl is not None and self is default_stl:
                                return res
                    _TRANS["in_hook"] = True
                    try:
                        _record_recent_escaped_pre_sub(res)
                        return _translate_renpy_text_arg(res, "renpy.string", True, False)
                    finally:
                        _TRANS["in_hook"] = False
                return res
            try:
                hooked_stl_translate._okm_stl_hooked = True
            except Exception:
                pass
            try:
                stl_cls.translate = hooked_stl_translate
            except Exception:
                pass
    # Hook renpy.input / renpy.exports.input to persist player-entered custom names on commit.
    input_targets = []
    if exp_mod is not None and hasattr(exp_mod, "input"):
        input_targets.append(exp_mod)
    if hasattr(r, "input") and r is not exp_mod:
        input_targets.append(r)
    for host in input_targets:
        orig_inp_fn = getattr(host, "input", None)
        if orig_inp_fn is not None and not getattr(orig_inp_fn, "_okm_input_hooked", False):
            if _TRANS["orig_input"] is None:
                _TRANS["orig_input"] = orig_inp_fn
            def _make_hooked_input(fn):
                def hooked_input(*args, **kwargs):
                    ret = fn(*args, **kwargs)
                    if isinstance(ret, (_TEXT_TYPE, bytes)):
                        _record_custom_name(ret)
                    return ret
                try:
                    hooked_input._okm_input_hooked = True
                except Exception:
                    pass
                return hooked_input
            wrapped_inp = _make_hooked_input(orig_inp_fn)
            for h2 in input_targets:
                try:
                    if getattr(h2, "input", None) is orig_inp_fn:
                        h2.input = wrapped_inp
                except Exception:
                    pass
    char_mod = _safe_getattr(r, "character", None) or sys.modules.get("renpy.character")
    def _make_hooked_display_say(orig_fn):
        def hooked_display_say(who, what, *args, **kwargs):
            prev_who = _TRANS["active_say_who"]
            prev_what = _TRANS["active_say_what"]
            orig_what = what
            resolved_who = None
            if who is not None and isinstance(who, (_TEXT_TYPE, bytes)):
                resolved_who = _safe_text(who).strip()
            if _TRANS["enabled"] and not _TRANS["in_hook"]:
                _TRANS["in_hook"] = True
                try:
                    if who is not None:
                        who = _resolve_renpy_active_lang(who)
                        if isinstance(who, (_TEXT_TYPE, bytes)):
                            resolved_who = _safe_text(who).strip()
                        who = _translate_renpy_text_arg(who, "renpy.who", True, True)
                    if what is not None:
                        what = _resolve_renpy_active_lang(what)
                        what = _translate_renpy_text_arg(what, "renpy.say", True, True)
                finally:
                    _TRANS["in_hook"] = False
                if what != orig_what:
                    _rebuild_dtt_kwarg(kwargs, what, char_mod)
                if _TRANS["in_do_display"] <= 0:
                    _capture_renpy_lookahead(start_at_current=False)
                    _maybe_preload_current_scene(force=False)
            _TRANS["active_say_who"] = resolved_who
            _TRANS["active_say_what"] = _safe_text(what).strip() if isinstance(what, (_TEXT_TYPE, bytes)) else None
            try:
                return orig_fn(who, what, *args, **kwargs)
            finally:
                _TRANS["active_say_who"] = prev_who
                _TRANS["active_say_what"] = prev_what
        try:
            hooked_display_say._okm_ds_hooked = True
        except Exception:
            pass
        return hooked_display_say
    ds_wrappers = {}
    for ds_host in (char_mod, exp_mod):
        if ds_host is None or not _safe_hasattr(ds_host, "display_say"):
            continue
        cur_ds = _safe_getattr(ds_host, "display_say", None)
        if cur_ds is None or getattr(cur_ds, "_okm_ds_hooked", False):
            continue
        ds_key = id(cur_ds)
        wrapped_ds = ds_wrappers.get(ds_key)
        if wrapped_ds is None:
            wrapped_ds = _make_hooked_display_say(cur_ds)
            ds_wrappers[ds_key] = wrapped_ds
        ds_host.display_say = wrapped_ds
    def _make_hooked_do_display(orig_fn, flag_attr=None):
        def hooked_do_display(self, who, what, *args, **kwargs):
            prev_who = _TRANS["active_say_who"]
            prev_what = _TRANS["active_say_what"]
            orig_what = what
            resolved_who = None
            if who is not None and isinstance(who, (_TEXT_TYPE, bytes)):
                resolved_who = _safe_text(who).strip()
            if _TRANS["enabled"] and not _TRANS["in_hook"]:
                _TRANS["in_hook"] = True
                try:
                    if who is not None:
                        who = _resolve_renpy_active_lang(who)
                        if isinstance(who, (_TEXT_TYPE, bytes)):
                            resolved_who = _safe_text(who).strip()
                        who = _translate_renpy_text_arg(who, "renpy.who", True, True)
                    if what is not None:
                        what = _resolve_renpy_active_lang(what)
                        what = _translate_renpy_text_arg(what, "renpy.say", True, True)
                finally:
                    _TRANS["in_hook"] = False
                if what != orig_what:
                    _rebuild_dtt_kwarg(kwargs, what, char_mod)
                _capture_renpy_lookahead(start_at_current=False)
                _maybe_preload_current_scene(force=False)
            _TRANS["active_say_who"] = resolved_who
            _TRANS["active_say_what"] = _safe_text(what).strip() if isinstance(what, (_TEXT_TYPE, bytes)) else None
            _TRANS["in_do_display"] += 1
            try:
                return orig_fn(self, who, what, *args, **kwargs)
            finally:
                _TRANS["in_do_display"] -= 1
                _TRANS["active_say_who"] = prev_who
                _TRANS["active_say_what"] = prev_what
        if flag_attr:
            try:
                setattr(hooked_do_display, flag_attr, True)
            except Exception:
                pass
        return hooked_do_display
    adv_cls = _safe_getattr(char_mod, "ADVCharacter", None) if char_mod is not None else None
    if adv_cls is not None and _safe_hasattr(adv_cls, "do_display"):
        orig_disp = adv_cls.do_display
        if not getattr(orig_disp, "_okm_adv_hooked", False):
            adv_cls.do_display = _make_hooked_do_display(orig_disp, "_okm_adv_hooked")
    store_mod = _safe_getattr(r, "store", None)
    nvl_cls = _safe_getattr(store_mod, "NVLCharacter", None) if store_mod is not None else None
    if nvl_cls is not None and _safe_hasattr(nvl_cls, "do_display"):
        orig_nvl_disp = nvl_cls.do_display
        if not getattr(orig_nvl_disp, "_okm_nvl_hooked", False) and not getattr(orig_nvl_disp, "_okm_adv_hooked", False):
            nvl_cls.do_display = _make_hooked_do_display(orig_nvl_disp, "_okm_nvl_hooked")
    text_pkg = getattr(r, "text", None)
    text_mod = (getattr(text_pkg, "text", None) if text_pkg is not None else None) or sys.modules.get("renpy.text.text")
    text_cls = getattr(text_mod, "Text", None) if text_mod is not None else None
    if text_cls is not None:
        if hasattr(text_cls, "__init__"):
            orig_t_init = text_cls.__init__
            def hooked_text_init(self, text, *args, **kwargs):
                is_input_widget = _is_renpy_input_widget(self, r)
                is_console_widget = (
                    _is_in_console_screen(r)
                    or _is_console_screen_obj(self)
                    or _safe_text(kwargs.get("style_prefix") or "") in _CONSOLE_SCREEN_NAMES
                )
                if is_input_widget or is_console_widget:
                    try:
                        self._okm_skip_translate = True
                        self._okm_applied_tr = None
                    except Exception:
                        pass
                    if is_input_widget and _TRANS["enabled"]:
                        cjk_tok = _ensure_cjk_font(r)
                        if cjk_tok and not _TRANS["subsegment_hooked"] and not _is_icon_font_name(kwargs.get("font")) and not _is_emoji_font_name(kwargs.get("font"), r):
                            kwargs["font"] = cjk_tok
                    return orig_t_init(self, text, *args, **kwargs)
                if _is_renpy_predicting(r):
                    return orig_t_init(self, text, *args, **kwargs)
                raw_text = text
                has_interp = False
                style_kw = kwargs.get("style")
                style_obj_name = getattr(getattr(self, "style", None), "name", "") or ""
                is_say_label = _is_say_label_style(style_kw) or _is_say_label_style(style_obj_name)
                if isinstance(raw_text, (_TEXT_TYPE, bytes)):
                    raw_stripped = _safe_text(raw_text).strip()
                elif isinstance(raw_text, (list, tuple)) and len(raw_text) == 1 and isinstance(raw_text[0], (_TEXT_TYPE, bytes)):
                    raw_stripped = _safe_text(raw_text[0]).strip()
                else:
                    raw_stripped = ""
                active_who_match = bool(
                    _TRANS["in_do_display"] > 0
                    and _TRANS["active_say_who"] is not None
                    and raw_stripped
                    and raw_stripped == _TRANS["active_say_who"]
                )
                is_who_widget = (kwargs.get("id") == "who" or getattr(self, "id", None) == "who" or is_say_label or active_who_match)
                try:
                    self._okm_is_who = is_who_widget
                except Exception:
                    pass
                active_what_match = bool(
                    not is_who_widget
                    and _TRANS["active_say_what"] is not None
                    and raw_stripped
                    and raw_stripped == _TRANS["active_say_what"]
                )
                is_what_widget = (kwargs.get("id") == "what" or getattr(self, "id", None) == "what" or active_what_match)
                try:
                    self._okm_is_what = is_what_widget
                except Exception:
                    pass
                entry_in_hook = _TRANS["in_hook"]
                is_pure_interp = False
                if not entry_in_hook:
                    sub_arg = kwargs["substitute"] if "substitute" in kwargs else (args[2] if len(args) >= 3 else None)
                    effective_sub = (sub_arg is True) or (sub_arg is None and getattr(self, "substitute", True) is not False)
                    if _TRANS["enabled"] and not is_what_widget and sub_arg is not False:
                        raw_text = _resolve_renpy_active_lang(raw_text)
                        text = raw_text
                    has_interp = _has_renpy_interp(raw_text)
                    is_pure_interp = bool(
                        effective_sub
                        and not is_what_widget
                        and not getattr(self, "tokenized", False)
                        and not kwargs.get("tokenized", False)
                        and not getattr(self, "locked", False)
                        and not kwargs.get("locked", False)
                        and _is_pure_interp_text_arg(raw_text)
                    )
                    try:
                        self._okm_has_interp = has_interp
                        self._okm_is_pure_interp = is_pure_interp
                        if not isinstance(raw_text, _TEXT_TYPE) or not _is_known_translated_output(raw_text) or _has_exact_dict_override(raw_text):
                            self._okm_orig_text = raw_text
                    except Exception:
                        pass
                    if _TRANS["enabled"] and not is_what_widget and not is_pure_interp:
                        _TRANS["in_hook"] = True
                        try:
                            text_ctx = "renpy.who" if is_who_widget else "renpy.text"
                            text = _translate_renpy_text_arg(text, text_ctx)
                        finally:
                            _TRANS["in_hook"] = False
                    if not is_pure_interp:
                        try:
                            self._okm_applied_tr = text if text != raw_text else None
                        except Exception:
                            pass
                if _TRANS["enabled"]:
                    cjk_tok = _ensure_cjk_font(r)
                    if cjk_tok and not _TRANS["subsegment_hooked"] and not _is_icon_font_name(kwargs.get("font")) and not _is_emoji_font_name(kwargs.get("font"), r):
                        kwargs["font"] = cjk_tok
                prev_hook = _TRANS["in_hook"]
                _TRANS["in_hook"] = True
                try:
                    res = orig_t_init(self, text, *args, **kwargs)
                    if is_pure_interp and _TRANS["enabled"] and not getattr(self, "locked", False) and not getattr(self, "tokenized", False):
                        if _apply_pure_interp_post_sub(self, r, capture=True):
                            try:
                                self.dirty = True
                            except Exception:
                                pass
                            if hasattr(self, "kill_layout") and callable(self.kill_layout):
                                self.kill_layout()
                            if hasattr(self, "update") and callable(self.update):
                                self.update()
                finally:
                    _TRANS["in_hook"] = prev_hook
                if not has_interp or is_pure_interp:
                    _track_live_text(self)
                return res
            text_cls.__init__ = hooked_text_init
        if hasattr(text_cls, "set_text"):
            orig_set_text = text_cls.set_text
            def hooked_set_text(self, text, *args, **kwargs):
                if (
                    getattr(self, "_okm_skip_translate", False)
                    or _is_renpy_input_widget(self, r)
                    or _is_in_console_screen(r)
                    or _is_console_screen_obj(self)
                ):
                    try:
                        self._okm_skip_translate = True
                    except Exception:
                        pass
                    return orig_set_text(self, text, *args, **kwargs)
                if _is_renpy_predicting(r):
                    return orig_set_text(self, text, *args, **kwargs)
                raw_text = text
                has_interp = False
                if isinstance(raw_text, (_TEXT_TYPE, bytes)):
                    raw_stripped_st = _safe_text(raw_text).strip()
                elif isinstance(raw_text, (list, tuple)) and len(raw_text) == 1 and isinstance(raw_text[0], (_TEXT_TYPE, bytes)):
                    raw_stripped_st = _safe_text(raw_text[0]).strip()
                else:
                    raw_stripped_st = ""
                is_what_widget = bool(
                    getattr(self, "_okm_is_what", False)
                    or getattr(self, "id", None) == "what"
                    or kwargs.get("id") == "what"
                    or (
                        not getattr(self, "_okm_is_who", False)
                        and _TRANS["active_say_what"] is not None
                        and raw_stripped_st
                        and raw_stripped_st == _TRANS["active_say_what"]
                    )
                )
                if is_what_widget and not getattr(self, "_okm_is_what", False):
                    try:
                        self._okm_is_what = True
                    except Exception:
                        pass
                is_pure_interp = False
                if not _TRANS["in_hook"]:
                    if getattr(self, "locked", False):
                        return orig_set_text(self, text, *args, **kwargs)
                    if hasattr(self, "_okm_orig_end"):
                        try:
                            delattr(self, "_okm_orig_end")
                        except Exception:
                            pass
                    if "substitute" in kwargs:
                        sub_arg = kwargs["substitute"]
                    elif len(args) >= 2:
                        sub_arg = args[1]
                    else:
                        sub_arg = False
                    if "update" in kwargs:
                        upd_arg = kwargs["update"]
                    elif len(args) >= 3:
                        upd_arg = args[2]
                    else:
                        upd_arg = True
                    effective_sub = (sub_arg is True) or (sub_arg is None and getattr(self, "substitute", True) is not False)
                    if _TRANS["enabled"] and not is_what_widget and sub_arg is not False:
                        raw_text = _resolve_renpy_active_lang(raw_text)
                        text = raw_text
                    has_interp = _has_renpy_interp(raw_text)
                    is_pure_interp = bool(
                        effective_sub
                        and not is_what_widget
                        and not getattr(self, "tokenized", False)
                        and not getattr(self, "locked", False)
                        and _is_pure_interp_text_arg(raw_text)
                    )
                    try:
                        self._okm_has_interp = has_interp
                        self._okm_is_pure_interp = is_pure_interp
                        if not is_pure_interp:
                            self._okm_post_sub_orig = None
                            self._okm_post_sub_tr = None
                        if not isinstance(raw_text, _TEXT_TYPE) or not _is_known_translated_output(raw_text) or _has_exact_dict_override(raw_text):
                            self._okm_orig_text = raw_text
                    except Exception:
                        pass
                    if is_pure_interp:
                        prev_ps_orig = getattr(self, "_okm_post_sub_orig", None)
                        prev_ps_tr = getattr(self, "_okm_post_sub_tr", None)
                        cur_before = getattr(self, "text", None)
                        restored_for_call = False
                        if prev_ps_orig is not None and prev_ps_tr is not None and _text_equals(cur_before, prev_ps_tr):
                            try:
                                self.text = prev_ps_orig
                                restored_for_call = True
                            except Exception:
                                pass
                        prev_hook = _TRANS["in_hook"]
                        _TRANS["in_hook"] = True
                        try:
                            res = orig_set_text(self, text, *args, **kwargs)
                        except Exception:
                            if restored_for_call:
                                try:
                                    self.text = cur_before
                                except Exception:
                                    pass
                            raise
                        finally:
                            _TRANS["in_hook"] = prev_hook
                        cur_after = getattr(self, "text", None)
                        if getattr(self, "locked", False):
                            if restored_for_call:
                                try:
                                    self.text = cur_before
                                except Exception:
                                    pass
                            return res
                        baseline_cmp = prev_ps_orig if restored_for_call else cur_before
                        if res is False:
                            changed_by_orig = False
                        elif res is True:
                            changed_by_orig = True
                        else:
                            changed_by_orig = not _text_equals(cur_after, baseline_cmp)
                        if upd_arg is False:
                            if not changed_by_orig or _text_equals(cur_after, baseline_cmp):
                                if restored_for_call:
                                    try:
                                        self.text = cur_before
                                    except Exception:
                                        pass
                            elif _TRANS["enabled"]:
                                prev_hook = _TRANS["in_hook"]
                                _TRANS["in_hook"] = True
                                try:
                                    if _apply_pure_interp_post_sub(self, r, capture=True):
                                        try:
                                            self.dirty = True
                                        except Exception:
                                            pass
                                        if hasattr(self, "kill_layout") and callable(self.kill_layout):
                                            self.kill_layout()
                                finally:
                                    _TRANS["in_hook"] = prev_hook
                            else:
                                try:
                                    self._okm_post_sub_orig = cur_after
                                    self._okm_post_sub_tr = None
                                    self._okm_applied_tr = None
                                except Exception:
                                    pass
                            _track_live_text(self)
                            return res
                        if not changed_by_orig:
                            if not _TRANS["enabled"]:
                                if restored_for_call:
                                    try:
                                        self._okm_post_sub_tr = None
                                        self._okm_applied_tr = None
                                        self.dirty = True
                                    except Exception:
                                        pass
                                    prev_hook = _TRANS["in_hook"]
                                    _TRANS["in_hook"] = True
                                    try:
                                        if hasattr(self, "kill_layout") and callable(self.kill_layout):
                                            self.kill_layout()
                                        if hasattr(self, "update") and callable(self.update):
                                            self.update()
                                    finally:
                                        _TRANS["in_hook"] = prev_hook
                            elif restored_for_call:
                                try:
                                    self.text = cur_before
                                except Exception:
                                    pass
                            _track_live_text(self)
                            return res
                        if _TRANS["enabled"]:
                            prev_hook = _TRANS["in_hook"]
                            _TRANS["in_hook"] = True
                            try:
                                if _apply_pure_interp_post_sub(self, r, capture=True):
                                    try:
                                        self.dirty = True
                                    except Exception:
                                        pass
                                    if hasattr(self, "kill_layout") and callable(self.kill_layout):
                                        self.kill_layout()
                                    if hasattr(self, "update") and callable(self.update):
                                        self.update()
                                    render_mod = getattr(getattr(r, "display", None), "render", None)
                                    redraw_fn = getattr(render_mod, "redraw", None) if render_mod is not None else None
                                    if callable(redraw_fn):
                                        try:
                                            redraw_fn(self, 0)
                                        except Exception:
                                            pass
                            finally:
                                _TRANS["in_hook"] = prev_hook
                        else:
                            try:
                                self._okm_post_sub_orig = cur_after
                                self._okm_post_sub_tr = None
                                self._okm_applied_tr = None
                            except Exception:
                                pass
                        _track_live_text(self)
                        return res
                    if _TRANS["enabled"] and not is_what_widget:
                        _TRANS["in_hook"] = True
                        try:
                            raw_stripped = _safe_text(raw_text).strip() if isinstance(raw_text, (_TEXT_TYPE, bytes)) else ""
                            active_who_match = bool(
                                _TRANS["in_do_display"] > 0
                                and _TRANS["active_say_who"] is not None
                                and raw_stripped
                                and raw_stripped == _TRANS["active_say_who"]
                            )
                            text_ctx = "renpy.who" if (getattr(self, "_okm_is_who", False) or active_who_match) else "renpy.text"
                            text = _translate_renpy_text_arg(text, text_ctx)
                        finally:
                            _TRANS["in_hook"] = False
                    try:
                        self._okm_applied_tr = text if text != raw_text else None
                    except Exception:
                        pass
                if is_what_widget:
                    prev_hook = _TRANS["in_hook"]
                    _TRANS["in_hook"] = True
                    try:
                        res = orig_set_text(self, text, *args, **kwargs)
                    finally:
                        _TRANS["in_hook"] = prev_hook
                else:
                    res = orig_set_text(self, text, *args, **kwargs)
                if not has_interp:
                    _track_live_text(self)
                return res
            text_cls.set_text = hooked_set_text
    if exp_mod is None:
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
                            resolved_it0 = _resolve_renpy_active_lang(it[0])
                            new_items.append((_translate_renpy_text_arg(resolved_it0, "renpy.menu"),) + it[1:])
                        elif isinstance(it, list) and len(it) >= 2 and isinstance(it[0], (_TEXT_TYPE, bytes)):
                            resolved_it0 = _resolve_renpy_active_lang(it[0])
                            new_items.append([_translate_renpy_text_arg(resolved_it0, "renpy.menu")] + it[1:])
                        else:
                            new_items.append(it)
                    items = new_items
                finally:
                    _TRANS["in_hook"] = False
                _capture_renpy_lookahead(start_at_current=True)
                _maybe_preload_current_scene(force=False)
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
    if _safe_hasattr(obj, "__dict__"):
        d = _safe_getattr(obj, "__dict__", None)
        if isinstance(d, dict):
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
    return _safe_hasattr(val, "__dict__")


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
    if _safe_hasattr(val, "__dict__"):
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
        elif _safe_hasattr(cur, p):
            sentinel = object()
            nxt = _safe_getattr(cur, p, sentinel)
            if nxt is sentinel:
                return None
            cur = nxt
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
    return _safe_getattr(parent, leaf, None)


def _set_child(parent, leaf, value):
    if isinstance(parent, dict) or type(parent).__name__ == "RevertableDict":
        parent[leaf] = value
    elif isinstance(parent, list) or type(parent).__name__ == "RevertableList":
        parent[int(leaf)] = value
    else:
        setattr(parent, leaf, value)


def _run_main_thread(fn, *args, **kwargs):
    renpy = _get_renpy()
    invoker = _get_renpy_export(renpy, "invoke_in_main_thread", None) if renpy is not None else None
    if callable(invoker):
        return invoker(fn, *args, **kwargs)
    if _is_main_thread():
        return fn(*args, **kwargs)
    return None


def _schedule_main_thread_action(renpy, fn, *args, **kwargs):
    invoker = _get_renpy_export(renpy, "invoke_in_main_thread", None) if renpy is not None else None
    if callable(invoker):
        return invoker(fn, *args, **kwargs)
    raise RuntimeError("invoke_in_main_thread unavailable")


def __okm_renpy_ready_info():
    renpy = _get_renpy()
    version_str = "Ren'Py"
    title_str = "Ren'Py Game"
    if renpy is not None:
        version_str = _get_renpy_version_str(renpy)
        cfg = _safe_getattr(renpy, "config", None)
        if cfg is not None:
            name = _safe_getattr(cfg, "name", None) or _safe_getattr(cfg, "window_title", None)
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
        "version": _get_renpy_version_str(renpy),
        "title": _safe_text(_safe_getattr(cfg, "name", "Ren'Py Game")) if cfg is not None else "Ren'Py Game",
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
        pers = _safe_getattr(renpy, "persistent", None) if renpy is not None else None
        save_fn = _safe_getattr(pers, "save", None) if pers is not None else None
        if callable(save_fn):
            try:
                save_fn()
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
    elif scope == "persistent" or type(parent).__name__ == "Persistent":
        p_dict = _safe_getattr(parent, "__dict__", None)
        cls_hasattr = _safe_getattr(type(parent), "_hasattr", None)
        exists = (leaf in p_dict) if isinstance(p_dict, dict) else (bool(cls_hasattr(parent, leaf)) if callable(cls_hasattr) else _safe_hasattr(parent, leaf))
        if exists:
            delattr(parent, leaf)
    elif _safe_hasattr(parent, leaf):
        delattr(parent, leaf)
    if scope == "persistent":
        renpy = _get_renpy()
        pers = _safe_getattr(renpy, "persistent", None) if renpy is not None else None
        save_fn = _safe_getattr(pers, "save", None) if pers is not None else None
        if callable(save_fn):
            try:
                save_fn()
            except Exception:
                pass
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
        jump_fn = _get_renpy_export(renpy, "jump", None)
        if not callable(jump_fn):
            raise RuntimeError("renpy.jump unavailable")
        _schedule_main_thread_action(renpy, jump_fn, label)
        return {"ok": True, "action": action, "label": label}
    if action == "call":
        label = params.get("label", "")
        if not label:
            raise ValueError("missing label")
        call_fn = _get_renpy_export(renpy, "call", None)
        if not callable(call_fn):
            raise RuntimeError("renpy.call unavailable")
        _schedule_main_thread_action(renpy, call_fn, label)
        return {"ok": True, "action": action, "label": label}
    if action == "rollback":
        rb_fn = _get_renpy_export(renpy, "rollback", None)
        if not callable(rb_fn):
            raise RuntimeError("renpy.rollback unavailable")
        _schedule_main_thread_action(renpy, rb_fn, force=True)
        return {"ok": True, "action": action}
    if action == "toggleDeveloper":
        if cfg is not None:
            cfg.developer = params.get("value", not bool(_safe_getattr(cfg, "developer", False)))
        return {"ok": True, "developer": bool(_safe_getattr(cfg, "developer", False))}
    if action == "toggleConsole":
        if cfg is not None:
            cfg.console = params.get("value", not bool(_safe_getattr(cfg, "console", False)))
        return {"ok": True, "console": bool(_safe_getattr(cfg, "console", False))}
    if action == "toggleSkip":
        if cfg is not None:
            if "value" in params:
                raw_skip = params["value"]
                if raw_skip in ("slow", "fast"):
                    cfg.skipping = raw_skip
                elif raw_skip:
                    cfg.skipping = "slow"
                else:
                    cfg.skipping = None
            else:
                cfg.skipping = None if _safe_getattr(cfg, "skipping", None) else "slow"
        return {"ok": True, "skipping": bool(_safe_getattr(cfg, "skipping", None))}
    if action == "toggleAuto":
        pref = _safe_getattr(game, "preferences", None) if game is not None else None
        if pref is not None:
            pref.afm_enable = params.get("value", not bool(_safe_getattr(pref, "afm_enable", False)))
        return {"ok": True, "autoForward": bool(_safe_getattr(pref, "afm_enable", False)) if pref is not None else False}
    if action == "quicksave":
        save_fn = _get_renpy_export(renpy, "save", None)
        if not callable(save_fn):
            raise RuntimeError("renpy.save unavailable")
        _run_main_thread(save_fn, "quick-1", "OKM QuickSave")
        return {"ok": True, "action": action}
    if action == "quickload":
        load_fn = _get_renpy_export(renpy, "load", None)
        if not callable(load_fn):
            raise RuntimeError("renpy.load unavailable")
        _schedule_main_thread_action(renpy, load_fn, "quick-1")
        return {"ok": True, "action": action}
    if action == "restartInteraction":
        ri_fn = _get_renpy_export(renpy, "restart_interaction", None)
        if not callable(ri_fn):
            raise RuntimeError("renpy.restart_interaction unavailable")
        _run_main_thread(ri_fn)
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
            cur = _safe_getattr(cur, p, None)
    return cur


def _data_inspect(params):
    path = params.get("path", "renpy.store")
    obj = _resolve_path(path)
    if obj is None:
        return {"path": path, "type": "null", "entries": []}
    items = _children_items(obj, include_private=False)[:200]
    if not items and not isinstance(obj, (dict, list, tuple)) and not _safe_hasattr(obj, "__dict__"):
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

        if isinstance(obj, dict) or type(obj).__name__ == "RevertableDict" or _safe_hasattr(obj, "__dict__"):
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
            res = _call_on_renpy_main_thread(lambda: _store_set(params))
        elif method == "store.delete":
            res = _call_on_renpy_main_thread(lambda: _store_delete(params))
        elif method == "adv.labels":
            res = _adv_labels(params)
        elif method == "adv.control":
            res = _call_on_renpy_main_thread(lambda: _adv_control(params))
        elif method == "script.eval":
            res = _call_on_renpy_main_thread(lambda: _script_eval(params))
        elif method == "data.snapshot":
            res = _data_snapshot()
        elif method == "data.applyPatch":
            res = _call_on_renpy_main_thread(lambda: _data_apply_patch(params))
        elif method == "data.inspect":
            res = _data_inspect(params)
        elif method == "data.set":
            res = _call_on_renpy_main_thread(lambda: _data_set(params))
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
            _call_on_renpy_main_thread(__okm_renpy_tick_locks)
            res = rule
        elif method == "lock.remove":
            rid = params.get("id")
            _LOCKS[:] = [x for x in _LOCKS if x.get("id") != rid]
            res = {"removed": True}
        elif method == "translation.configure":
            prev_enabled = _TRANS["enabled"]
            prev_capture = _TRANS["capture"]
            if "enabled" in params:
                _TRANS["enabled"] = bool(params["enabled"])
            if "captureUntranslated" in params:
                _TRANS["capture"] = bool(params["captureUntranslated"])
            if "maxCaptured" in params:
                _TRANS["max_captured"] = max(100, int(params["maxCaptured"] or 2000))
            _apply_lookahead_config(params, prev_enabled, prev_capture)
            if _TRANS["enabled"]:
                _install_translation_hooks()
                _maybe_preload_current_scene(force=False)
            else:
                _install_periodic_pump(_get_renpy())
            _sync_window_title()
            if prev_enabled != _TRANS["enabled"]:
                _refresh_live_renpy_texts(force_restart=True)
            res = {
                "enabled": _TRANS["enabled"],
                "captureUntranslated": _TRANS["capture"],
                "lookaheadPreset": _TRANS["lookahead_preset"],
                "lookaheadDepth": _TRANS["lookahead_depth"],
                "lookaheadBranchPeek": _TRANS["lookahead_branch_peek"],
                "preloadScene": _TRANS["preload_scene"],
                "dictSize": len(_TRANS["dict"]),
                "hitCount": _TRANS["hits"],
                "missCount": _TRANS["misses"],
                "capturedCount": len(_TRANS["captured"]),
                "hooksInstalled": _TRANS["hooked"],
            }
        elif method == "translation.setEntries":
            tx_id = _safe_text(params.get("txId")) if params.get("txId") else ""
            silent = bool(params.get("silent"))
            if params.get("abort"):
                staged = _TRANS.get("staged")
                if staged is not None and (not tx_id or not staged.get("tx_id") or staged.get("tx_id") == tx_id):
                    _TRANS["staged"] = None
                res = {
                    "ok": True,
                    "aborted": True,
                    "dictSize": len(_TRANS["dict"]),
                }
            elif params.get("staged") or params.get("commit"):
                if params.get("replace"):
                    _TRANS["staged"] = {
                        "tx_id": tx_id,
                        "is_replace": True,
                        "dict": {},
                        "post_sub_dict": {},
                        "num_tpl": {},
                        "outputs": set(),
                        "interp_output_res": [],
                        "interp_output_seen": set(),
                    }
                elif _TRANS.get("staged") is None:
                    raise RuntimeError("translation.setEntries staged transaction not initialized")
                elif _TRANS["staged"].get("tx_id") != tx_id:
                    raise RuntimeError("translation.setEntries staged txId mismatch")
                st_buf = _TRANS["staged"]
                incoming = params.get("entries") or {}
                added = 0
                rejected_unsafe = 0
                for k, v in incoming.items():
                    tk = _safe_text(k)
                    tv = _safe_text(v)
                    if tk and tv:
                        if not _is_safe_renpy_translation(tk, tv):
                            rejected_unsafe += 1
                            continue
                        st_buf["dict"][tk] = tv
                        if "[[" in tk:
                            pk = _unescape_renpy_double_brackets(tk)
                            if pk and pk != tk:
                                pv = _unescape_renpy_double_brackets(tv)
                                st_buf["post_sub_dict"][pk] = pv
                        _register_num_template(tk, tv, st_buf["num_tpl"])
                        _register_translated_output(tv, st_buf, orig=tk)
                        added += 1
                if params.get("commit"):
                    _TRANS["dict"] = st_buf["dict"]
                    _TRANS["post_sub_dict"] = st_buf["post_sub_dict"]
                    _TRANS["num_tpl"] = st_buf["num_tpl"]
                    _TRANS["outputs"] = st_buf["outputs"]
                    _TRANS["interp_output_res"] = st_buf["interp_output_res"]
                    _TRANS["interp_output_seen"] = st_buf["interp_output_seen"]
                    _recompute_dict_lang_hints(_TRANS["dict"])
                    if st_buf.get("is_replace"):
                        _TRANS["recent_escaped_pre_sub"].clear()
                        _TRANS["recent_escaped_order"][:] = []
                    _TRANS["staged"] = None
                    if _TRANS["enabled"] and not silent:
                        _install_periodic_pump(_get_renpy())
                        _sync_window_title()
                        _refresh_live_renpy_texts(force_restart=True)
                    res = {
                        "ok": True,
                        "added": added,
                        "committed": True,
                        "rejectedUnsafe": rejected_unsafe,
                        "dictSize": len(_TRANS["dict"]),
                        "debug": {
                            "periodicInstalled": _TRANS["periodic_installed"],
                            "periodicTicks": _TRANS["periodic_ticks"],
                            "refreshRuns": _TRANS["refresh_runs"],
                            "scopesHit": _TRANS["refresh_scopes_hit"],
                            "widgetsHit": _TRANS["refresh_widgets_hit"],
                            "screens": _TRANS["refresh_last_screens"],
                            "lastErr": _TRANS["refresh_last_err"],
                        },
                    }
                else:
                    res = {
                        "ok": True,
                        "added": added,
                        "staged": True,
                        "stagedSize": len(st_buf["dict"]),
                        "rejectedUnsafe": rejected_unsafe,
                        "dictSize": len(_TRANS["dict"]),
                    }
            else:
                if params.get("replace"):
                    _TRANS["staged"] = None
                    _TRANS["dict"].clear()
                    _TRANS["post_sub_dict"].clear()
                    _TRANS["num_tpl"].clear()
                    _TRANS["outputs"].clear()
                    _TRANS["interp_output_res"][:] = []
                    _TRANS["interp_output_seen"].clear()
                    _TRANS["recent_escaped_pre_sub"].clear()
                    _TRANS["recent_escaped_order"][:] = []
                incoming = params.get("entries") or {}
                added = 0
                rejected_unsafe = 0
                for k, v in incoming.items():
                    tk = _safe_text(k)
                    tv = _safe_text(v)
                    if tk and tv:
                        if not _is_safe_renpy_translation(tk, tv):
                            rejected_unsafe += 1
                            continue
                        _TRANS["dict"][tk] = tv
                        if "[[" in tk:
                            pk = _unescape_renpy_double_brackets(tk)
                            if pk and pk != tk:
                                pv = _unescape_renpy_double_brackets(tv)
                                _TRANS["post_sub_dict"][pk] = pv
                        _register_num_template(tk, tv)
                        _register_translated_output(tv, orig=tk)
                        added += 1
                _recompute_dict_lang_hints(_TRANS["dict"])
                if added > 0 and _TRANS["enabled"] and not silent:
                    _install_periodic_pump(_get_renpy())
                    _sync_window_title()
                    _refresh_live_renpy_texts(force_restart=True)
                res = {
                    "ok": True,
                    "added": added,
                    "rejectedUnsafe": rejected_unsafe,
                    "dictSize": len(_TRANS["dict"]),
                    "debug": {
                        "periodicInstalled": _TRANS["periodic_installed"],
                        "periodicTicks": _TRANS["periodic_ticks"],
                        "refreshRuns": _TRANS["refresh_runs"],
                        "scopesHit": _TRANS["refresh_scopes_hit"],
                        "widgetsHit": _TRANS["refresh_widgets_hit"],
                        "screens": _TRANS["refresh_last_screens"],
                        "lastErr": _TRANS["refresh_last_err"],
                    },
                }
        elif method == "translation.pollCaptured":
            if _TRANS["enabled"] and _TRANS["capture"] and _TRANS["preload_scene"]:
                _maybe_preload_current_scene(force=False)
            lim = max(1, min(500, int(params.get("limit") or 100)))
            batch = _TRANS["captured"][:lim]
            del _TRANS["captured"][:lim]
            for it in batch:
                _TRANS["captured_set"].discard(it["original"])
            la_items = []
            la_replace = False
            if _TRANS["lookahead_dirty"]:
                la_items = _TRANS["lookahead_queue"]
                _TRANS["lookahead_queue"] = []
                _TRANS["lookahead_dirty"] = False
                la_replace = True
            pre_batch = []
            pre_reset = False
            if _TRANS["preload_reset_pending"]:
                pre_reset = True
                _TRANS["preload_reset_pending"] = False
            if _TRANS["preload_queue"]:
                pre_batch = _TRANS["preload_queue"][:100]
                del _TRANS["preload_queue"][:100]
            new_custom = []
            for cn in _TRANS["custom_names"]:
                key = ("custom", cn.lower())
                if key not in _TRANS["reported_roster"]:
                    _TRANS["reported_roster"].add(key)
                    new_custom.append(cn)
            new_cast = []
            for cn in _TRANS["cast_names"]:
                key = ("cast", cn.lower())
                if key not in _TRANS["reported_roster"]:
                    _TRANS["reported_roster"].add(key)
                    new_cast.append(cn)
            res = {
                "items": batch,
                "remaining": len(_TRANS["captured"]),
                "hitCount": _TRANS["hits"],
                "missCount": _TRANS["misses"],
                "dictSize": len(_TRANS["dict"]),
                "lookaheadItems": la_items,
                "lookaheadReplace": la_replace,
                "preloadItems": pre_batch,
                "preloadReset": pre_reset,
                "recentContext": list(_TRANS["recent_shown"]),
                "customNames": new_custom,
                "castNames": new_cast,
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
                                resolved_who = _resolve_ast_speaker(who, r)
                                if resolved_who:
                                    _add_rp(resolved_who, fname + " speaker")
                                    _record_cast_name(resolved_who)
                                else:
                                    ws = _safe_text(who).strip()
                                    if ws and not re.match(r"^[A-Za-z_][A-Za-z0-9_]*$", ws):
                                        _add_rp(ws, fname + " speaker")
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
                            cls_names = [getattr(b, "__name__", "") for b in getattr(type(sv), "__mro__", ())]
                            is_char = (
                                "ADVCharacter" in cls_names
                                or "NVLCharacter" in cls_names
                                or (hasattr(sv, "do_display") and isinstance(getattr(sv, "name", None), (_TEXT_TYPE, bytes)))
                            )
                            if is_char:
                                nm = getattr(sv, "name", None)
                                if nm and isinstance(nm, (_TEXT_TYPE, bytes)):
                                    _add_rp(nm, "Character:" + sk)
                                    _record_cast_name(nm)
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
