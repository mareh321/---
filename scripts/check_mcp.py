"""Exercise the MCP server as a separate stdio process using scratch files."""

import argparse
import gzip
import json
from pathlib import Path
from queue import Queue
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread


def check_exchange(tool, directory):
    source = Path(__file__).resolve().parents[1] / "fixtures" / "exchange"
    folder = directory / "project"
    shutil.copytree(source, folder)
    main = folder / "main.xmcd"
    packed = folder / "main.xmcdz"
    plain = folder / "plain.xmcdz"
    plain.write_bytes(main.read_bytes())
    tool("open_sheet", path=str(plain))
    assert tool("get_region", region_id="3")["value"] == "12"
    packed.write_bytes(gzip.compress(main.read_bytes()))
    tool("open_sheet", path=str(packed))

    def verify(product, independent):
        def region(number):
            return tool("get_region", region_id=str(number))

        assert region(2)["editable"]
        assert region(3)["value"] == str(product)
        assert region(3)["top"] == 135
        assert "внешний компонент" in region(4)["error"]
        assert region(5)["error_origin"]["region_id"] == "4"
        assert region(6)["value"] == str(independent)

    verify(12, 5)
    tool("set_display_unit", region_id="3", unit="m", error="защищён")
    tool("delete_region", region_id="3", error="защищён")
    tool("move_region", region_id="3", left=50, top=350, error="защищён")
    tool("edit_formula", region_id="3", formula="x + 2 =", error="защищён")
    tool("edit_formula", region_id="2", formula="x := 6")
    tool("export_xmcd", path="detached.xmcd", error="относительными")
    assert not (directory / "detached.xmcd").exists()
    tool("export_xmcd", path="project/copy.xmcd")
    verify(18, 7)
    assert gzip.decompress(packed.read_bytes()) == (source / main.name).read_bytes()
    assert main.read_bytes() == (source / main.name).read_bytes()
    copy = (folder / "copy.xmcd").read_text(encoding="utf-8")
    assert 'is-protected="true"' in copy and 'href="factor.xmcd"' in copy
    assert '<component item-idref="7">' in copy

    moved = directory / "перенос проекта"
    folder.rename(moved)
    target = moved / "copy.xmcd"
    tool("open_sheet", path=str(target))
    verify(18, 7)
    tool("delete_region", region_id="3", error="защищён")
    tool("export_report", path="result.html")
    html = (directory / "result.html").read_text(encoding="utf-8")
    assert '<span class="res">= 18</span>' in html

    factor = moved / "factor.xmcd"
    original = factor.read_text(encoding="utf-8")
    factor.unlink()
    tool("open_sheet", path=str(target), error="не найден")
    verify(18, 7)
    factor.write_text(copy.replace('href="factor.xmcd"', 'href="copy.xmcd"'), encoding="utf-8")
    tool("open_sheet", path=str(target), error="цикл")
    verify(18, 7)
    factor.write_text(original.replace(">3<", ">5<"), encoding="utf-8")
    tool("open_sheet", path=str(target))
    verify(30, 7)

    locked = moved / "protected.xmcd"
    locked.write_text(copy.replace('region-id="2"', 'region-id="2" is-protected="1"'), encoding="utf-8")
    tool("open_sheet", path=str(locked))
    assert not tool("get_region", region_id="2")["editable"]
    tool("set_input", region_id="2", value=9, error="защищён")
    tool("reset_input", region_id="2", error="защищён")
    assert tool("get_region", region_id="3")["value"] == "30"


def check_pdesolve(tool, directory):
    import math
    folder = Path(__file__).resolve().parents[1] / "fixtures/mathcad15-pde"
    points = [(0,.5),(1,.5),(.5,0),(.25,.125),(.5,.25),(.5,.5),(.5,1),(.375,.3125)]
    # Separate Mathcad 15 COM observations from analytic tolerances.
    native = {
        "heat":[0,0,1,.519557918275888,.539848402118755,.291358968271373,.084805518984567,.427442052222886],
        "drift":[0,0,1.64872127070013,.646631777681993,.83619725272621,.423970198627914,.108891826922651,.57522428099539],
        "wave":[0,0,1,.49926253397539,-.0000636668221134576,-.996755617043386,.999999467141279,-.352797182703447],
    }
    for name, refs in native.items():
        tool("open_sheet",path=str(folder / f"{name}.xmcd"),discard_unsaved=True)
        for reload in (False,True):
            if reload:
                tool("export_xmcd",path=f"{name}-pde-copy.xmcd")
                tool("open_sheet",path=f"{name}-pde-copy.xmcd",discard_unsaved=True)
            tool("set_precision",precision=15)
            first = 10 if name=="wave" else 8
            error = 0.
            for i, (x,t) in enumerate(points):
                expected = math.sin(math.pi*x)
                if name=="wave":
                    expected *= math.cos(2*math.pi*t)
                else:
                    expected *= math.exp(-math.pi**2*t/4 + (x-t/4 if name=="drift" else 0))
                row = tool("get_region",region_id=str(first+i))
                actual = float(row["value"])
                assert abs(actual-expected)<1e-10, (name,i,actual,expected)
                error = max(error,abs(actual-refs[i]))
            assert error < .005, (name,error)
            print("Pdesolve",name,"reload",reload,"max Mathcad difference",error)
            if name=="wave":
                speed=float(tool("get_region",region_id="18")["value"])
                assert abs(speed+2*math.pi)<1e-10 and abs(speed+6.26790132909469)<.016
                rows=tool("export_csv",region_id="9",format="prn")["csv"].splitlines()
                assert len(rows)==41*41
                for index,line in enumerate(rows):
                    x,t,u,v=map(float,line.split())
                    i,j=divmod(index,41)
                    assert abs(x-j/40)<1e-12 and abs(t-i/40)<1e-12
                    assert abs(u-math.sin(math.pi*x)*math.cos(2*math.pi*t))<1e-10
                    assert abs(v+2*math.pi*math.sin(math.pi*x)*math.sin(2*math.pi*t))<1e-10


    # A nonzero edge or invalid domain must be reported locally, without
    # poisoning an unrelated definition. Mutate only the scratch copy.
    import xml.etree.ElementTree as ET
    for case in ("boundary", "outside"):
        root = ET.parse(folder / "heat.xmcd")
        region = "5" if case == "boundary" else "8"
        numbers = root.find(f".//{{*}}region[@region-id='{region}']").findall(".//{*}real")
        numbers[-1].text = "2"
        copy = directory / f"pde-{case}.xmcd"
        root.write(copy,encoding="utf-8",xml_declaration=True)
        tool("open_sheet",path=copy.name,discard_unsaved=True)
        error = tool("get_region",region_id="7" if case=="boundary" else "8")
        assert "Pdesolve:" in str(error), error
        assert float(tool("get_region",region_id="1")["value"])==.25


