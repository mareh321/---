"""Recheck Mathcad 15 symbolic references with the CLI, including stale cached answers."""
import argparse
from fractions import Fraction
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
import xml.etree.ElementTree as ET
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
REFERENCE = ROOT / "fixtures" / "mathcad15-sym-091.zip"
ML = "{http://schemas.mathsoft.com/math30}"


def calculate(cli, path):
    run = subprocess.run([cli, path, "--once"], capture_output=True, timeout=60, encoding="utf-8")
    rows = {}
    for line in run.stdout.splitlines():
        match = re.match(r"^([! *])\s*#\d+\s+\[(\d+)\] (.*)", line)
        if match:
            rows[int(match[2])] = ("!" if match[1] == "!" else "") + match[3]
    if not rows or (run.returncode and not any(v.startswith("!") for v in rows.values())):
        raise RuntimeError((path, run.stderr, run.stdout[:300]))
    return rows


def number(node):
    """Only numeric XML literals and simple exact operations, never evaluate code."""
    if node.tag == ML + "real":
        return Fraction(node.text)
    if node.tag == ML + "apply":
        if len(node) == 2 and node[0].tag == ML + "neg":
            return -number(node[1])
        if len(node) == 3 and node[0].tag == ML + "div":
            return number(node[1]) / number(node[2])
    raise ValueError("not a literal")


def check(cli, directory):
    results = {}
    total = 0
    literal_checks = 0
    rounded = []
    with ZipFile(REFERENCE) as archive:
        for name in archive.namelist():
            if not re.fullmatch(r"[a-z0-9-]+\.xmcd", name):
                raise ValueError(name)
            path = directory / name
            data = archive.read(name)
            path.write_bytes(data)
            xml = ET.fromstring(data)
            ids = {int(r.get("region-id")) for r in xml.find("{*}regions")}
            rows = calculate(cli, path)
            assert ids == rows.keys(), (name, ids ^ rows.keys())
            for region in xml.find("{*}regions"):
                region_id = int(region.get("region-id"))
                answer = region.find("./{*}math/{*}symEval/{*}symResult")
                if answer is None or len(answer) != 1 or region[0].get("error"):
                    continue
                try:
                    native = number(answer[0])
                    local = Fraction(rows[region_id].partition(" = ")[2].split("  [")[0])
                except (ValueError, ZeroDivisionError):
                    continue
                if native != local:
                    rounded.append((name, region_id, str(native), str(local)))
                else:
                    literal_checks += 1
            for node in xml.iter():
                for child in list(node):
                    if child.tag in {ML + "symResult", ML + "result"}:
                        node.remove(child)
            ET.register_namespace("ml", ML[1:-1])
            ET.register_namespace("", "http://schemas.mathsoft.com/worksheet30")
            ET.ElementTree(xml).write(path, encoding="utf-8")
            assert rows == calculate(cli, path), name
            total += len(rows)
            results[path.stem] = rows
    print(f"{len(results)} sheets, {total} regions unchanged after removing cached answers.")

    print(f"{literal_checks} exact numeric comparisons with Mathcad; differences: {rounded}")
    assert literal_checks >= 69 and not rounded, rounded
    assert len(results) == 46 and total == 748

    def value(name, region, expected):
        row = results[name][region]
        assert not row.startswith("!") and row.partition(" = ")[2] == expected, (name, region, row)

    def error(name, region):
        assert results[name][region].startswith("!"), (name, region, results[name][region])

    for i, answer in enumerate(["−∞", "∞", "∞", "6·x", "1", "4·x", "2", "-1", "1"], 1):
        value("nested", i, answer)
    for i in [1, 2, 8, 9]:
        error("nested-both", i)
    for i, answer in enumerate(["2", "1", "1/2"], 5):
        value("calculus", i, answer)
    for i, answer in enumerate(["3/2", "0", "−∞"], 1):
        value("limits", i, answer)
    value("exact", 9, "1  [x − 1 ≠ 0]")
    value("forms", 3, "11 + 2·i")
    value("forms", 4, "i")
    value("rational", 6, "x = 1/3, y = 1/3")
    value("rational", 7, "x = 1, y = 2, z = 3")
    value("rank", 18, "x = −y + 2, y ∈ ℂ")
    value("rank-v1", 18, "∅")
    value("pivots", 17, "x = 4/3, y = 1/3")
    value("pivots-v1", 17, "∅")
    value("pivots-v2", 17, "x = y + 1, y ∈ ℂ")
    value("system-chains", 8, "x = b, y = c  [a ≠ 0]")
    value("system-chains", 10, "y = b, x = b + c")
    value("laplace", 5, "2 / (s − 2)^3  [Re(s) > 2]")
    value("branches", 8, "1  [x > 0]")
    value("parameters-free", 20, "3×1 [5; 3; 2]")
    value("mixed", 3, "51")
    value("mixed", 4, "34")
    value("mixed-v1", 3, "27")
    value("inputs-v1", 4, "0")
    value("inputs-v2", 4, "9")
    error("inputs-v1", 7)
    error("rational-pole", 9)
    value("large-systems", 12, "1")
    value("large-systems", 14, "48")
    value("parameters", 20, "634")
    for name in ["pivots-v1", "pivots-v2"]:
        for i in range(18, 22):
            error(name, i)
        value(name, 22, "42")
    value("vectors-free", 4, "3")
    value("vectors-free", 6, "2")
    value("vectors-free", 10, "-2")
    value("vectors-free-a-4", 10, "4")
    value("vectors-free-a0", 10, "0")
    value("vectors-free-a0", 18, "2")
    error("vectors-free-a0", 5)
    error("vectors", 8)
    print("Limits, parameter changes, singular systems and vector checks passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory() as tmp:
        check(args.cli.resolve(), Path(tmp))
