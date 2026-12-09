"""Test fonts for alice-sfnt (tests/fonts/), made here from drawn shapes: no third-party font data.

    uv run -q --no-project --with fonttools python3 crates/alice-sfnt/tests/fonts/make_test_fonts.py [--only transform]

quad.ttf   TrueType: A (triangle, lines), O (four quadratic arcs), space (empty), comp (composite: A moved and
           scaled by 1/2, plus O), cmap formats 4 + 12 (U+1F600 -> O) + 14 (A+VS1 default, O+VS1 -> comp)
cubic.otf  CFF: A (lines), O (four cubic arcs), space
cubic2.otf CFF2: the same glyphs as cubic.otf
pair.ttc   a collection of quad.ttf and cubic.otf
transform.ttf TrueType composites beyond a 1/2 scale: rot (A rotated 30 degrees and moved), skew (A sheared in x
           by 1/4 of y), nest (a composite of `inner`, itself A scaled by 1/2 and moved, scaled again by 3/4 and
           moved, plus rot), and a short hmtx: the last two glyphs share one advance, so numberOfHMetrics is less
           than the glyph count and their advance is the last entry's

head.created / head.modified are pinned (HEAD_TIME) and fontTools is told not to stamp the save time, so running
the script again writes the same bytes; `--only transform` writes transform.ttf alone.

The outlines the tests expect are the shapes drawn below, written out in tests/oracle.rs by hand.
"""
import io
from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.t2CharStringPen import T2CharStringPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTCollection, TTFont

OUT = Path(__file__).resolve().parent
NAMES = {"familyName": "AliceSfntTest", "styleName": "Regular"}
METRICS = {".notdef": (500, 0), "A": (600, 20), "O": (700, 40), "space": (250, 0), "comp": (800, 0)}


def draw_a(pen):
    pen.moveTo((20, 0))
    pen.lineTo((300, 700))
    pen.lineTo((580, 0))
    pen.closePath()


def draw_o_quad(pen):
    pen.moveTo((350, 0))
    pen.qCurveTo((660, 0), (660, 350))
    pen.qCurveTo((660, 700), (350, 700))
    pen.qCurveTo((40, 700), (40, 350))
    pen.qCurveTo((40, 0), (350, 0))
    pen.closePath()


def draw_o_cubic(pen):
    pen.moveTo((350, 0))
    pen.curveTo((520, 0), (660, 160), (660, 350))
    pen.curveTo((660, 540), (520, 700), (350, 700))
    pen.curveTo((180, 700), (40, 540), (40, 350))
    pen.curveTo((40, 160), (180, 0), (350, 0))
    pen.closePath()


def common(fb, order, cmap, uvs=None):
    fb.setupCharacterMap(cmap, uvs=uvs)
    fb.setupHorizontalMetrics({g: METRICS[g] for g in order})
    fb.setupHorizontalHeader(ascent=800, descent=-200)
    fb.setupNameTable(NAMES)
    fb.setupOS2()
    fb.setupPost()


def quad() -> TTFont:
    order = [".notdef", "A", "O", "space", "comp"]
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder(order)
    glyphs = {}
    for name, draw in ((".notdef", draw_a), ("A", draw_a), ("O", draw_o_quad), ("space", None)):
        pen = TTGlyphPen(None)
        if draw:
            draw(pen)
        glyphs[name] = pen.glyph()
    pen = TTGlyphPen(glyphs)
    pen.addComponent("A", (0.5, 0, 0, 0.5, 100, 50))
    pen.addComponent("O", (1, 0, 0, 1, 0, 0))
    glyphs["comp"] = pen.glyph()
    fb.setupGlyf(glyphs)
    cmap = {ord("A"): "A", ord("O"): "O", ord(" "): "space", 0x1F600: "O", ord("C"): "comp"}
    common(fb, order, cmap, uvs=[(ord("A"), 0xFE00, None), (ord("O"), 0xFE00, "comp")])
    return fb.font


