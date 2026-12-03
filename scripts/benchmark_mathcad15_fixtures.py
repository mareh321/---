"""Generate equal numerical inputs and use each application's own chart format."""

from copy import deepcopy
import math
import xml.etree.ElementTree as ET

WS = "{http://schemas.mathsoft.com/worksheet30}"
ML = "{http://schemas.mathsoft.com/math30}"
LIST = "{urn:list-rs:worksheet}"
ET.register_namespace("", WS[1:-1])
ET.register_namespace("ml", ML[1:-1])
ET.register_namespace("list", LIST[1:-1])

def element(kind, value=None, children=(), **attrs):
    result = ET.Element(kind, attrs)
    result.text = value
    result.extend(children)
    return result

def number(n):
    return element(ML + "real", format(n, ".12g"))

def name(s):
    return element(ML + "id", s, **{"{http://www.w3.org/XML/1998/namespace}space": "preserve"})

def apply(operator, *args):
    return element(ML + "apply", children=(element(ML + operator), *args))

def define(n, expr):
    return element(ML + "define", children=(name(n), expr))

def matrix(rows, cols, f):
    return element(ML + "matrix", children=(number(f(r,c)) for c in range(cols) for r in range(rows)),
                   rows=str(rows), cols=str(cols))

def new_sheet(template):
    root = deepcopy(template)
    for tag in ("regions","binaryContent","rendering"):
        for child in root.findall(WS + tag):
            root.remove(child)
    return root, ET.SubElement(root, WS + "regions")

def region(regions, content, tag=""):
    seq = len(regions) + 1
    top = 24 * seq
    attrs = {"region-id":str(seq),"left":"12","top":str(top),"width":"300","height":"18",
             "align-x":"12","align-y":str(top),"tag":tag}
    return element(WS + "region", children=(content,), **attrs)

def add(regions, expr, tag=""):
    regions.append(region(regions, element(WS + "math", children=(expr,)), tag))

def save(root, output, title):
    ET.ElementTree(root).write(output / (title + ".xmcd"), encoding="UTF-8", xml_declaration=True)

def native_chart(root, regions, source, region_id):
    orig = ET.parse(source).getroot()
    ns = orig.tag.split("}")[0] + "}"
    chart = deepcopy(next(r for r in orig.iter(ns+"region") if r.get("region-id")==region_id))
    for node in chart.iter():
        node.tag = node.tag.replace("worksheet20}", "worksheet30}").replace("math20}", "math30}")
    for child in list(chart):
        if child.tag not in (WS+"plot", WS+"component"):
            chart.remove(child)
    item_ids = {n.get("item-idref") for n in chart.iter() if n.get("item-idref")}
    binary = ET.SubElement(root, WS+"binaryContent")
    for item in orig.iter(ns+"item"):
        if item.get("item-id") in item_ids:
            binary.append(element(WS+"item", item.text, **item.attrib))
    assert len(binary) == len(item_ids) == 1
    chart.attrib.update({"region-id":str(len(regions)+1),"top":"120","align-y":"120",
                         "left":"12","align-x":"12","width":"390","height":"255",
                         "is-protected":"false","tag":"benchplot"})
    regions.append(chart)
    return chart


def generate(template_path, samples, output):
    """Create common formula data and per-application chart descriptions."""
    template = ET.parse(template_path).getroot()
    root, regions = new_sheet(template)
    add(regions, define("n", number(2)), "bench_input")
    add(regions, define("p", apply("mult", name("n"), number(2))), "bench_edit")
    for i in range(510):
        add(regions, define("v"+str(i), apply("plus", name("p") if i < 6 else number(i), number(i+1))))
    save(root, output, "formulas")

    root, regions = new_sheet(template)
    add(regions, define("matrixsource", element(ML + "apply", children=(name("identity"), number(256)))))
    add(regions, define("matrixscaled", apply("mult", name("matrixsource"), number(2))))
    add(regions, define("matrixcheck", apply("indexer", name("matrixscaled"),
        element(ML + "sequence", children=(number(255), number(255))))))
    add(regions, element(ML + "eval", children=(name("matrixcheck"),)))
    save(root, output, "array")

    root, regions = new_sheet(template)
    add(regions, define("x", matrix(2000, 1, lambda r,c: r*0.006)))
    add(regions, define("y", matrix(2000, 1, lambda r,c: math.sin(r*0.006))))
    chart = native_chart(root, regions, samples / "tutorial/Features/feat_04a.xmcd", "4073")
    save(root, output, "plot2d-native")
    chart.find(WS+"plot").attrib.pop("item-idref")
    root.remove(root.find(WS+"binaryContent"))
    root.find(WS+"pointReleaseData").append(element(LIST+"chart", region=chart.get("region-id"),
        mode="vectors", x="x", y="y"))
    save(root, output, "plot2d-list")

    root, regions = new_sheet(template)
    add(regions, define("S", matrix(40,40,lambda r,c: math.sin(r*0.21)*math.cos(c*0.19))))
    chart = native_chart(root, regions, samples / "Visualization/surfrot.xmcd", "241")
    save(root, output, "plot3d-native")
    chart.remove(chart.find(WS+"component"))
    chart.append(element(WS+"plot"))
    root.remove(root.find(WS+"binaryContent"))
    root.find(WS+"pointReleaseData").append(element(LIST+"plot3d", region=chart.get("region-id"),
        mode="surface", source="matrix", matrix="S", grid="40", yaw="38", pitch="30"))
    save(root, output, "plot3d-list")
