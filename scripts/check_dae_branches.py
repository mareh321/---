"""Optional NUM-06 sweep of regular quadratic and cubic algebraic branches."""
import argparse
from copy import deepcopy
from itertools import product
from math import sqrt
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
import xml.etree.ElementTree as ET


def problem(template, degree, branch, k, end, steps):
    """x'=1, u=z-k*x², u²=1 or u³-u=0, z(0)=branch."""
    tree = deepcopy(template)
    regions = tree.find("{*}regions")
    regions[0].find(".//{*}real").text = str(branch)
    equation = regions[3].find(".//{*}apply")
    power = equation[1]
    power.find(".//{*}real").text = str(k)
    if degree == 3:
        power[2].text = "3"
        diff = ET.Element(power.tag)
        ET.SubElement(diff, "{http://schemas.mathsoft.com/math30}minus")
        diff.extend([power, deepcopy(power[1])])
        equation[1] = diff
        equation[2].text = "0"
    stop, count = regions[6].findall(".//{*}real")
    stop.text, count.text = str(end), str(steps)
    level, direction = regions[9].findall(".//{*}real")
    level.text = str(branch + k / 2)
    direction.text = "1" if k > 0 else "-1"
    sample = regions[7]
    del regions[7:9]
    expected = {10: end / sqrt(2), 11: 42}
    for i in range(17):
        t = end * i / 16
        probe = deepcopy(sample)
        probe.set("region-id", str(i + 12))
        probe.set("top", str((i + 12) * 45))
        probe.find(".//{*}real").text = str(t)
        regions.append(probe)
        expected[i + 12] = branch + k * t * t
    return tree, expected


def sweep(cli, path):
    template = ET.parse(Path(__file__).resolve().parents[1] / "fixtures/dae-branches.xmcd")
    cases = samples = 0
    worst = 0
    roots = [(2, -1), (2, 1), (3, -1), (3, 0), (3, 1)]
    for (degree, branch), k, end, n in product(
            roots, (-20, -8, -6, -4, 4, 6, 8, 20), (-1, 1), (1, 3, 16)):
        case = (degree, branch, k, end, n)
        tree, expected = problem(template, *case)
        tree.write(path, encoding="utf-8")
        run = subprocess.run([cli, path, "--once"], capture_output=True,
                             encoding="utf-8", timeout=30)
        values = {int(i): float(y) for i, y in re.findall(
            r"\[(\d\d+)\].*? = (\S+)", run.stdout)}
        if run.returncode or expected.keys() != values.keys():
            raise RuntimeError((case, run.stdout, run.stderr))
        for region, target in expected.items():
            error = abs(target - values[region])
            if not error <= 1e-6:
                raise AssertionError((case, region, values[region], target))
            worst = max(worst, error)
        cases += 1
        samples += len(values)
    print(f"{cases} solves, {samples} comparisons, max absolute error={worst:.6g}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory() as folder:
        sweep(args.cli.resolve(strict=True), Path(folder) / "branches.xmcd")
