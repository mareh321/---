
import json
import math
import subprocess
import argparse
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

parser = argparse.ArgumentParser(description="Check ODE examples from Mathcad 15 QuickSheets.")
parser.add_argument("bin_directory", type=Path)
parser.add_argument("--quicksheets", type=Path, required=True)
args = parser.parse_args()
bin_dir = args.bin_directory.resolve(strict=True)
base = args.quicksheets.resolve(strict=True)
source = base / "Calculus_DEs/odeqs3.xmcd"

def exact_pde(x,t):
    # Fourier coefficients after u=exp(x-t/4)*y, y_t=y_xx/4.
    def integral(k):
        return (1-(-1)**k*math.exp(-6))/(1+(k*math.pi/6)**2)
    if t==0:
        return math.sin(math.pi*x/6)+.5*math.sin(math.pi*x/2)
    return math.exp(x-t/4)*sum(
        (integral(n-1)-integral(n+1)+.5*(integral(n-3)-integral(n+3)))/6
        *math.sin(n*math.pi*x/6)*math.exp(-t*(n*math.pi/12)**2)
        for n in range(1,151))


def check_native_pde(tool, base, work):
    import hashlib
    for name, field, refs in [
        ("PDE","u",[.0802808893081991,.505429018035282,.619686128612914,0,.998571515573197]),
        ("wave","w",[.0477454649917341,.0339035267572032,.729740355308658,0,.479295943568385]),
    ]:
        path = base / "Calculus_DEs" / (name+".xmcd")
        original = hashlib.sha256(path.read_bytes()).digest()
        tool("open_sheet",path=str(path),discard_unsaved=True)
        tool("set_precision",precision=15)
        def sample(x,t):
            result = tool("eval_expr", expression=f"{field}({x},{t}) =",use_current_sheet=True)
            return float(result["value"])
        points = [(.1,.2),(1,1),(3,.5),(0,.2),(1,0)]
        values = [sample(x,t) for x,t in points]
        expected = [exact_pde(x,t) if name=="PDE" else math.sin(x/2)*math.cos(1.5*t)
                    for x,t in points]
        native_error = max(abs(a-b) for a,b in zip(values,refs))
        error = max(abs(a-b) for a,b in zip(values,expected))
        print(name,values,"Mathcad delta",native_error,"analytic delta",error)
        assert native_error < .002 and error < (1e-4 if name=="PDE" else 1e-10)
        if name=="PDE":
            xml = path.read_text(encoding="utf-8-sig")
            root = ET.fromstring(xml)
            region = root.find(".//{*}region[@region-id='1396']")
            count = region.find(".//{*}real")
            assert float(count.text)==50
            count.text = "100"
            copy = Path(work)/"pde-fine.xmcd"
            ET.ElementTree(root).write(copy, encoding="utf-8",xml_declaration=True)
            tool("open_sheet",path=copy.name,discard_unsaved=True)
            tool("set_precision",precision=15)
            fine = abs(sample(.1,.2)-expected[0])
            print("PDE at (.1,.2), refined error",fine)
            assert fine < abs(values[0]-expected[0])/10
        assert hashlib.sha256(path.read_bytes()).digest()==original


def reference_lorenz(samples):
    # Independent fixed-grid reference for the first second of the
    # installed worksheet's three-component system.
    def rhs(state):
        x, y, z = state
        return (8*(y-x), 30*x+y-x*z, x*y-8*z/3)

    def advance(state, change, step):
        return tuple(v + step*d for v, d in zip(state, change))

    h = 0.0001
    state = (-1., 0., 1.)
    wanted = {sample*100: sample for sample in samples}
    checks = {}
    for step in range(1, max(wanted) + 1):
        a = rhs(state)
        b = rhs(advance(state, a, h/2))
        c = rhs(advance(state, b, h/2))
        d = rhs(advance(state, c, h))
        slope = tuple((q + 2*r + 2*s + u)/6 for q,r,s,u in zip(a,b,c,d))
        state = advance(state, slope, h)
        if step in wanted:
            checks[wanted[step]] = state
    return checks
