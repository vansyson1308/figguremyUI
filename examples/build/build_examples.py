#!/usr/bin/env python3
"""Build the example prototypes from nothing, through the headless MCP server.

    python3 examples/build/build_examples.py --cli target/debug/figguremyui-cli --out examples
    python3 examples/build/build_examples.py --cli ... --out /tmp/x --only pantry-dashboard

Each example is one function below (`signup_flow`, `pantry_dashboard`, `bike_repair_booking`,
`swim_signup_directions`, `gym_for_everyone`) that
starts `figguremyui-cli --no-system-fonts mcp` (built-in fonts only, so the layout is the same on
every machine), builds the file with `run_command`, `batch`, `create_node` and `set_properties` as
an AI agent would, checks it, and saves it. The same binary gives the same bytes: nothing here
reads the clock, random numbers or the machine's fonts.

Over MCP every command runs as the client's AI agent ("Example builder (agent)"), so the end
states, screen states and required elements it declares and the decisions it records are
*proposals* that wait for a person. The separate step `accept_as_maintainer()` (on by default;
`--no-accept-as-maintainer` leaves the proposals in place) then runs `figguremyui-cli run`, which
acts as the user, to accept them. The maintainers' acceptance step stands in for a person's review
of these example files; in your own files an agent's proposals stay proposals until you accept
them.

Any tool error stops the build with a non-zero exit, naming the call and the error. Standard
library only.
"""

import argparse
import json
import os
import subprocess
import sys
import tempfile

CLIENT = {"name": "examples-build", "title": "Example builder", "version": "1"}


class BuildError(Exception):
    pass


# ---------------------------------------------------------------------------------------------
# MCP stdio client (newline-delimited JSON-RPC 2.0)
# ---------------------------------------------------------------------------------------------


class Mcp:
    def __init__(self, cli):
        self.proc = subprocess.Popen(
            [cli, "--no-system-fonts", "mcp"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        )
        self.next_id = 0
        self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": CLIENT})
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def _send(self, msg):
        self.proc.stdin.write(json.dumps(msg, ensure_ascii=False).encode("utf-8") + b"\n")
        self.proc.stdin.flush()

    def request(self, method, params):
        self.next_id += 1
        self._send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        line = self.proc.stdout.readline()
        if not line:
            raise BuildError("the MCP server closed its output during %s (exit code %s)" % (method, self.proc.poll()))
        reply = json.loads(line)
        if "error" in reply:
            raise BuildError("%s: JSON-RPC error %s" % (method, json.dumps(reply["error"], ensure_ascii=False)))
        return reply.get("result", {})

    def call(self, tool, args):
        """A tool call that must succeed: the first text block, read as JSON when it is JSON."""
        res = self.request("tools/call", {"name": tool, "arguments": args})
        texts = [c.get("text", "") for c in res.get("content", []) if c.get("type") == "text"]
        if res.get("isError"):
            raise BuildError("%s %s\n  failed: %s" % (tool, json.dumps(args, ensure_ascii=False)[:1500], texts[0] if texts else res))
        if not texts:
            return res
        try:
            return json.loads(texts[0])
        except ValueError:
            return texts[0]

    def run(self, command, params=None):
        return self.call("run_command", {"command": command, "params": params or {}})

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=30)
        except Exception:
            self.proc.kill()


# ---------------------------------------------------------------------------------------------
# A small vocabulary over the commands: theme variables, text styles, layout frames and texts
# ---------------------------------------------------------------------------------------------

# Colours, per mode. Text colours pass WCAG AA (4.5:1) on the surfaces they are used on:
# text on surface 15.6:1, muted on surface 6.9:1 (6.4:1 on canvas), on_accent on accent >= 5.8:1,
# danger on surface 6.5:1 (5.5:1 on danger_soft), success on success_soft 4.65:1,
# muted on disabled 5.4:1.
BASE_THEME = {
    "canvas": "#F4F6F8",
    "surface": "#FFFFFF",
    "text": "#1B2430",
    "muted": "#4D5B6A",
    "border": "#8A96A3",
    "divider": "#D5DBE1",
    "on_accent": "#FFFFFF",
    "danger": "#B3261E",
    "danger_soft": "#FCE8E6",
    "success": "#1E7B45",
    "success_soft": "#E6F4EA",
    "disabled": "#DDE3E8",
    "scrim": "#1B243066",
}

TEXT_STYLES = {
    # name: (size, style, line height)
    "Display": (28, "Bold", 34),
    "Title": (22, "Bold", 28),
    "Heading": (17, "SemiBold", 24),
    "Body": (15, "Regular", 22),
    "Label": (14, "SemiBold", 20),
    "Caption": (13, "Regular", 18),
}
FONT = "Inter"


class Builder:
    def __init__(self, mcp, accent):
        self.m = mcp
        self.styles = {}
        theme = dict(BASE_THEME)
        theme.update(accent)
        self.theme = theme
        # What the agent proposed and the maintainers' step accepts (see accept_as_maintainer).
        self.proposed_end_states = []
        self.proposed_decisions = []
        self.proposed_states = []
        self.proposed_required = []

    # -- setup ------------------------------------------------------------------------------
    def setup_theme(self):
        styles = self.m.run("text.fonts", {"family": FONT})
        for _, (_, style, _) in TEXT_STYLES.items():
            if style not in styles:
                raise BuildError("this figguremyui-cli has no %s %s: build it with craft-fonts (CRAFT_FONTS_DIR), "
                                 "or the text would lay out in nothing" % (FONT, style))
        self.m.call("batch", {"label": "Theme colours", "commands": [
            {"command": "variable.createCollection", "params": {"name": "Theme", "modes": ["Light"]}}] + [
            {"command": "variable.create", "params": {"collection": "Theme", "name": name, "type": "color", "value": self.theme[name]}}
            for name in sorted(self.theme)]})
        for name, (size, style, lh) in TEXT_STYLES.items():
            r = self.m.run(
                "style.create",
                {"type": "text", "name": name, "value": {"fontFamily": FONT, "fontStyle": style, "fontSize": size, "lineHeight": lh}},
            )
            self.styles[name] = r["id"] if isinstance(r, dict) and "id" in r else r

    def collection(self, name, variables):
        """A collection of prototype state: [(name, type, value)]."""
        self.m.call("batch", {"label": name + " variables", "commands": [
            {"command": "variable.createCollection", "params": {"name": name, "modes": ["Default"]}}] + [
            {"command": "variable.create", "params": {"collection": name, "name": vname, "type": vtype, "value": value}}
            for vname, vtype, value in variables]})

    # -- layers -----------------------------------------------------------------------------
    def node(self, kind, parent=None, name=None, props=None, **kw):
        args = {"type": kind}
        if parent is not None:
            args["parent"] = parent
        if name is not None:
            args["name"] = name
        args.update(kw)
        if props:
            args["props"] = props
        return self.m.call("create_node", args)["id"]

    def frame(self, parent=None, name="Frame", layout=None, gap=None, padding=None, fill=None, stroke=None, radius=None,
              w=None, h=None, x=None, y=None, sizing=None, align=None, cross=None, wrap=None, cross_gap=None, clip=None,
              extra=None):
        props = {}
        if fill is not None:
            props["fill"] = {"$var": "Theme/" + fill}
        else:
            props["fill"] = "none"
        if stroke is not None:
            props["stroke"] = {"$var": "Theme/" + stroke}
            props["strokeWeight"] = 1
            props["strokeAlign"] = "inside"
        if radius is not None:
            props["cornerRadius"] = radius
        if layout is not None:
            props["layout"] = layout
            if gap is not None:
                props["gap"] = gap
            if padding is not None:
                props["padding"] = padding
            if align is not None:
                props["mainAlign"] = align
            if cross is not None:
                props["crossAlign"] = cross
            if wrap is not None:
                props["wrap"] = wrap
            if cross_gap is not None:
                props["crossGap"] = cross_gap
        if clip is not None:
            props["clip"] = clip
        kw = {}
        for k, v in (("x", x), ("y", y), ("width", w), ("height", h)):
            if v is not None:
                kw[k] = v
        nid = self.node("frame", parent, name, props, **kw)
        later = {}
        if sizing is not None:
            later["sizingH"], later["sizingV"] = sizing
        if extra:
            later.update(extra)
        if later:
            self.set(nid, later)
        return nid

    def text(self, parent, chars, style="Body", color="text", name=None, fill_width=False, align=None, extra=None):
        props = {"textStyle": self.styles[style], "fill": {"$var": "Theme/" + color}}
        nid = self.node("text", parent, name or chars[:40], props, text=chars)
        later = {}
        if fill_width:
            later["sizingH"] = "fill"
            later["textAutoResize"] = "height"
        if align is not None:
            later["textAlign"] = align
        if extra:
            later.update(extra)
        if later:
            self.set(nid, later)
        return nid

    def set(self, ids, props):
        if not isinstance(ids, list):
            ids = [ids]
        return self.m.call("set_properties", {"ids": ids, "props": props})

    def bind(self, ids, field, variable):
        if not isinstance(ids, list):
            ids = [ids]
        return self.m.run("variable.bind", {"ids": ids, "field": field, "variable": variable})

    def instance(self, component, parent, name=None, props=None, sizing=None):
        nid = self.m.run("instance.create", {"component": component, "parent": parent})["id"]
        later = {}
        if name:
            later["name"] = name
        if sizing:
            later["sizingH"], later["sizingV"] = sizing
        if later:
            self.set(nid, later)
        if props:
            self.m.run("instance.setProperties", {"ids": [nid], "properties": props})
        return nid

    def child(self, root, name):
        """The id of the first layer called `name` under `root` (instance children included)."""
        r = self.m.run("node.find", {"root": root, "name": name, "limit": 50})
        for i in r["ids"]:
            n = self.m.call("get_node", {"id": i, "depth": 0, "fields": ["name"]})
            if n.get("name") == name:
                return i
        raise BuildError("no layer named %r under %s" % (name, root))

    def on(self, node, trigger, actions, **extra):
        trig = trigger if isinstance(trigger, dict) else {"type": trigger}
        p = {"id": node, "trigger": trig}
        if isinstance(actions, list):
            p["actions"] = actions
        else:
            p["action"] = actions
        p.update(extra)
        return self.m.run("proto.interaction.add", p)



    def override(self, inst, layer, chars):
        """Override the text of layer `layer` (by name) inside instance `inst`."""
        self.m.run("text.set", {"id": self.child(inst, layer), "characters": chars})

    def variant_set(self, name, x, y, variants, gap=40):
        """A component set `name` from `variants`: [(variant name, fn(frame id)), ...]. Each fn
        builds the variant's frame (made by `make(name, x, y)`), returning its id. Returns the set
        id and {variant name: component id}."""
        ids = []
        cx = x
        for vname, build in variants:
            fid = build(vname, cx, y)
            comp = self.m.run("component.create", {"ids": [fid]})["id"]
            ids.append(comp)
            w = self.m.call("get_node", {"id": comp, "depth": 0, "fields": ["width"]})["width"]
            cx += w + gap
        s = self.m.run("component.combineVariants", {"ids": ids})["id"]
        self.set(s, {"name": name})
        names = {}
        for comp in ids:
            names[self.m.call("get_node", {"id": comp, "depth": 0, "fields": ["name"]})["name"]] = comp
        return s, names

    # -- design context and flow ------------------------------------------------------------
    def end_state(self, frame, reason):
        r = self.m.run("proto.endState.set", {"id": frame, "reason": reason})
        if r.get("status") == "proposed":
            self.proposed_end_states.append(frame)

    def decision(self, wait=False, **kw):
        """`wait`: nobody has reviewed it, so accept_as_maintainer() leaves it a proposal."""
        r = self.m.run("design.decision.add", kw)
        if r.get("status") == "proposed" and not wait:
            self.proposed_decisions.append(r["id"])
        return r["id"]

    def state(self, frame, kind, shown_by, reason, name=None):
        """Declare a state of screen `frame` (proto.state.set): `shown_by` is {"node": id} or
        {"instance": id, "variant": name}."""
        p = {"frame": frame, "kind": kind, "shownBy": shown_by, "reason": reason}
        if name:
            p["name"] = name
        r = self.m.run("proto.state.set", p)
        if r["state"].get("status") == "proposed":
            key = {"frame": frame, "kind": kind}
            if name:
                key["name"] = name
            self.proposed_states.append(key)

    def required(self, text, screens, nodes):
        """A required element of the brief (design.required.add), linked to its layers."""
        r = self.m.run("design.required.add", {"text": text, "screens": screens, "nodes": nodes})
        if r.get("status") == "proposed":
            self.proposed_required.append(r["id"])
        return r["id"]

    def assumption(self, text, links):
        return self.m.run("design.assumption.add", {"text": text, "links": links})["id"]

    def scenario(self, name, start, purpose, steps, expect=None):
        p = {"name": name, "start": start, "purpose": purpose, "steps": steps}
        if expect is not None:
            p["expect"] = expect
        return self.m.run("proto.scenario.add", p)["id"]


def set_var(variable, value):
    return {"type": "setVariable", "variable": variable, "value": value}


def set_expr(variable, expression):
    return {"type": "setVariable", "variable": variable, "expression": expression}


def nav(dest):
    return {"type": "navigate", "dest": dest}


def back():
    return {"type": "back"}


def when(*blocks):
    """A conditional: blocks of (expression, [actions]); expression None is the else."""
    out = []
    for cond, acts in blocks:
        b = {"actions": acts}
        if cond is not None:
            b["expression"] = cond
        out.append(b)
    return {"type": "conditional", "blocks": out}


def click(node, note=None, expect=None, gesture=None):
    s = {"type": "gesture", "node": node}
    if gesture:
        s["gesture"] = gesture
    if note:
        s["note"] = note
    if expect is not None:
        s["expect"] = expect
    return s


def typing(variable, value, note, expect=None):
    s = {"type": "setVariable", "variable": variable, "value": value, "note": note}
    if expect is not None:
        s["expect"] = expect
    return s


def wait(note=None, expect=None):
    s = {"type": "wait"}
    if note:
        s["note"] = note
    if expect is not None:
        s["expect"] = expect
    return s


# ---------------------------------------------------------------------------------------------
# Components the examples share (each file gets its own copy, built from scratch)
# ---------------------------------------------------------------------------------------------


def make_button(b, x, y, width=342, name="Button", hug=False):
    """Button: State=Default|Pressed|Disabled. Default shows Pressed while pressed. `hug`: as wide
    as its label (desktop toolbars), else `width` wide (phone screens stretch it)."""

    def variant(fill, color):
        def build(vname, cx, cy):
            pad = [12, 16, 12, 16] if hug else [15, 20, 15, 20]
            f = b.frame(name=vname, layout="horizontal", padding=pad, fill=fill, radius=12 if not hug else 10, w=width, h=52,
                        x=cx, y=cy, align="center", cross="center", sizing=("hug" if hug else "fixed", "hug"),
                        extra={"minHeight": 44 if hug else 52, "minWidth": 44})
            b.text(f, "Button", "Label", color, name="label", align="center", fill_width=not hug)
            return f
        return build

    s, v = b.variant_set(name, x, y, [
        ("State=Default", variant("accent", "on_accent")),
        ("State=Pressed", variant("accent_pressed", "on_accent")),
        ("State=Disabled", variant("disabled", "muted")),
    ])
    b.on(v["State=Default"], "onPress", {"type": "changeTo", "dest": v["State=Pressed"]})
    return s, v


def make_text_button(b, x, y, wraps=False):
    """Text button: a link-like action with a 44 px tall target. No left padding, so its text lines
    up with the text above and below it. `wraps`: a copy that fills its column puts a long or
    enlarged label on more lines."""
    f = b.frame(name="Text button", layout="horizontal", padding=[12, 12, 12, 0], w=80, h=44, x=x, y=y,
                align="min" if wraps else "center", cross="center", sizing=("hug", "hug"), extra={"minHeight": 44, "minWidth": 44})
    b.text(f, "Action", "Label", "accent", name="label", fill_width=wraps)
    return b.m.run("component.create", {"ids": [f]})["id"]


def make_field(b, x, y, width=342):
    """Field: State=Empty|Filled|Error, with a label, a placeholder, a value and an error message."""

    def variant(kind):
        def build(vname, cx, cy):
            f = b.frame(name=vname, layout="vertical", gap=6, w=width, h=100, x=cx, y=cy, sizing=("fixed", "hug"))
            b.text(f, "Label", "Label", "text", name="label", fill_width=True)
            box = b.frame(f, "box", layout="horizontal", padding=[13, 14, 13, 14], fill="surface",
                          stroke="danger" if kind == "Error" else "border", radius=10, cross="center",
                          sizing=("fill", "hug"), extra={"minHeight": 48, "strokeWeight": 2 if kind == "Error" else 1})
            ph = b.text(box, "Placeholder", "Body", "muted", name="placeholder", fill_width=True)
            val = b.text(box, "Value", "Body", "text", name="value", fill_width=True)
            err = b.text(f, "Error message", "Caption", "danger", name="error", fill_width=True)
            if kind == "Filled":
                b.set([ph, err], {"visible": False})
            elif kind == "Error":
                b.set([val], {"visible": False})
            else:
                b.set([val, err], {"visible": False})
            return f
        return build

    return b.variant_set("Field", x, y, [("State=" + k, variant(k)) for k in ("Empty", "Filled", "Error")])


def make_checkbox(b, x, y):
    """Checkbox: Checked=No|Yes, a 24 px box in the top-left corner of a 44 px target (level with the
    first line of a label beside it, and with the left edge of the fields above it)."""

    def variant(on):
        def build(vname, cx, cy):
            f = b.frame(name=vname, layout="horizontal", w=44, h=44, x=cx, y=cy, align="min", cross="min")
            box = b.frame(f, "box", fill="accent" if on else "surface", stroke=None if on else "border", radius=6, w=24, h=24,
                          extra={"strokeWeight": 2} if not on else None)
            if on:
                b.node("vector", box, "tick", {"fill": "none", "stroke": {"$var": "Theme/on_accent"}, "strokeWeight": 2.5,
                                                "strokeCap": "round", "strokeJoin": "round"},
                       path="M6 12.5 L10.5 17 L18 8", x=0, y=0)
            return f
        return build

    return b.variant_set("Checkbox", x, y, [("Checked=No", variant(False)), ("Checked=Yes", variant(True))])


def make_chip(b, x, y, name="Chip", width=110):
    """A choice: Selected=No|Yes (segments, date and time chips, filters)."""

    def variant(on):
        def build(vname, cx, cy):
            f = b.frame(name=vname, layout="horizontal", padding=[12, 12, 12, 12], fill="accent" if on else "surface",
                        stroke=None if on else "border", radius=10, w=width, h=44, x=cx, y=cy, align="center", cross="center",
                        sizing=("fixed", "hug"), extra={"minHeight": 44})
            b.text(f, "Option", "Label", "on_accent" if on else "text", name="label", align="center")
            return f
        return build

    return b.variant_set(name, x, y, [("Selected=No", variant(False)), ("Selected=Yes", variant(True))])


# ---------------------------------------------------------------------------------------------
# 1. Sign-up flow: "Lớp bơi cộng đồng: đăng ký"
# ---------------------------------------------------------------------------------------------