def cff(cff2: bool) -> TTFont:
    order = [".notdef", "A", "O", "space"]
    fb = FontBuilder(1000, isTTF=False)
    fb.setupGlyphOrder(order)
    strings = {}
    for name, draw in ((".notdef", draw_a), ("A", draw_a), ("O", draw_o_cubic), ("space", None)):
        pen = T2CharStringPen(None if cff2 else METRICS[name][0], None, CFF2=cff2)
        if draw:
            draw(pen)
        strings[name] = pen.getCharString()
    if cff2:
        fb.setupCFF2(strings)
    else:
        fb.setupCFF("AliceSfntTest-Regular", {"FullName": "AliceSfntTest Regular"}, strings, {})
    common(fb, order, {ord("A"): "A", ord("O"): "O", ord(" "): "space"})
    return fb.font


TRANSFORM_METRICS = {".notdef": (500, 0), "A": (600, 20), "rot": (900, 0), "skew": (800, 0), "inner": (500, 0),
                     "nest": (1000, 0), "tail1": (444, 0), "tail2": (444, 0)}


def transform() -> TTFont:
    order = [".notdef", "A", "rot", "skew", "inner", "nest", "tail1", "tail2"]
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder(order)
    glyphs = {}
    for name in (".notdef", "A", "tail1", "tail2"):
        pen = TTGlyphPen(None)
        draw_a(pen)
        glyphs[name] = pen.glyph()
    c30, s30 = 0.8660254037844386, 0.5
    for name, parts in (
        ("rot", [("A", (c30, s30, -s30, c30, 300, 100))]),
        ("skew", [("A", (1, 0, 0.25, 1, 50, 0))]),
        ("inner", [("A", (0.5, 0, 0, 0.5, 100, 50))]),
    ):
        pen = TTGlyphPen(glyphs)
        for g, t in parts:
            pen.addComponent(g, t)
        glyphs[name] = pen.glyph()
    pen = TTGlyphPen(glyphs)
    pen.addComponent("inner", (0.75, 0, 0, 0.75, 200, 80))
    pen.addComponent("rot", (1, 0, 0, 1, 0, 0))
    glyphs["nest"] = pen.glyph()
    fb.setupGlyf(glyphs)
    fb.setupCharacterMap({ord("A"): "A", ord("R"): "rot", ord("S"): "skew", ord("I"): "inner", ord("N"): "nest",
                          ord("x"): "tail1", ord("y"): "tail2"})
    fb.setupHorizontalMetrics({g: TRANSFORM_METRICS[g] for g in order})
    fb.setupHorizontalHeader(ascent=800, descent=-200)
    fb.setupNameTable(NAMES)
    fb.setupOS2()
    fb.setupPost()
    return fb.font


def check_transform(data: bytes):
    # the properties the font is for, read back from the compiled bytes
    f = TTFont(io.BytesIO(data))
    assert f["hhea"].numberOfHMetrics < f["maxp"].numGlyphs, "hmtx is not short"
    comps = {c.glyphName: c for c in f["glyf"]["rot"].components}
    assert comps["A"].transform[0][1] != 0, "rot has no rotation"
    assert f["glyf"]["inner"].isComposite() and "inner" in [c.glyphName for c in f["glyf"]["nest"].components]


# 2026-01-01 00:00:00 in the head table's epoch (seconds since 1904-01-01), a fixed date for reproducible bytes
HEAD_TIME = 3850070400


def save(font, name) -> bytes:
    font["head"].created = HEAD_TIME
    font["head"].modified = HEAD_TIME
    font.recalcTimestamp = False
    buf = io.BytesIO()
    font.save(buf)
    (OUT / name).write_bytes(buf.getvalue())
    return buf.getvalue()


def main():
    import sys
    t = save(transform(), "transform.ttf")
    check_transform(t)
    if sys.argv[1:] == ["--only", "transform"]:
        print("transform.ttf", len(t))
        return
    q = save(quad(), "quad.ttf")
    c = save(cff(False), "cubic.otf")
    save(cff(True), "cubic2.otf")
    ttc = TTCollection()
    ttc.fonts = [TTFont(io.BytesIO(q)), TTFont(io.BytesIO(c))]
    for f in ttc.fonts:
        f.recalcTimestamp = False
    buf = io.BytesIO()
    ttc.save(buf)
    (OUT / "pair.ttc").write_bytes(buf.getvalue())
    for p in sorted(OUT.glob("*.tt[fc]")) + sorted(OUT.glob("*.otf")):
        print(p.name, p.stat().st_size)


if __name__ == "__main__":
    main()