def check_native_calculus(tool, directory):
    check_pdesolve(tool, directory)
    import math
    refs = Path(__file__).resolve().parents[1] / "fixtures/mathcad15-ode-reference"
    # Errors for orders above five and the sinc tail in Mathcad 15 are
    # intentional. Use analytic values for these List extensions.
    cases = {
        "analysis": [(2, 119.999999964829, 1e-5), (3, 720, 1e-4), (4, 5040, 1e-3),
                     (5, 40320, 1e-2), (6, 4, 1e-6), (7, math.pi/2, 1e-4),
                     (8, 0.499999999986754, 1e-5)],
        "box": [(7, 2.000003, 1e-5), (12, 2.000003, 1e-5)],
        "bvp-endpoints": [(8, 0, 1e-9), (9, .75, 1e-9), (10, 1., 1e-9)],
        "dae-explicit": [(6, .73575911437723274, 1e-6), (7, .54134147438973845, 1e-6)],
    }
    for name, checks in cases.items():
        tool("open_sheet", path=str(refs / f"{name}.xmcd"), discard_unsaved=True)
        tool("set_precision", precision=15)
        for region, expected, tolerance in checks:
            data = tool("get_region", region_id=str(region))
            actual = float(data["value"])
            assert abs(actual-expected) < tolerance, (name, region, actual, expected)
            if name == "box":
                assert actual == 2, actual
    solve_refs = refs.parent / "mathcad15-solve-reference"
    # Mathcad 15 COM, TOL=1e-3 and 1e-9, CTOL=1e-3. Use a scalar
    # diagnostic as well as both vector components to check output shape.
    for name, checks in {
        "params": [(5, 3), (6, 5), (12, 6)],
        "seed": [(5, 3), (6, -3)],
        "local": [(5, 10), (6, 16)],
        "complex": [(5, 2)],
        "vector": [(11, 8)],
        "units": [(11, 2.5)],
    }.items():
        for tol in ("0.001", "0.000000001"):
            xml = (solve_refs / f"{name}.xmcd").read_text(encoding="utf-8")
            case = directory / f"solve-{name}-{tol}.xmcd"
            case.write_text(xml.replace('convergence-tolerance="0.001"',
                                        f'convergence-tolerance="{tol}"'), encoding="utf-8")
            tool("open_sheet", path=case.name, discard_unsaved=True)
            for copy in (False, True):
                if copy:
                    path = f"solve-{name}-{tol}-copy.xmcd"
                    tool("export_xmcd", path=path)
                    tool("open_sheet", path=path, discard_unsaved=True)
                tool("set_precision", precision=15)
                for region, expected in checks:
                    result = tool("get_region", region_id=str(region))
                    assert abs(float(result["value"])-expected) < 1e-8, (name,result)
                if name == "vector":
                    csv = tool("export_csv", region_id="4", format="prn")["csv"]
                    values = list(map(float,csv.splitlines()))
                    assert len(values)==2 and max(abs(a-b) for a,b in zip(values,[3,5])) < 1e-8
    print("Six extended Given/Find cases passed before and after reload.")
    # The differential component uses linear interpolation. On this
    # exponential trajectory the crossing time error scales as h²/8.
    errors = {}
    for n, tol, refs in [(100, "0.001", (.693149686100514,.692650400098363)),
                         (100, "0.000000001", (.693147174211741,.693147315598592)),
                         (1000,"0.000000001", (.693147176023302,.693147342936013))]:
        xml = (solve_refs / "event.xmcd").read_text(encoding="utf-8")
        xml = xml.replace('convergence-tolerance="0.001"',f'convergence-tolerance="{tol}"')
        xml = xml.replace("<ml:real>100</ml:real>",f"<ml:real>{n}</ml:real>")
        case = directory / f"event-{n}-{tol}.xmcd"
        case.write_text(xml, encoding="utf-8")
        tool("open_sheet", path=case.name, discard_unsaved=True)
        tool("set_precision", precision=15)
        for symbol, native in zip(("f","g"),refs):
            result = tool("eval_expr", expression=f"ode_event({symbol}, 1) =", use_current_sheet=True)
            hit = float(result["value"])
            delta = abs(hit-math.log(2))
            print(symbol, n, tol, "event",hit, "error",delta)
            assert abs(hit-native)<max(float(tol), 1/(8*n*n)+2e-7)
            assert delta < 1/(8*n*n)+1e-8
            if n==1000:
                assert delta < errors[symbol]/50
            errors[symbol] = delta
    tool("new_sheet", discard_unsaved=True)
    print("Four Mathcad 15 worksheets: calculus, box constraints, BVP and DAE passed.")


def check_numerics(tool, directory):
    tool("new_sheet")
    ids = {}
    for formula in (
        "prod([2; 3; 4]) =",
        "p(x) := x^6",
        "diff(p, 2, 6) =",
        "v := [2; 3; 4]",
        "prod(v) =",
        "loss(x,y) := 1000000*x + (y-3)^2",
        "minimize(loss,[0;0],[0;0],[10;10]) =",
        "scaled(x) := 0.000000000001*(x-3)^2",
        "minimize(scaled, 0) =",
        "edge(x) := (x-0.000001)^2",
        "minimize(edge, 0, 0, 10) =",
        "weak(x) := 1/sqrt(abs(x))",
        "integ(weak, -1, 1) =",
        "integ_singular(weak, -1, 1) =",
        "split := 0.3",
        "peak(x) := 1/sqrt(abs(x-split))",
        "integ_singular(peak, 0, 1, split) =",
        "integ_estimate(peak, 0, 1, split) =",
        "wave(x) := sin(x)/x",
        "integ(wave, 0, inf) =",
        "integ_estimate(wave, 0, inf) =",
        "TOL := 0.000000001",
        "D(t,Y) := [Y[1]; -Y[0]]",
        "trajectory := Adams([0;1], 0, 1, 10, D)",
        "trajectory[5,0] =",
        "trajectory[10,1] =",
        "trajectory[10,2] =",
    ):
        region = tool("insert_region", kind="formula", formula=formula)["region"]
        ids[formula] = region["region_id"]

    def verify():
        def value(formula):
            return tool("get_region", region_id=ids[formula])["value"]

        assert value("prod([2; 3; 4]) =") == value("prod(v) =") == "24"
        assert abs(float(value("diff(p, 2, 6) =")) - 720) < 1e-4
        point = value("minimize(loss,[0;0],[0;0],[10;10]) =")
        x, y = map(float, point.splitlines())
        assert x == 0 and abs(y - 3) < 1e-6, point
        assert abs(float(value("minimize(scaled, 0) =")) - 3) < 1e-6
        assert abs(float(value("minimize(edge, 0, 0, 10) =")) - 1e-6) < 1e-9
        assert value("integ(weak, -1, 1) =") == value("integ_singular(weak, -1, 1) =") == "4"
        expected = 2 * (0.3 ** 0.5 + 0.7 ** 0.5)
        assert abs(float(value("integ_singular(peak, 0, 1, split) =")) - expected) < 1e-8
        pair = value("integ_estimate(peak, 0, 1, split) =")
        integral, delta = map(float, pair.splitlines())
        assert abs(integral - expected) < 1e-8 and 0 <= delta < 1e-6, pair
        import math
        table = value("trajectory := Adams([0;1], 0, 1, 10, D)")
        rows = table.splitlines()
        assert len(rows) == 11, table
        for index, row in enumerate(rows):
            t, position, speed = map(float, row.split())
            assert abs(t - index / 10) < 1e-12
            assert abs(position - math.sin(t)) < 1e-8, row
            assert abs(speed - math.cos(t)) < 1e-8, row
        assert float(value("trajectory[5,0] =")) == 0.5
        assert abs(float(value("trajectory[10,1] =")) - 0.8414709848078965) < 1e-8
        assert abs(float(value("trajectory[10,2] =")) - 0.5403023058681398) < 1e-8
        wave = float(value("integ(wave, 0, inf) ="))
        oscillatory = value("integ_estimate(wave, 0, inf) =")
        integral, delta = map(float, oscillatory.splitlines())
        assert abs(wave - 1.5707963267948966) < 1e-8 and integral == wave
        assert 0 <= delta < 1e-8, oscillatory

    verify()
    tool("export_xmcd", path="solver.xmcd")
    tool("open_sheet", path="solver.xmcd")
    verify()
    tool("edit_formula", region_id=ids["v := [2; 3; 4]"], formula="v := [-5; 3; 4]")
    assert tool("get_region", region_id=ids["prod(v) ="])["value"] == "-60"
    tool("set_input", region_id=ids["split := 0.3"], value=0.61)
    estimate = tool("get_region", region_id=ids["integ_estimate(peak, 0, 1, split) ="])
    assert abs(float(estimate["value"].splitlines()[0]) - 2 * (0.61 ** 0.5 + 0.39 ** 0.5)) < 1e-8