with tempfile.TemporaryDirectory(prefix="list-calculus-") as work:
    with subprocess.Popen([bin_dir / "list-mcp.exe"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8", cwd=work) as server:
        req_id = 0

        def send(method, params=None, notify=False):
            global req_id
            req_id += 1
            data = {"jsonrpc": "2.0", "method": method, "params": params or {}}
            if not notify:
                data["id"] = req_id
            server.stdin.write(json.dumps(data) + "\n")
            server.stdin.flush()
            if not notify:
                reply = json.loads(server.stdout.readline())
                assert reply.get("id") == req_id and "error" not in reply, reply
                return reply["result"]

        def tool(name, **args):
            payload = send("tools/call", {"name": name, "arguments": args})
            assert not payload.get("isError"), payload
            return json.loads(payload["content"][0]["text"])

        send("initialize", {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "calculus-check", "version": "1"}})
        send("notifications/initialized", notify=True)
        def table(region_id):
            data = tool("export_csv", region_id=region_id, format="prn")["csv"]
            return [tuple(map(float, line.split())) for line in data.splitlines()]

        import hashlib
        original = hashlib.sha256(source.read_bytes()).digest()
        status = tool("open_sheet", path=str(source))
        solution = table("455")
        rkadapt = table("406")
        time_column = table("408")
        assert len(solution) == len(rkadapt) == len(time_column) == 1001
        assert all(len(row) == 4 for row in solution) and solution[0] == (0., -1., 0., 1.)
        assert all(row[0] == time[0] and math.isclose(row[0], index/100, abs_tol=1e-14)
                   for index, (row, time) in enumerate(zip(solution, time_column)))
        references = reference_lorenz([10, 50, 100])
        error = max(abs(a-b) for index, ref in references.items() for a,b in zip(solution[index][1:],ref))
        assert error < 2e-5, error
        assert max(abs(a-b) for row1,row2 in zip(solution,rkadapt) for a,b in zip(row1,row2)) < 1e-7

        def function_value(name, t):
            result = tool("eval_expr", expression=f"{name}({t}) =", use_current_sheet=True)
            return float(result["value"])

        tool("set_precision", precision=15)
        expected_start = [-1., 0., 1.]
        for name,value in zip(("f","g","h1"), expected_start):
            assert function_value(name, 0) == value
        for offset,name in enumerate(("f","g","h1"),1):
            interpolated = (solution[10][offset] + solution[11][offset])/2
            actual = function_value(name, 0.105)
            assert math.isclose(actual, interpolated, abs_tol=1e-9, rel_tol=1e-9), (name,actual,interpolated)
        # First segment of each published component, including projected slots.
        def check_events():
            for col, name in enumerate(("f", "g", "h1"), 1):
                a, b = solution[0][col], solution[1][col]
                assert a != b
                level = (a + b) / 2
                result = tool("eval_expr", expression=f"ode_event({name}, {level}) =", use_current_sheet=True)
                assert math.isclose(float(result["value"]), 0.005, abs_tol=1e-10), result

        check_events()
        tool("export_xmcd", path="native-solution-copy.xmcd")
        tool("open_sheet", path="native-solution-copy.xmcd")
        assert table("455") == solution
        check_events()
        print("First level reached in all three Odesolve components at t=0.005 before and after reload.")
        assert function_value("h1", 0) == 1
        assert hashlib.sha256(source.read_bytes()).digest() == original
        print(f"Full native Mathcad 15 worksheet: solution 1001x4, all three functions, interpolation and XMCD round trip passed. Independent reference max error {error:.3g}.")
        ws = "{http://schemas.mathsoft.com/worksheet30}"
        ml = "{http://schemas.mathsoft.com/math30}"
        ET.register_namespace("", ws[1:-1])
        ET.register_namespace("ml", ml[1:-1])
        source = base / "Applications/dampharm.xmcd"
        original = hashlib.sha256(source.read_bytes()).digest()
        native = ET.parse(source)
        assert any(node.get("method") == "radau" for node in native.iter(ml + "Odesolve"))
        tool("open_sheet", path=str(source))
        tool("set_precision", precision=15)
        for t in (0., 0.125, 1., 1.5, 3.25, 6.):
            expected = (1 + t) * math.exp(-t)
            actual = function_value("disp", t)
            assert math.isclose(actual, expected, abs_tol=4e-6, rel_tol=4e-6), (t, actual, expected)
        tool("export_xmcd", path="damped-copy.xmcd")
        tool("open_sheet", path="damped-copy.xmcd")
        assert abs(function_value("disp", 1.5) - 2.5 * math.exp(-1.5)) < 1e-8
        assert hashlib.sha256(source.read_bytes()).digest() == original
        print("Original Mathcad 15 damped oscillator: native Radau, six analytic points and XMCD round trip passed.")

        def region(index, math_xml):
            return f'<region region-id="{index}" top="{index * 24}"><math>{math_xml}</math></region>'

        def equation(primes, point, value):
            derivative = "y" + "'" * primes
            return f"<m:apply><m:equal/><m:apply><m:id>{derivative}</m:id>{point}</m:apply><m:real>{value}</m:real></m:apply>"

        parts = [region(1, "<m:id>Given</m:id>"),
                 region(2, equation(5, "<m:id>t</m:id>", 0))]
        for order, value in enumerate((1, 2, 0, 0, 24)):
            parts.append(region(3 + order, equation(order, "<m:real>0</m:real>", value)))
        parts.append(region(8, '<m:define><m:id>polynomial</m:id><m:apply><m:Odesolve method="fixed"/><m:id>t</m:id><m:real>1</m:real><m:real>20</m:real></m:apply></m:define>'))
        xml = '<worksheet xmlns="' + ws[1:-1] + '" xmlns:m="' + ml[1:-1] + '"><regions>' + ''.join(parts) + '</regions></worksheet>'
        (Path(work) / "fifth-order.xmcd").write_text(xml, encoding="utf-8")
        tool("open_sheet", path="fifth-order.xmcd")
        assert math.isclose(function_value("polynomial", 1), 4., abs_tol=1e-9)
        assert math.isclose(function_value("polynomial", 0.5), 2.0625, abs_tol=1e-9)
        print("Fifth-order equation verified against the analytic polynomial.")
        source = base / "Calculus_DEs/coupling_matrix.xmcd"
        original = hashlib.sha256(source.read_bytes()).digest()
        tool("open_sheet", path=str(source))
        solution = table("646")
        assert len(solution) == 1001 and solution[0] == (0., 1., 0., 0.), solution[:1]
        assert solution[-1][0] == 40000.
        assert all(abs(sum(row[1:]) - 1.) < 3e-8 for row in solution)
        # Integrate the reduced Robertson system independently up to t=40
        # on a much finer fixed grid. y2 is determined by conservation.
        y0, y1 = 1., 0.
        h = 0.0002
        def kinetics(a, b):
            transfer = 10000*b*(1-a-b) - 0.04*a
            return transfer, -transfer - 3e7*b*b
        for _ in range(200000):
            a, b = kinetics(y0, y1)
            c, d = kinetics(y0 + a*h/2, y1 + b*h/2)
            e, f = kinetics(y0 + c*h/2, y1 + d*h/2)
            g, j = kinetics(y0 + e*h, y1 + f*h)
            y0 += h*(a + 2*c + 2*e + g)/6
            y1 += h*(b + 2*d + 2*f + j)/6
        reference = (y0, y1, 1-y0-y1)
        assert all(abs(a - b) < 5e-5 for a,b in zip(solution[1][1:],reference)), (solution[1], reference)
        tool("export_xmcd", path="coupling-copy.xmcd")
        tool("open_sheet", path="coupling-copy.xmcd")
        assert table("646") == solution
        assert hashlib.sha256(source.read_bytes()).digest() == original
        print("Original coupling_matrix.xmcd: 1001 rows, mass balance, reference at t=40 and XMCD round trip passed.")
        native_xml = '<worksheet xmlns="http://schemas.mathsoft.com/worksheet30"\n              xmlns:m="http://schemas.mathsoft.com/math30"><regions>\n            <region region-id="1" top="1"><math><m:id>Given</m:id></math></region>\n            <region region-id="2" top="2"><math><m:apply><m:equal/>\n              <m:apply><m:id>x\'</m:id><m:id>t</m:id></m:apply>\n              <m:apply><m:neg/><m:apply><m:id>x</m:id><m:id>t</m:id></m:apply></m:apply>\n            </m:apply></math></region>\n            <region region-id="3" top="3"><math><m:apply><m:equal/>\n              <m:apply><m:id>z</m:id><m:id>t</m:id></m:apply>\n              <m:apply><m:pow/><m:apply><m:id>x</m:id><m:id>t</m:id></m:apply><m:real>2</m:real></m:apply>\n            </m:apply></math></region>\n            <region region-id="4" top="4"><math><m:apply><m:equal/><m:apply><m:id>x</m:id><m:real>0</m:real></m:apply><m:real>1</m:real></m:apply></math></region>\n            <region region-id="5" top="5"><math><m:apply><m:equal/><m:apply><m:id>z</m:id><m:real>0</m:real></m:apply><m:real>1</m:real></m:apply></math></region>\n            <region region-id="6" top="6"><math><m:define>\n              <m:matrix rows="2" cols="1"><m:id>g</m:id><m:id>f</m:id></m:matrix>\n              <m:apply><m:Odesolve method="fixed"/><m:sequence>\n                <m:matrix rows="2" cols="1"><m:id>z</m:id><m:id>x</m:id></m:matrix>\n                <m:id>t</m:id><m:real>1</m:real><m:real>100</m:real>\n              </m:sequence></m:apply>\n            </m:define></math></region>\n            <region region-id="7" top="7"><math><m:eval><m:apply><m:id>f</m:id><m:real>1</m:real></m:apply></m:eval></math></region>\n            <region region-id="8" top="8"><math><m:eval><m:apply><m:id>g</m:id><m:real>1</m:real></m:apply></m:eval></math></region>\n            <region region-id="9" top="9"><math><m:eval><m:real>42</m:real></m:eval></math></region>\n          </regions></worksheet>'
        (Path(work) / "native-index-one.xmcd").write_text(native_xml, encoding="utf-8")
        tool("open_sheet", path="native-index-one.xmcd")
        result = table("6")
        assert len(result) == 101 and result[0] == (0., 1., 1.)
        assert max(abs(z - x*x) for _,z,x in result) < 1e-8
        assert abs(result[-1][2]-math.exp(-1)) < 1e-8
        tool("export_xmcd", path="native-index-one-copy.xmcd")
        tool("open_sheet", path="native-index-one-copy.xmcd")
        assert table("6") == result
        print("Native Given/Odesolve index-one worksheet: automatic Radau, both states, and XMCD round trip passed.")

        initial = Path(__file__).resolve().parents[1] / "fixtures/dae-initial.xmcd"
        tool("open_sheet", path=str(initial))
        result = table("6")
        assert len(result) == 101 and result[0] == (0., 4., 2.), result[0]
        assert max(abs(z - x*x) for _,z,x in result) < 1e-8
        assert abs(result[-1][2]-2*math.exp(-1)) < 1e-8
        tool("export_xmcd", path="dae-initial-copy.xmcd")
        tool("open_sheet", path="dae-initial-copy.xmcd")
        assert table("6") == result
        midpoint_error = function_value("g", 0.005) - function_value("f", 0.005)**2
        assert abs(midpoint_error) < 1e-10, midpoint_error
        for t in (0.001, 0.045, 0.333, 0.999):
            assert abs(function_value("g", t) - function_value("f", t)**2) < 1e-10
        crossing = tool("eval_expr", expression="ode_event(g, 3.96, -1) =", use_current_sheet=True)
        event_time = float(crossing["value"])
        assert 0 < event_time < 0.01 and abs(function_value("g", event_time)-3.96) < 1e-10
        print(f"Between-node constraint residual at t=0.005: {midpoint_error:.9g}")
        print("Missing z(0) recovered as 4, all 101 nodes and XMCD reload passed.")

        # Add w = z + x. Leave z(0) unknown and pin w(0) in two variants.
        coupled = initial.read_text(encoding="utf-8").replace(
            '<m:matrix rows="2" cols="1"><m:id>g', '<m:matrix rows="3" cols="1"><m:id>h</m:id><m:id>g'
        ).replace(
            '<m:matrix rows="2" cols="1"><m:id>z', '<m:matrix rows="3" cols="1"><m:id>w</m:id><m:id>z'
        )
        constraint = """<region region-id="10" top="200"><math><m:apply><m:equal/>
          <m:apply><m:id>w</m:id><m:id>t</m:id></m:apply>
          <m:apply><m:plus/><m:apply><m:id>z</m:id><m:id>t</m:id></m:apply>
          <m:apply><m:id>x</m:id><m:id>t</m:id></m:apply></m:apply>
          </m:apply></math></region>"""
        for fixed in (None, 6, 7):
            condition = "" if fixed is None else f"""<region region-id="5" top="300">
              <math><m:apply><m:equal/><m:apply><m:id>w</m:id><m:real>0</m:real></m:apply>
              <m:real>{fixed}</m:real></m:apply></math></region>"""
            marker = '<region region-id="6"'
            case = Path(work) / f"coupled-{fixed}.xmcd"
            case.write_text(coupled.replace(marker, constraint + condition + marker), encoding="utf-8")
            tool("open_sheet", path=case.name)
            if fixed == 7:
                failed = tool("get_region", region_id="6")
                assert "согласовать" in str(failed), failed
                assert tool("get_region", region_id="9")["value"] == "42"
            else:
                rows = table("6")
                assert rows[0] == (0., 6., 4., 2.), rows[0]
                assert max(abs(w-z-x) for _,w,z,x in rows) < 1e-8
                for t in (0.005, 0.875):
                    x = function_value("f", t)
                    assert abs(function_value("g", t)-x*x) < 1e-10
                    assert abs(function_value("h", t)-x*x-x) < 1e-10
        print("Coupled constraints: two unknowns, one fixed, and inconsistent explicit data passed.")

        source = base / "Calculus_DEs/pendulum.xmcd"
        original = hashlib.sha256(source.read_bytes()).digest()
        tool("open_sheet", path=str(source))
        first, second = table("1499"), table("1531")
        assert len(first) == len(second) == 1001
        for i, (row, other) in enumerate(zip(first, second)):
            t, x, y, force = row
            assert len(other) == 4 and max(abs(a-b) for a,b in zip(row,other)) < 1e-8
            assert abs(t-i/10) < 1e-10
            assert abs(x*x+y*y-1) < 1e-10
            # Energy conservation gives v² = 1 - 2g(y+1), F = v² - gy.
            assert abs(force-(1-9.81*(3*y+2))) < 1e-6, (i,row)
        tool("set_precision", precision=15)
        for region, ref in [("1583",.3151656584704),("1593",-.315042873283476),
                            ("1595",.32063120333174128)]:
            actual = float(tool("get_region",region_id=region)["value"])
            print("Mathcad 15 pendulum",region,actual,"delta",actual-ref)
            assert abs(actual-ref) < 2e-6
        # The differentiated equation in 1531 drifts in Mathcad at default TOL.
        # Compare short runs directly and check the long run independently.
        tight = {
            .1: (.0982152252412712,-.99516522341154,10.6677116470401),
            .55: (.31217662666514,-.950033172677796,9.33947537878099),
            1: (.00951541738706531,-.999954773664385,10.8086673612605),
            10: (-.0936298715745036,-.995607046010012,10.6807159361053),
            100: (-.0574881190211778,-.998345268007463,10.7613384083745),
        }
        # Fixed-grid RK4, independent of both native interpolation and List's
        # adaptive step doubling. Check the grid refinement at every probe.
        def reference_circle(steps):
            q, w, h = 0., 1., 1/steps
            values = {}
            wanted = {round(t*steps):t for t in tight}
            def acceleration(angle):
                return -9.81*math.sin(angle)
            for i in range(1,100*steps+1):
                a = acceleration(q)
                b = acceleration(q+h*w/2)
                c = acceleration(q+h*(w+h*a/2)/2)
                d = acceleration(q+h*(w+h*b/2))
                q += h*(w+h*(a+b+c)/6)
                w += h*(a+2*b+2*c+d)/6
                if i in wanted:
                    values[wanted[i]] = (math.sin(q),-math.cos(q),w*w+9.81*math.cos(q))
            return values
        coarse, fine = reference_circle(1000), reference_circle(2000)
        for t, reference in [
            (.1, (.0982143123240926,-.995163067323311,10.6677791469815)),
            (.55,(.31218067581939,-.950029274356822,9.3394130142901)),
            (1, (.00951569971731871,-.999951585875835,10.8086683731542)),
            (10,(-.0936270761411666,-.995615339189686,10.6806071323356)),
            (100,(-.0323884819369704,-1.0010938814208,10.7744075164531)),
        ]:
            actual = tuple(function_value(f,t) for f in ("x","y","F"))
            delta = max(abs(a-b) for a,b in zip(actual,reference))
            print("Pendulum 1531",t,actual,"max delta",delta)
            assert delta < (.026 if t==100 else .001)
            # t=.55 lies between output nodes. Mathcad interpolates F there
            # with a larger error even when convergence-tolerance is 1e-8.
            for j, value in enumerate(actual):
                assert abs(value-tight[t][j]) < (.0004 if t==.55 and j==2 else 2e-5)
                assert abs(coarse[t][j]-fine[t][j]) < 1e-8
                assert abs(value-fine[t][j]) < 1e-6, (t,j,value,fine[t][j])
        assert hashlib.sha256(source.read_bytes()).digest() == original
        fixture = Path(__file__).resolve().parents[1] / "fixtures/dae-pendulum-unsupported.xmcd"
        tool("open_sheet", path=str(fixture), discard_unsaved=True)
        tool("export_xmcd", path="circle-copy.xmcd")
        tool("open_sheet", path="circle-copy.xmcd")
        from decimal import Decimal, localcontext
        from pendulum_reference import solution as pendulum
        rows = table("10")
        assert len(rows) == 11
        tool("set_precision", precision=15)
        with localcontext() as context:
            context.prec = 60
            for i,(t,x,y,z) in enumerate(rows):
                assert abs(t-i/10)<1e-12
                ref = pendulum(Decimal(i)/10,192)
                assert max(abs(a-float(b)) for a,b in zip((x,y,z),ref)) < 1e-8
            ref = pendulum(Decimal("0.55"),192)
            for name,v in zip(("f","g","h"),ref):
                assert abs(function_value(name,.55)-float(v)) < 1e-8
            event = tool("eval_expr", expression=f"ode_event(g, {float(ref[1])}) =", use_current_sheet=True)
            assert abs(float(event["value"])-.55) < 1e-8, event
        print("Both Mathcad pendulum blocks, Taylor reference, interpolation and event passed.")
        fixture = Path(__file__).resolve().parents[1] / "fixtures/ode-event.xmcd"
        tool("open_sheet", path=str(fixture), discard_unsaved=True)
        tool("export_xmcd", path="events-copy.xmcd")
        tool("open_sheet", path="events-copy.xmcd")
        for region, expected in [(5, 0.375), (6, 0.375), (8, 1.), (10, 1.75)]:
            actual = tool("get_region", region_id=str(region))
            assert float(actual["value"]) == expected, actual
        for region in ("7", "9"):
            actual = tool("get_region", region_id=region)
            assert "не достигнут" in str(actual), actual
        print("Saved event expressions: direction, endpoint, missed levels, and independent result passed.")
        # Mathcad 15, COM 14.1.5.594. See docs/HANDOFF.md, release 0.6.79.
        refs = Path(__file__).resolve().parents[1] / "fixtures/mathcad15-ode-reference"
        source = base / "Calculus_DEs/odeqs1.xmcd"
        original = hashlib.sha256(source.read_bytes()).digest()
        tool("open_sheet", path=str(source))
        tool("set_precision", precision=15)

        def number(region):
            data = tool("get_region", region_id=str(region))
            return float(data["value"])

        expected = [tuple(map(float, line.split())) for line in
                    (refs / "adams.tsv").read_text(encoding="ascii").splitlines()]
        actual = table("197")
        assert len(actual) == len(expected) == 1001 and all(len(row) == 2 for row in actual)
        dt, dy = [max(abs(a[j]-b[j]) for a,b in zip(actual, expected)) for j in (0,1)]
        assert dt < 1e-10 and dy < 1e-5, (dt, dy)
        assert abs(number(325) - 1.79779423003536) < 5e-5 and number(330) == number(325)
        print(f"Native Adams 1001 rows: max time error {dt:.3g}, state error {dy:.3g}")

        # Inject probes only into a temporary copy. Keep the original solution blocks.
        raw = source.read_text(encoding="utf-8-sig")
        points = ("0", "0.125", "1.234", "5", "15", "25")
        probes = []
        for fn in ("y", "yk05", "yk10", "fy"):
            op = f"<ml:id>{fn}</ml:id>"
            if fn == "fy":
                op = f"<ml:apply>{op}<ml:real>0.5</ml:real></ml:apply>"
            for t in points:
                i = len(probes)
                probes.append(f'<region region-id="{1000+i}" left="36" top="{4000+45*i}">'
                              f'<math><ml:eval><ml:apply fixity="prefix">{op}<ml:parens>'
                              f'<ml:real>{t}</ml:real></ml:parens></ml:apply></ml:eval></math></region>')
        assert raw.count("</regions>") == 1
        path = Path(work) / "probe-odeqs1.xmcd"
        path.write_text(raw.replace("</regions>", "".join(probes)+"</regions>"), encoding="utf-8")
        tool("open_sheet", path=path.name, discard_unsaved=True)
        tool("set_precision", precision=15)
        expected = [float(line.split()[1]) for line in
                    (refs / "samples.tsv").read_text(encoding="ascii").splitlines()]
        assert len(expected) == len(probes) == 24
        samples = [number(1000+i) for i in range(24)]
        assert samples[:6] == samples[12:18] and samples[6:12] == samples[18:]
        error = max(abs(a-b) for a,b in zip(samples, expected))
        assert error < 5e-5, error
        tool("export_xmcd", path="prefix-copy.xmcd")
        tool("open_sheet", path="prefix-copy.xmcd")
        assert samples == [number(1000+i) for i in range(24)]
        assert hashlib.sha256(source.read_bytes()).digest() == original
        print(f"Native Odesolve: 24 samples, nested calls and reload passed, max error {error:.3g}")
        check_native_pde(tool,base,work)
        server.stdin.close()
        assert server.wait(timeout=10) == 0
