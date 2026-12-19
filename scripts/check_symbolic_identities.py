"""Compare rational identities in List and Mathcad 15 by exact cross multiplication.

This checks the value on the common domain. Domain exclusions, branches and
poles are checked separately in check_symbolic_mathcad15.py.
"""
import argparse
import ast
from fractions import Fraction
from pathlib import Path
from tempfile import TemporaryDirectory
import xml.etree.ElementTree as ET
from zipfile import ZipFile
from check_symbolic_mathcad15 import REFERENCE, calculate


def add(a, b):
    result = a.copy()
    for key, value in b.items():
        result[key] = result.get(key, 0) + value
        if not result[key]:
            del result[key]
    return result


def multiply(a, b):
    result = {}
    for u, x in a.items():
        for v, y in b.items():
            term = tuple(sorted(u + v))
            result[term] = result.get(term, 0) + x * y
    return {k: v for k, v in result.items() if v}


def literal(v):
    return ({(): Fraction(v)} if v else {}, {(): 1})


def symbol(name):
    if name in {"∞", "undefined", "π", "i", "e"}:
        raise ValueError(name)
    return {(name,): 1}, {(): 1}


def operation(op, a, b):
    x, y = a
    u, v = b
    if op in ("Add", "plus"):
        return add(multiply(x, v), multiply(y, u)), multiply(y, v)
    if op in ("Sub", "minus"):
        return operation("plus", a, ({k: -p for k, p in u.items()}, v))
    if op in ("Mult", "mult"):
        return multiply(x, u), multiply(y, v)
    if op in ("Div", "div") and u:
        return multiply(x, v), multiply(y, u)
    if op in ("Pow", "pow") and set(u) <= {()} and set(v) == {()}:
        exp = Fraction(u.get((), 0), v[()])
        if exp.denominator != 1 or abs(exp) > 16 or (not x and exp <= 0):
            raise ValueError("power")
        base = (y, x) if exp < 0 else a
        result = literal(1)
        for _ in range(abs(int(exp))):
            result = operation("mult", result, base)
        return result
    raise ValueError(op)


def native(n):
    kind = n.tag.split("}")[-1]
    if kind == "real":
        return literal(Fraction(n.text))
    if kind == "id":
        return symbol(n.text)
    if kind == "parens":
        return native(n[0])
    if kind == "apply":
        op = n[0].tag.split("}")[-1]
        if op == "neg":
            return operation("minus", literal(0), native(n[1]))
        if len(n) == 3:
            return operation(op, native(n[1]), native(n[2]))
    raise ValueError(kind)


def local(n):
    if isinstance(n, ast.Constant) and type(n.value) is int:
        return literal(n.value)
    if isinstance(n, ast.Name):
        return symbol(n.id)
    if isinstance(n, ast.UnaryOp) and isinstance(n.op, ast.USub):
        return operation("minus", literal(0), local(n.operand))
    if isinstance(n, ast.BinOp):
        return operation(type(n.op).__name__, local(n.left), local(n.right))
    raise ValueError(type(n).__name__)


def compare(cli, directory):
    checked = set()
    mismatches = []
    skipped = []
    with ZipFile(REFERENCE) as archive:
        for name in archive.namelist():
            if "/" in name or "\\" in name or not name.endswith(".xmcd"):
                raise ValueError(name)
            path = directory / name
            path.write_bytes(archive.read(name))
            rows = calculate(cli, path)
            for region in ET.parse(path).find("{*}regions"):
                i = int(region.get("region-id"))
                answer = region.find("./{*}math/{*}symEval/{*}symResult")
                if answer is None or len(answer) != 1 or region[0].get("error") or rows[i].startswith("!"):
                    continue
                text = rows[i].partition(" = ")[2].split("  [")[0].split(" + O(")[0]
                expected = [answer[0]]
                actual = [text]
                if text.startswith("[") and text.endswith("]") and answer[0].get("cols") == "1":
                    actual = text[1:-1].split("; ")
                    expected = list(answer[0])
                if len(actual) != len(expected):
                    mismatches.append((name, i, "shape"))
                    continue
                try:
                    for part, node in zip(actual, expected):
                        source = part.replace("−", "-").replace("·", "*").replace("^", "**")
                        x, y = local(ast.parse(source, mode="eval").body)
                        u, v = native(node)
                        if multiply(x, v) != multiply(u, y):
                            mismatches.append((name, i, part))
                            break
                    else:
                        checked.add((name, i))
                except (ValueError, SyntaxError):
                    skipped.append((name, i))
    print(f"{len(checked)} rational identities across {len({s for s, _ in checked})} files, "
          f"{len(skipped)} expressions outside this comparison, {len(mismatches)} mismatches.")
    assert not mismatches, mismatches
    assert len(checked) >= 207


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory() as tmp:
        compare(args.cli.resolve(), Path(tmp))