SIGNUP_PARAGRAPH = (
    "Khóa học dành cho người mới bắt đầu từ sáu tuổi trở lên, học tại bể bơi của phường vào các buổi tối "
    "trong tuần. Mỗi buổi kéo dài bốn mươi lăm phút, có huấn luyện viên hướng dẫn và nhân viên cứu hộ trực "
    "suốt giờ học. Đăng ký chỉ mất khoảng hai phút; sau đó lớp sẽ gửi mã xác nhận đến số điện thoại hoặc "
    "email của bạn."
)
CONSENT = (
    "Tôi đồng ý để lớp bơi liên lạc với tôi qua số điện thoại hoặc email ở trên về lịch học, và tôi đã đọc "
    "nội quy an toàn của bể bơi cộng đồng."
)
# The hint under "Tiếp tục", before and after the consent box is ticked (it stays, so the button
# doesn't move), and what the error summary says.
CONSENT_HINT = "Hãy đánh dấu ô đồng ý để bật nút Tiếp tục."
CONSENT_HINT_DONE = "Đã đồng ý. Bấm Tiếp tục để nhận mã xác nhận."
CONSENT_ERROR = "Hãy đánh dấu ô đồng ý ở phía trên trước khi tiếp tục."
MISSING_BOTH = "Còn thiếu họ tên và cách liên lạc. Hãy điền hai ô được đánh dấu đỏ."
MISSING_NAME = "Còn thiếu họ và tên người học."
MISSING_CONTACT = "Còn thiếu số điện thoại hoặc email."


def signup_flow(b):
    m = b.m
    m.run("page.rename", {"name": "Sign-up flow"})
    b.setup_theme()
    b.collection("Sign-up", [
        ("name_filled", "boolean", False),
        ("contact_filled", "boolean", False),
        ("consent", "boolean", False),
        ("needs_consent", "boolean", True),
        ("attempts", "number", 0),
        ("error_message", "string", ""),
        ("show_error", "boolean", False),
        # What the error summary is about: "consent" (the greyed button was tapped) or "fields"
        # (Continue found empty fields). A fix updates or hides it.
        ("error_kind", "string", ""),
        ("consent_hint", "string", CONSENT_HINT),
        ("name_state", "string", "Empty"),
        ("contact_state", "string", "Empty"),
        ("code_filled", "boolean", False),
        ("code_state", "string", "Empty"),
        ("age_group", "string", "6–11 tuổi"),
        ("age_child", "string", "Yes"),
        ("age_teen", "string", "No"),
        ("age_adult", "string", "No"),
        ("consent_box", "string", "No"),
    ])
    m.run("proto.settings", {"device": "iPhone 16"})

    # Components, in a row under the screens.
    button, bv = make_button(b, 0, 1000)
    text_button = make_text_button(b, 1240, 1000)
    field, fv = make_field(b, 0, 1120)
    checkbox, cv = make_checkbox(b, 1240, 1120)
    chip, chv = make_chip(b, 1460, 1120, name="Segment")

    W, H = 390, 844
    xs = [0, 470, 940, 1410]

    def screen(name, x, padding=(24, 24, 32, 24)):
        # Scrolls once longer or enlarged text needs more than the screen.
        return b.frame(name=name, layout="vertical", gap=24, padding=list(padding), fill="surface", w=W, h=H, x=x, y=0,
                       align="spaceBetween", clip=True, extra={"overflow": "vertical"})

    def column(parent, name, gap=16):
        return b.frame(parent, name, layout="vertical", gap=gap, sizing=("fill", "hug"))

    def btn(parent, label, name, state=None):
        i = b.instance(button, parent, name=name, sizing=("fill", "hug"), props={"State": state} if state else None)
        b.override(i, "label", label)
        return i

    def link(parent, label, name):
        i = b.instance(text_button, parent, name=name)
        b.override(i, "label", label)
        return i

    def a_field(parent, name, label, placeholder, value, error, state_var):
        i = b.instance(field, parent, name=name, sizing=("fill", "hug"))
        b.override(i, "label", label)
        b.override(i, "placeholder", placeholder)
        b.override(i, "value", value)
        b.override(i, "error", error)
        b.bind(i, "componentProperties/State", state_var)
        return i

    # -- Welcome
    welcome = screen("Welcome", xs[0], padding=(56, 24, 32, 24))
    intro = column(welcome, "Intro")
    b.text(intro, "Phường Sông Mây · Khóa học mùa hè", "Caption", "muted", name="Eyebrow", fill_width=True)
    b.text(intro, "Lớp bơi cộng đồng", "Display", "text", name="Title", fill_width=True)
    b.text(intro, SIGNUP_PARAGRAPH, "Body", "text", name="About the class", fill_width=True)
    facts = b.frame(intro, "Facts", layout="vertical", gap=8, padding=[16, 16, 16, 16], fill="canvas", radius=12,
                    sizing=("fill", "hug"))
    for line in ("Hai buổi mỗi tuần: tối thứ Ba và tối thứ Năm", "Tối đa 12 học viên mỗi lớp", "Ba nhóm tuổi: 6–11, 12–17 và từ 18 tuổi"):
        b.text(facts, "• " + line, "Body", "text", name="Fact", fill_width=True)
    wfoot = column(welcome, "Footer", gap=12)
    start = btn(wfoot, "Đăng ký ngay", "Start sign-up")
    b.text(wfoot, "Bản mẫu: dữ liệu là giả lập, không có máy chủ.", "Caption", "muted", name="Prototype note",
           fill_width=True, align="center")

    # -- Sign-up form
    form = screen("Sign-up form", xs[1], padding=(12, 24, 32, 24))
    fbody = column(form, "Content")
    form_back = link(fbody, "‹ Quay lại", "Back to welcome")
    b.text(fbody, "Thông tin người học", "Title", "text", name="Title", fill_width=True)
    banner = b.frame(fbody, "Error summary", layout="horizontal", padding=[12, 14, 12, 14], fill="danger_soft", radius=10,
                     sizing=("fill", "hug"))
    err_text = b.text(banner, "Còn thiếu thông tin.", "Body", "danger", name="Error message", fill_width=True)
    b.bind(err_text, "characters", "error_message")
    b.bind(banner, "visible", "show_error")
    name_f = a_field(fbody, "Name field", "Họ và tên người học", "Chạm để nhập họ tên", "Lê Minh Khang",
                     "Vui lòng nhập họ và tên người học.", "name_state")
    contact_f = a_field(fbody, "Contact field", "Số điện thoại hoặc email", "Chạm để nhập số điện thoại hoặc email",
                        "0900 000 123", "Cần số điện thoại hoặc email để gửi mã xác nhận.", "contact_state")
    age = column(fbody, "Age group", gap=8)
    b.text(age, "Nhóm tuổi", "Label", "text", name="Label", fill_width=True)
    # As wide as their labels, on a second row when they need one.
    seg_row = b.frame(age, "Segments", layout="horizontal", gap=8, wrap=True, cross_gap=8, sizing=("fill", "hug"))
    segs = []
    for label, var in (("6–11 tuổi", "age_child"), ("12–17 tuổi", "age_teen"), ("Từ 18 tuổi", "age_adult")):
        i = b.instance(chip, seg_row, name="Age " + label, sizing=("hug", "hug"))
        b.override(i, "label", label)
        b.bind(i, "componentProperties/Selected", var)
        segs.append((i, label, var))
    for i, label, var in segs:
        acts = [set_var("age_group", label)] + [set_var(v, "Yes" if v == var else "No") for _, _, v in segs]
        b.on(i, "onClick", acts)
    consent_row = b.frame(fbody, "Consent", layout="horizontal", gap=0, sizing=("fill", "hug"))
    box = b.instance(checkbox, consent_row, name="Consent checkbox")
    b.bind(box, "componentProperties/Checked", "consent_box")
    consent_text = b.text(consent_row, CONSENT, "Body", "text", name="Consent text", fill_width=True)
    ffoot = column(form, "Footer", gap=8)
    cont_off = btn(ffoot, "Tiếp tục", "Continue (disabled)", state="Disabled")
    cont = btn(ffoot, "Tiếp tục", "Continue")
    # The hint stays (its words change once the box is ticked), so "Tiếp tục" doesn't move.
    hint = b.text(ffoot, CONSENT_HINT, "Caption", "muted", name="Consent hint", fill_width=True, align="center")
    b.bind(hint, "characters", "consent_hint")
    b.bind(cont_off, "visible", "needs_consent")
    b.bind(cont, "visible", "consent")

    # -- Verify code
    verify = screen("Verify code", xs[2], padding=(12, 24, 32, 24))
    vbody = column(verify, "Content")
    verify_back = link(vbody, "‹ Quay lại", "Back to form")
    b.text(vbody, "Nhập mã xác nhận", "Title", "text", name="Title", fill_width=True)
    b.text(vbody, "Mã gồm 6 chữ số đã được gửi đến số điện thoại hoặc email bạn vừa nhập. Trong bản mẫu này, chạm vào ô "
                  "để điền một mã giả lập.", "Body", "muted", name="Explanation", fill_width=True)
    code_f = a_field(vbody, "Code field", "Mã xác nhận", "Chạm để nhập mã", "482 913",
                     "Mã còn trống. Hãy nhập 6 chữ số trong tin nhắn.", "code_state")
    resend = link(vbody, "Gửi lại mã", "Resend code")
    vfoot = column(verify, "Footer", gap=8)
    confirm = btn(vfoot, "Xác nhận", "Confirm code")

    # -- Done
    done = b.frame(name="Done", layout="vertical", gap=16, padding=[120, 24, 32, 24], fill="surface", w=W, h=H, x=xs[3], y=0,
                   cross="center", clip=True)
    badge = b.frame(done, "Success badge", layout="horizontal", fill="success_soft", radius=40, w=80, h=80, align="center",
                    cross="center")
    b.node("vector", badge, "tick", {"fill": "none", "stroke": {"$var": "Theme/success"}, "strokeWeight": 4,
                                     "strokeCap": "round", "strokeJoin": "round"}, path="M4 18 L14 28 L34 6", x=0, y=0)
    b.text(done, "Đăng ký thành công!", "Title", "text", name="Title", fill_width=True, align="center")
    b.text(done, "Lớp sẽ gọi điện hoặc gửi email trước buổi học đầu tiên để xác nhận giờ học. Bạn có thể đóng trang này.",
           "Body", "text", name="Next steps", fill_width=True, align="center")
    b.text(done, "Mã đăng ký (giả lập): SM-0427", "Caption", "muted", name="Reference", fill_width=True, align="center")

    # -- Toast overlay
    toast = b.frame(name="Toast: code sent again", layout="horizontal", padding=[14, 16, 14, 16], fill="text", radius=12,
                    w=342, h=60, x=xs[3] + 470, y=0, sizing=("fixed", "hug"))
    b.text(toast, "Đã gửi lại mã, có hiệu lực trong 10 phút.", "Body", "surface", name="Message", fill_width=True)

    # -- Interactions
    b.on(start, "onClick", nav(form))
    b.on(form_back, "onClick", back())
    # A fix (a field filled, the box ticked) updates the error summary to what is still missing,
    # or hides it once nothing is.
    hide_error = [set_var("show_error", False), set_var("error_kind", "")]
    refresh_error = when(
        ('show_error and error_kind == "consent" and consent', hide_error),
        ('show_error and error_kind == "fields" and name_filled and contact_filled', hide_error),
        ('show_error and error_kind == "fields" and not name_filled and not contact_filled', [set_var("error_message", MISSING_BOTH)]),
        ('show_error and error_kind == "fields" and not name_filled', [set_var("error_message", MISSING_NAME)]),
        ('show_error and error_kind == "fields" and not contact_filled', [set_var("error_message", MISSING_CONTACT)]),
    )
    b.on(name_f, "onClick", [set_var("name_filled", True), set_var("name_state", "Filled"), refresh_error])
    b.on(contact_f, "onClick", [set_var("contact_filled", True), set_var("contact_state", "Filled"), refresh_error])
    b.on(box, "onClick", when(
        ("consent", [set_var("consent", False), set_var("needs_consent", True), set_var("consent_box", "No"),
                     set_var("consent_hint", CONSENT_HINT)]),
        (None, [set_var("consent", True), set_var("needs_consent", False), set_var("consent_box", "Yes"),
                set_var("consent_hint", CONSENT_HINT_DONE), refresh_error]),
    ))
    b.on(cont_off, "onClick", [set_var("show_error", True), set_var("error_kind", "consent"),
                               set_var("error_message", CONSENT_ERROR)])
    b.on(cont, "onClick", [
        when(("not name_filled", [set_var("name_state", "Error")])),
        when(("not contact_filled", [set_var("contact_state", "Error")])),
        when(
            ("name_filled and contact_filled", hide_error + [nav(verify)]),
            (None, [
                set_expr("attempts", "attempts + 1"),
                set_var("show_error", True),
                set_var("error_kind", "fields"),
                when(
                    ("not name_filled and not contact_filled", [set_var("error_message", MISSING_BOTH)]),
                    ("not name_filled", [set_var("error_message", MISSING_NAME)]),
                    (None, [set_var("error_message", MISSING_CONTACT)]),
                ),
            ]),
        ),
    ])
    b.on(verify_back, "onClick", back())
    b.on(code_f, "onClick", [set_var("code_filled", True), set_var("code_state", "Filled")])
    b.on(confirm, "onClick", when(("code_filled", [nav(done)]), (None, [set_var("code_state", "Error")])))
    # Right under the link that asked for it (a manual position with no offset): it covers no button.
    b.on(resend, "onClick", {"type": "openOverlay", "dest": toast, "position": "manual", "close_on_outside": True})
    b.on(toast, {"type": "afterDelay", "ms": 2500}, {"type": "closeOverlay"})
    m.run("proto.flow.add", {"start": welcome, "name": "Đăng ký lớp bơi"})
    b.end_state(done, "The sign-up is complete: the class contacts the person, so there is nothing left to do here "
                      "and the viewer closes the page.")

    # -- Scenarios (one person, one situation each)
    fill_name = typing("name_filled", True, "Typing a name into “Họ và tên người học” (a text input in the real app; "
                                            "tapping the field fills a sample name in the prototype).")
    fill_name_state = typing("name_state", "Filled", "The field shows what was typed.")
    fill_contact = typing("contact_filled", True, "Typing a phone number into “Số điện thoại hoặc email” (a text input "
                                                  "in the real app).")
    fill_contact_state = typing("contact_state", "Filled", "The field shows what was typed.")
    b.scenario("Happy path", welcome,
               "A parent signing up a child for the first time gets from the poster's QR code to a confirmed place.",
               [
                   click(start, "Starts on the welcome screen and taps “Đăng ký ngay”.", {"screen": form}),
                   fill_name, fill_name_state, fill_contact, fill_contact_state,
                   click(segs[0][0], "Keeps the age group 6–11.", {"variables": {"age_group": "6–11 tuổi"},
                                                                    "variants": [{"instance": segs[0][0], "variant": "Yes"}]}),
                   click(box, "Ticks the consent box.", {"variables": {"consent": True}, "visible": [cont, hint],
                                                         "hidden": [cont_off],
                                                         "text": [{"node": hint, "equals": CONSENT_HINT_DONE}]}),
                   click(cont, "Taps “Tiếp tục”.", {"screen": verify, "variables": {"attempts": 0}}),
                   typing("code_filled", True, "Types the 6-digit code from the text message (a text input in the real app)."),
                   typing("code_state", "Filled", "The code field shows the code."),
                   click(confirm, "Taps “Xác nhận”.", {"screen": done}),
               ],
               {"screen": done, "endState": True, "overlays": []})
    b.scenario("Missing contact shows an error", welcome,
               "Someone who skips the contact field is told, in words, what is missing and stays on the form.",
               [
                   click(start, "Opens the form.", {"screen": form}),
                   click(name_f, "Taps the name field (the prototype fills a sample name).",
                         {"variants": [{"instance": name_f, "variant": "Filled"}]}),
                   click(box, "Ticks the consent box.", {"variables": {"consent": True}}),
                   click(cont, "Taps “Tiếp tục” without a phone number or email.", {
                       "screen": form,
                       "variants": [{"instance": contact_f, "variant": "Error"}, {"instance": name_f, "variant": "Filled"}],
                       "visible": [err_text],
                       "text": [{"node": err_text, "equals": "Còn thiếu số điện thoại hoặc email."}],
                       "variables": {"attempts": 1, "show_error": True},
                   }),
               ],
               {"screen": form, "overlays": []})
    b.scenario("Back keeps what was typed", welcome,
               "A person who goes back from the code screen to check their number finds the form as they left it.",
               [
                   click(start, "Opens the form.", {"screen": form}),
                   click(name_f, "Taps the name field (fills a sample name)."),
                   click(contact_f, "Taps the contact field (fills a sample number)."),
                   click(segs[2][0], "Chooses “Từ 18 tuổi”: they are signing up themselves.",
                         {"variables": {"age_group": "Từ 18 tuổi"}}),
                   click(box, "Ticks the consent box."),
                   click(cont, "Taps “Tiếp tục”.", {"screen": verify}),
                   click(verify_back, "Taps “‹ Quay lại” to check the number.", {"screen": form}),
               ],
               {"screen": form,
                "variables": {"name_filled": True, "contact_filled": True, "consent": True, "age_group": "Từ 18 tuổi"},
                "variants": [{"instance": name_f, "variant": "Filled"}, {"instance": contact_f, "variant": "Filled"},
                             {"instance": segs[2][0], "variant": "Yes"}, {"instance": segs[0][0], "variant": "No"},
                             {"instance": box, "variant": "Yes"}],
                "visible": [cont], "hidden": [cont_off, banner]})
    b.scenario("Resend toast closes by itself", verify,
               "Someone whose code hasn't arrived asks for it again and sees a short confirmation that goes away on its own.",
               [
                   click(resend, "Taps “Gửi lại mã”.", {"overlays": [toast]}),
                   wait("Waits a few seconds without touching anything.", {"overlays": []}),
               ],
               {"screen": verify, "overlays": []})
    b.scenario("Continue explains itself while consent is off", form,
               "Someone who fills the form but misses the consent box learns why “Tiếp tục” doesn't go on.",
               [
                   click(name_f, "Taps the name field."),
                   click(contact_f, "Taps the contact field."),
                   click(cont_off, "Taps the greyed-out “Tiếp tục”.", {
                       "screen": form, "visible": [err_text, hint],
                       "text": [{"node": err_text, "equals": CONSENT_ERROR}, {"node": hint, "equals": CONSENT_HINT}],
                   }),
                   click(box, "Ticks the consent box: the error goes, as it is fixed.", {
                       "visible": [cont, hint], "hidden": [cont_off, banner],
                       "variables": {"show_error": False}, "text": [{"node": hint, "equals": CONSENT_HINT_DONE}]}),
                   click(cont, "Taps “Tiếp tục”.", {"screen": verify}),
               ],
               {"screen": verify})
    b.scenario("Fixing the form updates the error", form,
               "Someone told what is missing fills it in and sees the message change to what is left, then go away.",
               [
                   click(box, "Ticks the consent box."),
                   click(cont, "Taps “Tiếp tục” with both fields empty.", {
                       "screen": form, "visible": [err_text],
                       "text": [{"node": err_text, "equals": MISSING_BOTH}],
                       "variants": [{"instance": name_f, "variant": "Error"}, {"instance": contact_f, "variant": "Error"}]}),
                   click(name_f, "Fills in the name: the message names only the contact now.", {
                       "screen": form, "visible": [err_text],
                       "text": [{"node": err_text, "equals": MISSING_CONTACT}],
                       "variants": [{"instance": name_f, "variant": "Filled"}, {"instance": contact_f, "variant": "Error"}]}),
                   click(contact_f, "Fills in the contact: nothing is missing, so the summary goes.", {
                       "screen": form, "hidden": [banner], "variables": {"show_error": False},
                       "variants": [{"instance": contact_f, "variant": "Filled"}]}),
                   click(cont, "Taps “Tiếp tục”.", {"screen": verify}),
               ],
               {"screen": verify})

    b.scenario("Confirm without a code says what to type", verify,
               "Someone who taps “Xác nhận” before the code arrives is told, under the field, what is missing.",
               [
                   click(confirm, "Taps “Xác nhận” with the code field empty.", {
                       "screen": verify, "variants": [{"instance": code_f, "variant": "Error"}],
                       "variables": {"code_state": "Error"}}),
               ],
               {"screen": verify, "overlays": []})

    # -- Design context
    m.run("design.brief.set", {
        "audience": "Residents of a fictional ward (Phường Sông Mây) signing up an adult or a child for a beginners' swimming "
                    "class at the ward's community pool; many use older Android phones and rarely fill in forms online.",
        "sponsor": "The ward's sports and culture office, which wants class lists it can call back without paper forms, "
                   "and fewer people turning up without a place.",
        "job": "Put one learner's name, a way to reach them and an age group on next term's list, and know the place is held.",
        "context": "On a phone, in the evening or at the pool gate after seeing the poster; mobile data comes and goes.",
        "content": "What the class is, the three age groups, one contact for the confirmation code, consent to be contacted "
                   "and to the pool's safety rules.",
        "format": "A four-screen phone flow (390×844) opened from a QR code on the pool's poster. A prototype: the data is "
                  "simulated and there is no backend; tapping a field stands in for typing, and scenarios set the "
                  "variables typing would.",
        "tone": "Warm, plain Vietnamese; short sentences; no jargon.",
        "constraints": ["Vietnamese UI copy with diacritics", "Primary buttons at least 44×44 px",
                        "Text contrast at least WCAG AA", "No account or password"],
        "success": ["A first-time user finishes in under two minutes in a hallway test",
                    "Every missing field is named in words, not only in colour",
                    "Fewer than one in ten attempts stop at the same error twice"],
    })
    a1 = b.assumption("Most sign-ups are made by a parent for a child, so the 6–11 group is the right default.", [seg_row])
    a2 = b.assumption("One contact (a phone number or an email) is enough; nobody needs to give an address to hold a place.",
                      [contact_f])
    b.assumption("The confirmation code arrives within a minute, so a resend link with a short toast is enough help.",
                 [resend, toast])
    b.decision(title="Ask for a phone number or an email in one field",
               rationale="One box is less to skip on a small screen, and either reaches the person for the code.",
               rejected="Separate phone and email fields (two boxes, twice the errors); an account with a password "
                        "(forgotten by next term).",
               assumptions=[a2], links=[contact_f])
    b.decision(title="“Tiếp tục” looks disabled until consent is ticked, and a tap on it says why",
               rationale="The hint under the button says what unlocks it, and a tap on the greyed button names the box, so "
                         "nobody is left pressing a button that does nothing.",
               rejected="An enabled button that fails only on consent (the error comes after the effort); an inert disabled "
                        "button (taps do nothing and people don't know why).",
               links=[cont_off, cont, hint])
    b.decision(title="Default the age group to 6–11",
               rationale="If most sign-ups are for children, one tap fewer for most people; the choice stays visible.",
               rejected="No default (one more required choice and one more error).",
               assumptions=[a1], links=[seg_row])
    # -- Where time passes: the states each screen has, and what shows each.
    b.state(form, "error", {"node": banner},
            "A field left empty or consent not ticked: the summary names what is missing, in words.")
    b.state(verify, "error", {"instance": code_f, "variant": "State=Error"},
            "Confirm tapped with no code: the field says what to type.")
    b.state(verify, "success", {"node": done}, "The code is right: the place is held and the class will call.")
    b.state(verify, "other", {"node": toast}, "The code didn't arrive: a resend is confirmed, then goes away.",
            name="Code sent again")
    b.required("Consent to be contacted and to the pool's safety rules, beside its box, before the form is sent",
               [form], [consent_text, box])
    m.run("design.stage.set", {"stage": "converging"})
    return {"screens": [welcome, form, verify, done], "overlays": [toast]}