def check_prescribed_dae(tool, directory):
    """NUM-06: explicit paths, implied derivatives and a nonlinear branch."""
    from math import asin, sin, sqrt

    def load(name):
        filename = f"dae-{name}.xmcd"
        source = Path(__file__).resolve().parents[1] / "fixtures" / filename
        shutil.copyfile(source, directory / filename)
        tool("open_sheet", path=filename, discard_unsaved=True)

    def verify(first, expected):
        for i, target in enumerate(expected, first):
            actual = tool("get_region", region_id=str(i))
            assert abs(float(actual["value"]) - target) < 1e-8, (i, target, actual)

    load("index2")
    verify(7, [.125, 1.125, 6, .5, 42])
    tool("set_input", region_id="1", value=4)
    verify(7, [.25, 2.25, 12, sqrt(1.625) - 1, 42])
    load("index3")
    tool("set_input", region_id="1", value=3)
    for reopen in (False, True):
        if reopen:
            tool("export_xmcd", path="index3-copy.xmcd")
            tool("open_sheet", path="index3-copy.xmcd", discard_unsaved=True)
        x = 3 * sin(.375)
        verify(8, [x, -x, -3 * sin(1), asin(1 / 3), 42])
        result = tool("eval_expr", expression="g(0.625) =", use_current_sheet=True)
        assert abs(float(result["value"]) + 3 * sin(.625)) < 1e-8
    load("chain")
    verify(9, [.03125, .375, 3.375, .5, 42])
    load("path-roots")
    for sign in (-1, 1, 0, -1):
        tool("set_input", region_id="1", value=sign)
        if sign == 0:
            failed = tool("get_region", region_id="9")
            assert failed.get("error") and not failed.get("value"), failed
            verify(12, [42])
        else:
            verify(8, [.625, sign * sqrt(1.5), sign * sqrt(2)])
            if sign < 0:
                verify(11, [.5625, 42])


def check_bvp(tool, directory):
    """Check edits, export, units and recovery in real solver blocks."""
    from math import sinh, sqrt

    def load(name):
        source = Path(__file__).resolve().parents[1] / "fixtures" / name
        shutil.copyfile(source, directory / name)
        tool("open_sheet", path=name, discard_unsaved=True)

    def value(i):
        return tool("get_region", region_id=str(i))["value"]

    def verify(b):
        event = (1 + b - sqrt((1 + b)**2 - 1.75)) / 2
        for i, expected in enumerate([0, .25 + b / 2, b, event, 42], 8):
            assert abs(float(value(i)) - expected) < 1e-8, (b, i, value(i))

    load("bvp-endpoints.xmcd")
    verify(1)
    tool("set_input", region_id="1", value=2)
    verify(2)
    tool("export_xmcd", path="bvp-copy.xmcd")
    tool("open_sheet", path="bvp-copy.xmcd", discard_unsaved=True)
    verify(2)
    load("bvp-mixed-units.xmcd")
    assert [value(i) for i in range(8, 12)] == ["1 m", "1.515625 m", "3 m", "0.5 s"]
    load("bvp-layer.xmcd")
    for i, t in [(9, .5), (11, .125)]:
        assert abs(float(value(i)) - sinh(30 * (1 - t)) / sinh(30)) < 1e-7
    load("bvp-nonlinear.xmcd")
    tool("set_input", region_id="2", value=0)
    failed = tool("get_region", region_id="9")
    assert failed.get("error") and not failed.get("value"), failed
    assert value(12) == "42"
    tool("set_input", region_id="2", value=1e-7)
    assert abs(float(value(9)) - 2 / 3) < 1e-7
    assert abs(float(value(11)) - .25) < 1e-7


def check_dae_branches(tool, directory):
    """NUM-06: explicit roots survive edits, failed solves and file round trips."""
    from math import sqrt

    for filename, coupled in (("dae-branches.xmcd", False),
                              ("dae-coupled-branches.xmcd", True)):
        source = Path(__file__).resolve().parents[1] / "fixtures" / filename
        shutil.copyfile(source, directory / filename)
        tool("open_sheet", path=filename, discard_unsaved=True)

        def verify(branch):
            z = 1.5 + branch
            crossing = sqrt((2 - branch) / 6)
            values = ({9: z, 10: 3 * z + 0.5, 11: 3 * branch,
                       12: 19 + 3 * branch, 13: crossing} if coupled else
                      {8: z, 9: 6 + branch, 10: crossing, 11: 42})
            for index, expected in values.items():
                actual = float(tool("get_region", region_id=str(index))["value"])
                assert abs(actual - expected) < 1e-7, (filename, branch, index, actual)
            for t in (0.125, 0.375, 0.625, 0.875):
                result = tool("eval_expr", expression=f"g({t}) =", use_current_sheet=True)
                assert abs(float(result["value"]) - (6 * t * t + branch)) < 1e-8

        verify(-1)
        tool("set_input", region_id="1", value=1)
        verify(1)
        copy = "copy-" + filename
        tool("export_xmcd", path=copy)
        tool("open_sheet", path=copy, discard_unsaved=True)
        verify(1)
        tool("set_input", region_id="1", value=0)
        failed = tool("get_region", region_id="9" if coupled else "8")
        assert failed.get("error") and not failed.get("value"), failed
        tool("set_input", region_id="1", value=-1)
        verify(-1)


