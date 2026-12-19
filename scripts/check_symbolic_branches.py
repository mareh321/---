"""Replay Mathcad 15 branch and assignment probes without their saved answers."""
import argparse
import math
import ast
from check_symbolic_identities import native, local, multiply
from pathlib import Path
import tempfile
import xml.etree.ElementTree as ET

from check_symbolic_mathcad15 import calculate, ROOT, ML

FIXTURES = ROOT / "fixtures" / "mathcad15-sym-092"


def check(cli, directory):
    count = 0
    results = {}
    for path in sorted(FIXTURES.glob("*.xmcd")):
        xml = ET.parse(path)
        before = calculate(cli, path)
        for node in xml.iter():
            for child in list(node):
                if child.tag in {ML + "symResult", ML + "result"}:
                    node.remove(child)
        temp = directory / path.name
        xml.write(temp, encoding="utf-8")
        rows = calculate(cli, temp)
        assert before == rows and len(rows) == len(xml.find("{*}regions")), path
        results[path.stem] = rows
        count += len(rows)

    def verify(sheet, i, expected):
        row = results[sheet][i]
        if expected is None:
            assert row.startswith("!") and "ноль" in row, (sheet, i, row)
        else:
            assert not row.startswith("!") and row.partition(" = ")[2] == expected, (sheet, i, row)

    for i, answer in enumerate(["x = sqrt(2)", "x = sqrt(2)", "x ∈ {4·i; −4·i}",
                                "x ∈ {i; −i}", "x = -3", "x = -3", "x = 2", "x = 2",
                                "0", None, "0"], 1):
        verify("manual92", i, answer)
    for i, fraction in [(16, 4/3), (17, 1/3)]:
        assert math.isclose(float(results["manual92"][i].partition(" = ")[2]), fraction, rel_tol=1e-10)
    for i, expected in enumerate(["11 + 2·i", "i", "-1 + i", "−i"], 1):
        verify("complex", i, expected)
    for i, expected in enumerate([2, 2, 2, -2, -2, -2, 0, 0, 0], 1):
        verify("empty", i, f"x = {expected}")
    for i in range(1, 5):
        verify("scalar", i, "0")
    for i in [5, 6]:
        assert "вектор" in results["scalar"][i]
    for i, value in [(3, "3"), (5, "2"), (7, "-2"), (11, "0"), (14, "2×1 [0; 0]"),
                     (15, "0"), (16, "2"), (21, "-4"), (22, "2×1 [2i; -2i]"), (23, "4")]:
        verify("specialize", i, value)
    for i in [12, 13]:
        assert results["specialize"][i].startswith("!")
    for i, value in [(3, "1"), (4, "1"), (5, "2"), (10, "-5"), (11, "1"), (12, "-4")]:
        verify("unpack", i, value)
    for i, expected in enumerate(["x ∈ {3; 2; 1}", "x = -1", "x = -1", "x = -2",
                                  "x = b  [a ≠ 0]", "x ∈ {sqrt(a); −sqrt(a)}  [a ≥ 0]"], 1):
        verify("scope", i, expected)
    for i, expected in enumerate(["x ∈ {sqrt(2); −sqrt(2)}", "x ∈ {i; −i}", "x = a"], 1):
        verify("repeated", i, expected)
    series = ET.parse(FIXTURES / "series.xmcd").find("{*}regions")
    assert len(series) == 18
    for i, region in enumerate(series, 1):
        answer = region.find("./{*}math/{*}symEval/{*}symResult")
        u, v = native(answer[0])
        text = results["series"][i].partition(" = ")[2].split(" + O(")[0]
        expr = text.replace("−", "-").replace("·", "*").replace("^", "**")
        x, y = local(ast.parse(expr, mode="eval").body)
        assert multiply(x, v) == multiply(u, y), (i, text)
    for i, answer in enumerate(["-2", "0", "3", "1", None, "1", "2", "0", "3"], 1):
        verify("boundary", i, answer)
    verify("roots", 13, "x ∈ {2; -2}")
    verify("row", 3, "1")
    verify("row", 4, "1")
    verify("row", 5, "2")
    print(f"{len(results)} native worksheets, {count} regions stable without cached answers.")
    print("Manual edit, solve/assume scope, original poles and row unpacking passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        check(args.cli.resolve(), Path(tmp))