# ---------------------------------------------------------------------------------------------
# 2. Pantry dashboard: "Community pantry stock"
# ---------------------------------------------------------------------------------------------

NB = "\u00a0"  # a no-break space keeps a number with its unit
LONG_ITEM = ("Rolled oats, wholegrain, 1" + NB + "kg bags (donated in bulk by the Riverside Bakery co-op; repack into 500" + NB
             + "g portions before shelving)")
LOW_STOCK = [
    # (name in the list, short name for the detail, left, usual, unit, next delivery), the smallest share left first
    ("Tinned chickpeas, 400" + NB + "g", "Tinned chickpeas", 7, 60, "tins", "Next delivery: none booked"),
    ("Long-life milk, 1" + NB + "L", "Long-life milk", 5, 40, "cartons", "Next delivery: Friday afternoon"),
    (LONG_ITEM, "Rolled oats, wholegrain", 4, 30, "bags", "Next delivery: Thursday morning"),
    ("Rice, 2" + NB + "kg", "Rice, 2" + NB + "kg", 6, 25, "bags", "Next delivery: Thursday morning"),
    ("Nappies, size" + NB + "4", "Nappies, size" + NB + "4", 3, 12, "packs", "Next delivery: none booked"),
]


def item_left(item):
    return "%d %s left" % (item[2], item[4])


def item_usual(item):
    return "Usually %d %s" % (item[3], item[4])


KPIS = [
    ("Items in stock", "412", "across 58 products"),
    ("Families served this week", "138", "up 9 on last week"),
    ("Volunteers on shift today", "6", "2 more needed at 4 pm"),
]
# What a headline number shows while the count loads.
KPI_LOADING = "—"
# Where the dashboard's components sit: right of the dashboard and below its overlays (the
# dashboard grows tall at phone width; frames read top to bottom, so it stays first).
COMPONENTS_X = 2060
COMPONENTS_Y = 520


# How long the bar beside a count is when the shelf is as full as usual.
LEVEL = 72


def pantry_dashboard(b):
    m = b.m
    m.run("page.rename", {"name": "Dashboard"})
    b.setup_theme()
    b.collection("Dashboard", [
        ("status", "string", "loading"),
        ("is_loading", "boolean", True),
        ("is_ready", "boolean", False),
        ("is_empty", "boolean", False),
        ("is_error", "boolean", False),
        ("show_list", "boolean", False),
        ("filter_on", "boolean", False),
        ("filter_chip", "string", "No"),
        ("fail_next", "boolean", False),
        ("fail_switch", "string", "No"),
        ("updated_text", "string", "Syncing with the stock sheet…"),
        ("detail_name", "string", LOW_STOCK[0][1]),
        ("detail_left", "string", item_left(LOW_STOCK[0])),
        ("detail_usual", "string", item_usual(LOW_STOCK[0])),
        ("detail_next", "string", LOW_STOCK[0][5]),
    ] + [("row_%d" % n, "string", "No") for n in range(1, len(LOW_STOCK) + 1)] + [("kpi_%d" % n, "string", KPI_LOADING) for n in range(1, len(KPIS) + 1)])
    m.run("proto.settings", {"device": "Desktop"})

    # Components, under the dashboard.
    button, _ = make_button(b, COMPONENTS_X, COMPONENTS_Y, hug=True)
    chip, chips = make_chip(b, COMPONENTS_X + 600, COMPONENTS_Y, name="FilterChip", width=170)
    for c in chips.values():
        b.set(b.child(c, "label"), {"sizingH": "fill", "textAutoResize": "height", "textAlign": "center"})

    def toggle(on):
        def build(vname, cx, cy):
            f = b.frame(name=vname, layout="horizontal", gap=10, padding=[12, 14, 12, 12], fill="surface", stroke="border",
                        radius=10, w=200, h=44, x=cx, y=cy, cross="center", sizing=("hug", "hug"), extra={"minHeight": 44})
            track = b.frame(f, "Track", layout="horizontal", padding=[2, 2, 2, 2], fill="accent" if on else "border", radius=10,
                            w=36, h=20, align="max" if on else "min", cross="center")
            b.frame(track, "Knob", fill="surface", radius=8, w=16, h=16)
            b.text(f, "Toggle", "Label", "text", name="label", fill_width=True)
            return f
        return build

    switch, _ = b.variant_set("Toggle", COMPONENTS_X + 1100, COMPONENTS_Y, [("On=No", toggle(False)), ("On=Yes", toggle(True))])

    # A figure stands on the page, under a hairline: the panel is kept for what is acted on, the list.
    kpi_main = b.frame(name="KpiFigure", layout="vertical", gap=12, w=240, h=100, x=COMPONENTS_X, y=COMPONENTS_Y + 160,
                       sizing=("fixed", "hug"))
    b.frame(kpi_main, "hairline", fill="divider", h=1, sizing=("fill", "fixed"))
    kpi_text = b.frame(kpi_main, "Figure", layout="vertical", gap=2, sizing=("fill", "hug"))
    b.text(kpi_text, "Label", "Caption", "muted", name="label", fill_width=True)
    b.text(kpi_text, "0", "Title", "text", name="value", fill_width=True)
    b.text(kpi_text, "Note", "Caption", "muted", name="note", fill_width=True)
    kpi = m.run("component.create", {"ids": [kpi_main]})["id"]

    def stock_row(picked):
        """StockRow: Selected=No|Yes. The number ends and its unit starts at the same place in every
        row, so counts are read down; a bar at the edge marks the row last opened."""

        def build(vname, cx, cy):
            f = b.frame(name=vname, layout="horizontal", w=640, h=52, x=cx, y=cy, fill="accent_soft" if picked else "surface",
                        sizing=("fixed", "hug"), extra={"minHeight": 52})
            body = b.frame(f, "body", layout="horizontal", gap=12, padding=[14, 12, 14, 16], cross="center", wrap=True, cross_gap=6,
                           sizing=("fill", "hug"))
            b.text(body, "Item", "Body", "text", name="name", fill_width=True, extra={"minWidth": 160})
            count = b.frame(body, "Count", layout="horizontal", gap=6, cross="center", sizing=("hug", "hug"))
            number = b.frame(count, "number", layout="horizontal", align="max", w=28, h=24, sizing=("hug", "hug"), extra={"minWidth": 28})
            b.text(number, "0", "Heading", "text", name="left")
            unit = b.frame(count, "unit", layout="horizontal", w=96, h=18, sizing=("hug", "hug"), extra={"minWidth": 96})
            b.text(unit, "of 0", "Caption", "muted", name="usual")
            level = b.frame(body, "Level", fill="disabled", radius=3, w=LEVEL, h=6, clip=True)
            b.frame(level, "level left", fill="warn", radius=3, w=LEVEL / 4, h=6, x=0, y=0)
            # Out of the flow and held by the row's top and bottom, so it is as tall as the row.
            mark = b.frame(f, "mark", fill="accent" if picked else None, w=4, h=52, x=0, y=0)
            b.set(mark, {"absolute": True, "constraints": {"horizontal": "left", "vertical": "topBottom"}})
            b.set(mark, {"x": 0, "y": 0})
            return f
        return build

    row, _ = b.variant_set("StockRow", COMPONENTS_X + 320, COMPONENTS_Y + 160, [("Selected=No", stock_row(False)), ("Selected=Yes", stock_row(True))])

    def btn(parent, label, name):
        i = b.instance(button, parent, name=name)
        b.override(i, "label", label)
        return i

    # -- The dashboard: one frame, responsive by auto layout (wrapping rows, fill children with min widths)
    dash = b.frame(name="Pantry dashboard", layout="vertical", gap=24, padding=[32, 32, 40, 32], fill="canvas", w=1440, h=900,
                   x=0, y=0, sizing=("fixed", "hug"), clip=True, extra={"minHeight": 900})
    header = b.frame(dash, "Header", layout="horizontal", gap=16, wrap=True, cross_gap=12, cross="center",
                     sizing=("fill", "hug"))
    titles = b.frame(header, "Titles", layout="vertical", gap=4, sizing=("fill", "hug"), extra={"minWidth": 240})
    b.text(titles, "Community pantry stock", "Title", "text", name="Title", fill_width=True)
    updated = b.text(titles, "Syncing with the stock sheet…", "Caption", "muted", name="Updated", fill_width=True)
    b.bind(updated, "characters", "updated_text")
    refresh = btn(header, "Refresh", "Refresh")

    banner = b.frame(dash, "Error banner", layout="horizontal", gap=12, wrap=True, cross_gap=8, padding=[12, 16, 12, 16],
                     fill="danger_soft", radius=12, cross="center", sizing=("fill", "hug"))
    b.text(banner, "Couldn't reach the stock sheet. The numbers below are from the last good sync.", "Body", "danger",
           name="Message", fill_width=True, extra={"minWidth": 200})
    retry = btn(banner, "Retry", "Retry")
    b.bind(banner, "visible", "is_error")

    main = b.frame(dash, "Main", layout="horizontal", gap=24, wrap=True, cross_gap=24, sizing=("fill", "hug"))
    content = b.frame(main, "Low stock", layout="vertical", gap=12, padding=[20, 20, 20, 20], fill="surface", radius=8,
                      sizing=("fill", "hug"), extra={"minWidth": 280})
    top = b.frame(content, "List heading", layout="horizontal", gap=12, wrap=True, cross_gap=8, cross="center", sizing=("fill", "hug"))
    words = b.frame(top, "Words", layout="vertical", gap=2, sizing=("fill", "hug"), extra={"minWidth": 200})
    b.text(words, "Low on stock", "Heading", "text", name="Heading", fill_width=True)
    b.text(words, "Below a week's need, the emptiest shelf first. Select a row for details.", "Caption", "muted", name="Hint",
           fill_width=True)
    # As wide as drawn while it fits, its label on two lines when enlarged text needs them.
    filt = b.instance(chip, top, name="Only out of stock", sizing=("fill", "hug"))
    b.set(filt, {"minWidth": 170, "maxWidth": 170})
    b.override(filt, "label", "Only out of stock")
    b.bind(filt, "componentProperties/Selected", "filter_chip")
    skeleton = b.frame(content, "Loading", layout="vertical", gap=8, sizing=("fill", "hug"))
    for n in range(3):
        b.frame(skeleton, "Placeholder row", fill="canvas", radius=8, h=48, sizing=("fill", "fixed"))
    b.text(skeleton, "Loading the latest count…", "Caption", "muted", name="Loading text", fill_width=True)
    b.bind(skeleton, "visible", "is_loading")
    # The gap between rows shows the list's own fill: hairlines, not boxes.
    listing = b.frame(content, "List", layout="vertical", gap=1, fill="divider", sizing=("fill", "hug"))
    rows = []
    for n, item in enumerate(LOW_STOCK, start=1):
        i = b.instance(row, listing, name="Row " + item[1], sizing=("fill", "hug"))
        b.override(i, "name", item[0])
        b.override(i, "left", str(item[2]))
        b.override(i, "usual", "of %d %s" % (item[3], item[4]))
        b.set(b.child(i, "level left"), {"width": round(LEVEL * item[2] / item[3], 1)})
        b.bind(i, "componentProperties/Selected", "row_%d" % n)
        rows.append(i)
    b.bind(listing, "visible", "show_list")
    empty = b.frame(content, "Empty state", layout="vertical", gap=8, padding=[24, 16, 24, 16], fill="canvas", radius=8,
                    cross="center", sizing=("fill", "hug"))
    b.text(empty, "Nothing is out of stock", "Heading", "text", name="Title", fill_width=True, align="center")
    b.text(empty, "Every low item still has a few left. Clear the filter to see them.", "Body", "muted", name="Message",
           fill_width=True, align="center")
    clear = btn(empty, "Clear filter", "Clear filter")
    b.bind(empty, "visible", "is_empty")

    side = b.frame(main, "Side panel", layout="vertical", gap=16, sizing=("fill", "hug"),
                   extra={"minWidth": 280, "maxWidth": 440})
    deliveries = b.frame(side, "Deliveries", layout="vertical", gap=8, padding=[20, 0, 8, 0], sizing=("fill", "hug"))
    b.text(deliveries, "Deliveries this week", "Heading", "text", name="Heading", fill_width=True)
    for line in ("Tue · Riverside Bakery co-op · 40 loaves", "Thu · Weekly food bank run · oats, rice, chickpeas",
                 "Fri · School drive · milk and nappies"):
        b.text(deliveries, line, "Body", "text", name="Delivery", fill_width=True)
    notes = b.frame(side, "Shift notes", layout="vertical", gap=8, sizing=("fill", "hug"))
    b.text(notes, "Shift notes", "Heading", "text", name="Heading", fill_width=True)
    b.text(notes, "Fresh produce goes out first. Check dates on the bottom shelf before restocking, and log anything "
                  "past its date in the waste sheet.", "Body", "muted", name="Note", fill_width=True)

    # -- The rest of the week in three figures, after the list they give context to
    kpis = b.frame(dash, "KPIs", layout="horizontal", gap=16, wrap=True, cross_gap=16, sizing=("fill", "hug"))
    kpi_values = []
    for n, (label, value, note) in enumerate(KPIS, start=1):
        i = b.instance(kpi, kpis, name="KPI " + label, sizing=("fill", "hug"))
        # 200: three across from 696 px (3 × 200 + 2 gaps of 16 and the padding), one at 360.
        b.set(i, {"minWidth": 200})
        b.override(i, "label", label)
        b.override(i, "value", value)
        b.override(i, "note", note)
        # A placeholder while the count loads, the number once it has.
        v = b.child(i, "value")
        b.bind(v, "characters", "kpi_%d" % n)
        kpi_values.append(v)

    # -- What belongs to the prototype and not to the product, at the end
    about = b.frame(dash, "Prototype", layout="horizontal", gap=16, wrap=True, cross_gap=8, cross="center", sizing=("fill", "hug"))
    b.text(about, "Hillside Community Pantry (fictional) · simulated data, no backend", "Caption", "muted", name="Note",
           fill_width=True, extra={"minWidth": 240})
    fail = b.instance(switch, about, name="Simulate a failed sync", sizing=("fill", "hug"))
    b.set(fail, {"minWidth": 224, "maxWidth": 224})
    b.override(fail, "label", "Simulate a failed sync")
    b.bind(fail, "componentProperties/On", "fail_switch")

    # -- Overlays: the sync toast and an item's details
    toast = b.frame(name="Sync toast", layout="horizontal", gap=10, padding=[14, 18, 14, 18], fill="text", radius=12, w=320, h=52,
                    x=1540, y=0, cross="center", sizing=("hug", "hug"))
    b.text(toast, "Syncing with the stock sheet…", "Body", "surface", name="Message")
    detail = b.frame(name="Item detail", layout="vertical", gap=12, padding=[24, 24, 24, 24], fill="surface", radius=16,
                     w=420, h=300, x=1540, y=120, sizing=("fixed", "hug"))
    d_name = b.text(detail, LOW_STOCK[0][1], "Title", "text", name="Name", fill_width=True)
    d_left = b.text(detail, item_left(LOW_STOCK[0]), "Heading", "warn", name="Left", fill_width=True)
    d_usual = b.text(detail, item_usual(LOW_STOCK[0]), "Body", "muted", name="Usual", fill_width=True)
    d_next = b.text(detail, LOW_STOCK[0][5], "Body", "text", name="Next delivery", fill_width=True)
    for t, var in ((d_name, "detail_name"), (d_left, "detail_left"), (d_usual, "detail_usual"), (d_next, "detail_next")):
        b.bind(t, "characters", var)
    b.text(detail, "Simulated: these numbers aren't read from a real stock sheet.", "Caption", "muted", name="Note",
           fill_width=True)
    close = btn(detail, "Close", "Close")

    # -- Interactions
    def state(status, loading=False, ready=False, empty_=False, error=False, show=False, updated=None):
        acts = [set_var("status", status), set_var("is_loading", loading), set_var("is_ready", ready),
                set_var("is_empty", empty_), set_var("is_error", error), set_var("show_list", show)]
        if updated:
            acts.append(set_var("updated_text", updated))
        # The headline numbers: placeholders while loading, the count after (a failed sync keeps
        # the last good one).
        acts += [set_var("kpi_%d" % n, KPI_LOADING if loading else value) for n, (_, value, _) in enumerate(KPIS, start=1)]
        return acts

    finish = when(
        ("fail_next", state("error", error=True, show=True, updated="Last sync failed · showing the 7:40 count (simulated)")
         + [set_var("fail_next", False), set_var("fail_switch", "No")]),
        ("filter_on", state("empty", empty_=True, updated="Updated just now (simulated)")),
        (None, state("ready", ready=True, show=True, updated="Updated just now (simulated)")),
    )
    def size(node):
        n = m.call("get_node", {"id": node, "depth": 0, "fields": ["width", "height"]})
        return n["width"], n["height"]

    def start_sync(button):
        # Right under the button that started it, aligned to its right edge: over the page's
        # content, never over an action, and clear of the presenter's bar at the window's bottom
        # (where a bottom-centred toast was hidden without the device frame).
        (bw, bh), (tw, _) = size(button), size(toast)
        return state("loading", loading=True, updated="Syncing with the stock sheet…") + [
            {"type": "openOverlay", "dest": toast, "position": "manual", "offset": [bw - tw, bh + 8],
             "close_on_outside": False}]
    b.on(dash, {"type": "afterDelay", "ms": 1200}, [finish])
    b.on(toast, {"type": "afterDelay", "ms": 1200}, [finish, {"type": "closeOverlay"}])
    b.on(refresh, "onClick", start_sync(refresh))
    b.on(retry, "onClick", start_sync(retry))
    b.on(fail, "onClick", when(("fail_next", [set_var("fail_next", False), set_var("fail_switch", "No")]),
                               (None, [set_var("fail_next", True), set_var("fail_switch", "Yes")])))
    b.on(filt, "onClick", when(
        ("filter_on", [set_var("filter_on", False), set_var("filter_chip", "No"),
                       when(("is_empty", state("ready", ready=True, show=True)))]),
        (None, [set_var("filter_on", True), set_var("filter_chip", "Yes"),
                when(("is_ready", state("empty", empty_=True)))]),
    ))
    b.on(clear, "onClick", [set_var("filter_on", False), set_var("filter_chip", "No")] + state("ready", ready=True, show=True))
    # The row opened stays marked, so the eye comes back to it when the panel closes.
    for n, (i, item) in enumerate(zip(rows, LOW_STOCK), start=1):
        b.on(i, "onClick", [set_var("row_%d" % k, "Yes" if k == n else "No") for k in range(1, len(rows) + 1)]
             + [set_var("detail_name", item[1]), set_var("detail_left", item_left(item)), set_var("detail_usual", item_usual(item)),
                set_var("detail_next", item[5]),
                {"type": "openOverlay", "dest": detail, "position": "center", "close_on_outside": True, "background": "#1B243066"}])
    b.on(close, "onClick", {"type": "closeOverlay"})
    m.run("proto.flow.add", {"start": dash, "name": "Pantry stock"})

    # -- Scenarios
    load = wait("Waits while the count loads.", {"visible": [listing], "hidden": [skeleton], "variables": {"status": "ready"},
                                                 "text": [{"node": kpi_values[0], "equals": KPIS[0][1]}]})
    b.scenario("Load, then ready", dash,
               "A volunteer opening the dashboard at the start of a shift sees a loading state, then the low-stock list.",
               [load],
               {"variables": {"status": "ready", "is_ready": True}, "visible": rows, "hidden": [skeleton, empty, banner]})
    b.scenario("Filter to empty and clear", dash,
               "A coordinator checking for anything completely gone finds nothing and gets back to the list in one tap.",
               [
                   load,
                   click(filt, "Turns on “Only out of stock”.", {
                       "variables": {"status": "empty", "filter_on": True}, "visible": [empty, clear], "hidden": [listing],
                       "variants": [{"instance": filt, "variant": "Yes"}]}),
                   click(clear, "Taps “Clear filter”.", {"variants": [{"instance": filt, "variant": "No"}]}),
               ],
               {"variables": {"status": "ready", "filter_on": False}, "visible": [listing], "hidden": [empty]})
    b.scenario("Error, retry, ready", dash,
               "When the stock sheet can't be reached, the volunteer sees why, keeps the last numbers and retries.",
               [
                   load,
                   click(fail, "Turns on “Simulate a failed sync” (stands in for the network failing).",
                         {"variants": [{"instance": fail, "variant": "Yes"}]}),
                   click(refresh, "Taps “Refresh”: placeholders while it loads.", {
                       "overlays": [toast], "visible": [skeleton], "variables": {"status": "loading"},
                       "text": [{"node": v, "equals": KPI_LOADING} for v in kpi_values]}),
                   wait("The sync fails.", {"overlays": [], "visible": [banner, listing],
                                            "variables": {"status": "error", "fail_next": False},
                                            "variants": [{"instance": fail, "variant": "No"}]}),
                   click(retry, "Taps “Retry” on the banner.", {"overlays": [toast], "variables": {"status": "loading"}}),
                   wait("The retry goes through."),
               ],
               {"overlays": [], "variables": {"status": "ready", "is_error": False}, "hidden": [banner], "visible": [listing],
                "text": [{"node": v, "equals": value} for v, (_, value, _) in zip(kpi_values, KPIS)]})
    b.scenario("Row detail closes on an outside click", dash,
               "A volunteer checks when oats are next delivered, then clicks beside the panel to get back to the list.",
               [
                   load,
                   click(rows[2], "Selects the oats row.", {"overlays": [detail],
                                                           "text": [{"node": d_name, "equals": LOW_STOCK[2][1]},
                                                                    {"node": d_next, "equals": LOW_STOCK[2][5]}]}),
                   {"type": "clickOutside", "note": "Clicks on the dimmed page beside the panel.", "expect": {"overlays": []}},
               ],
               {"overlays": [], "visible": [listing],
                "variants": [{"instance": rows[2], "variant": "Selected=Yes"}, {"instance": rows[0], "variant": "Selected=No"}]})
    b.scenario("Row detail closes with its button", dash,
               "A volunteer looks up the chickpeas and closes the panel with its Close button.",
               [
                   load,
                   click(rows[0], "Selects the chickpeas row.", {"overlays": [detail],
                                                                "text": [{"node": d_name, "equals": LOW_STOCK[0][1]},
                                                                         {"node": d_left, "equals": item_left(LOW_STOCK[0])}]}),
                   click(close, "Taps “Close”.", {"overlays": []}),
               ],
               {"overlays": []})

    # -- Design context
    m.run("design.brief.set", {
        "audience": "Volunteers and the two part-time coordinators of a fictional neighbourhood food pantry, checking stock "
                    "before and during a shift, on the pantry's laptop or their own phones.",
        "sponsor": "The pantry's coordinators, who want shelves restocked before families arrive and fewer emergency "
                   "shopping runs.",
        "job": "See at a glance what is running low, why, and when more is coming, and spot when the numbers can't be trusted.",
        "context": "Start of a shift at the storeroom laptop, or on a phone between the shelves; the stock sheet sync is "
                   "sometimes slow or fails on the pantry's wifi.",
        "content": "The low-stock list with how many are left of how many, three figures for the week, deliveries this week, shift notes, and "
                   "what to do when the sync fails.",
        "format": "One responsive desktop frame (designed at 1440×900, checked from 360 to 1440 wide) shown in a browser. A "
                  "prototype: the data is simulated and there is no backend; a toggle stands in for a failing network.",
        "tone": "Calm and practical; plain English, no exclamation marks.",
        "constraints": ["Works from 360 px to 1440 px wide without a second layout", "Text contrast at least WCAG AA",
                        "Loading, empty and error states are real states with words, not blank space"],
        "success": ["A new volunteer names the three lowest items within 10 seconds", "Nobody restocks from numbers a failed "
                    "sync left stale without noticing", "The layout holds at phone width with nothing cut off"],
    })
    a1 = b.assumption("Volunteers trust the list more when a failed sync keeps the last numbers with a clear banner than "
                      "when the list is cleared.", [banner, listing])
    b.assumption("Most checks happen on the storeroom laptop, so the desktop width is the one to design first.", [dash])
    b.assumption("Five or so low items at a time is normal; the list doesn't need search or paging yet.", [listing])
    b.decision(title="One responsive frame, not a separate phone layout",
               rationale="Wrapping rows with minimum widths let the figures stack (three, then one per row) and the "
                         "side panel move under the list when the frame is narrower than 648 px (two 280 px columns, the "
                         "24 px gap and the padding), so one frame covers 360 to 1440 px and nothing is kept in step by "
                         "hand. Between 648 and about 1000 px the list and the panel share the width.",
               rejected="A second compact frame (two copies to keep in step); a fixed 1440 px canvas (unusable on phones).",
               links=[kpis, main, side])
    b.decision(title="A failed sync keeps the last numbers under a banner with Retry",
               rationale="Stale numbers with a clear warning are more useful on the floor than an empty list, and Retry is "
                         "where the eye already is.",
               rejected="Clearing the list on error (nothing to work from); a modal error (blocks the whole page).",
               assumptions=[a1], links=[banner, retry])
    b.decision(title="Item details open in a panel over the list",
               rationale="The volunteer keeps their place in the list; a click beside the panel or Close returns to it, and the "
                         "row that was opened stays marked.",
               rejected="A separate item page (loses the place in the list); expanding the row in place (pushes the rest "
                        "of the list down at phone width).",
               links=[detail])
    b.decision(wait=True,
               title="The list comes before the figures, and only the list is a panel",
               rationale="What is low is what a volunteer came for: on a phone stacked figures pushed it off the first "
                         "screen. The figures stand on the page under hairlines, so the one panel is the thing to act on.",
               rejected="A row of number cards on top (the same weight for what is acted on and what is only context); a "
                        "figure counting the low items (the list right above it already shows them).",
               links=[content, kpis])
    # -- Where time passes: the dashboard waits for the stock sheet, can have nothing to list, and
    # can fail to sync.
    b.state(dash, "loading", {"node": skeleton}, "The count is being fetched from the stock sheet: placeholder rows.")
    b.state(dash, "empty", {"node": empty}, "The out-of-stock filter finds nothing: say so, and offer to clear it.")
    b.state(dash, "error", {"node": banner}, "The sync fails: the last good numbers stay, under a banner with Retry.")
    b.state(dash, "success", {"node": listing}, "The count arrived: the low-stock list.")
    b.required("When the numbers were last synced, so nobody restocks from stale ones without noticing", [dash], [updated])
    m.run("design.stage.set", {"stage": "converging"})
    return {"screens": [dash], "overlays": [toast, detail]}


