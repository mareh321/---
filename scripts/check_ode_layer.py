"""Optional CLI sweep for the nonlinear initial layer in NUM-06."""
import argparse
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
import xml.etree.ElementTree as ET


def worksheet(steps):
    source = Path(__file__).resolve().parents[1] / "fixtures" / "ode-nonlinear.xmcd"
    xml = ET.parse(source)
    regions = xml.find("{*}regions")
    coefficient = regions[0].find(".//{*}real")
    tolerance = regions[1].find(".//{*}real")
    regions[5].findall(".//{*}real")[-1].text = str(steps)
    del regions[6:]
    if steps <= 100:
        nodes = range(steps + 1)
    else:
        nodes = (1, 2, 3, 5, 10, 25, 40, 50, 100, 150, steps // 3,
                 steps // 2, 750, 999, steps)
    times = {10 + node: node / steps for node in nodes}
    for region_id, t in times.items():
        region = ET.fromstring(f"""
            <region xmlns="http://schemas.mathsoft.com/worksheet30"
                    xmlns:m="http://schemas.mathsoft.com/math30"
                    region-id="{region_id}" top="{region_id * 45}">
              <math><m:eval><m:apply><m:id>f</m:id><m:real>{t:.17f}</m:real>
              </m:apply></m:eval></math>
            </region>""")
        regions.append(region)
    return xml, coefficient, tolerance, times


def sweep(cli, path):
    cases = samples = 0
    worst = 0
    for steps in (1, 3, 7, 10, 31, 100, 1000):
        xml, coefficient, tolerance, times = worksheet(steps)
        for k in (0.1, 1, 7, 30, 200, 1000, 10000, 100000):
            coefficient.text = str(k)
            for tol in (1e-4, 1e-5, 1e-6, 1e-7, 1e-8):
                tolerance.text = f"{tol:.12f}"
                xml.write(path, encoding="utf-8")
                run = subprocess.run([cli, path, "--once"], capture_output=True,
                                     encoding="utf-8", timeout=30)
                results = {int(i): float(y) for i, y in re.findall(
                    r"\[(\d\d+)\].*? = (\S+)", run.stdout)}
                if run.returncode or results.keys() != times.keys():
                    raise RuntimeError((steps, k, tol, run.stdout, run.stderr))
                max_error = 0
                for index, t in times.items():
                    expected = k * t / (1 + k * t)
                    error = abs(results[index] - expected)
                    if not error <= tol:
                        raise AssertionError((steps, k, tol, t, results[index], expected))
                    max_error = max(max_error, error)
                if steps == 10 and k == 1000:
                    print(f"k={k}, N={steps}, TOL={tol:g}, max error={max_error:.6g}")
                worst = max(worst, max_error / tol)
                cases += 1
                samples += len(times)
    print(f"{cases} solves, {samples} samples, worst error/TOL={worst:.6g}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory() as folder:
        sweep(args.cli.resolve(strict=True), Path(folder) / "layer.xmcd")
