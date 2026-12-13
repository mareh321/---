"""Compare native second-order boundary blocks with an exact quadratic."""
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from copy import deepcopy
from math import sqrt
from pathlib import Path


def main(cli):
    source = Path(__file__).resolve().parents[1] / "fixtures/bvp-endpoints.xmcd"
    tree = ET.parse(source)
    regions = tree.find("{*}regions")
    expected = {}
    for j in range(17):
        sample = deepcopy(regions[8])
        sample.set("region-id", str(13 + j))
        sample.set("top", str((13 + j) * 45))
        sample.find(".//{*}real").text = str(j / 16)
        regions.append(sample)
    count = 0
    worst = 0
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "samples.xmcd"
        for method in ["fixed", "adaptive", "radau", "adams/bdf (auto)"]:
            regions[6].find(".//{*}Odesolve").set("method", method)
            for n in (3, 10, 1000):
                regions[6].findall(".//{*}real")[-1].text = str(n)
                for b in (1, 2, 3):
                    regions[0].find(".//{*}real").text = str(b)
                    tree.write(path, encoding="utf-8")
                    result = subprocess.run([cli, path, "--once"], capture_output=True,
                                            encoding="utf-8", timeout=30, check=True)
                    values = dict(re.findall(r"\[(\d+)\].*? = (\S+)", result.stdout))
                    expected[11] = (1 + b - sqrt((1 + b)**2 - 1.75)) / 2
                    for j in range(17):
                        t = j / 16
                        expected[13 + j] = t * (1 + b - t)
                    for key, target in expected.items():
                        assert str(key) in values, result.stdout
                        error = abs(float(values[str(key)]) - target)
                        assert error < 1e-7, (method, n, b, key, error)
                        worst = max(worst, error)
                        count += 1
    print(f"BVP: {count} comparisons, max absolute error {worst:.3g}")


if __name__ == "__main__":
    main(sys.argv[1])
