"""Compare warm worksheet operations in an installed Mathcad 15 and a List release."""

import argparse
from collections import defaultdict
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
from queue import Queue
import re
import statistics
import struct
import subprocess
import time
from threading import Thread

from benchmark_mathcad15_fixtures import generate

ROOT = Path(__file__).resolve().parents[1]
CSCRIPT = Path(os.environ["WINDIR"]) / "SysWOW64" / "cscript.exe"
RUNS = 7


@contextmanager
def worker(args, encoding="utf-8"):
    process = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               encoding=encoding)
    replies = Queue()

    def collect():
        for line in process.stdout:
            replies.put(line)
        replies.put("")

    Thread(target=collect, daemon=True).start()
    try:
        yield process, replies
    finally:
        process.stdin.close()
        try:
            process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def transact(connection, line):
    process, replies = connection
    process.stdin.write(line + "\n")
    process.stdin.flush()
    reply = replies.get(timeout=90)
    assert reply, ("worker terminated", line)
    return reply.rstrip()


class Mathcad:
    def __init__(self, connection):
        self.connection = connection
        self.version = connection[1].get(timeout=90).strip()
        assert re.fullmatch(r"\d+(?:\.\d+)+", self.version), self.version

    def request(self, *args):
        reply = transact(self.connection, "\t".join(map(str, args)))
        assert not reply.startswith("error:"), (args, reply)
        return reply


class List:
    def __init__(self, connection):
        self.connection = connection
        process, _ = connection
        self.sequence = 0
        self.version = self.request("initialize", protocolVersion="2025-11-25",
            capabilities={}, clientInfo={"name":"perf-a12","version":"1"})["serverInfo"]["version"]
        process.stdin.write(json.dumps({"jsonrpc":"2.0","method":"notifications/initialized"})+"\n")
        process.stdin.flush()

    def request(self, method, **params):
        self.sequence += 1
        reply = transact(self.connection, json.dumps({"jsonrpc":"2.0","id":self.sequence,
                         "method":method,"params":params}))
        reply = json.loads(reply)
        assert reply["id"] == self.sequence and "error" not in reply, reply
        return reply["result"]

    def tool(self, name, **args):
        reply = self.request("tools/call", name=name, arguments=args)
        body = reply["content"][0]["text"]
        assert not reply.get("isError"), body
        return json.loads(body)

    def open(self, path):
        result = self.tool("open_sheet", path=str(path), discard_unsaved=True)
        assert result["summary"]["errors"] == 0, result["summary"]
        return result

    def number(self, index):
        return float(self.tool("get_region",index=index)["value"].replace(",", "."))


def measure(samples, key, func, *args, **kwargs):
    start = time.perf_counter_ns()
    result = func(*args, **kwargs)
    samples[key].append((time.perf_counter_ns()-start)/1_000_000)
    return result


def cli_full(cli, samples, key, path, check):
    result = subprocess.run([cli, path, "--once"], check=True,
                            capture_output=True, encoding="utf-8", timeout=30)
    match = re.search(r"Полный расчёт ([0-9.]+) мс",result.stdout)
    assert match and re.search(check,result.stdout,re.MULTILINE), result.stdout[-700:]
    samples[key].append(float(match.group(1)))


def native_image(path):
    img_links = re.findall(r"<img\b[^>]*\bsrc=\"([^\"]+)\"", path.read_text(encoding="latin1"), re.I)
    assert len(img_links) >= 2, (path, img_links)
    chart = path.parent / img_links[-1].replace("\\","/")
    png = chart.read_bytes()
    assert png[:8] == b"\x89PNG\r\n\x1a\n" and len(png)>3000, (chart,len(png))
    return struct.unpack(">II",png[16:24])