# ---------------------------------------------------------------------------------------------
# 3. Bike repair booking: "Đặt lịch sửa xe đạp"
# ---------------------------------------------------------------------------------------------

SERVICES = [
    # (key, Vietnamese title, English line, duration and price)
    ("tune", "Bảo dưỡng tổng quát", "Tune-up: gears, brakes, chain and wheels", "60 phút · 250.000 ₫"),
    ("flat", "Vá hoặc thay săm", "Flat tyre: patch or new inner tube", "20 phút · 60.000 ₫"),
    ("brake", "Kiểm tra phanh", "Brake check: pads, cables and adjustment", "30 phút · 90.000 ₫"),
]
DAYS = ["Thứ Năm", "Thứ Sáu", "Thứ Bảy"]
TIMES = ["08:30", "10:00", "14:00", "16:30"]


def make_service_card(b, x, y, width=342):
    """ServiceCard: Selected=No|Yes, a title, an English line, the time and price, and a radio mark."""

    def variant(on):
        def build(vname, cx, cy):
            f = b.frame(name=vname, layout="horizontal", gap=12, padding=[14, 16, 14, 16], fill="accent_soft" if on else "surface",
                        stroke="accent" if on else "border", radius=12, w=width, h=80, x=cx, y=cy, cross="center",
                        sizing=("fixed", "hug"), extra={"strokeWeight": 2 if on else 1, "minHeight": 72})
            col = b.frame(f, "Text", layout="vertical", gap=2, sizing=("fill", "hug"))
            b.text(col, "Service", "Heading", "text", name="title", fill_width=True)
            b.text(col, "English description", "Caption", "muted", name="subtitle", fill_width=True)
            b.text(col, "Time · price", "Caption", "text", name="meta", fill_width=True)
            mark = b.frame(f, "Radio", layout="horizontal", fill="accent" if on else "surface", stroke=None if on else "border",
                           radius=12, w=24, h=24, align="center", cross="center", extra=None if on else {"strokeWeight": 2})
            if on:
                b.frame(mark, "Dot", fill="on_accent", radius=5, w=10, h=10)
            return f
        return build

    return b.variant_set("ServiceCard", x, y, [("Selected=No", variant(False)), ("Selected=Yes", variant(True))])


def make_steps(b, x, y, width=342):
    """Steps: Step=1|2|3, a three-part progress bar with labels."""
    labels = ["1. Dịch vụ", "2. Thời gian", "3. Xác nhận"]

    def variant(step):
        def build(vname, cx, cy):
            f = b.frame(name=vname, layout="horizontal", gap=8, w=width, h=40, x=cx, y=cy, sizing=("fixed", "hug"))
            for i, label in enumerate(labels, start=1):
                seg = b.frame(f, "Step %d" % i, layout="vertical", gap=6, sizing=("fill", "hug"))
                b.frame(seg, "Bar", fill="accent" if i <= step else "divider", radius=2, h=4, sizing=("fill", "fixed"))
                b.text(seg, label, "Caption", "text" if i == step else "muted", name="label", fill_width=True,
                       extra={"fontStyle": "SemiBold"} if i == step else None)
            return f
        return build

    return b.variant_set("Steps", x, y, [("Step=%d" % s, variant(s)) for s in (1, 2, 3)])


