"""Generate standalone Mathcad 15 test copies. Never modify source worksheets."""
import argparse
from copy import deepcopy
from pathlib import Path
import re
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1] / "fixtures"
ML = "{http://schemas.mathsoft.com/math30}"
WS = "{http://schemas.mathsoft.com/worksheet30}"
ET.register_namespace("ml", ML[1:-1])
ET.register_namespace("", WS[1:-1])


def variants(name, regions):
    yield "", regions
    changes = {
        "pivots": [{"a": -1}, {"a": -1, "b": -1}],
        "rank": [{"b": 5}],
        "vectors": [{"a": 0}, {"a": -4}],
        "inputs": [{"a": 0}, {"a": 3}],
        "mixed": [{"a": 4, "x": 9}],
        "equations": [{"a": 0}, {"a": -1}],
        "parameters": [{"a": 0}],
        "large-systems": [{"a": 0}],
        "system-chains": [{"p": 4}],
        "chains": [{"x": 9}],
    }
    for i, patch in enumerate(changes.get(name, []), 1):
        changed = deepcopy(regions)
        for node in changed.iter(ML + "define"):
            if node[0].text in patch and node[1].tag == ML + "real":
                node[1].text = str(patch[node[0].text])
        yield f"-v{i}", changed
    if name in {"vectors", "mixed", "inputs", "parameters", "chains"}:
        free = deepcopy(regions)
        for region in list(free):
            definition = region.find("./{*}math/{*}define")
            if definition is not None and definition[0].text == "x":
                free.remove(region)
        yield "-free", free
        if name in {"vectors", "parameters"}:
            for a in ([0, -4] if name == "vectors" else [0]):
                changed = deepcopy(free)
                for node in changed.iter(ML + "define"):
                    if node[0].text == "a":
                        node[1].text = str(a)
                yield f"-free-a{a}", changed
    if name == "nested":
        both = deepcopy(regions)
        for op in both.iter(ML + "limit"):
            op.attrib.pop("direction", None)
        yield "-both", both
    if name == "rational":
        pole = deepcopy(regions)
        pole[8].find(".//{*}bounds")[0].text = "-2"
        yield "-pole", pole


def prepare(directory):
    template = (ROOT / "mathcad15-symbolic.xmcd").read_text(encoding="utf-8")
    header = re.sub(r"<\?validation.*?\?>", "", template.split("<regions>")[0])
    directory.mkdir(parents=True, exist_ok=False)
    (directory / "out").mkdir()
    for path in sorted(ROOT.glob("symbolic-*.xmcd")):
        name = path.stem.removeprefix("symbolic-")
        regions = ET.parse(path).find(WS + "regions")
        for region in regions:
            top = int(region.get("region-id")) * 90
            region.attrib.update(top=str(top), left="20", width="380", height="70")
            region.set("align-x", "20")
            region.set("align-y", str(top + 30))
        for arrow in regions.iter(ML + "symEval"):
            for cache in arrow.findall(ML + "symResult"):
                arrow.remove(cache)
        for suffix, data in variants(name, regions):
            xml = header + ET.tostring(data, encoding="unicode") + "</worksheet>"
            (directory / f"{name}{suffix}.xmcd").write_text(xml, encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="new directory outside the repository")
    prepare(parser.parse_args().directory)