def run(bin_directory, mathcad_root, output, runs):
    scratch = output / time.strftime("run-%Y%m%d-%H%M%S")
    scratch.mkdir(parents=True)
    inputs = scratch / "inputs"
    inputs.mkdir()
    generate(ROOT / "fixtures/mathcad15-calculus.xmcd",
             mathcad_root / "Resource Center/EN/qsheet", inputs)
    cli = bin_directory / "list-rs.exe"
    formulas, array = [inputs / (stem + ".xmcd") for stem in ("formulas","array")]
    plot2d_native = inputs/"plot2d-native.xmcd"
    plot2d_list = inputs/"plot2d-list.xmcd"
    plot3d_native = inputs/"plot3d-native.xmcd"
    plot3d_list = inputs/"plot3d-list.xmcd"
    data = (formulas,array,plot2d_native,plot2d_list,plot3d_native,plot3d_list)
    hashes = {f.name: hashlib.sha256(f.read_bytes()).hexdigest() for f in data}
    all_samples = {}
    evidence = {}
    with worker([CSCRIPT,"//nologo",Path(__file__).with_suffix(".vbs")],"oem") as mcproc:
        native = Mathcad(mcproc)
        with worker([bin_directory / "list-mcp.exe"]) as lproc:
            listed = List(lproc)
            for cycle in range(runs + 1):
                native_samples, list_samples = defaultdict(list), defaultdict(list)
                # Alternate execution order to distribute warm-cache and system noise.
                for side in (("Mathcad","List") if cycle % 2 == 0 else ("List","Mathcad")):
                    if side == "Mathcad":
                        measure(native_samples,"open",native.request,"open",formulas)
                        native.request("prepare")
                        assert float(native.request("value","p").replace(",",".")) == 4
                        measure(native_samples,"full",native.request,"full")
                        measure(native_samples,"incremental",native.request,"input",5)
                        assert float(native.request("value","p").replace(",",".")) == 10
                        assert float(native.request("value","v5").replace(",",".")) == 16
                        measure(native_samples,"edit",native.request,"edit",3)
                        assert float(native.request("value","p").replace(",",".")) == 15
                        native.request("close")
                        native.request("open",formulas)
                        report = scratch/f"mathcad-{cycle}-formulas.html"
                        measure(native_samples,"html",native.request,"html",report)
                        assert report.stat().st_size>1000
                        native.request("close")
                        native.request("open",array)
                        measure(native_samples,"array",native.request,"full")
                        assert re.search(r"<result[^>]*>\s*<ml:real>2</ml:real>", native.request("evaluation"))
                        native.request("close")
                        for metric, file in (("plot2d",plot2d_native),("plot3d",plot3d_native)):
                            native.request("open",file)
                            native.request("full")
                            report = scratch/f"mathcad-{cycle}-{metric}.html"
                            measure(native_samples,metric,native.request,"html",report)
                            evidence[f"Mathcad {metric} PNG width and height"] = native_image(report)
                            native.request("close")
                    else:
                        measure(list_samples,"open",listed.open,formulas)
                        assert listed.number(2) == 4
                        cli_full(cli, list_samples,"full",formulas,r"v5 = 10$")
                        updated = measure(list_samples,"incremental",listed.tool,"set_input",index=1,value=5)
                        assert not updated["errors"] and listed.number(2)==10 and listed.number(8)==16
                        evidence["List incremental formulas"] = updated["recalculated"]
                        changed = measure(list_samples,"edit",listed.tool,"edit_formula",index=2,formula="p := n*3")
                        assert not changed["errors"] and listed.number(2)==15
                        listed.open(formulas)
                        report = scratch/f"list-{cycle}-formulas.html"
                        measure(list_samples,"html",listed.tool,"export_report",path=str(report))
                        assert report.stat().st_size>1000
                        cli_full(cli, list_samples,"array",array,r"matrixcheck = 2$")
                        for metric,file,marker in (("plot2d",plot2d_list,"polyline"),("plot3d",plot3d_list,"polygon")):
                            opened = listed.open(file)
                            assert opened["summary"]["plots_"+metric[-2:]] == 1, opened["summary"]
                            report = scratch/f"list-{cycle}-{metric}.html"
                            measure(list_samples,metric,listed.tool,"export_report",path=str(report))
                            text = report.read_text(encoding="utf-8")
                            found = re.findall(r"<"+marker+r"\b[^>]*\bpoints=\"([^\"]+)\"", text)
                            assert found, (report, marker)
                            count = sum(len(points.split()) for points in found) if metric == "plot2d" else len(found)
                            assert count == (2000 if metric=="plot2d" else 1521), (report,metric,count)
                            evidence[f"List {metric} vertices or facets"] = count
                if cycle > 0:
                    for side, samples in (("Mathcad",native_samples),("List",list_samples)):
                        for key, values in samples.items():
                            all_samples.setdefault(side,{}).setdefault(key,[]).extend(values)
                print(f"Finished cycle {cycle} of {runs} (0 is warm-up)", flush=True)
    assert hashes == {f.name: hashlib.sha256(f.read_bytes()).hexdigest() for f in data}
    payload = {"runs": runs, "warmups":1,"versions":{"Mathcad":native.version,"List":listed.version},
               "inputs_sha256":hashes,"validation":evidence,"samples_ms":all_samples}
    (scratch/"measurements.json").write_text(json.dumps(payload,indent=2)+"\n", encoding="utf-8")
    print(scratch)
    for name in all_samples["Mathcad"]:
        print(name,*[(side,round(statistics.median(t[name]),3),round(min(t[name]),3),round(max(t[name]),3))
                     for side,t in all_samples.items()])

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True, help="directory with List CLI and MCP executables")
    parser.add_argument("--output", type=Path, required=True, help="directory for generated inputs, reports and samples")
    parser.add_argument("--mathcad-root", type=Path,
                        default=Path(r"C:/Program Files (x86)/Mathcad/Mathcad 15"))
    parser.add_argument("--runs", type=int, default=RUNS, help="timed cycles after one warm-up")
    options = parser.parse_args()
    if options.runs < 1:
        parser.error("--runs must be positive")
    run(options.bin.resolve(), options.mathcad_root.resolve(), options.output.resolve(), options.runs)