def bike_repair_booking(b):
    m = b.m
    m.run("page.rename", {"name": "Booking flow"})
    b.setup_theme()
    variables = [
        ("service", "string", "Chưa chọn dịch vụ"),
        ("service_en", "string", "No service chosen yet"),
        ("price", "string", "—"),
        ("has_service", "boolean", False),
        ("needs_service", "boolean", True),
        ("choose_hint", "string", "Chọn một dịch vụ để tiếp tục."),
    ]
    variables += [("sel_" + key, "string", "No") for key, _, _, _ in SERVICES]
    variables += [("day", "string", ""), ("time", "string", ""), ("has_day", "boolean", False), ("has_time", "boolean", False),
                  ("slot_ready", "boolean", False), ("needs_slot", "boolean", True),
                  ("details_hint", "string", "Chọn ngày và giờ để tiếp tục.")]
    variables += [("day_%d" % i, "string", "No") for i in range(1, len(DAYS) + 1)]
    variables += [("time_%d" % i, "string", "No") for i in range(1, len(TIMES) + 1)]
    variables += [("slot", "string", "Chưa chọn giờ"), ("notes_state", "string", "Empty"),
                  ("notes_text", "string", "Không có ghi chú")]
    b.collection("Booking", variables)
    m.run("proto.settings", {"device": "iPhone 16"})

    button, _ = make_button(b, 0, 1000)
    text_button = make_text_button(b, 1240, 1000)
    field, _ = make_field(b, 0, 1120)
    chip, _ = make_chip(b, 1240, 1120, width=104)
    card, _ = make_service_card(b, 0, 1300)
    steps, _ = make_steps(b, 800, 1300)

    W, H = 390, 844
    xs = [0, 470, 940, 1410]

    def screen(name, x, padding=(12, 24, 32, 24)):
        # Scrolls once longer or enlarged text needs more than the screen.
        return b.frame(name=name, layout="vertical", gap=24, padding=list(padding), fill="surface", w=W, h=H, x=x, y=0,
                       align="spaceBetween", clip=True, extra={"overflow": "vertical"})

    def column(parent, name, gap=16):
        return b.frame(parent, name, layout="vertical", gap=gap, sizing=("fill", "hug"))

    def btn(parent, label, name, state=None):
        i = b.instance(button, parent, name=name, sizing=("fill", "hug"), props={"State": state} if state else None)
        b.override(i, "label", label)
        return i

    def link(parent, label, name):
        i = b.instance(text_button, parent, name=name)
        b.override(i, "label", label)
        return i

    def step_bar(parent, n):
        return b.instance(steps, parent, name="Steps", sizing=("fill", "hug"), props={"Step": str(n)})

    def heading(parent, vi, en):
        b.text(parent, vi, "Title", "text", name="Title", fill_width=True)
        b.text(parent, en, "Caption", "muted", name="Subtitle", fill_width=True)

    # -- Choose service
    # Clear of the phone's camera cut-out, as Welcome in the sign-up is (QC2-02): the other steps
    # start with a Back row there.
    choose = screen("Choose service", xs[0], padding=(56, 24, 32, 24))
    cbody = column(choose, "Content")
    step_bar(cbody, 1)
    head = column(cbody, "Heading", gap=4)
    heading(head, "Chọn dịch vụ", "Choose a service · Xưởng xe đạp Cây Bàng (fictional)")
    cards = column(cbody, "Services", gap=12)
    card_ids = {}
    for key, vi, en, meta in SERVICES:
        i = b.instance(card, cards, name="Card " + key, sizing=("fill", "hug"))
        b.override(i, "title", vi)
        b.override(i, "subtitle", en)
        b.override(i, "meta", meta)
        b.bind(i, "componentProperties/Selected", "sel_" + key)
        card_ids[key] = i
    cfoot = column(choose, "Footer", gap=8)
    choose_hint = b.text(cfoot, "Chọn một dịch vụ để tiếp tục.", "Caption", "muted", name="Hint", fill_width=True, align="center")
    b.bind(choose_hint, "characters", "choose_hint")
    b.bind(choose_hint, "visible", "needs_service")
    choose_off = btn(cfoot, "Tiếp tục", "Continue (disabled)", state="Disabled")
    choose_next = btn(cfoot, "Tiếp tục", "Continue")
    b.bind(choose_off, "visible", "needs_service")
    b.bind(choose_next, "visible", "has_service")

    # -- Details
    details = screen("Details", xs[1])
    dbody = column(details, "Content")
    details_back = link(dbody, "‹ Quay lại", "Back")
    step_bar(dbody, 2)
    head = column(dbody, "Heading", gap=4)
    heading(head, "Chọn ngày và giờ", "Pick a day and a time")
    chosen = column(dbody, "Chosen service", gap=2)
    b.text(chosen, "Dịch vụ đã chọn", "Caption", "muted", name="Label", fill_width=True)
    chosen_value = b.text(chosen, "Chưa chọn dịch vụ", "Label", "text", name="Service", fill_width=True)
    b.bind(chosen_value, "characters", "service")

    def chip_row(parent, title, options, prefix, var, has):
        col = column(parent, title, gap=8)
        b.text(col, title, "Label", "text", name="Label", fill_width=True)
        # As wide as their labels, on a second row when they need one: a time is never split in two.
        row = b.frame(col, "Options", layout="horizontal", gap=8, wrap=True, cross_gap=8, sizing=("fill", "hug"))
        ids = []
        for n, label in enumerate(options, start=1):
            i = b.instance(chip, row, name="%s %s" % (title, label), sizing=("hug", "hug"))
            b.override(i, "label", label)
            b.bind(i, "componentProperties/Selected", "%s_%d" % (prefix, n))
            ids.append(i)
        for n, (i, label) in enumerate(zip(ids, options), start=1):
            acts = [set_var(var, label), set_var(has, True)]
            acts += [set_var("%s_%d" % (prefix, k), "Yes" if k == n else "No") for k in range(1, len(options) + 1)]
            acts.append(when(("has_day and has_time", [set_var("slot_ready", True), set_var("needs_slot", False)])))
            b.on(i, "onClick", acts)
        return ids

    day_ids = chip_row(dbody, "Ngày", DAYS, "day", "day", "has_day")
    time_ids = chip_row(dbody, "Giờ", TIMES, "time", "time", "has_time")
    notes = b.instance(field, dbody, name="Notes field", sizing=("fill", "hug"))
    b.override(notes, "label", "Ghi chú cho thợ (không bắt buộc)")
    b.override(notes, "placeholder", "Chạm để thêm ghi chú")
    b.override(notes, "value", "Phanh sau kêu khi xuống dốc.")
    b.override(notes, "error", "Ghi chú quá dài.")
    b.bind(notes, "componentProperties/State", "notes_state")
    dfoot = column(details, "Footer", gap=8)
    details_hint = b.text(dfoot, "Chọn ngày và giờ để tiếp tục.", "Caption", "muted", name="Hint", fill_width=True, align="center")
    b.bind(details_hint, "characters", "details_hint")
    b.bind(details_hint, "visible", "needs_slot")
    details_off = btn(dfoot, "Tiếp tục", "Continue (disabled)", state="Disabled")
    details_next = btn(dfoot, "Tiếp tục", "Continue")
    b.bind(details_off, "visible", "needs_slot")
    b.bind(details_next, "visible", "slot_ready")

    # -- Confirm
    confirm = screen("Confirm", xs[2])
    fbody = column(confirm, "Content")
    confirm_back = link(fbody, "‹ Quay lại", "Back")
    step_bar(fbody, 3)
    head = column(fbody, "Heading", gap=4)
    heading(head, "Xác nhận lịch hẹn", "Check your booking")
    summary = b.frame(fbody, "Summary", layout="vertical", gap=4, padding=[8, 16, 8, 16], fill="canvas", radius=12,
                      sizing=("fill", "hug"))

    def summary_row(label, var, sub_var=None, change=None):
        row = b.frame(summary, label, layout="horizontal", gap=8, padding=[8, 0, 8, 0], cross="center", sizing=("fill", "hug"))
        col = b.frame(row, "Text", layout="vertical", gap=2, sizing=("fill", "hug"))
        b.text(col, label, "Caption", "muted", name="Label", fill_width=True)
        value = b.text(col, "—", "Label", "text", name="Value", fill_width=True)
        b.bind(value, "characters", var)
        sub = None
        if sub_var:
            sub = b.text(col, "—", "Caption", "muted", name="Detail", fill_width=True)
            b.bind(sub, "characters", sub_var)
        link_id = link(row, "Đổi", "Change " + label) if change else None
        return value, sub, link_id

    service_value, service_en_value, change_service = summary_row("Dịch vụ · Service", "service", "service_en", True)
    slot_value, _, change_slot = summary_row("Thời gian · Time", "slot", None, True)
    price_value, _, _ = summary_row("Giá dự kiến · Estimated price", "price")
    notes_value, _, _ = summary_row("Ghi chú · Notes", "notes_text")
    b.text(fbody, "Trả tiền tại tiệm sau khi sửa xong. Bản mẫu: không có máy chủ, không có lịch hẹn nào được gửi đi.",
           "Caption", "muted", name="Payment note", fill_width=True)
    ffoot = column(confirm, "Footer", gap=8)
    book = btn(ffoot, "Đặt lịch", "Book")

    # -- Booked
    booked = b.frame(name="Booked", layout="vertical", gap=16, padding=[120, 24, 32, 24], fill="surface", w=W, h=H, x=xs[3], y=0,
                     cross="center", clip=True)
    badge = b.frame(booked, "Success badge", layout="horizontal", fill="success_soft", radius=40, w=80, h=80, align="center",
                    cross="center")
    b.node("vector", badge, "tick", {"fill": "none", "stroke": {"$var": "Theme/success"}, "strokeWeight": 4,
                                     "strokeCap": "round", "strokeJoin": "round"}, path="M4 18 L14 28 L34 6", x=0, y=0)
    b.text(booked, "Đã đặt lịch!", "Title", "text", name="Title", fill_width=True, align="center")
    b.text(booked, "Booked", "Caption", "muted", name="Subtitle", fill_width=True, align="center")
    booked_service = b.text(booked, "—", "Label", "text", name="Service", fill_width=True, align="center")
    b.bind(booked_service, "characters", "service")
    booked_slot = b.text(booked, "—", "Body", "text", name="Time", fill_width=True, align="center")
    b.bind(booked_slot, "characters", "slot")
    b.text(booked, "Tiệm sẽ nhắn tin nhắc bạn một giờ trước giờ hẹn. Mã lịch hẹn (giả lập): XD-1162.", "Body", "muted",
           name="Next steps", fill_width=True, align="center")

    # -- Interactions
    for key, vi, en, meta in SERVICES:
        acts = [set_var("service", vi), set_var("service_en", en), set_var("price", meta.split(" · ")[1]),
                set_var("has_service", True), set_var("needs_service", False)]
        acts += [set_var("sel_" + k, "Yes" if k == key else "No") for k, _, _, _ in SERVICES]
        b.on(card_ids[key], "onClick", acts)
    b.on(choose_off, "onClick", set_var("choose_hint", "Bạn chưa chọn dịch vụ: chạm vào một thẻ ở trên."))
    b.on(choose_next, "onClick", nav(details))
    # Back goes to the step before, in step order: after "Đổi" on Confirm the history is
    # Confirm → Details, and a history back would go to step 3.
    b.on(details_back, "onClick", nav(choose))
    b.on(notes, "onClick", [set_var("notes_state", "Filled"), set_var("notes_text", "Phanh sau kêu khi xuống dốc.")])
    b.on(details_off, "onClick", set_var("details_hint", "Hãy chọn cả ngày và giờ ở trên."))
    b.on(details_next, "onClick", [set_expr("slot", 'day + ", " + time'), nav(confirm)])
    b.on(confirm_back, "onClick", nav(details))
    b.on(change_service, "onClick", nav(choose))
    b.on(change_slot, "onClick", nav(details))
    b.on(book, "onClick", nav(booked))
    m.run("proto.flow.add", {"start": choose, "name": "Đặt lịch sửa xe"})
    b.end_state(booked, "The booking is made: the shop texts a reminder, so the flow ends here and the viewer closes "
                        "the page.")

    # -- Scenarios
    to_confirm = [
        click(card_ids["tune"], "Taps “Bảo dưỡng tổng quát”.",
              {"variants": [{"instance": card_ids["tune"], "variant": "Yes"}], "visible": [choose_next]}),
        click(choose_next, "Taps “Tiếp tục”.", {"screen": details}),
        click(day_ids[1], "Picks Thứ Sáu.", {"variants": [{"instance": day_ids[1], "variant": "Yes"}]}),
        click(time_ids[1], "Picks 10:00.", {"visible": [details_next], "hidden": [details_off]}),
        click(details_next, "Taps “Tiếp tục”.", {"screen": confirm}),
    ]
    b.scenario("Book a tune-up", choose,
               "Someone whose gears skip books a tune-up for Friday morning and sees what they booked.",
               to_confirm + [
                   click(book, "Checks the summary and taps “Đặt lịch”.", {"screen": booked}),
               ],
               {"screen": booked, "endState": True,
                "text": [{"node": booked_service, "equals": "Bảo dưỡng tổng quát"}, {"node": booked_slot, "equals": "Thứ Sáu, 10:00"}]})
    b.scenario("Change the service from Confirm", choose,
               "Someone who remembers on the summary that it's the brakes, not a tune-up, changes it and sees the new choice.",
               to_confirm + [
                   click(change_service, "Taps “Đổi” next to the service.", {
                       "screen": choose, "variants": [{"instance": card_ids["tune"], "variant": "Yes"}]}),
                   click(card_ids["brake"], "Taps “Kiểm tra phanh”.", {
                       "variants": [{"instance": card_ids["brake"], "variant": "Yes"},
                                    {"instance": card_ids["tune"], "variant": "No"}]}),
                   click(choose_next, "Taps “Tiếp tục”.", {
                       "screen": details, "variants": [{"instance": day_ids[1], "variant": "Yes"},
                                                       {"instance": time_ids[1], "variant": "Yes"}]}),
                   click(details_next, "Keeps Friday at 10:00 and taps “Tiếp tục”.", {"screen": confirm}),
               ],
               {"screen": confirm,
                "text": [{"node": service_value, "equals": "Kiểm tra phanh"}, {"node": slot_value, "equals": "Thứ Sáu, 10:00"},
                         {"node": price_value, "equals": "90.000 ₫"}]})
    b.scenario("Back from Details keeps the service highlighted", choose,
               "Someone who goes back from the time step to reread the services still sees their choice marked.",
               [
                   click(card_ids["flat"], "Taps “Vá hoặc thay săm”."),
                   click(choose_next, "Taps “Tiếp tục”.", {"screen": details}),
                   click(details_back, "Taps “‹ Quay lại”.", {"screen": choose}),
               ],
               {"screen": choose, "visible": [choose_next], "hidden": [choose_off],
                "variants": [{"instance": card_ids["flat"], "variant": "Yes"}, {"instance": card_ids["tune"], "variant": "No"},
                             {"instance": card_ids["brake"], "variant": "No"}]})
    b.scenario("Booked is where the flow ends", choose,
               "The shortest booking, a flat tyre this Thursday afternoon, ends on Booked, which is an end state.",
               [
                   click(card_ids["flat"], "Taps “Vá hoặc thay săm”."),
                   click(choose_next, "Taps “Tiếp tục”."),
                   click(day_ids[0], "Picks Thứ Năm."),
                   click(time_ids[2], "Picks 14:00."),
                   click(notes, "Adds a note (the prototype fills a sample note).",
                         {"variants": [{"instance": notes, "variant": "Filled"}]}),
                   click(details_next, "Taps “Tiếp tục”.",
                         {"screen": confirm, "text": [{"node": notes_value, "equals": "Phanh sau kêu khi xuống dốc."}]}),
                   click(book, "Taps “Đặt lịch”."),
               ],
               {"screen": booked, "endState": True, "overlays": []})
    b.scenario("Continue waits for a day and a time", choose,
               "Someone who taps “Tiếp tục” before picking a time is told what is still missing.",
               [
                   click(choose_off, "Taps the greyed-out “Tiếp tục” before choosing.",
                         {"screen": choose, "text": [{"node": choose_hint, "equals": "Bạn chưa chọn dịch vụ: chạm vào một thẻ ở trên."}]}),
                   click(card_ids["brake"], "Taps “Kiểm tra phanh”."),
                   click(choose_next, "Taps “Tiếp tục”.", {"screen": details}),
                   click(day_ids[2], "Picks Thứ Bảy but no time."),
                   click(details_off, "Taps the greyed-out “Tiếp tục”.", {
                       "screen": details, "visible": [details_hint],
                       "text": [{"node": details_hint, "equals": "Hãy chọn cả ngày và giờ ở trên."}]}),
               ],
               {"screen": details})
    b.scenario("Back after changing the time goes to step 1", choose,
               "Someone who changes the time from the summary, then taps “‹ Quay lại” on step 2, goes to step 1, "
               "not back to the summary.",
               to_confirm + [
                   click(change_slot, "Taps “Đổi” next to the time.", {"screen": details}),
                   click(details_back, "Taps “‹ Quay lại”.", {"screen": choose}),
               ],
               {"screen": choose, "variants": [{"instance": card_ids["tune"], "variant": "Yes"}]})

    # -- Design context
    m.run("design.brief.set", {
        "audience": "Everyday cyclists in a fictional neighbourhood (commuters, students, delivery riders) booking a repair at "
                    "a small two-mechanic shop; most read Vietnamese first, some prefer English.",
        "sponsor": "The shop owner, who wants fewer phone calls during repairs and a day plan that doesn't overbook the stand.",
        "job": "Book one repair at a time that suits them and know what it will roughly cost.",
        "context": "On a phone, often right after something broke (a flat tyre on the way to work), sometimes standing next "
                   "to the bike.",
        "content": "Three common services with time and price, a day and a time slot, an optional note for the mechanic, and a "
                   "summary to check before booking.",
        "format": "A four-step phone flow (390×844) linked from the shop's chat page. A prototype: the data is simulated, "
                  "there is no backend and no booking is sent; tapping the note field stands in for typing.",
        "tone": "Friendly and brief; Vietnamese titles with English secondary lines.",
        "constraints": ["Vietnamese first, English secondary text", "Primary buttons at least 44×44 px",
                        "Text contrast at least WCAG AA", "Payment happens at the shop, not in the flow"],
        "success": ["A first-time customer books in under a minute in a hallway test",
                    "People can change the service or the time from the summary without starting over",
                    "Calls asking 'did my booking go through?' drop after launch"],
    })
    a1 = b.assumption("Three services cover most walk-in repairs, so a short list beats a search.", [cards])
    a2 = b.assumption("People know which day suits them but not the exact hour, so day and time are separate choices.",
                      day_ids + time_ids)
    b.assumption("Showing an estimated price before booking reduces no-shows more than it scares people off.", [price_value])
    b.decision(title="“Đổi” links on the summary go back to the step that owns the choice",
               rationale="Changing the service or the time keeps everything else, so a late change costs one step, not "
                         "the whole flow.",
               rejected="Editing in place on the summary (a second set of controls to keep in step); a single 'Start over' "
                        "button (loses the day and time).",
               links=[change_service, change_slot])
    b.decision(title="Day and time are chips, not a calendar",
               rationale="The shop opens three days a week with four slots; chips show every option at once and take "
                         "one tap each.",
               rejected="A month calendar (mostly closed days); a single list of day-and-time slots (12 rows to scroll).",
               assumptions=[a2], links=day_ids + time_ids)
    b.decision(title="Services are three cards with time and price on each",
               rationale="Time and price decide most choices, so they sit on the card rather than on a details page.",
               rejected="A dropdown of services (hides the price); a free-text 'what's wrong' box (the shop can't plan from it).",
               assumptions=[a1], links=[cards])
    # -- Where time passes: going on too early is answered in words; booking ends on Booked.
    b.state(choose, "error", {"node": choose_hint}, "“Tiếp tục” tapped before a service is chosen: the hint says what to do.")
    b.state(details, "error", {"node": details_hint}, "“Tiếp tục” tapped without a day and a time: the hint says which is missing.")
    b.state(confirm, "success", {"node": booked}, "The booking is made: what was booked, and that the shop will text.")
    b.required("The estimated price, on the summary before booking (payment happens at the shop)", [confirm], [price_value])
    m.run("design.stage.set", {"stage": "converging"})
    return {"screens": [choose, details, confirm, booked], "overlays": []}


# ---------------------------------------------------------------------------------------------
# 4. Swimming sign-up, three directions: the same classes, fields and button; what comes first differs
# ---------------------------------------------------------------------------------------------

SWIM_CLASSES = [
    # (name, time, days and ages, places, full)
    ("Làm quen nước", "18:00–18:45", "Thứ Ba và thứ Năm · 6–11 tuổi", "Còn 4 chỗ", False),
    ("Bơi ếch cơ bản", "19:00–19:45", "Thứ Tư và thứ Sáu · 12–17 tuổi", "Còn 2 chỗ", False),
    ("Bơi sải cơ bản", "07:30–09:00", "Thứ Bảy · từ 18 tuổi", "Hết chỗ", True),
]
SWIM_PICK = "Hãy chọn một lớp còn chỗ."
SWIM_FULL = "Bơi sải cơ bản đã đủ người. Hai lớp còn lại vẫn còn chỗ."


def picked_tick(b, parent, color):
    """The mark of the class picked, so that it doesn't show by colour alone."""
    box = b.frame(parent, "picked", w=18, h=18)
    b.node("vector", box, "tick", {"fill": "none", "stroke": {"$var": "Theme/" + color}, "strokeWeight": 2.5, "strokeCap": "round",
                                   "strokeJoin": "round"}, path="M3 9.5 L7 13.5 L15 5", x=0, y=0)


def make_class_row(b, x, y, width=342):
    """Class row: Selected=No|Yes and Full. The name leads, the time stands at the right edge, so
    both columns are read down."""

    def variant(kind):
        def build(vname, cx, cy):
            on, full = kind == "Yes", kind == "Full"
            f = b.frame(name=vname, layout="vertical", gap=2, padding=[11, 13, 11, 13] if on else [12, 14, 12, 14], w=width, h=80, x=cx, y=cy,
                        fill="accent_soft" if on else "canvas" if full else "surface",
                        stroke="accent" if on else "divider" if full else "border", radius=10, sizing=("fixed", "hug"),
                        extra={"strokeWeight": 2 if on else 1, "minHeight": 44})
            top = b.frame(f, "top", layout="horizontal", gap=8, wrap=True, cross_gap=0, sizing=("fill", "hug"))
            ink = "muted" if full else "text"
            b.text(top, "Class", "Heading", ink, name="name", fill_width=True, extra={"minWidth": 140})
            b.text(top, "00:00–00:00", "Heading", ink, name="time")
            b.text(f, "Days and ages", "Caption", "muted", name="details", fill_width=True)
            last = b.frame(f, "bottom", layout="horizontal", gap=6, cross="center", sizing=("fill", "hug"))
            if on:
                picked_tick(b, last, "accent")
            b.text(last, "Places", "Caption", "muted" if full else "accent", name="places", fill_width=True)
            return f
        return build

    return b.variant_set("Class row", x, y, [("Selected=" + k, variant(k)) for k in ("No", "Yes", "Full")])


def make_lane(b, x, y, width=390):
    """Lane: Selected=No|Yes and Full. A class as a lane of the pool, the time first and largest;
    the float line under it is what separates it from the next lane."""

    def variant(kind):
        def build(vname, cx, cy):
            on, full = kind == "Yes", kind == "Full"
            f = b.frame(name=vname, layout="vertical", gap=0, w=width, h=110, x=cx, y=cy, sizing=("fixed", "hug"),
                        fill="accent" if on else "accent_soft", clip=True)
            lane = b.frame(f, "lane", layout="vertical", gap=2, padding=[14, 24, 14, 24], sizing=("fill", "hug"))
            top = b.frame(lane, "top", layout="horizontal", gap=8, wrap=True, cross_gap=0, cross="center", sizing=("fill", "hug"))
            ink = "on_accent" if on else "muted" if full else "text"
            b.text(top, "00:00–00:00", "Title", ink, name="time", fill_width=True, extra={"minWidth": 150})
            left = b.frame(top, "places left", layout="horizontal", gap=6, cross="center", sizing=("hug", "hug"))
            if on:
                picked_tick(b, left, "on_accent")
            b.text(left, "Places", "Label", "on_accent" if on else "muted" if full else "accent_pressed", name="places")
            b.text(lane, "Class", "Heading", ink, name="name", fill_width=True)
            b.text(lane, "Days and ages", "Caption", "on_accent" if on else "muted", name="details", fill_width=True)
            # The float line of a pool: round floats on a rope, one dashed stroke.
            rope = b.frame(f, "rope", layout="vertical", padding=[3, 0, 3, 0], sizing=("fill", "hug"))
            b.node("line", rope, "float line", {"stroke": {"$var": "Theme/accent"}, "strokeWeight": 6, "dashCap": "round",
                                             "dashes": [0.1, 14], "opacity": 0.45, "sizingH": "fill"}, x=0, y=0, width=width, height=0)
            return f
        return build

    return b.variant_set("Lane", x, y, [("Selected=" + k, variant(k)) for k in ("No", "Yes", "Full")])


