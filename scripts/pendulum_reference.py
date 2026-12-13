"""Synthetic reference for fixtures/dae-pendulum-unsupported.xmcd.

Unit length, unit gravity, (x,y)=(1,0), released from rest. Differentiating
x*x+y*y=1 twice gives z=v*v-y. Energy conservation gives v*v=-2*y,
so x''=3*x*y and y''=3*y*y-1. Compare independent Taylor truncations.
"""
from decimal import Decimal as D, localcontext


def solution(t, degree):
    x, y = [D(1), D(0)], [D(0), D(0)]
    for n in range(degree - 1):
        xy = sum(x[j] * y[n - j] for j in range(n + 1))
        yy = sum(y[j] * y[n - j] for j in range(n + 1))
        factor = (n + 1) * (n + 2)
        x.append(3 * xy / factor)
        y.append((3 * yy - int(n == 0)) / factor)

    def evaluate(coefficients):
        value = speed = D(0)
        for coeff in reversed(coefficients):
            speed = speed * t + value
            value = value * t + coeff
        return value, speed

    a, u = evaluate(x)
    b, v = evaluate(y)
    assert abs(a*a+b*b-1) < D("1e-22")
    assert abs(a*u+b*v) < D("1e-22")
    assert abs(u*u+v*v+2*b) < D("1e-22")
    return a, b, u*u+v*v-b


def compare_angle(cli, reference):
    """Cross-check the Cartesian series using the existing scalar RK4 solver."""
    import math
    from pathlib import Path
    import re
    import subprocess
    from tempfile import TemporaryDirectory

    def call(name, arg):
        return f"<m:apply><m:id>{name}</m:id>{arg}</m:apply>"

    def real(n):
        return f"<m:real>{n}</m:real>"

    def equal(a, b):
        return f"<m:apply><m:equal/>{a}{b}</m:apply>"

    t = "<m:id>t</m:id>"
    rhs = "<m:apply><m:neg/>" + call("sin", call("x", t)) + "</m:apply>"
    with TemporaryDirectory() as directory:
        path = Path(directory) / "angle.xmcd"
        for steps in (10, 20, 40, 80, 160, 320):
            rows = ["<m:id>Given</m:id>", equal(call("x''", t), rhs),
                    equal(call("x", real(0)), real(math.pi / 2)),
                    equal(call("x'", real(0)), real(0)),
                    '<m:define><m:id>f</m:id><m:apply><m:Odesolve method="fixed"/>'
                    + t + real(1) + real(steps) + "</m:apply></m:define>"]
            rows.extend("<m:eval>" + call("f", real(i/10)) + "</m:eval>" for i in range(11))
            regions = "".join(f'<region region-id="{i}" top="{45*i}" left="30">'
                              f'<math>{row}</math></region>' for i, row in enumerate(rows, 1))
            path.write_text('<worksheet xmlns="http://schemas.mathsoft.com/worksheet30" '
                            'xmlns:m="http://schemas.mathsoft.com/math30"><regions>'
                            + regions + '</regions></worksheet>', encoding="utf-8")
            run = subprocess.run([cli, path, "--once"], check=True, timeout=30,
                                 encoding="utf-8", capture_output=True)
            values = dict(re.findall(r"\[(\d+)\].*? = (\S+)", run.stdout))
            worst = 0.
            for i, exact in enumerate(reference):
                theta = float(values[str(i+6)])
                actual = math.sin(theta), -math.cos(theta), 3*math.cos(theta)
                worst = max(worst, *(abs(float(a)-b) for a, b in zip(exact, actual)))
            print(f"RK4: {steps} steps, max error {worst:.3g}")
            assert worst < 0.005 / steps**4 + 2e-11


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli")
    args = parser.parse_args()
    reference = []
    with localcontext() as ctx:
        ctx.prec = 60
        for i in range(11):
            time = D(i)/10
            low = solution(time, 128)
            high = solution(time, 192)
            assert max(abs(a-b) for a, b in zip(low, high)) < D("1e-22")
            reference.append(high)
            print(f"{time:.1f}", *(f"{value:.15f}" for value in high))
    if args.cli:
        compare_angle(args.cli, reference)
