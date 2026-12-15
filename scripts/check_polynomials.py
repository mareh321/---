"""Compare factor -> expand -> coeffs with independently generated polynomials."""
import argparse
from fractions import Fraction
from itertools import product
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory


def op(name, a, b):
    return f"<m:apply><m:{name}/>{a}{b}</m:apply>"


def num(n):
    return f"<m:real>{n}</m:real>"


def main(cli):
    x = "<m:id>x</m:id>"
    commands = ("<m:command><m:id>factor</m:id></m:command>"
                "<m:command><m:id>expand</m:id></m:command>"
                "<m:command><m:sequence><m:id>coeffs</m:id>"
                + x + "</m:sequence></m:command>")
    regions = []
    expected = {}
    for roots in product((-3, -1, 0, 1, 2), repeat=3):
        coefficients = [Fraction(-2, 7)]
        for p, q in zip(roots, (1, 2, 3)):
            # Multiply by q*x - p. Send only the expanded polynomial to the CLI.
            out = [Fraction(0)] * (len(coefficients) + 1)
            for i, c in enumerate(coefficients):
                out[i] -= p*c
                out[i+1] += q*c
            coefficients = out
        expr = num(0)
        for i, c in enumerate(coefficients):
            term = op("div", num(c.numerator), num(c.denominator))
            expr = op("plus", expr, op("mult", term, op("pow", x, num(i))))
        k = len(regions) + 1
        regions.append(f'<region region-id="{k}" top="{45*k}" left="20"><math>'
                       f'<m:symEval>{expr}{commands}</m:symEval></math></region>')
        expected[str(k)] = "[" + "; ".join(map(str, coefficients)) + "]"
    with TemporaryDirectory() as temp:
        path = Path(temp) / "polynomials.xmcd"
        path.write_text('<worksheet xmlns="http://schemas.mathsoft.com/worksheet30" '
                        'xmlns:m="http://schemas.mathsoft.com/math30"><regions>'
                        + "".join(regions) + "</regions></worksheet>", encoding="utf-8")
        run = subprocess.run([cli, path, "--once"], capture_output=True, timeout=30, encoding="utf-8")
        if run.returncode:
            raise RuntimeError(run.stderr or "\n".join(
                line for line in run.stdout.splitlines() if line.startswith("!"))[:500])
        results = dict(re.findall(r"\[(\d+)\].*? = ([^\r\n]+)", run.stdout))
        for key, target in expected.items():
            if results.get(key) != target:
                raise ValueError((key, target, results.get(key)))
    print(f"SYM-01: {len(expected)} polynomial round trips passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    main(parser.parse_args().cli.resolve())