def swim_signup_directions(b):
    m = b.m
    m.run("page.rename", {"name": "Three directions"})
    b.setup_theme()
    # Each direction keeps its own answers (`page_`, `steps_`, `lanes_`), so walking one leaves the others alone.
    for d in ("page", "steps", "lanes"):
        b.collection(d.capitalize(), [
            (d + "_class", "string", ""),
            (d + "_first", "string", "No"),
            (d + "_second", "string", "No"),
            (d + "_chosen", "boolean", False),
            (d + "_message", "string", SWIM_PICK),
            (d + "_warn", "boolean", False),
            (d + "_name", "string", "Empty"),
            (d + "_phone", "string", "Empty"),
            (d + "_summary", "string", ""),
        ])
    b.collection("Where", [
        ("step", "string", "Bước 1 trên 3"),
        ("at_class", "boolean", True),
        ("at_person", "boolean", False),
        ("at_review", "boolean", False),
        ("held", "string", ""),
    ])
    m.run("proto.settings", {"device": "iPhone 16"})
    button, _ = make_button(b, 0, 1100)
    text_button = make_text_button(b, 1240, 1100)
    field, _ = make_field(b, 0, 1220)
    row, _ = make_class_row(b, 0, 1400)
    lane, _ = make_lane(b, 0, 1540)

    W, H = 390, 844

    def column(parent, name, gap=16, padding=None):
        return b.frame(parent, name, layout="vertical", gap=gap, padding=padding, sizing=("fill", "hug"))

    def btn(parent, label, name):
        i = b.instance(button, parent, name=name, sizing=("fill", "hug"))
        b.override(i, "label", label)
        return i

    def link(parent, label, name):
        i = b.instance(text_button, parent, name=name)
        b.override(i, "label", label)
        return i

    def header(parent):
        h = column(parent, "Header", gap=4)
        b.text(h, "Bể bơi phường Sông Mây", "Caption", "muted", name="Place", fill_width=True)
        b.text(h, "Đăng ký lớp bơi", "Title", "text", name="Title", fill_width=True)

    def classes(parent, d, component):
        """The three classes, and the line that says what to do when none, or a full one, is tapped."""
        out = []
        for i, (name, time, details, places, full) in enumerate(SWIM_CLASSES):
            c = b.instance(component, parent, name="Class " + name, sizing=("fill", "hug"), props={"Selected": "Full"} if full else None)
            for layer, chars in (("name", name), ("time", time), ("details", details), ("places", places)):
                b.override(c, layer, chars)
            if full:
                b.on(c, "onClick", [set_var(d + "_message", SWIM_FULL), set_var(d + "_warn", True)])
            else:
                b.bind(c, "componentProperties/Selected", d + ("_first" if i == 0 else "_second"))
                b.on(c, "onClick", [
                    set_var(d + "_class", name), set_var(d + "_chosen", True), set_var(d + "_warn", False),
                    set_var(d + "_first", "Yes" if i == 0 else "No"), set_var(d + "_second", "No" if i == 0 else "Yes"),
                    set_var(d + "_summary", "%s · %s\n%s" % (name, time, details)),
                ])
            out.append(c)
        return out

    def warning(parent, d):
        t = b.text(parent, SWIM_PICK, "Label", "danger", name="Class message", fill_width=True)
        b.bind(t, "characters", d + "_message")
        b.bind(t, "visible", d + "_warn")
        return t

    def fields(parent, d):
        out = []
        for key, label, placeholder, value, error in (
            ("_name", "Tên người học", "Chạm để nhập tên", "Lê Minh Khang", "Vui lòng nhập tên người học."),
            ("_phone", "Số điện thoại", "Chạm để nhập số điện thoại", "0900 000 123", "Cần số điện thoại để báo giờ học."),
        ):
            i = b.instance(field, parent, name=label, sizing=("fill", "hug"))
            for layer, chars in (("label", label), ("placeholder", placeholder), ("value", value), ("error", error)):
                b.override(i, layer, chars)
            b.bind(i, "componentProperties/State", d + key)
            b.on(i, "onClick", [set_var(d + key, "Filled")])
            out.append(i)
        return out

    def missing(d):
        """Say what is still missing beside the field it is missing from."""
        return [when(('%s%s == "Empty"' % (d, k), [set_var(d + k, "Error")])) for k in ("_name", "_phone")]

    def filled(d):
        return '%s_name == "Filled" and %s_phone == "Filled"' % (d, d)

    # -- Done, the same for all three
    done = b.frame(name="Done", layout="vertical", gap=12, padding=[96, 24, 32, 24], fill="surface", w=W, h=H, x=1880, y=0,
                   clip=True, extra={"overflow": "vertical"})
    b.text(done, "Đã giữ chỗ", "Display", "text", name="Title", fill_width=True)
    held = b.text(done, "Lớp", "Heading", "accent", name="Class held", fill_width=True)
    b.bind(held, "characters", "held")
    b.text(done, "Bể bơi sẽ gọi trước buổi đầu tiên. Bạn có thể đóng trang này.", "Body", "text", name="What comes next", fill_width=True)
    b.text(done, "Bản mẫu: dữ liệu là giả lập, không có máy chủ.", "Caption", "muted", name="Prototype note", fill_width=True)

    def hold(d):
        return [set_expr("held", d + "_summary"), nav(done)]

    # -- One page (the original): everything at once, corrected beside where it is missing
    page = b.frame(name="One page", layout="vertical", gap=24, padding=[24, 24, 32, 24], fill="surface", w=W, h=H, x=0, y=0,
                   align="spaceBetween", clip=True, extra={"overflow": "vertical"})
    body = column(page, "Content", gap=20)
    header(body)
    pick = column(body, "Classes", gap=8)
    b.text(pick, "Chọn lớp", "Label", "text", name="Label", fill_width=True)
    page_classes = classes(pick, "page", row)
    page_warn = warning(pick, "page")
    who = column(body, "Learner", gap=12)
    page_name, page_phone = fields(who, "page")
    page_hold = btn(column(page, "Footer", gap=8), "Giữ chỗ", "Hold a place")
    b.on(page_hold, "onClick", [
        when(("not page_chosen", [set_var("page_message", SWIM_PICK), set_var("page_warn", True)])),
        *missing("page"),
        when(("page_chosen and " + filled("page"), hold("page"))),
    ])

    # -- The two others start as copies of it, so the set knows its source; their content is laid out anew
    def direction(name, tradeoffs, **record):
        p = {"source": page, "name": name}
        p.update(record)
        node = m.run("design.alternative.create", p)["node"]
        m.run("design.alternative.update", {"set": "V1", "node": node, "tradeoffs": tradeoffs})
        for c in m.call("get_node", {"id": node, "depth": 1, "fields": ["name"]})["children"]:
            m.run("edit.delete", {"ids": [c["id"]]})
        return node

    steps = direction(
        "Step by step", constraint="One thing to decide per screen, and every answer kept when going back",
        changes="The same questions are asked one at a time",
        question="What should a person settle first when they sign up for a class: everything at once, one thing at a time, or the time?",
        constraints=["The same three classes, two fields and one button", "390 px phone, works at 320 px and with 200% text",
                     "The ward pool's colours and type", "A full class is shown and explained, not hidden"],
        intent="Someone who rarely fills in forms, or is often interrupted: little to read at a time and a last look before sending",
        tradeoffs="Two more taps, and the class is out of sight while the name is typed (its summary stays)")
    lanes = direction(
        "Schedule first", constraint="The time is the largest thing on the screen; no field until a class is picked",
        changes="The timetable comes first and the fields appear once a class is picked",
        intent="A family that can only come on certain evenings: whether there is a time that fits is the real decision",
        tradeoffs="The class name is read second, and a newcomer doesn't see beforehand that a phone number will be asked for")

    # -- Step by step
    sbody = column(steps, "Content", gap=20)
    header(sbody)
    at = b.text(sbody, "Bước 1 trên 3", "Label", "accent", name="Step", fill_width=True)
    b.bind(at, "characters", "step")

    def go(n):
        return [set_var("step", "Bước %d trên 3" % n)] + [set_var(v, i == n) for i, v in enumerate(("at_class", "at_person", "at_review"), 1)]

    s1 = column(sbody, "Step 1: class", gap=8)
    b.text(s1, "Chọn lớp", "Label", "text", name="Label", fill_width=True)
    step_classes = classes(s1, "steps", row)
    step_warn = warning(s1, "steps")
    s2 = column(sbody, "Step 2: learner", gap=12)
    s2_class = b.text(s2, "Lớp", "Body", "text", name="Class picked", fill_width=True)
    change_class = link(s2, "‹ Đổi lớp", "Change class")
    step_name, step_phone = fields(s2, "steps")
    s3 = column(sbody, "Step 3: review", gap=12)
    s3_class = b.text(s3, "Lớp", "Heading", "text", name="Class picked", fill_width=True)
    b.text(s3, "Lê Minh Khang\n0900 000 123", "Body", "text", name="Learner", fill_width=True)
    change_person = link(s3, "‹ Sửa thông tin", "Change details")
    for t in (s2_class, s3_class):
        b.bind(t, "characters", "steps_summary")
    foot = column(steps, "Footer", gap=8)
    next1, next2 = btn(foot, "Tiếp tục", "Continue to learner"), btn(foot, "Tiếp tục", "Continue to review")
    step_hold = btn(foot, "Giữ chỗ", "Hold a place")
    for ids, var in (([s1, next1], "at_class"), ([s2, next2], "at_person"), ([s3, step_hold], "at_review")):
        b.bind(ids, "visible", var)
    b.on(next1, "onClick", when(("steps_chosen", go(2)), (None, [set_var("steps_message", SWIM_PICK), set_var("steps_warn", True)])))
    b.on(next2, "onClick", missing("steps") + [when((filled("steps"), go(3)))])
    b.on(change_class, "onClick", go(1))
    b.on(change_person, "onClick", go(2))
    b.on(step_hold, "onClick", hold("steps"))

    # -- Schedule first: the pool, edge to edge, a lane per class
    b.set(lanes, {"padding": [24, 0, 32, 0]})
    lbody = column(lanes, "Content", gap=16)
    top = column(lbody, "Top", gap=20, padding=[0, 24, 0, 24])
    header(top)
    b.text(top, "Chạm một làn để chọn lớp", "Label", "text", name="What to do", fill_width=True)
    pool = column(lbody, "Pool", gap=0)
    lane_classes = classes(pool, "lanes", lane)
    under = column(lbody, "Under the pool", gap=16, padding=[0, 24, 0, 24])
    lane_warn = warning(under, "lanes")
    lform = column(under, "Learner", gap=12)
    lfoot = column(lanes, "Footer", gap=8, padding=[0, 24, 0, 24])
    lane_name, lane_phone = fields(lform, "lanes")
    lane_hold = btn(lfoot, "Giữ chỗ", "Hold a place")
    b.bind([lform, lane_hold], "visible", "lanes_chosen")
    b.on(lane_hold, "onClick", missing("lanes") + [when((filled("lanes"), hold("lanes")))])

    m.run("proto.flow.add", {"start": page, "name": "Đăng ký lớp bơi"})
    b.end_state(done, "The place is held and the class named: the pool calls, nothing is left to do here.")

    # -- The same task in each direction, then what goes wrong in each
    first = "%s · %s\n%s" % SWIM_CLASSES[0][:3]
    second = "%s · %s\n%s" % SWIM_CLASSES[1][:3]
    ends = {"screen": done, "endState": True, "text": [{"node": held, "equals": first}]}
    task = "A parent holds a place in the Tuesday and Thursday class for a child."
    b.scenario("One page: hold a place", page, task, [
        click(page_classes[0], "Picks “Làm quen nước”."), click(page_name, "Fills in the name."), click(page_phone, "Fills in the phone number."),
        click(page_hold, "Taps “Giữ chỗ”.")], ends)
    b.scenario("Step by step: hold a place", steps, task, [
        click(step_classes[0], "Picks “Làm quen nước”."), click(next1, "Goes on.", {"visible": [s2_class], "hidden": [s1]}),
        click(step_name, "Fills in the name."), click(step_phone, "Fills in the phone number."),
        click(next2, "Goes on.", {"visible": [s3_class], "text": [{"node": at, "equals": "Bước 3 trên 3"}]}),
        click(step_hold, "Taps “Giữ chỗ”.")], ends)
    b.scenario("Schedule first: hold a place", lanes, task, [
        click(lane_classes[0], "Taps the 18:00 lane: the fields appear.", {"visible": [lane_name, lane_hold]}),
        click(lane_name, "Fills in the name."), click(lane_phone, "Fills in the phone number."), click(lane_hold, "Taps “Giữ chỗ”.")], ends)
    b.scenario("One page: what is missing is said beside it", page,
               "Someone in a hurry taps “Giữ chỗ” first and mends the form without losing their way.", [
                   click(page_hold, "Taps “Giữ chỗ” on the empty form.", {
                       "screen": page, "visible": [page_warn],
                       "variants": [{"instance": page_name, "variant": "Error"}, {"instance": page_phone, "variant": "Error"}]}),
                   click(page_classes[1], "Picks a class: that message goes.", {"hidden": [page_warn]}),
                   click(page_name, "Fills in the name."), click(page_phone, "Fills in the phone number."),
                   click(page_hold, "Taps “Giữ chỗ” again.")],
               {"screen": done, "text": [{"node": held, "equals": second}]})
    b.scenario("Step by step: another class, the same answers", steps,
               "Someone who sees on the last step that the day is wrong changes the class and keeps the name and number.", [
                   click(step_classes[0], "Picks “Làm quen nước”."), click(next1, "Goes on."),
                   click(step_name, "Fills in the name."), click(step_phone, "Fills in the phone number."), click(next2, "Goes on."),
                   click(change_person, "Goes back a step."), click(change_class, "And another.", {"visible": [s1]}),
                   click(step_classes[1], "Picks “Bơi ếch cơ bản”."),
                   click(next1, "Goes on.", {"variants": [{"instance": step_name, "variant": "Filled"}, {"instance": step_phone, "variant": "Filled"}]}),
                   click(next2, "Goes on."), click(step_hold, "Taps “Giữ chỗ”.")],
               {"screen": done, "text": [{"node": held, "equals": second}]})
    b.scenario("Step by step: nothing picked", steps, "Someone taps “Tiếp tục” before picking a class.", [
        click(next1, "Taps “Tiếp tục”.", {"screen": steps, "visible": [step_warn], "text": [{"node": step_warn, "equals": SWIM_PICK}]})])
    b.scenario("Schedule first: the class is full", lanes, "The Saturday class suits best and has no places left.", [
        click(lane_classes[2], "Taps the full lane.", {"visible": [lane_warn], "hidden": [lane_hold], "text": [{"node": lane_warn, "equals": SWIM_FULL}]}),
        click(lane_classes[1], "Takes the Wednesday and Friday lane instead.", {"hidden": [lane_warn], "visible": [lane_hold]}),
        click(lane_hold, "Taps “Giữ chỗ” too early.", {
            "variants": [{"instance": lane_name, "variant": "Error"}, {"instance": lane_phone, "variant": "Error"}]}),
        click(lane_name, "Fills in the name."), click(lane_phone, "Fills in the phone number."), click(lane_hold, "Taps “Giữ chỗ”.")],
               {"screen": done, "text": [{"node": held, "equals": second}]})

    # -- Design context
    m.run("design.brief.set", {
        "audience": "Residents of a fictional ward (Phường Sông Mây) signing up a child, a teenager or themselves for a beginners' "
                    "swimming class; many use older phones and rarely fill in forms online.",
        "sponsor": "The ward's pool, which wants every place held by someone who can come at that time, and a number to call.",
        "job": "Find a class they can come to and hold one place in it.",
        "context": "On a phone, standing at the pool gate or in the evening at home.",
        "content": "Three classes with their name, time, days, ages and places left; the learner's name; a phone number.",
        "format": "A phone screen (390×844). A prototype: the data is simulated and there is no backend; tapping a field stands in for typing.",
        "tone": "Warm, plain Vietnamese; short sentences; no jargon.",
        "constraints": ["Vietnamese UI copy with diacritics", "Text contrast at least WCAG AA", "No account or password"],
        "success": ["The class held is the one that was meant", "Every missing answer is named in words beside where it is missing"],
    })
    b.assumption("For most families the time decides which class they can take; the kind of class comes second.", [pool])
    b.state(page, "error", {"node": page_warn}, "“Giữ chỗ” tapped with no class picked, or a full class tapped: the line says what to do.")
    b.state(page, "success", {"node": done}, "The place is held; the class and time are repeated.")
    # The builder's recommendation. It stays a proposal: choosing among directions is for a person.
    m.run("design.alternative.choose", {
        "set": "V1", "node": lanes,
        "rationale": "It might fit the pool gate best: whether a time suits can be read in one look, before anything is asked. It takes as many "
                     "taps as the one page. This rests on the untested assumption that the time decides; watch five people sign up with "
                     "each before settling it. The one page is the safer choice if people come for a kind of class."})
    m.run("design.stage.set", {"stage": "converging"})
    return {"screens": [page, steps, lanes, done], "overlays": []}


# ---------------------------------------------------------------------------------------------
# 5. Gym for Everyone: learn a movement, train away from the phone, rest, see what was counted
# ---------------------------------------------------------------------------------------------

