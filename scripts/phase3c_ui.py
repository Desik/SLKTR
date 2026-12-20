"""Run after cargo build --locked. Exercises the real Rune viewport and input handlers."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target" / "phase3c"
OUT.mkdir(exist_ok=True)


def capture(name, events=(), mode="dj", size="1600x960"):
    script = OUT / f"{name}-events.json"
    script.write_text(json.dumps(events))
    tree = OUT / f"{name}.json"
    with tempfile.TemporaryDirectory() as profile:
        env = dict(os.environ, APPDATA=profile, XDG_CONFIG_HOME=profile,
                   SLKTR_DJ_STAGE=mode, SLKTR_DJ_LIBRARY="1", SLKTR_STAGE_QUEUE="1",
                   SLKTR_STAGE_QUEUE_W="340", SLKTR_SAMPLE_KIT="1")
        subprocess.run([ROOT / "target/debug/slktr.exe", "--size", size, "--scale", "1",
                        "--fps", "12", "--at", str(max([0.6] + [e["t"] + 0.25 for e in events])), "--script", script,
                        "--snap", OUT / f"{name}.png", "--tree", tree],
                       env=env, cwd=ROOT, check=True)
    data = json.loads(tree.read_text(encoding="utf8"))
    assert not data["warnings"], data["warnings"]
    return {e["path"].split("/")[-1]: e for e in data["elements"]}


def bounds(name):
    data = json.loads((OUT / f"{name}.json").read_text(encoding="utf8"))
    nodes = {e["path"]: e for e in data["elements"]}
    for path, node in nodes.items():
        if node["role"] not in ("text", "button", "slider"):
            continue
        parent = nodes[path.rpartition("/")[0]]
        x, _, w, _ = node["rect"]
        left, _, width, _ = parent["rect"]
        if node["role"] == "text" and parent["role"] == "button":
            _, y, _, h = node["rect"]
            _, top, _, height = parent["rect"]
            assert abs(h - node["textStyle"]["lineHeight"]) < 1, path
            assert abs(y + h/2 - top - height/2) < 1, path
        assert left - 1 <= x and x+w <= left+width+1, (name, path, node["rect"], parent["rect"])


def tap(key, t=0.1):
    return {"type": "tap", "key": key, "t": t}


def preset_actions():
    def choose(index, t=0.1):
        return [tap("dropdown-trigger-3", t), tap(f"dropdown-row-3-{index}", t + 0.25)]

    def file_action(name, index, path):
        events = choose(index) + [dict(t=0.55, type="file-dialog", path=str(path))]
        return capture(name, events)["status"]["text"]

    with tempfile.TemporaryDirectory() as folder:
        new = Path(folder) / "new.json"
        export = Path(folder) / "export.json"
        assert "Created new preset" in file_action("preset-new", 0, new) and new.is_file()
        file_action("preset-export", 4, export)
        assert export.is_file()
        assert "Preset loaded" in file_action("preset-import", 3, export)
    recalled = capture("preset-recall", choose(1) + choose(2, 0.85))
    assert "Preset loaded" in recalled["status"]["text"]


def verify():
    for mode in ("dj", "selector"):
        for size in ("1360x720", "1600x960"):
            name = f"{mode}-{size}"
            view = capture(name, mode=mode, size=size)
            bounds(name)
            for key in ("dj-deck-0-next", "dj-deck-1-next", "queue-next"):
                assert view[key]["rect"][2] >= 36
            stop = view["global-stop"]
            window = next(n for n in view.values() if n.get("label") == "Minimize")
            assert window["rect"][0] - sum(stop["rect"][::2]) >= 10
            assert stop["fill"] == view["header-hamburger"]["fill"]
            assert stop["borderColor"] == view["library-search-well"]["borderColor"]
            assert view["status-footer"]["rect"][3] == (12 if size.startswith("1360") else 14)
            assert "queue-row-0-load-a" in view and "queue-row-0-load-b" in view
            assert not {"queue-row-0-up", "queue-row-0-down"} & view.keys()
            assert view["queue-panel"]["rect"][2] == 340
            assert (view["global-stop"]["rect"][2] == 26) == size.startswith("1360")
    for size in ("1360x720", "1600x960"):
        focus = dict(t=0.1, focus_key="library-search-input")
        empty = capture(f"focus-{size}", [focus], size=size)
        query = capture(f"query-{size}", [focus, dict(t=0.3, type="type", text="Raw")], size=size)
        assert query["library-search-input"]["text"] == "Raw"
        for nodes in (empty, query):
            field = nodes["library-search-input"]
            _, top, _, height = nodes["library-search-well"]["rect"]
            assert abs(field["baseline"] - (top + height/2 + 3)) <= 1
    assert view["sampler-panel"]["rect"][3] == 200
    iso = capture("iso", [tap("dj-library-toggle")])
    assert "isolator-bay" in iso and "library-table" not in iso
    assert iso["sampler-panel"]["rect"] == view["sampler-panel"]["rect"]
    fx = capture("fx-off", [tap("console-toggle")])
    assert "echo-preset-prev" not in fx and "library-table" in fx and "sampler-panel" in fx
    assert "library-sidebar-header" in view
    assert "library-sidebar-new-crate" in view and "library-sidebar-add-folder" in view
    assert "library-sidebar-actions" not in view
    new_crate = capture("new-crate", [tap("library-sidebar-new-crate")])
    assert "library-new-crate-input" in new_crate
    assert "mix-style-readout" in view
    compact_view = json.loads((OUT / "dj-1360x720.json").read_text(encoding="utf8"))
    compact_keys = {e["path"].split("/")[-1]: e for e in compact_view["elements"]}
    assert "mix-style-readout" not in compact_keys
    assert compact_keys["console-toggle"]["rect"][2] == 26
    # BLEND -> CUT -> LINEAR -> BLEND
    curve1 = capture("curve-cut", [tap("header-crossfader-curve")])
    assert curve1["header-crossfader-curve"]["label"] == "CUT"
    curve2 = capture("curve-lin", [tap("header-crossfader-curve", 0.1), tap("header-crossfader-curve", 0.35)])
    assert curve2["header-crossfader-curve"]["label"] == "LINEAR"
    curve3 = capture("curve-blend", [tap("header-crossfader-curve", 0.1), tap("header-crossfader-curve", 0.35), tap("header-crossfader-curve", 0.6)])
    assert curve3["header-crossfader-curve"]["label"] == "BLEND"
    # MIX left-click toggles mix_armed without opening popover; right-click cycles style; chevron opens popover without curve controls
    mix_on = capture("mix-on", [tap("mix-toggle")])
    assert mix_on["status"]["text"] == "Mix armed (BASS)." and "autodj-popover" not in mix_on
    assert mix_on["mix-toggle"]["fill"] != view["mix-toggle"]["fill"]
    mix_off = capture("mix-off", [tap("mix-toggle", 0.1), tap("mix-toggle", 0.35)])
    assert mix_off["status"]["text"] == "Mix disarmed."
    assert mix_off["mix-toggle"]["fill"] != mix_on["mix-toggle"]["fill"]
    mix_rc = capture("mix-right-click", [dict(t=0.1, type="tap", key="mix-toggle", button="secondary")])
    assert mix_rc["mix-style-readout"]["text"] == "ECHO" and "autodj-popover" not in mix_rc
    popover = capture("mix-popover", [tap("autodj-trigger")])
    assert "autodj-popover" in popover and "curve-0" not in popover
    menu = capture("menu", [tap("dropdown-trigger-3")])
    assert [menu[f"dropdown-row-3-{i}"]["label"] for i in range(6)] == [
        "New", "Save", "Load", "Import", "Export", "Reset"]
    reset = capture("reset", [tap("dropdown-trigger-3"), tap("dropdown-row-3-5", 0.35)])
    assert reset["status"]["text"] == "Preset reset to Default." and "Default" in reset["dropdown-trigger-3"]["label"]
    dialog = capture("stop", [tap("global-stop")])
    assert "stop-dialog" in dialog
    assert dialog["stop-confirm"]["fill"] == dialog["stop-cancel"]["fill"]
    bar = view["scroll-bar"]["rect"]
    x, y, w, h = bar
    drag = capture("drag", [dict(t=0.1, type="drag", x=x+w/2, y=y+7, dy=h, dur=0.25)])
    def offset(nodes):
        # Virtualization removes leading rows from the rendered container.
        first = min(int(k.split("-")[-1]) for k in nodes if k.startswith("lib-local-"))
        _, top, _, height = nodes[f"lib-local-{first}"]["rect"]
        return nodes["library-table-scroll"]["rect"][1] - top + first*height
    end = view["library-table-rows"]["rect"][3] - view["library-table-scroll"]["rect"][3]
    assert abs(offset(drag)-end) < 1, (offset(drag), end)
    page = capture("page", [dict(t=0.1, type="tap", x=x+w/2, y=y+h-6)])
    wheel = capture("wheel", [dict(t=0.1, type="wheel", x=x-50, y=y+20, dy=-65)])
    assert 0 < offset(page) <= end and 0 < offset(wheel) <= end
    preset_actions()
    print("Phase 3c UI checks passed")


if __name__ == "__main__":
    verify()
