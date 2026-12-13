"""NUM-06. Independent exact paths for x'=z-x and x''=z in native XMCD."""
import argparse
from copy import deepcopy
from math import cos, exp, log, sin
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
import xml.etree.ElementTree as ET


MATH = "{http://schemas.mathsoft.com/math30}"


def expression(tree):
    if isinstance(tree, tuple):
        op, *args = tree
        node = ET.Element(MATH + "apply")
        if op in ("sin", "cos", "exp", "ln"):
            node.append(expression(op))
        else:
            ET.SubElement(node, MATH + op)
        node.extend(expression(arg) for arg in args)
    else:
        node = ET.Element(MATH + ("id" if isinstance(tree, str) else "real"))
        node.text = str(tree)
    return node


# Each oracle returns h, h' and h''. No numerical differentiation.
PATHS = {
    "quadratic": (("pow", "t", 2), lambda t: (t*t, 2*t, 2)),
    "sine": (("sin", ("mult", 2, "t")),
             lambda t: (sin(2*t), 2*cos(2*t), -4*sin(2*t))),
    "cosine": (("cos", ("pow", "t", 2)),
               lambda t: (cos(t*t), -2*t*sin(t*t), -2*sin(t*t)-4*t*t*cos(t*t))),
    "quotient": (("div", "t", ("plus", 1, "t")),
                 lambda t: (t/(1+t), (1+t)**-2, -2*(1+t)**-3)),
    "log": (("ln", ("plus", 1, "t")),
            lambda t: (log(1+t), 1/(1+t), -(1+t)**-2)),
    "product": (("mult", "t", ("exp", ("neg", "t"))),
                lambda t: (t*exp(-t), (1-t)*exp(-t), (t-2)*exp(-t))),
    "difference": (("minus", ("pow", "t", 3), "t"),
                   lambda t: (t**3-t, 3*t*t-1, 6*t)),
}


def build(template, index, path_name, end, steps):
    tree = deepcopy(template)
    regions = tree.find("{*}regions")
    path, exact = PATHS[path_name]
    constraint = regions[3].find(".//{*}apply")
    constraint[2 if index == 2 else 1] = expression(path)
    for i, initial in enumerate(exact(0)[:index-1], 4):
        regions[i].find(".//{*}apply")[2] = expression(initial)
    solver = index + 3
    stop, grid = regions[solver].findall(".//{*}real")
    stop.text, grid.text = str(end), str(steps)
    sample = regions[solver+1]
    del regions[solver+1:]
    expected = {}
    for j in range(17):
        t = end*j/16
        h, dh, ddh = exact(t)
        for name, value in (("f", h), ("g", dh+h if index == 2 else ddh)):
            probe = deepcopy(sample)
            number = 20 + len(expected)
            probe.set("region-id", str(number))
            probe.set("top", str(number*45))
            probe.find(".//{*}id").text = name
            probe.find(".//{*}real").text = str(t)
            regions.append(probe)
            expected[number] = value
    return tree, expected


def main(cli):
    cases = checks = 0
    worst = 0.
    with TemporaryDirectory() as directory:
        path = Path(directory) / "probe.xmcd"
        for index in (2, 3):
            source = Path(__file__).resolve().parents[1] / "fixtures" / f"dae-index{index}.xmcd"
            template = ET.parse(source)
            for name in PATHS:
                for end in (-.75, .75):
                    for steps in (1, 7, 1000):
                        tree, expected = build(template, index, name, end, steps)
                        tree.write(path, encoding="utf-8")
                        run = subprocess.run([cli, path, "--once"], timeout=30,
                                             encoding="utf-8", capture_output=True)
                        assert run.returncode == 0, (index, name, end, steps, run.stderr, run.stdout[:700])
                        values = dict(re.findall(r"\[(\d+)\].*? = (\S+)", run.stdout))
                        for region, target in expected.items():
                            assert str(region) in values, (index, name, end, steps, run.stdout[:750])
                            error = abs(float(values[str(region)])-target)
                            assert error < 1e-8, (index, name, end, steps, region, error)
                            worst = max(worst, error)
                            checks += 1
                        cases += 1
    print(f"Prescribed DAE: {cases} cases, {checks} comparisons, max absolute error {worst:.3g}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    main(parser.parse_args().cli.resolve())