# Every word is a variable with a value per language, so the language is a mode of one collection
# and stays chosen wherever the flow goes. (name, Vietnamese, English)
GYM_WORDS = [
    ("lang_vi", "Tiếng Việt", "Tiếng Việt"),
    ("lang_en", "English", "English"),
    ("back", "‹ Quay lại", "‹ Back"),
    ("learn_title", "Tập tại nhà", "Train at home"),
    ("learn_pick", "Chọn động tác", "Pick a movement"),
    ("squat", "Ngồi xổm", "Squat"),
    ("push", "Đẩy tường", "Wall push-up"),
    ("squat_why", "Tập đùi và hông, giúp đứng lên ngồi xuống nhẹ hơn.", "Works thighs and hips, for getting up and down with less effort."),
    ("push_why", "Tập ngực và tay mà không phải nằm xuống sàn.", "Works chest and arms without lying on the floor."),
    ("squat_cue", "Đẩy hông ra sau", "Hips back"),
    ("push_cue", "Giữ lưng thẳng", "Back straight"),
    ("squat_see", "Đặt điện thoại cách 2–3 mét, để camera thấy từ đầu đến chân.", "Put the phone 2–3 metres away, so the camera sees you from head to feet."),
    ("push_see", "Đặt điện thoại bên cạnh, cách 2 mét, để camera thấy cả người và tường.", "Put the phone to your side, 2 metres away, so the camera sees you and the wall."),
    ("pose_start", "Bắt đầu", "Start"),
    ("pose_end", "Hạ xuống", "Lower"),
    ("why", "Để làm gì", "What it is for"),
    ("use_camera", "Tập với camera", "Train with the camera"),
    ("use_hand", "Tập không camera, tự đếm", "Train without it, count myself"),
    ("camera_title", "Đặt điện thoại", "Place the phone"),
    ("camera_light", "Chọn chỗ đủ sáng, không có người đi qua phía sau.", "Pick a well-lit spot with nobody passing behind you."),
    ("camera_ask", "Cho phép dùng camera để đếm?", "Allow the camera to count?"),
    ("camera_ask_why", "Camera chỉ dùng để đếm số lần. Đây là bản mẫu: không có hình nào được quay.", "The camera only counts repetitions. This is a prototype: nothing is filmed."),
    ("allow", "Cho phép", "Allow"),
    ("decline", "Không cho phép", "Don't allow"),
    ("declined", "Camera đang tắt. Bạn vẫn tập được và tự đếm bằng nút +1.", "The camera is off. You can still train, and count with the +1 button."),
    ("ask_again", "Hỏi lại về camera", "Ask about the camera again"),
    ("set_word", "Hiệp", "Set"),
    ("of_word", "trên", "of"),
    ("reps", "lần", "reps"),
    ("seen", "Camera đang đếm", "The camera is counting"),
    ("paused", "Đang tạm dừng", "Paused"),
    ("lost", "Không thấy bạn", "Can't see you"),
    ("lost_cue", "Lùi lại một bước", "Take a step back"),
    ("lost_why", "Đã ngừng đếm, không đoán.", "Counting stopped. No guessing."),
    ("you_count", "Bạn tự đếm", "You are counting"),
    ("sim_tap", "Mô phỏng: chạm vào số để giả làm một lần tập.", "Simulated: tap the number to stand in for one repetition."),
    ("pause", "Tạm dừng", "Pause"),
    ("resume", "Tập tiếp", "Resume"),
    ("stop", "Kết thúc", "End"),
    ("im_back", "Tôi đã quay lại", "I'm back"),
    ("count_myself", "Để tôi tự đếm", "I'll count myself"),
    ("set_done", "Xong hiệp này", "Finish this set"),
    ("rest_title", "Nghỉ", "Rest"),
    ("rest_sim", "Mô phỏng: đồng hồ không chạy.", "Simulated: the clock doesn't run."),
    ("seconds", "giây", "seconds"),
    ("more_rest", "Thêm 15 giây", "15 more seconds"),
    ("next_set", "Hiệp tới tập bao nhiêu lần?", "How many in the next set?"),
    ("easier", "Nhẹ hơn · 3", "Easier · 3"),
    ("same", "Như cũ · 5", "Same · 5"),
    ("harder", "Khó hơn · 7", "Harder · 7"),
    ("next", "Tập hiệp tới", "Start the next set"),
    ("end_here", "Kết thúc buổi tập", "End the session"),
    ("sum_title", "Buổi tập của bạn", "Your session"),
    ("sum_sim", "Số liệu mô phỏng", "Simulated numbers"),
    ("counted", "Đã đếm", "Counted"),
    ("counted_camera", "Camera đếm", "By the camera"),
    ("counted_hand", "Bạn tự đếm", "By you"),
    ("looked_at", "Đã xem dáng", "Form looked at"),
    ("assessed_n", "Lần camera thấy rõ cả người", "Reps the camera saw in full"),
    ("unknown", "Không biết", "Not known"),
    ("unknown_gaps", "Lần camera mất dấu bạn", "Times the camera lost you"),
    ("unknown_body", "Bạn thấy mệt, đau hay dễ chịu: camera không biết được. Chỉ bạn biết.", "Whether it felt hard, sore or fine: the camera can't know. Only you do."),
    ("not_done", "Chưa muốn dừng? Tập tiếp", "Not done yet? Keep going"),
    ("again", "Tập lại từ đầu", "Start over"),
]


def gym_figure(b, parent, name, limbs, head, w=128, h=168, props=()):
    """A person seen from the side, drawn from round-ended strokes: `limbs` are paths, `head` the
    centre of a circle; `props` are the still things around them (a wall)."""
    f = b.frame(parent, name, w=w, h=h)
    round_line = {"fill": "none", "strokeCap": "round", "strokeJoin": "round"}
    for d in props:
        b.node("vector", f, "surroundings", dict(round_line, stroke={"$var": "Theme/border"}, strokeWeight=6), path=d, x=0, y=0)
    for part, color, weight, d in limbs:
        b.node("vector", f, part, dict(round_line, stroke={"$var": "Theme/" + color}, strokeWeight=weight), path=d, x=0, y=0)
    b.node("ellipse", f, "head", {"fill": {"$var": "Theme/figure"}}, x=head[0] - 13, y=head[1] - 13, width=26, height=26)
    return f


def gym_for_everyone(b):
    m = b.m
    m.run("page.rename", {"name": "Training flow"})
    b.setup_theme()
    # Read from across the room: a count, a cue and labels far larger than anything held in hand.
    for name, size, style, lh in (("Far count", 176, "Bold", 176), ("Far cue", 36, "Bold", 44), ("Far label", 24, "Bold", 32),
                                  ("Near count", 64, "Bold", 72)):
        b.styles[name] = m.run("style.create", {"type": "text", "name": name, "value": {
            "fontFamily": FONT, "fontStyle": style, "fontSize": size, "lineHeight": lh}})["id"]

    m.call("batch", {"label": "Words in two languages", "commands": [
        {"command": "variable.createCollection", "params": {"name": "Words", "modes": ["Tiếng Việt", "English"]}}] + [
        {"command": "variable.create", "params": {"collection": "Words", "name": n, "type": "string",
                                                  "values": {"Tiếng Việt": vi, "English": en}}} for n, vi, en in GYM_WORDS]})

    def per_movement(name, kind, squat, push):
        return {"command": "variable.create", "params": {"collection": "Movement", "name": name, "type": kind,
                                                         "values": {"Squat": squat, "Wall push-up": push}}}

    m.call("batch", {"label": "What differs between the movements", "commands": [
        {"command": "variable.createCollection", "params": {"name": "Movement", "modes": ["Squat", "Wall push-up"]}}] + [
        per_movement(n, "string", {"alias": "Words/squat" + tail}, {"alias": "Words/push" + tail})
        for n, tail in (("name", ""), ("purpose", "_why"), ("cue", "_cue"), ("camera", "_see"))] + [
        per_movement("is_squat", "boolean", True, False), per_movement("is_push", "boolean", False, True)]})
    b.collection("Session", [
        ("count", "number", 0), ("target", "number", 5), ("set", "number", 1), ("rest", "number", 45),
        ("by_camera", "number", 0), ("by_hand", "number", 0), ("assessed", "number", 0), ("gaps", "number", 0),
        ("asking", "boolean", True), ("camera_off", "boolean", False),
        ("counting", "boolean", True), ("paused", "boolean", False), ("lost", "boolean", False), ("manual", "boolean", False),
        ("with_camera", "boolean", True),
        ("sel_vi", "string", "Yes"), ("sel_en", "string", "No"), ("sel_squat", "string", "Yes"), ("sel_push", "string", "No"),
        ("sel_easier", "string", "No"), ("sel_same", "string", "Yes"), ("sel_harder", "string", "No"),
    ])
    m.run("proto.settings", {"device": "iPhone 16"})

    button, _ = make_button(b, 0, 1000)
    text_button = make_text_button(b, 1240, 1000, wraps=True)
    chip, _ = make_chip(b, 1240, 1120, width=104)

    def make_far_button(kind, fill, color, stroke=None):
        def build(vname, cx, cy):
            f = b.frame(name=vname, layout="horizontal", padding=[20, 16, 20, 16], fill=fill, stroke=stroke, radius=20, w=342, h=88,
                        x=cx, y=cy, align="center", cross="center", sizing=("fixed", "hug"), extra={"minHeight": 88})
            b.text(f, "Button", "Far label", color, name="label", align="center", fill_width=True)
            return f
        return ("Kind=" + kind, build)

    far_button, _ = b.variant_set("Far button", 0, 1120, [
        make_far_button("Main", "night_accent", "night"), make_far_button("Quiet", "night", "night_text", "night_muted")])

    W, H = 390, 844
    xs = [0, 470, 940, 1410, 1880]

    def screen(name, x, fill="surface", padding=(56, 24, 32, 24), gap=24):
        return b.frame(name=name, layout="vertical", gap=gap, padding=list(padding), fill=fill, w=W, h=H, x=x, y=0,
                       align="spaceBetween", clip=True, extra={"overflow": "vertical"})

    def column(parent, name, gap=16, **kw):
        return b.frame(parent, name, layout="vertical", gap=gap, sizing=("fill", "hug"), **kw)

    def word(parent, key, style="Body", color="text", name=None, align=None, collection="Words", shown=None):
        first = dict((n, vi) for n, vi, _ in GYM_WORDS)
        start = first.get(key) or first[{"name": "squat", "purpose": "squat_why", "cue": "squat_cue", "camera": "squat_see"}[key]]
        t = b.text(parent, start, style, color, name=name or key, fill_width=True, align=align)
        b.bind(t, "characters", "%s/%s" % (collection, key))
        if shown:
            b.bind(t, "visible", shown)
        return t

    def number(parent, var, style, color="text", name=None, **kw):
        t = b.text(parent, "0", style, color, name=name or var, **kw)
        b.bind(t, "characters", "Session/" + var)
        return t

    def labelled(component, parent, key, name, sizing=("fill", "hug"), props=None, shown=None):
        i = b.instance(component, parent, name=name, sizing=sizing, props=props)
        b.bind(b.child(i, "label"), "characters", "Words/" + key)
        if shown:
            b.bind(i, "visible", shown)
        return i

    def choices(parent, name, options):
        """Chips where one is chosen: [(word, name, the variable that says it is)]."""
        row = b.frame(parent, name, layout="horizontal", gap=8, wrap=True, cross_gap=8, sizing=("fill", "hug"))
        out = []
        for key, cname, var in options:
            i = labelled(chip, row, key, cname, sizing=("hug", "hug"))
            b.bind(i, "componentProperties/Selected", "Session/" + var)
            out.append(i)
        return out

    def figures(parent, name, scale_words=True):
        """Both movements, start and end pose side by side; the chosen one shows."""
        for var, title, poses in (
            ("is_squat", "Squat", (
                ("start", [("leg", "figure", 14, "M52 92 L54 124 L52 156 L68 156"), ("body", "figure", 16, "M52 48 L52 92"),
                           ("arm", "accent", 10, "M52 54 L56 84")], (54, 24), ()),
                ("end", [("leg", "figure", 14, "M30 110 L66 122 L50 156 L66 156"), ("body", "figure", 16, "M56 72 L30 110"),
                         ("arm", "accent", 10, "M57 76 L98 74")], (66, 50), ()))),
            ("is_push", "Wall push-up", (
                ("start", [("leg", "figure", 14, "M34 156 L20 156 L42 100"), ("body", "figure", 16, "M42 100 L62 52"),
                           ("arm", "accent", 10, "M62 58 L108 58")], (72, 28), ("M118 8 L118 160",)),
                ("end", [("leg", "figure", 14, "M34 156 L20 156 L56 102"), ("body", "figure", 16, "M56 102 L84 58"),
                         ("arm", "accent", 10, "M84 64 L78 92 L108 66")], (96, 36), ("M118 8 L118 160",))))):
            row = b.frame(parent, "%s %s" % (name, title), layout="horizontal", gap=16, padding=[16, 16, 12, 16], fill="accent_soft",
                          radius=16, sizing=("fill", "hug"), align="center", cross="center", extra={})
            for pose, limbs, head, props in poses:
                col = b.frame(row, "%s pose" % pose, layout="vertical", gap=4, cross="center", sizing=("fill", "hug"))
                gym_figure(b, col, "%s, %s" % (title, pose), limbs, head, props=props)
                word(col, "pose_" + pose, "Label", "text", align="center")
            b.bind(row, "visible", "Movement/" + var)

    # -- Learn: held in the hand
    learn = screen("Learn", xs[0], gap=16)
    lbody = column(learn, "Content", gap=16)
    lang_vi, lang_en = choices(lbody, "Language", [("lang_vi", "Tiếng Việt", "sel_vi"), ("lang_en", "English", "sel_en")])
    word(lbody, "learn_title", "Title", name="Title")
    pick = column(lbody, "Pick a movement", gap=8)
    word(pick, "learn_pick", "Label", name="Label")
    pick_squat, pick_push = choices(pick, "Movements", [("squat", "Squat", "sel_squat"), ("push", "Wall push-up", "sel_push")])
    figures(lbody, "Figure")
    about = column(lbody, "About", gap=4)
    name_learn = word(about, "name", "Heading", name="Movement", collection="Movement")
    purpose = word(about, "purpose", name="Purpose", collection="Movement")
    needs = word(about, "camera", "Body", "muted", name="Camera needs", collection="Movement")
    lfoot = column(learn, "Footer", gap=8)
    go_camera = labelled(button, lfoot, "use_camera", "Train with the camera")
    go_hand = labelled(text_button, lfoot, "use_hand", "Train without the camera", sizing=("fill", "hug"))

    # -- Camera: still in the hand, about to be put down
    camera = screen("Camera", xs[1])
    cbody = column(camera, "Content")
    camera_back = labelled(text_button, cbody, "back", "Back", sizing=("fill", "hug"))
    word(cbody, "camera_title", "Title", name="Title")
    name_camera = word(cbody, "name", "Label", "muted", name="Movement", collection="Movement")
    word(cbody, "camera", name="Where to put it", collection="Movement")
    word(cbody, "camera_light", name="Light")
    ask = column(cbody, "Question", gap=8, padding=[16, 16, 16, 16], fill="accent_soft", radius=16)
    word(ask, "camera_ask", "Heading", name="Question")
    word(ask, "camera_ask_why", name="Why")
    b.bind(ask, "visible", "Session/asking")
    off = column(cbody, "Camera off", gap=8, padding=[16, 16, 16, 16], fill="warn_soft", radius=16)
    off_text = word(off, "declined", "Body", "warn", name="Camera is off")
    b.bind(off, "visible", "Session/camera_off")
    cfoot = column(camera, "Footer", gap=8)
    allow = labelled(button, cfoot, "allow", "Allow", shown="Session/asking")
    decline = labelled(text_button, cfoot, "decline", "Don't allow", sizing=("fill", "hug"), shown="Session/asking")
    hand_after = labelled(button, cfoot, "use_hand", "Count myself", shown="Session/camera_off")
    ask_again = labelled(text_button, cfoot, "ask_again", "Ask again", sizing=("fill", "hug"), shown="Session/camera_off")

    # -- Train: read from several metres away. One number, one cue, two big buttons.
    train = screen("Train", xs[2], fill="night", padding=(56, 24, 24, 24), gap=16)
    top = column(train, "Status", gap=4)
    status = {}
    for state, key, color in (("counting", "seen", "night_accent"), ("paused", "paused", "night_text"),
                              ("lost", "lost", "night_warn"), ("manual", "you_count", "night_accent")):
        status[state] = word(top, key, "Far label", color, name="Status " + state, align="center", shown="Session/" + state)
    set_row = b.frame(top, "Set", layout="horizontal", gap=8, align="center", cross="center", sizing=("fill", "hug"))
    for part in ("set_word", None):
        if part:
            t = b.text(set_row, "Hiệp", "Heading", "night_muted", name="Set word")
            b.bind(t, "characters", "Words/set_word")
        else:
            number(set_row, "set", "Heading", "night_muted", name="Set number")
    middle = column(train, "Count and cue", gap=16)
    tap = b.frame(middle, "Count", layout="vertical", gap=0, cross="center", sizing=("fill", "hug"))
    count = number(tap, "count", "Far count", "night_text", name="Repetitions", fill_width=True, align="center")
    goal = b.frame(tap, "Goal", layout="horizontal", gap=8, align="center", cross="center", sizing=("fill", "hug"))
    for key, var in (("of_word", None), (None, "target"), ("reps", None)):
        if key:
            t = b.text(goal, "trên", "Far label", "night_muted", name=key)
            b.bind(t, "characters", "Words/" + key)
        else:
            number(goal, var, "Far label", "night_muted", name="Target")
    cue = word(middle, "cue", "Far cue", "night_accent", name="Cue", align="center", collection="Movement")
    b.bind(cue, "visible", "Session/counting")
    lost_cue = word(middle, "lost_cue", "Far cue", "night_warn", name="Cue when lost", align="center", shown="Session/lost")
    lost_why = word(middle, "lost_why", "Heading", "night_text", name="Counting stopped", align="center", shown="Session/lost")
    plus = b.instance(far_button, middle, name="Add one", sizing=("fill", "hug"), props={"Kind": "Main"})
    b.override(plus, "label", "+1")
    b.bind(plus, "visible", "Session/manual")
    tfoot = column(train, "Controls", gap=12)
    sim_note = word(tfoot, "sim_tap", "Caption", "night_muted", name="Simulated", align="center", shown="Session/counting")
    pause = labelled(far_button, tfoot, "pause", "Pause", props={"Kind": "Main"}, shown="Session/counting")
    resume = labelled(far_button, tfoot, "resume", "Resume", props={"Kind": "Main"}, shown="Session/paused")
    im_back = labelled(far_button, tfoot, "im_back", "I'm back", props={"Kind": "Main"}, shown="Session/lost")
    count_myself = labelled(far_button, tfoot, "count_myself", "Count myself", props={"Kind": "Quiet"}, shown="Session/lost")
    set_done = labelled(far_button, tfoot, "set_done", "Finish set", props={"Kind": "Quiet"}, shown="Session/manual")
    stop = labelled(far_button, tfoot, "stop", "End", props={"Kind": "Quiet"})

    # -- Rest: the phone is in the hand again
    rest = screen("Rest", xs[3])
    rbody = column(rest, "Content", gap=24)
    head = column(rbody, "Time left", gap=0)
    word(head, "rest_title", "Title", name="Title")
    left = b.frame(head, "Seconds", layout="horizontal", gap=8, cross="baseline", sizing=("fill", "hug"))
    seconds = number(left, "rest", "Near count", name="Rest left")
    t = b.text(left, "giây", "Heading", "muted", name="Unit")
    b.bind(t, "characters", "Words/seconds")
    word(head, "rest_sim", "Caption", "muted", name="Simulated")
    more = labelled(text_button, head, "more_rest", "More rest", sizing=("fill", "hug"))
    level = column(rbody, "Next set", gap=8)
    word(level, "next_set", "Label", name="Label")
    easier, same, harder = choices(level, "Levels", [("easier", "Easier", "sel_easier"), ("same", "Same", "sel_same"), ("harder", "Harder", "sel_harder")])
    rfoot = column(rest, "Footer", gap=8)
    next_set = labelled(button, rfoot, "next", "Start the next set")
    end_here = labelled(text_button, rfoot, "end_here", "End the session", sizing=("fill", "hug"))

    # -- Summary: what was counted, what was looked at and what nobody knows, never added up
    summary = screen("Summary", xs[4])
    sbody = column(summary, "Content")
    word(sbody, "sum_title", "Title", name="Title")
    pill = b.frame(sbody, "Simulated", layout="horizontal", padding=[4, 12, 4, 12], fill="warn_soft", radius=14, sizing=("hug", "hug"))
    simulated = b.text(pill, "Số liệu mô phỏng", "Label", "warn", name="Simulated numbers")
    b.bind(simulated, "characters", "Words/sum_sim")
    name_summary = word(sbody, "name", "Heading", name="Movement", collection="Movement")

    def group(key, fill, rows, note=None):
        g = column(sbody, key, gap=8, padding=[12, 16, 12, 16], fill=fill, radius=12)
        word(g, key, "Label", name="Label")
        out = []
        for rkey, var in rows:
            row = b.frame(g, rkey, layout="horizontal", gap=12, cross="center", sizing=("fill", "hug"))
            word(row, rkey, name="What")
            out.append(number(row, var, "Heading", name="Number"))
        if note:
            word(g, note, "Body", "muted", name="Note")
        return g, out

    counted, (n_camera, n_hand) = group("counted", "canvas", [("counted_camera", "by_camera"), ("counted_hand", "by_hand")])
    assessed, (n_assessed,) = group("looked_at", "canvas", [("assessed_n", "assessed")])
    unknown, (n_gaps,) = group("unknown", "canvas", [("unknown_gaps", "gaps")], note="unknown_body")
    sfoot = column(summary, "Footer", gap=8)
    again = labelled(button, sfoot, "again", "Start over")
    keep_going = labelled(text_button, sfoot, "not_done", "Keep going", sizing=("fill", "hug"))

    # -- Interactions
    S = lambda name, value: set_var("Session/" + name, value)
    X = lambda name, expr: set_expr("Session/" + name, expr)

    def mode(collection, name):
        return {"type": "setVariableMode", "collection": collection, "mode": name}

    def now(state):
        """Train shows one of its four states."""
        return [S(s, s == state) for s in ("counting", "paused", "lost", "manual")]

    def one_of(prefix, chosen, every):
        return [S(prefix + k, "Yes" if k == chosen else "No") for k in every]

    for node, name, key in ((lang_vi, "Tiếng Việt", "vi"), (lang_en, "English", "en")):
        b.on(node, "onClick", [mode("Words", name)] + one_of("sel_", key, ("vi", "en")))
    for node, name, key in ((pick_squat, "Squat", "squat"), (pick_push, "Wall push-up", "push")):
        b.on(node, "onClick", [mode("Movement", name)] + one_of("sel_", key, ("squat", "push")))
    by_hand = [S("with_camera", False)] + now("manual") + [nav(train)]
    b.on(go_camera, "onClick", nav(camera))
    b.on(go_hand, "onClick", by_hand)
    b.on(camera_back, "onClick", back())
    b.on(allow, "onClick", [S("with_camera", True)] + now("counting") + [nav(train)])
    b.on(decline, "onClick", [S("asking", False), S("camera_off", True)])
    b.on(ask_again, "onClick", [S("asking", True), S("camera_off", False)])
    b.on(hand_after, "onClick", by_hand)
    # A tap on the number stands in for one repetition seen by the camera. The third of the first
    # set is counted as the person walks out of view: from then on the camera sees nobody.
    set_over = "count >= target"
    b.on(tap, "onClick", when(("counting", [
        X("count", "count + 1"), X("by_camera", "by_camera + 1"),
        when(("count == 3 and set == 1 and gaps == 0", now("lost") + [X("gaps", "gaps + 1")]),
             (None, [X("assessed", "assessed + 1"), when((set_over, [nav(rest)]))]))])))
    b.on(plus, "onClick", [X("count", "count + 1"), X("by_hand", "by_hand + 1"), when((set_over, [nav(rest)]))])
    b.on(pause, "onClick", now("paused"))
    b.on(resume, "onClick", now("counting"))
    b.on(im_back, "onClick", now("counting"))
    b.on(count_myself, "onClick", [S("with_camera", False)] + now("manual"))
    b.on(set_done, "onClick", nav(rest))
    b.on(stop, "onClick", nav(summary))
    b.on(more, "onClick", X("rest", "rest + 15"))
    for node, key, reps in ((easier, "easier", 3), (same, "same", 5), (harder, "harder", 7)):
        b.on(node, "onClick", [S("target", reps)] + one_of("sel_", key, ("easier", "same", "harder")))
    b.on(next_set, "onClick", [S("count", 0), S("rest", 45), X("set", "set + 1"),
                               when(("with_camera", now("counting")), (None, now("manual"))), nav(train)])
    b.on(end_here, "onClick", nav(summary))
    b.on(keep_going, "onClick", back())
    fresh = [S(n, 0) for n in ("count", "by_camera", "by_hand", "assessed", "gaps")] + [S("set", 1), S("rest", 45), S("asking", True), S("camera_off", False)]
    b.on(again, "onClick", fresh + [nav(learn)])
    m.run("proto.flow.add", {"start": learn, "name": "Một buổi tập"})
    b.end_state(summary, "The session is over: what was counted, looked at and not known is on the screen, and the person "
                         "puts the phone away.")

    # -- Scenarios
    def rep(note=None, expect=None):
        return click(tap, note or "One repetition (simulated: a tap on the number).", expect)

    to_train = [click(go_camera, "Reads what the movement is for and taps “Tập với camera”.", {"screen": camera}),
                click(allow, "Puts the phone 2–3 metres away and taps “Cho phép”.", {"screen": train, "visible": [pause, stop]})]
    b.scenario("A whole session, with the camera losing sight once", learn,
               "Someone trains across the room, steps out of view, comes back, rests longer, makes the next set harder, and "
               "sees counted, looked-at and unknown apart.",
               to_train + [rep(), rep(expect={"text": [{"node": count, "equals": "2"}]}),
                           rep("The third repetition ends as they step out of view.",
                               {"visible": [lost_cue, lost_why, im_back], "hidden": [cue, pause], "text": [{"node": count, "equals": "3"}]}),
                           click(im_back, "Steps back into view: the count is where it stopped.",
                                 {"visible": [cue, pause], "hidden": [lost_cue], "text": [{"node": count, "equals": "3"}]}),
                           rep(), rep("The fifth repetition ends the set.", {"screen": rest}),
                           click(more, "Still out of breath: 15 more seconds.", {"text": [{"node": seconds, "equals": "60"}]}),
                           click(harder, "Wants seven next time.", {"variants": [{"instance": harder, "variant": "Yes"}, {"instance": same, "variant": "No"}]}),
                           click(next_set, "Starts the next set.", {"screen": train, "text": [{"node": count, "equals": "0"}]}),
                           rep(), click(stop, "Has had enough and taps “Kết thúc”.")],
               {"screen": summary, "visible": [simulated],
                "text": [{"node": n_camera, "equals": "6"}, {"node": n_hand, "equals": "0"}, {"node": n_assessed, "equals": "5"},
                         {"node": n_gaps, "equals": "1"}]})
    b.scenario("Camera declined, counted by hand to the end", learn,
               "Someone who doesn't want the camera on still trains, counts with one big button and finishes.",
               [click(go_camera, "Taps “Tập với camera” to see what it asks.", {"screen": camera}),
                click(decline, "Taps “Không cho phép”.", {"screen": camera, "visible": [off_text, hand_after], "hidden": [allow]}),
                click(hand_after, "Taps “Tập không camera, tự đếm”.", {"screen": train, "visible": [plus, set_done], "hidden": [pause, sim_note]})]
               + [click(plus, "Counts one.") for _ in range(4)]
               + [click(plus, "Counts the fifth: the set is done.", {"screen": rest}),
                  click(end_here, "Ends after one set.")],
               {"screen": summary, "text": [{"node": n_camera, "equals": "0"}, {"node": n_hand, "equals": "5"}, {"node": n_assessed, "equals": "0"}]})
    b.scenario("Lost sight, then counted by hand", learn,
               "Someone with no room to step back takes over the counting; the two counts stay apart.",
               to_train + [rep(), rep(), rep("Steps out of view.", {"visible": [count_myself]}),
                           click(count_myself, "Taps “Để tôi tự đếm”.", {"visible": [plus], "hidden": [lost_cue]}),
                           click(plus, "Counts one."), click(set_done, "Stops at four and taps “Xong hiệp này”.", {"screen": rest}),
                           click(end_here, "Ends the session.")],
               {"screen": summary, "text": [{"node": n_camera, "equals": "3"}, {"node": n_hand, "equals": "1"}, {"node": n_gaps, "equals": "1"}]})
    b.scenario("Pause and resume keep the count", learn,
               "Someone whose doorbell rings pauses from the first big button they see and goes on where they were.",
               to_train + [rep(), click(pause, "Taps “Tạm dừng”.", {"visible": [resume, stop], "hidden": [pause, cue]}),
                           click(resume, "Taps “Tập tiếp”.", {"visible": [pause, cue], "text": [{"node": count, "equals": "1"}]}), rep()],
               {"screen": train, "text": [{"node": count, "equals": "2"}]})
    b.scenario("Ending by mistake is one tap away from going on", learn,
               "Someone who hits “Kết thúc” by accident returns to the set with its count.",
               to_train + [rep(), click(stop, "Taps “Kết thúc” by accident.", {"screen": summary}),
                           click(keep_going, "Taps “Chưa muốn dừng? Tập tiếp”.")],
               {"screen": train, "visible": [pause], "text": [{"node": count, "equals": "1"}]})
    b.scenario("Language and movement stay chosen after going back", learn,
               "An English speaker who picked wall push-ups goes to the camera step and back, and both choices are still there.",
               [click(lang_en, "Taps “English”.", {"variants": [{"instance": lang_en, "variant": "Yes"}]}),
                click(pick_push, "Taps “Wall push-up”.", {"text": [{"node": name_learn, "equals": "Wall push-up"}]}),
                click(go_camera, "Taps “Train with the camera”.", {"screen": camera, "text": [{"node": name_camera, "equals": "Wall push-up"}]}),
                click(camera_back, "Taps “‹ Back”.")],
               {"screen": learn, "text": [{"node": name_learn, "equals": "Wall push-up"}],
                "variants": [{"instance": lang_en, "variant": "Yes"}, {"instance": lang_vi, "variant": "No"},
                             {"instance": pick_push, "variant": "Yes"}, {"instance": pick_squat, "variant": "No"}]})

    # -- Design context
    m.run("design.brief.set", {
        "audience": "Adults who train alone at home without equipment or experience; most read Vietnamese, some prefer English.",
        "sponsor": "Synthetic: this file tests a design tool. No product, clinic or gym stands behind it.",
        "job": "Learn one movement, do a few sets without touching the phone, and know afterwards what was really counted.",
        "context": "The phone is held while learning, stands several metres away while training, and is picked up again during rest.",
        "content": "Two movements with a drawing of each, what they are for, where to put the phone, a count, a rest and a summary.",
        "format": "A phone flow (390×844). A prototype: no camera runs, a tap on the number stands in for a repetition, the rest "
                  "clock stands still, and every number is simulated.",
        "tone": "Calm and plain. No praise for numbers, no medical claims.",
        "constraints": ["Vietnamese first, English on request", "Readable from about three metres while training",
                        "One cue at a time while training", "Never guess a repetition the camera didn't see",
                        "No statement about health, injury or treatment"],
        "success": ["Someone can pause and end a set without looking for the button",
                    "Someone who declines the camera finishes a session",
                    "Someone reading the summary can say which numbers the camera made and what nobody knows"],
    })
    b.assumption("A 176 px numeral and a 36 px cue can be read from about three metres. Not measured with people.", [count, cue])
    b.assumption("One cue per movement helps more than three while someone is moving.", [cue, lost_cue])
    b.assumption("People understand that “Không thấy bạn” is about the camera, not a mistake of theirs.", [status["lost"]])
    b.decision(title="Training has its own density: one number, one cue, two buttons",
               rationale="The phone stands metres away, so everything that can wait until rest is left out.",
               rejected="The same layout as the other screens with a larger number (the cue and the buttons can't be read from there).",
               links=[count, cue, pause, stop], wait=True)
    b.decision(title="When the camera loses sight, counting stops and says so",
               rationale="A guessed repetition can't be told from a counted one afterwards, so the summary would be wrong without saying it.",
               rejected="Going on by rhythm; hiding the gap until the summary.",
               links=[status["lost"], lost_cue, lost_why], wait=True)
    b.decision(title="The summary keeps three groups apart and never adds them up",
               rationale="A total would mix what the camera saw, what the person says and what nobody knows.",
               rejected="One total with a percentage for form.",
               links=[counted, assessed, unknown], wait=True)
    b.state(camera, "error", {"node": off_text}, "The camera isn't allowed: training goes on, counted by hand.", name="Declined")
    b.state(train, "error", {"node": lost_cue}, "The camera sees nobody: counting stops until they are back or count themselves.", name="Lost")
    b.state(train, "other", {"node": resume}, "Paused: the count stays, nothing is added.", name="Paused")
    b.state(train, "other", {"node": plus}, "Counted by hand, without the camera.", name="By hand")
    b.required("A way to train without the camera, before it is asked for", [learn], [go_hand])
    b.required("Pause and end, each on screen while training", [train], [pause, stop])
    b.required("What the camera counted, apart from what the person counted", [summary], [n_camera, n_hand])
    b.required("That the numbers are simulated", [summary], [simulated])
    m.run("design.stage.set", {"stage": "converging"})
    return {"screens": [learn, camera, train, rest, summary], "overlays": []}