def check_ode_refinement_and_stop(tool, directory):
    """NUM-06: resolve the initial layer and stop before a later singularity."""
    import math

    def open_example(name):
        source = Path(__file__).resolve().parents[1] / "fixtures" / name
        shutil.copyfile(source, directory / name)
        tool("open_sheet", path=name, discard_unsaved=True)

    def verify_layer(tol):
        for i in range(11):
            t = i / 10
            result = tool("eval_expr", expression=f"f({t}) =", use_current_sheet=True)
            actual = float(result["value"])
            assert abs(actual - 1000 * t / (1 + 1000 * t)) <= tol, (tol, t, actual)

    open_example("ode-nonlinear.xmcd")
    for tol in (1e-6, 1e-7, 1e-8):
        tool("set_input", region_id="2", value=tol)
        verify_layer(tol)
    tool("export_xmcd", path="nonlinear-copy.xmcd")
    tool("open_sheet", path="nonlinear-copy.xmcd", discard_unsaved=True)
    verify_layer(1e-8)

    tool("new_sheet", discard_unsaved=True)
    for formula in ("TOL := 0.0000001", "D(t,Y) := 1000*(1-Y[0])*(1-Y[0])",
                    "A := BDF(0,0,1,10,D)"):
        result = tool("insert_region", kind="formula", formula=formula)["region"]
    rows = result["value"].splitlines()
    assert len(rows) == 11
    for i, row in enumerate(rows):
        t, y = map(float, row.split())
        assert abs(t - i / 10) < 1e-12
        assert abs(y - 1000 * t / (1 + 1000 * t)) <= 1e-7, row

    def verify_stop(level):
        table = tool("get_region", region_id="3")["value"].splitlines()
        expected = 1 - math.exp(-level)
        assert len(table) == math.ceil(expected * 100) + 1
        t, y = map(float, table[-1].split())
        assert abs(t - expected) < 1e-9 and y == level, (t, y)
        assert float(tool("get_region", region_id="6")["value"]) < 1e-9

    open_example("ode-until.xmcd")
    verify_stop(0.5)
    tool("set_input", region_id="1", value=0.75)
    verify_stop(0.75)
    tool("export_xmcd", path="until-copy.xmcd")
    tool("open_sheet", path="until-copy.xmcd", discard_unsaved=True)
    verify_stop(0.75)

    def verify_system(level):
        t = level / 2
        table = tool("get_region", region_id="3")["value"].splitlines()
        assert len(table) == math.ceil(t * 2) + 1
        for row in table:
            time, position, speed = map(float, row.split())
            assert abs(position - time ** 2) < 1e-10 and abs(speed - 2 * time) < 1e-10
        for region, expected in (("4", t), ("5", t ** 2), ("6", level)):
            actual = float(tool("get_region", region_id=region)["value"])
            assert abs(actual - expected) < 1e-10, (region, actual, expected)

    open_example("ode-system-stop.xmcd")
    verify_system(0.75)
    for level in (1, 4, 2.5):
        tool("set_input", region_id="1", value=level)
        verify_system(level)
    tool("export_xmcd", path="system-copy.xmcd")
    tool("open_sheet", path="system-copy.xmcd", discard_unsaved=True)
    verify_system(2.5)


def check_ode_auto(tool, directory):
    """Check automatic Odesolve and direct BDF after editing and reopening XMCD."""
    import math
    import xml.etree.ElementTree as ET

    fixture = Path(__file__).resolve().parents[1] / "fixtures" / "ode-auto.xmcd"
    shutil.copyfile(fixture, directory / fixture.name)
    tool("open_sheet", path=fixture.name, discard_unsaved=True)

    def verify(k):
        for region, t in (("7", 0.1), ("8", 1.0)):
            actual = float(tool("get_region", region_id=region)["value"])
            assert abs(actual + math.expm1(-k * t)) <= 1e-5, (region, k, actual)
        assert tool("get_region", region_id="9")["value"] == "42"

    verify(1000)
    for k in (0, 0.01, 1, 4, 6.5, 6.501, 10, 25, 50, 100, 500, 10000, 2):
        tool("set_input", region_id="1", value=k)
        verify(k)
    tool("export_xmcd", path="auto-copy.xmcd")
    doc = ET.parse(directory / "auto-copy.xmcd")
    assert doc.find(".//{*}Odesolve").get("method") == "adams/bdf (auto)"
    tool("open_sheet", path="auto-copy.xmcd", discard_unsaved=True)
    verify(2)
    tool("set_input", region_id="1", value=1000)
    verify(1000)

    # y' = 2t + k*t*(1-t)^3*(t^2-y). Stiffness rises and then falls.
    fixture = fixture.with_name("ode-switch.xmcd")
    shutil.copyfile(fixture, directory / fixture.name)
    tool("open_sheet", path=fixture.name, discard_unsaved=True)
    for k in (1000, 10000, 100000):
        tool("set_input", region_id="1", value=k)
        for node in range(11):
            t = node / 10
            result = tool("eval_expr", expression=f"f({t}) =", use_current_sheet=True)
            actual = float(result["value"])
            assert abs(actual - t * t) <= 1e-5, (k, t, actual)

    fixture = fixture.with_name("ode-parameters.xmcd")
    shutil.copyfile(fixture, directory / fixture.name)
    tool("open_sheet", path=fixture.name, discard_unsaved=True)
    for k in (1000, 3, 0, 0.5):
        tool("set_input", region_id="1", value=k)
        for region, rate in (("9", k), ("10", 1)):
            actual = float(tool("get_region", region_id=region)["value"])
            assert abs(actual + math.expm1(-rate)) <= 1e-5, (region, rate, actual)
    tool("export_xmcd", path="params-copy.xmcd")
    tool("open_sheet", path="params-copy.xmcd", discard_unsaved=True)
    for region, rate in (("9", 0.5), ("10", 1)):
        actual = float(tool("get_region", region_id=region)["value"])
        assert abs(actual + math.expm1(-rate)) <= 1e-5, (region, rate, actual)

    tool("new_sheet", discard_unsaved=True)
    for formula in ("TOL := 0.00001", "D(t,Y) := 1000*(1-Y[0])",
                    "A := BDF(0,0,1,10,D)", "A[10,1] ="):
        result = tool("insert_region", kind="formula", formula=formula)["region"]
    tool("export_xmcd", path="bdf-copy.xmcd")
    for reopen in (False, True):
        if reopen:
            tool("open_sheet", path="bdf-copy.xmcd", discard_unsaved=True)
        actual = float(tool("get_region", region_id=result["region_id"])["value"])
        assert abs(actual - 1) <= 1e-5, actual


