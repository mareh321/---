"""SYM-01: compare native command chains with Python's exact Fraction."""
import argparse
from copy import deepcopy
from fractions import Fraction
from itertools import product
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
import xml.etree.ElementTree as ET


def main(cli):
    source = Path(__file__).resolve().parents[1] / "fixtures" / "symbolic-exact.xmcd"
    xml = ET.parse(source)
    regions = xml.find("{*}regions")
    substitution = regions[5].find(".//{*}symEval")[-1]
    # Build (x + a/b)^n -> expand -> substitute x = k -> simplify.
    simplify = regions[0].find(".//{*}command")
    template = deepcopy(regions[1])
    del regions[:]
    expected = {}
    for a, b, n, k in product((-2, 1, 3), (2, 3, 7), (0, 1, 2, 3, 5, 8), (-2, 0, 1, 4)):
        i = len(expected) + 1
        region = deepcopy(template)
        region.set("region-id", str(i))
        region.set("top", str(i * 45))
        expr = region.find(".//{*}symEval")
        numerator, denominator, power = expr.findall(".//{*}real")
        numerator.text, denominator.text, power.text = str(a), str(b), str(n)
        command = deepcopy(substitution)
        command.find(".//{*}real").text = str(k)
        expr.extend([command, deepcopy(simplify)])
        regions.append(region)
        expected[i] = (Fraction(a, b) + k)**n
    with TemporaryDirectory() as temp:
        path = Path(temp) / "chains.xmcd"
        xml.write(path, encoding="utf-8")
        run = subprocess.run([cli, path, "--once"], capture_output=True,
                             timeout=30, encoding="utf-8")
        if run.returncode:
            raise RuntimeError(run.stderr or "\n".join(
                line for line in run.stdout.splitlines() if line.startswith("!"))[:500])
        results = dict(re.findall(r"\[(\d+)\].*? = ([^\r\n]+)", run.stdout))
        for i, target in expected.items():
            value = results[str(i)].replace("−", "-")
            if value != str(target):
                raise ValueError(f"region {i}: expected {target}, got {value}")
    print(f"SYM-01: {len(expected)} exact comparisons passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    main(parser.parse_args().cli.resolve())