# ---------------------------------------------------------------------------------------------
# Building, the maintainers' acceptance step, and checks
# ---------------------------------------------------------------------------------------------

EXAMPLES = {
    "signup-flow": (signup_flow, {"accent": "#0B6E8A", "accent_pressed": "#08566C", "accent_soft": "#E3F2F7"}),
    "pantry-dashboard": (pantry_dashboard, {"accent": "#2F6B4F", "accent_pressed": "#24543E", "accent_soft": "#E4F1EA",
                                            "warn": "#8A4B00", "warn_soft": "#FFF1DC"}),
    "bike-repair-booking": (bike_repair_booking, {"accent": "#A34700", "accent_pressed": "#7F3700", "accent_soft": "#FFF1DC"}),
    "swim-signup-directions": (swim_signup_directions, {"accent": "#0B6E8A", "accent_pressed": "#08566C", "accent_soft": "#E3F2F7"}),
    "gym-for-everyone": (gym_for_everyone, {"accent": "#4A3FA8", "accent_pressed": "#382F85", "accent_soft": "#ECEAF9", "figure": "#1B2430",
                                            "warn": "#8A4B00", "warn_soft": "#FFF1DC",
                                            "night": "#10131F", "night_text": "#FFFFFF", "night_muted": "#B7BDCB",
                                            "night_accent": "#C9F26B", "night_warn": "#FFC46B"}),
}

# Nobody has reviewed these: what the agent proposed stays proposed, so `proto.check` reports the
# end of the flow as a dead end until a person accepts it.
WAITS_FOR_A_PERSON = {"gym-for-everyone"}


def accept_as_maintainer(cli, path, end_states, decisions, states=(), required=()):
    """The maintainers' acceptance step. It stands in for a person's review of these example
    files: `figguremyui-cli run` acts as the user (not as an agent), so it may accept the end states,
    screen states, required elements and decisions the builder proposed. In your own files an
    agent's proposals stay proposals until you accept them."""
    steps = [{"command": "file.open", "params": {"path": path}}]
    steps += [{"command": "proto.endState.accept", "params": {"id": i}} for i in end_states]
    steps += [{"command": "proto.state.accept", "params": s} for s in states]
    steps += [{"command": "design.required.accept", "params": {"id": r}} for r in required]
    steps += [{"command": "design.decision.accept", "params": {"id": d}} for d in decisions]
    steps += [{"command": "file.save", "params": {"path": path}}]
    with tempfile.TemporaryDirectory() as tmp:
        script = os.path.join(tmp, "accept.json")
        with open(script, "w", encoding="utf-8") as f:
            json.dump(steps, f, ensure_ascii=False)
        out = subprocess.run([cli, "--no-system-fonts", "run", script], capture_output=True, text=True)
    if out.returncode != 0:
        raise BuildError("accept_as_maintainer (%s) failed:\n%s%s" % (path, out.stdout, out.stderr))
    return {"endStates": end_states, "decisions": decisions, "states": list(states), "required": list(required)}


def check(cli, path, shots=None, name=None):
    """Open the saved file over MCP and report the flow check (`check_prototype`), the stored
    scenarios (`run_scenarios`) and the design check at the file's stage (`check_design`). With
    `shots`, also write a PNG of every top-level frame and, with `proto.snapshot`, of the state each
    scenario ends in."""
    m = Mcp(cli)
    try:
        m.call("open_file", {"path": path})
        flow = m.call("check_prototype", {})
        runs = m.call("run_scenarios", {})
        design = m.call("check_design", {})
        report = {
            "flowOk": flow.get("ok"),
            "problems": [(p["rule"], p["severity"], p["message"]) for p in flow.get("problems", [])],
            "scenarios": [(r["id"], r["name"], r["passed"], r.get("failures") or [s for st in r.get("steps", []) for s in st.get("failures", [])])
                          for r in runs.get("results", [])],
            "findings": [(f["rule"], f["severity"], f["message"]) for f in design.get("findings", [])],
        }
        if shots:
            os.makedirs(shots, exist_ok=True)
            page = m.call("inspect_document", {"depth": 1, "fields": ["name", "type"]})
            cur = page.get("currentPage")
            for p in page.get("pages", []):
                if p.get("id") != cur:
                    continue
                for n in p.get("children", []):
                    fname = "%s--%s.png" % (name, n["name"].replace("/", "-").replace(" ", "_").replace(":", ""))
                    m.call("export", {"ids": [n["id"]], "format": "png", "scale": 1, "path": os.path.join(shots, fname)})
            for sc in m.run("proto.scenario.list", {})["scenarios"]:
                fname = "%s--%s-end.png" % (name, sc["id"])
                m.run("proto.snapshot", {"start": sc["start"], "steps": sc["steps"], "path": os.path.join(shots, fname)})
        return report
    finally:
        m.close()


def build(cli, out, name, accept=True, shots=None):
    fn, accent = EXAMPLES[name]
    path = os.path.abspath(os.path.join(out, name + ".figcraft"))
    m = Mcp(cli)
    try:
        b = Builder(m, accent)
        fn(b)
        m.call("select", {"ids": []})
        m.call("save_file", {"path": path})
    finally:
        m.close()
    accepted = None
    if accept:
        accepted = accept_as_maintainer(cli, path, b.proposed_end_states, b.proposed_decisions, b.proposed_states, b.proposed_required)
    report = check(cli, path, shots, name)
    return path, accepted, report


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--cli", required=True, help="path to figguremyui-cli")
    ap.add_argument("--out", required=True, help="folder to write the .figcraft files to")
    ap.add_argument("--only", choices=sorted(EXAMPLES), help="build one example")
    ap.add_argument("--accept-as-maintainer", dest="accept", action="store_true", default=True,
                    help="accept the end states and decisions the builder proposed, as the user (default)")
    ap.add_argument("--no-accept-as-maintainer", dest="accept", action="store_false",
                    help="leave the agent's end states and decisions as proposals")
    ap.add_argument("--shots", help="also write a PNG of every top-level frame to this folder")
    args = ap.parse_args(argv)
    os.makedirs(args.out, exist_ok=True)
    failed = False
    for name in sorted(EXAMPLES):
        if args.only and name != args.only:
            continue
        accept = args.accept and name not in WAITS_FOR_A_PERSON
        try:
            path, accepted, report = build(args.cli, args.out, name, accept, args.shots)
        except (BuildError, OSError) as e:
            print("error: %s: %s" % (name, e), file=sys.stderr)
            return 1
        print("built %s" % path)
        if accepted:
            print("  accepted as maintainer: end states %s, decisions %s, states %d, required %s" % (
                accepted["endStates"], accepted["decisions"], len(accepted["states"]), accepted["required"]))
        print("  proto.check ok: %s" % report["flowOk"])
        for p in report["problems"]:
            print("  problem: %s (%s) %s" % p)
        for sid, sname, passed, fails in report["scenarios"]:
            print("  %s %s: %s%s" % (sid, sname, "pass" if passed else "FAIL", "" if passed else " " + "; ".join(fails)))
            failed |= not passed
        for f in report["findings"]:
            print("  finding: %s (%s) %s" % f)
            failed |= f[1] in ("blocker", "major")
        failed |= accept and not report["flowOk"]
        if not accept:
            print("  left as proposals: the agent's end states and decisions; flow.deadEnd and the scenarios that "
                  "expect an end state fail until a person accepts them")
    if failed and args.accept:
        print("error: an example doesn't pass its checks (see above)", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