def check_numerical_parameters(tool):
    """Sweep the A02 inputs using the same dependency graph for every update."""
    tool("new_sheet", discard_unsaved=True)

    def insert(formula):
        return tool("insert_region", kind="formula", formula=formula)["region"]["region_id"]

    def result(region):
        return float(tool("get_region", region_id=region)["value"])

    split = insert("split := 0.3")
    insert("peak(x) := 1/sqrt(abs(x-split))")
    forward = insert("integ_singular(peak, 0, 1, split) =")
    reverse = insert("integ_singular(peak, 1, 0, split) =")
    for c in (0.03125, 0.11, 0.21, 0.3, 0.39, 0.45, 0.5, 0.61, 0.8125, 0.99):
        tool("set_input", region_id=split, value=c)
        expected = 2 * (c ** 0.5 + (1 - c) ** 0.5)
        for region, sign in ((forward, 1), (reverse, -1)):
            actual = result(region)
            assert abs(actual - sign * expected) < 1e-8, (c, sign, actual)

    scale = insert("factor := 1")
    center = insert("center := 3")
    insert("loss1(x) := factor*(x-center)^2")
    insert("score(x) := -factor*(x-center)^2")
    minimum = insert("minimize(loss1, 0, 0, 10) =")
    maximum = insert("maximize(score, 0, 0, 10) =")
    for a in (1e-16, 1e-12, 1, 1e12, 1e18):
        tool("set_input", region_id=scale, value=a)
        for b in (-3, 1e-6, 1.5, 4, 9.999999, 12):
            tool("set_input", region_id=center, value=b)
            expected = min(10, max(0, b))
            for region in (minimum, maximum):
                actual = result(region)
                assert abs(actual - expected) < 1e-7, (region, a, b, actual)


def check_native_inline(tool, directory):
    import re
    from html import unescape
    import xml.etree.ElementTree as ET
    original = Path(__file__).resolve().parents[1] / "fixtures/mathcad15-inline-eval.xmcd"
    tool("open_sheet", path=str(original))
    for phase, value in (("original", 9), ("changed", 16), ("copy", 16)):
        if phase == "changed":
            tool("set_input", region_id="1", value=4)
        if phase == "copy":
            tool("export_xmcd", path="inline-copy.xmcd")
            xml = ET.parse(Path(directory) / "inline-copy.xmcd")
            assert xml.find(".//{*}p/{*}region/{*}math/{*}eval/{*}apply/{*}pow") is not None
            tool("open_sheet", path="inline-copy.xmcd")
        name = f"inline-{phase}.html"
        tool("export_report", path=name)
        html = (Path(directory) / name).read_text(encoding="utf-8")
        text = unescape(re.sub("<[^>]+>", "", html)).replace(" ", "")
        assert re.search(rf"Square:.*?={value}units\.", text), (phase, text[-180:])
    print("Native inline evaluation: 9 to 16, preserved XMCD and HTML after reload.")


def check_native_lists(tool, directory):
    for kind, tag in [("disc", "ul"), ("decimal", "ol")]:
        original = Path(__file__).resolve().parents[1] / "fixtures" / f"mathcad15-list-{kind}.xmcd"
        tool("open_sheet", path=str(original))
        for phase in ("original", "copy"):
            name = f"list-{kind}-{phase}.html"
            tool("export_report", path=name)
            html = (Path(directory) / name).read_text(encoding="utf-8")
            assert html.count(f"<{tag} ") == 1 and html.count("<li>") == 3, (kind, phase)
            assert html.index("Mercury") < html.index("Venus") < html.index("Earth")
            if phase == "original":
                copy = f"list-{kind}-copy.xmcd"
                tool("export_xmcd", path=copy)
                xml = (Path(directory) / copy).read_text(encoding="utf-8-sig")
                assert xml.count(f'list-style-type="{kind}"') == 3, kind
                tool("open_sheet", path=copy)
    print("Mathcad lists: bullets and numbering survived XMCD reload and HTML export.")


def check_symbolic(tool, directory):
    """SYM-01: an XMCD round trip must keep rational coefficients and exclusions."""
    expected = ["1/2", "2·x / 3 + x^2 + 1/9", "1  [y ≠ 0]", "x^(-1/2)  [x > 0]",
                "0  [y ≠ 0]", "5/2", "1/10000000000000", "1", "1  [x − 1 ≠ 0]"]
    verify_symbolic_sheet(tool, directory, "symbolic-exact.xmcd", expected)
    expected = ["(x − 2)·(x − 3)", "(2·x + 1)·(x − 1)^2", "(2·x + 1)·(2·x − 1) / 6",
                "−3·x^2 + 2·x^3 + 1", "(x − 2)·(x − 3)  [x ≠ 0]", "x^2 + 1",
                "(x + 1)·(x − 1)·(x^2 + 1)", "−5·x + x^2 + 6", "[1; 0; -3; 2]",
                "[-1/6; 0; 2/3]"]
    verify_symbolic_sheet(tool, directory, "symbolic-factor.xmcd", expected)
    # Each new operator must survive an export without relying on symResult.
    for name, checks in {
        "calculus": {6: "1", 7: "1/2", 8: "120·x^3", 9: "2·x·cos(x^2)", 11: "8/3"},
        "nested": {1: "−∞", 2: "∞", 3: "∞", 4: "6·x", 5: "1", 6: "4·x", 7: "2", 8: "-1", 9: "1"},
        "limits": {1: "3/2", 3: "−∞", 4: "sin(1)", 6: "1"},
        "rational": {5: "x = 3, y = 2", 6: "x = 1/3, y = 1/3", 7: "x = 1, y = 2, z = 3"},
        "forms": {3: "11 + 2·i", 4: "i", 6: "−i", 9: "x = 2  [x ≠ 0]"},
        "laplace": {1: "6 / s^4  [Re(s) > 0]", 8: "sin(3·x)  [x ≥ 0]"},
        "mixed": {3: "2·x + 17", 5: "4", 6: "3·x^2 + 2", 7: "6", 8: "sin(2·x)",
                  9: "−x^(-2) + 1  [x ≠ 0]", 11: "2·x + 17", 12: "[2; 0; 3]", 14: "5", 15: "4·x·y"},
        "branches": {1: "x  [x ≥ 0]", 2: "−x  [x ≤ 0]", 3: "x  [x > 0]",
                     4: "−x·y  [x > 0, y < 0]", 5: "−x^3  [x < 0]", 6: "x^2",
                     7: "−x  [x < 0]", 8: "1  [x > 0]", 9: "ln(−x)  [x < 0]",
                     10: "abs(x)  [x ≠ 0]", 11: "−(x + y)  [x ≤ 0, y ≤ 0]",
                     12: "x − y  [x ≥ 0, y ≤ 0]"},
        "vectors": {4: "3", 6: "2", 9: "0", 10: "-2", 15: "[1; 1]", 17: "5", 18: "2"},
        "parameters": {1: "[c; b; a]", 2: "c + x·(a + b + y)", 3: "[−a·b; a − b; 1]",
                       4: "[a^3; 3·a^2; 3·a; 1]", 5: "[b; 0; 0; 0; a]", 7: "[b / 3; a^(-1)]  [a ≠ 0]",
                       8: "[cos(b); sin(a)]", 11: "[c; b]", 21: "10", 22: "[5; 3; 2]"},
        "multifactor": {2: "(a + x)^2", 6: "(a + b)·(x + y)", 7: "3·a·x·(3·a + 2·x)",
                        9: "(2·x + 3·y)·(2·x − 3·y)", 17: "[a·b; −a − b; 1]", 18: "x^2 − 9"},
        "decimals": {1: "3/10", 2: "0", 3: "-1/8", 4: "72057594037927945/8", 5: "480",
                     6: "[1/50; -1/2; 5/4]", 7: "x = 1/3", 9: "x = 2, y = 3/2", 10: "1/20", 13: "0.77"},
        "equations": {1: "x = −b / a  [a ≠ 0]", 3: "x ∈ {−sqrt(a); sqrt(a)}  [a ≥ 0]",
                      4: "x ∈ {−a; a}", 7: "x = a", 8: "x ∈ {1; 2; 3}", 9: "x ∈ {-1; 1; −i; i}",
                      12: "x ∈ {a; b; c}", 15: "x = a − b, y = b − c, z = c", 22: "6", 23: "3",
                      25: "x ∈ ℂ при t = 0, x ∈ ∅ при t ≠ 0", 26: "x = −z / t  [t ≠ 0]",
                      28: "x ∈ ℂ", 30: "x ∈ ∅"},
        "fractions": {1: "x = -1  [x − 1 ≠ 0]", 3: "x = 2/3  [x ≠ 0]", 6: "x ∈ {−i; i}  [x^2 − 1 ≠ 0]",
                      7: "x = 2  [x − 1 ≠ 0]", 12: "x = -1  [x − 1 ≠ 0]", 13: "x ∈ ℂ  [x − 1 ≠ 0]"},
        "chains": {1: "−a^2 + x^2", 3: "x ∈ {-3; 3}", 4: "x = 2", 5: "x = -2", 6: "x ∈ {0; 1}",
                   8: "x = sqrt(2)", 9: "x ∈ ∅", 10: "x = -3", 11: "x = 2", 13: "18", 14: "18", 15: "5", 16: "2",
                   17: "x = (sqrt(8) + 2) / 2", 18: "x = (−sqrt(8) + 2) / 2"},
        "rank": {1: "x = a − y, y ∈ ℂ при −2·a + b = 0; иначе ∅", 2: "x = a − y, y ∈ ℂ",
                 3: "∅", 4: "x = a − y − z, y ∈ ℂ, z ∈ ℂ", 13: "y = a − x, x ∈ ℂ при −2·a + b = 0; иначе ∅",
                 18: "x = −y + 2, y ∈ ℂ", 21: "∅", 22: "x = 1, y = 2", 23: "x ∈ ℂ, y ∈ ℂ"},
        "pivots": {8: "x = (a·b)^(-1), y = c / a при a·b ≠ 0; иначе ∅",
                   11: "x = a^(-2), y = b  [a ≠ 0]", 13: "∅", 17: "x = 4/3, y = 1/3", 22: "42"},
        "system-chains": {1: "x = y − 3, y ∈ ℂ", 2: "∅", 3: "x = 4/3, y = 1/3", 4: "x = y − 3, y ∈ ℂ",
                          8: "x = b, y = c  [a ≠ 0]", 10: "y = b, x = b + c", 17: "5"},
        "large-systems": {10: "x = 7/2, y = -3/2, z = 9/2, t = 1/2", 12: "32", 13: "792", 14: "48"},
        "inputs": {3: "6·x^2", 4: "8/3", 7: "−ln(2)"},
    }.items():
        filename = f"symbolic-{name}.xmcd"
        source = Path(__file__).resolve().parents[1] / "fixtures" / filename
        shutil.copyfile(source, directory / filename)
        tool("open_sheet", path=filename, discard_unsaved=True)
        def read_values():
            values = {}
            for region in tool("list_regions")["regions"]:
                key = region["region_id"]
                result = tool("get_region", region_id=str(key))
                assert result.get("value") and not result.get("error"), result
                values[int(key)] = result["value"]
            return values
        before = read_values()
        assert all(before[i] == v for i, v in checks.items()), (name, before)
        tool("export_xmcd", path="copy-" + filename)
        tool("open_sheet", path="copy-" + filename, discard_unsaved=True)
        assert before == read_values()
        if name == "rank":
            tool("set_input", region_id="17", value=5)
            changed = read_values()
            assert changed[18] == "∅" and changed[19] == "x = 5/2, y = 3"
        if name in ("pivots", "system-chains"):
            pivot, rhs, output = (14, 15, 17) if name == "pivots" else (11, 12, 13)
            tool("set_input", region_id=str(pivot), value=-1)
            assert tool("get_region", region_id=str(output))["value"] == "∅"
            tool("set_input", region_id=str(rhs), value=-1)
            assert tool("get_region", region_id=str(output))["value"] == "x = y + 1, y ∈ ℂ"
            for key in range(output + 1, output + (5 if name == "pivots" else 4)):
                stale = tool("get_region", region_id=str(key))
                assert stale.get("error") and not stale.get("value"), stale
            if name == "pivots":
                assert tool("get_region", region_id="22")["value"] == "42"
            tool("export_xmcd", path="singular-" + filename)
            tool("open_sheet", path="singular-" + filename, discard_unsaved=True)
            assert tool("get_region", region_id=str(output))["value"] == "x = y + 1, y ∈ ℂ"
            tool("set_input", region_id=str(pivot), value=2)
            tool("set_input", region_id=str(rhs), value=3)
            assert read_values() == before
        if name == "large-systems":
            assert "u32 = 32·n / m" in before[15] and "u32 ∈ ℂ" in before[15]
            tool("set_input", region_id="7", value=0)
            for key in ("11", "12", "13", "14"):
                stale = tool("get_region", region_id=key)
                assert stale.get("error") and not stale.get("value"), stale
            tool("set_input", region_id="7", value=2)
            assert read_values() == before
        if name == "parameters":
            tool("set_input", region_id="16", value=0)
            changed = read_values()
            assert changed[1] == before[1] and changed[21] == "8" and changed[22] == "[5; 3]"
            tool("set_input", region_id="16", value=2)
            assert read_values() == before
        if name == "chains":
            tool("set_input", region_id="12", value=4)
            changed = read_values()
            assert changed[13] == "5" and changed[14] == "5" and changed[15] == "5"
        if name == "equations":
            tool("set_input", region_id="24", value=1)
            restored = read_values()
            assert restored[25] == "x = −t" and restored[28] == "x = 0" and restored[30] == "x = -2", restored
            tool("set_input", region_id="24", value=0)
            assert read_values() == before
            tool("set_input", region_id="16", value=-1)
            singular = tool("get_region", region_id="20")
            assert singular.get("value") == "∅" and not singular.get("error"), singular
            tool("set_input", region_id="16", value=0)
            assert read_values()[19] == "x = -1/3"
            tool("set_input", region_id="16", value=2)
            assert read_values() == before
        if name == "mixed":
            tool("set_input", region_id="2", value=9)
            changed = read_values()
            assert changed[3] == changed[11] == "2·x + 9"
            assert changed[6] == before[6] and changed[12] == before[12]
            tool("set_input", region_id="1", value=4)
            changed = read_values()
            assert changed[5] == "16" and changed[7] == "24"
            assert changed[12] == "[8; 0; 3]" and changed[14] == "11"
        if name == "vectors":
            tool("set_input", region_id="1", value=0)
            for i in ("4", "18"):
                assert tool("get_region", region_id=i)["value"] == "1"
            for i in ("6", "10"):
                stale = tool("get_region", region_id=i)
                assert stale.get("error") and not stale.get("value"), stale
            tool("set_input", region_id="1", value=-4)
            complex_case = read_values()
            assert complex_case[10] == "4" and complex_case[15] == "[1; -5]", complex_case
            assert complex_case[17] == "5" and complex_case[19] == "1"
            tool("export_xmcd", path="updated-vectors.xmcd")
            tool("open_sheet", path="updated-vectors.xmcd", discard_unsaved=True)
            assert read_values() == complex_case
            tool("set_input", region_id="1", value=2)
            assert read_values() == before
        if name == "inputs":
            assert "x" in before[6], before
            tool("set_input", region_id="1", value=0)
            failed = tool("get_region", region_id="7")
            assert failed.get("error") and not failed.get("value"), failed
            assert tool("get_region", region_id="4")["value"] == "0"
            tool("set_input", region_id="1", value=3)
            assert tool("get_region", region_id="4")["value"] == "9"
            tool("set_input", region_id="1", value=2)
            assert read_values() == before



def verify_symbolic_sheet(tool, directory, filename, expected):
    source = Path(__file__).resolve().parents[1] / "fixtures" / filename
    shutil.copyfile(source, directory / filename)
    for path in (filename, "copy-" + filename):
        if path != filename:
            tool("export_xmcd", path=path)
        tool("open_sheet", path=path, discard_unsaved=True)
        for i, value in enumerate(expected, 1):
            actual = tool("get_region", region_id=str(i))
            assert actual.get("value") == value, (path, i, actual)
    assert source.read_bytes() == (directory / filename).read_bytes()


def check(binary, directory, include_pdf, exchange_only=False, numerics_only=False, symbolic_only=False):
    with subprocess.Popen(
        [str(binary)],
        cwd=directory,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        encoding="utf-8",
    ) as process:
        replies = Queue()
        def collect_replies():
            for line in process.stdout:
                replies.put(line)

        Thread(target=collect_replies, daemon=True).start()
        request_id = 0

        def send(message):
            process.stdin.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
            process.stdin.flush()

        def request(method, *, timeout=20, **params):
            nonlocal request_id
            request_id += 1
            send({"id": request_id, "method": method, "params": params})
            reply = json.loads(replies.get(timeout=timeout))
            assert reply["id"] == request_id, reply
            return reply.get("result", reply.get("error"))

        def tool(tool_name, *, error=None, timeout=20, **arguments):
            response = request("tools/call", timeout=timeout, name=tool_name, arguments=arguments)
            text = response["content"][0]["text"]
            if error:
                assert response["isError"] and error in text, response
                return
            assert not response["isError"], response
            return json.loads(text)

        try:
            assert request("server/discover")["code"] == -32601
            assert request("tools/list")["code"] == -32002
            init = request(
                "initialize",
                protocolVersion="2025-11-25",
                capabilities={},
                clientInfo={"name": "list-rs-smoke", "version": "1"},
            )
            assert init["protocolVersion"] == "2025-11-25"
            send({"method": "notifications/initialized"})
            assert request("ping") == {}
            if not (exchange_only or numerics_only or symbolic_only):
                check_native_calculus(tool, directory)
                check_native_lists(tool, directory)
                check_native_inline(tool, directory)
                tool("new_sheet")
            tools = {entry["name"] for entry in request("tools/list")["tools"]}
            required = {
                "new_sheet",
                "open_sheet",
                "list_regions",
                "get_region",
                "set_input",
                "reset_input",
                "insert_region",
                "edit_formula",
                "edit_native_table",
                "move_region",
                "delete_region",
                "set_display_unit",
                "set_precision",
                "eval_expr",
                "verify_snapshots",
                "recalculate_with_file_writes",
                "import_csv",
                "export_csv",
                "export_xmcd",
                "export_report",
            }
            assert required <= tools, f"Missing MCP tools: {sorted(required - tools)}"
            assert len(request("resources/list")["resources"]) == 3

            if exchange_only or numerics_only or symbolic_only:
                scenario = check_exchange if exchange_only else check_numerics
                if symbolic_only:
                    scenario = check_symbolic
                if numerics_only:
                    check_native_calculus(tool, directory)
                scenario(tool, directory)
                if numerics_only:
                    check_numerical_parameters(tool)
                    check_ode_auto(tool, directory)
                    check_ode_refinement_and_stop(tool, directory)
                    check_dae_branches(tool, directory)
                    check_bvp(tool, directory)
                    check_prescribed_dae(tool, directory)
                process.stdin.close()
                assert process.wait(timeout=10) == 0
                assert not process.stderr.read()
                return

            tool("new_sheet", demo=True)
            tool("set_input", index=2, value=60)
            assert tool("get_region", index=6)["value"] == "1.5 MPa"
            assert tool("eval_expr", expression="p / MPa =", use_current_sheet=True)["value"] == "1.5"
            assert len(tool("list_regions")["regions"]) == 9
            xml_resource = request("resources/read", uri="sheet://current/xml")
            assert ">60<" in xml_resource["contents"][0]["text"]
            tool("new_sheet", error="discard_unsaved")
            tool("set_display_unit", index=6, unit="kPa")
            assert tool("get_region", index=6)["value"] == "1500 kPa"
            tool("reset_input", index=2)
            assert tool("get_region", index=6)["value"] == "1000 kPa"
            tool("set_input", index=2, value=60)
            tool("set_precision", precision=8)

            region = tool("insert_region", kind="formula", formula="x := 2")["region"]
            region_id = region["region_id"]
            tool("edit_formula", region_id=region_id, formula="x := 5")
            tool("move_region", region_id=region_id, left=25, top=450)
            assert tool("get_region", region_id=region_id)["value"] == "5"
            tool("delete_region", region_id=region_id)
            assert tool("import_csv", name="M", csv_text="1,2\n3,4")["rows"] == 2
            table = next(r for r in tool("list_regions")["regions"] if r["label"] == "M")
            assert "1,2" in tool("export_csv", region_id=table["region_id"])["csv"]
            (directory / "matrix.prn").write_text("1.25   -2e1\n3.5\t4\n", encoding="utf-8")
            imported = tool("import_csv", name="PRNData", path="matrix.prn")
            prn_id = imported["region"]["region_id"]
            assert (imported["rows"], imported["cols"]) == (2, 2)
            assert tool("export_csv", region_id=prn_id)["csv"].splitlines() == ["1.25,-20", "3.5,4"]
            status = tool("export_csv", region_id=prn_id, path="roundtrip.PRN")
            assert status["csv"] == "1.25 -20\n3.5 4\n"
            assert (directory / "roundtrip.PRN").read_bytes() == status["csv"].encode("ascii")
            assert tool("export_csv", region_id=prn_id, format="prn")["csv"] == status["csv"]
            assert tool("import_csv", name="PRNCopy", path="roundtrip.PRN")["cols"] == 2
            tool("import_csv", name="BadPRN", path="roundtrip.PRN", delimiter=";", error="в PRN")
            tool("export_csv", index=2, format="prn", error="вещественных")
            tool("import_csv", name="BadEncoding", csv_text="1;2", encoding="utf-8", error="path")
            (directory / "ambiguous.csv").write_bytes(b"\xd0\x9f, x, y;Z\n1,25;2")
            explicit = tool("import_csv", name="Explicit", path="ambiguous.csv",
                            encoding="windows-1251", delimiter=";")
            assert explicit["headers"] == ["Рџ, x, y", "Z"]
            assert tool("import_csv", name="ForcedTab", csv_text="1,25\t2", delimiter="\t")["cols"] == 2
            quoted = '"Ось, мм";"Канал\nдва"\n"1,5";2\n3;4\n'
            for name, encoding in (("EncodedCyrillic", "cp1251"), ("EncodedWide", "utf-16")):
                filename = name + ".csv"
                (directory / filename).write_bytes(quoted.encode(encoding))
                imported = tool("import_csv", name=name, path=filename)
                assert imported["headers"] == ["Ось, мм", "Канал\nдва"]
                assert (imported["rows"], imported["cols"]) == (2, 2)
            assert tool("eval_expr", expression="PRNData[1, 0] =", use_current_sheet=True)["value"] == "3.5"
            assert tool("verify_snapshots")["failed"] == 0
            tool("export_report", path="report.html")
            assert "<html" in (directory / "report.html").read_text(encoding="utf-8")
            if include_pdf:
                tool("export_report", path="report.pdf", format="pdf", timeout=65)
                pdf = (directory / "report.pdf").read_bytes()
                assert pdf.startswith(b"%PDF-") and pdf.rstrip().endswith(b"%%EOF")

            path = directory / "Расчёт.xmcd"
            tool("export_xmcd", path=path.name)
            assert path.is_file()
            tool("set_input", index=2, value=48)
            tool("export_xmcd", path=path.name, error="Файл уже существует")
            tool("export_xmcd", path=path.name, overwrite=True)
            assert tool("open_sheet", path=path.name)["summary"]["errors"] == 0
            assert tool("get_region", index=6)["value"] == "1200 kPa"
            assert tool("export_csv", region_id=prn_id)["csv"].splitlines() == ["1.25,-20", "3.5,4"]
            tool("set_input", index=2, value=80)
            external = path.read_bytes() + b"\n"
            path.write_bytes(external)
            tool("export_xmcd", path=path.name, overwrite=True, error="изменён на диске")
            assert path.read_bytes() == external
            tool("open_sheet", path=path.name, discard_unsaved=True)
            assert tool("get_region", index=6)["value"] == "1200 kPa"

            if include_pdf:
                regions = [
                    f'<region region-id="{i + 1}" left="{16 + (i % 4) * 112}" '
                    f'top="{16 + (i // 4) * 28}" width="100" height="16">'
                    f'<text><p style="Normal">Cell {i + 1:02}</p></text></region>'
                    for i in range(60)
                ]
                (directory / "columns.xmcd").write_text(
                    '<worksheet xmlns="http://schemas.mathsoft.com/worksheet30">'
                    '<pointReleaseData><ls:page xmlns:ls="urn:list-rs:worksheet" paper="a4" '
                    'first-page="7"/></pointReleaseData><regions>'
                    + "".join(regions)
                    + '<region region-id="61" left="16" top="490" width="560" height="18">'
                    '<pageBreak/></region>'
                    '<region region-id="62" left="16" top="520" width="100" height="16">'
                    '<text><p style="Normal">Next worksheet page</p></text></region>'
                    "</regions></worksheet>",
                    encoding="utf-8",
                )
                tool("open_sheet", path="columns.xmcd")
                tool("export_report", path="columns.html", first_page=7, last_page=7)
                selected = (directory / "columns.html").read_text(encoding="utf-8")
                assert selected.count('class="page"') == 1
                assert "Cell 60" in selected and "Next worksheet page" not in selected
                tool("export_report", path="columns.pdf", format="pdf", first_page=7,
                     last_page=7, timeout=65)
                # Chromium writes its PDF page dictionaries outside compressed streams.
                exported = (directory / "columns.pdf").read_bytes()
                assert len(re.findall(rb"/Type\s*/Page\b", exported)) == 1

            workbook = Path(__file__).resolve().parents[1] / "fixtures" / "table-import.xlsx"
            shutil.copyfile(workbook, directory / "types.xlsx")
            options = {"path": "types.xlsx", "sheet": "Types", "name": "Typed", "mixed": True}
            before = len(tool("list_regions")["regions"])
            tool("import_csv", range="B2:E4", error="ячейка B2: дата или время Excel", **options)
            tool("import_csv", range="B3", error="ячейка B3: ошибка Excel #DIV/0!", **options)
            assert len(tool("list_regions")["regions"]) == before
            imported = tool("import_csv", range="B4:E4", **options)
            typed = imported["region"]["region_id"]
            assert tool("export_csv", region_id=typed)["csv"] == '46364,"007","007",3\n'
            assert (directory / "types.xlsx").read_bytes() == workbook.read_bytes()

            process.stdin.close()
            assert process.wait(timeout=10) == 0
            assert not process.stderr.read()
        finally:
            if process.poll() is None:
                process.kill()


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without -O so assertions are enabled.")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--exchange-only", action="store_true", help="only run IO-02 and QA-04")
    mode.add_argument("--numerics-only", action="store_true", help="only run the A02 worksheet round trip")
    mode.add_argument("--symbolic-only", action="store_true", help="only run the A03 symbolic round trip")
    mode.add_argument("--pdf", action="store_true", help="also test real browser PDF export")
    args = parser.parse_args()
    executable = args.executable.resolve(strict=True)
    with TemporaryDirectory(prefix="list-mcp-check-") as scratch:
        check(executable, Path(scratch), args.pdf, args.exchange_only, args.numerics_only, args.symbolic_only)
    if args.symbolic_only:
        print("A03: exact symbolic results and domains survived XMCD reload.")
    elif args.numerics_only:
        print("A02: products, differentiation, integrals, box optimization and ODEs passed.")
    elif args.exchange_only:
        print("IO-02 and QA-04 passed.")
    else:
        print("MCP stdio: required tools, 3 resources, calculations and file round trip passed.")
    if args.pdf:
        print("MCP PDF export passed.")
