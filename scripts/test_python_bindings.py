#!/usr/bin/env python3
"""Python-side tests for the `pyo3` feature (src/python.rs).

Builds the crate as a Python extension for the interpreter running this script
(`cargo rustc --lib --crate-type cdylib --features pyo3`, PYO3_PYTHON = this
interpreter), imports it as `alice_font` and checks each binding against values
computed here independently of the crate (the wire layouts are written out with
`struct`, the licence hash is FNV-1a 64 written out below, f32 arithmetic is
rounded with `struct`), so a binding that returns the wrong field, order or
width fails.

The extension is built in the debug profile on purpose: debug assertions make
pyo3 abort on a misaligned pyclass (contents aligned above CPython's 16 bytes),
which a release build would run as silent undefined behaviour (src/python.rs
also asserts the alignment of every pyclass at compile time).

Usage: python3 scripts/test_python_bindings.py
Exit 1 when the build fails, when a test fails or when no test ran.
"""

from __future__ import annotations

import importlib.util
import math
import os
import pathlib
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
MODULE = None  # set by load_module()


def f32(x: float) -> float:
    """Round a Python float to the nearest f32."""
    return struct.unpack("<f", struct.pack("<f", x))[0]


def fnv1a64(data: bytes) -> int:
    h = 0xCBF29CE484222325
    for b in data:
        h ^= b
        h = (h * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def pack_params(fields: list[float]) -> bytes:
    return struct.pack("<10f", *fields)


def build_extension() -> pathlib.Path:
    env = dict(os.environ)
    env["PYO3_PYTHON"] = sys.executable
    target_dir = pathlib.Path(env.get("CARGO_TARGET_DIR", ROOT / "target"))
    cmd = ["cargo", "rustc", "--lib", "--crate-type", "cdylib", "--features", "pyo3"]
    profile = "debug"
    if sys.platform == "darwin":
        # the interpreter provides the Python symbols at import time; maturin passes the same
        # two arguments (a dependency's build script cannot add link arguments to this cdylib)
        cmd += ["--", "-C", "link-arg=-undefined", "-C", "link-arg=dynamic_lookup"]
    print("+", " ".join(cmd), f"(PYO3_PYTHON={sys.executable})", flush=True)
    subprocess.run(cmd, cwd=ROOT, env=env, check=True)
    out = target_dir / profile
    for name in ("libalice_font.so", "libalice_font.dylib", "alice_font.dll"):
        if (out / name).is_file():
            return out / name
    raise SystemExit(f"no extension library found in {out}")


def load_module(lib: pathlib.Path, workdir: pathlib.Path):
    suffix = ".pyd" if sys.platform == "win32" else ".so"
    dest = workdir / f"alice_font{suffix}"
    shutil.copyfile(lib, dest)
    spec = importlib.util.spec_from_file_location("alice_font", dest)
    if spec is None or spec.loader is None:
        raise SystemExit(f"cannot load {dest}")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class MetaFontParamsTests(unittest.TestCase):
    FIELDS = [0.6, 1.1, 0.25, 0.3, 0.1, 0.5, 0.7, 0.82, 0.2, 0.4]

    def make(self, fields=None):
        return MODULE.MetaFontParams(*(fields or self.FIELDS))

    def test_encode_is_ten_little_endian_f32_in_declared_order(self):
        self.assertEqual(bytes(self.make().encode()), pack_params(self.FIELDS))

    def test_keyword_defaults_match_the_signature(self):
        defaults = [0.45, 1.0, 0.0, 0.15, 0.0, 0.52, 0.72, 0.80, 0.22, 0.3]
        self.assertEqual(bytes(MODULE.MetaFontParams().encode()), pack_params(defaults))
        p = MODULE.MetaFontParams(roundness=0.9, weight=0.1)
        expect = list(defaults)
        expect[0], expect[9] = 0.1, 0.9
        self.assertEqual(bytes(p.encode()), pack_params(expect))

    def test_decode_round_trips_and_getters_read_the_fields(self):
        p = MODULE.MetaFontParams.decode(pack_params(self.FIELDS))
        self.assertEqual(bytes(p.encode()), pack_params(self.FIELDS))
        got = [p.weight, p.width, p.serif, p.contrast, p.slant]
        self.assertEqual(got, [f32(v) for v in self.FIELDS[:5]])

    def test_decode_rejects_other_lengths(self):
        for n in (0, 39, 41):
            with self.subTest(n=n), self.assertRaises(ValueError):
                MODULE.MetaFontParams.decode(bytes(n))

    def test_lerp_endpoints_and_midpoint(self):
        a = self.make()
        other = [0.2, 0.9, 0.0, 0.1, 0.0, 0.45, 0.65, 0.75, 0.25, 0.1]
        b = self.make(other)
        self.assertEqual(bytes(a.lerp(b, 0.0).encode()), pack_params(self.FIELDS))
        self.assertEqual(bytes(a.lerp(b, 1.0).encode()), pack_params(other))
        mid = [f32(f32(f32(x) * 0.5) + f32(f32(y) * 0.5)) for x, y in zip(self.FIELDS, other)]
        self.assertEqual(bytes(a.lerp(b, 0.5).encode()), pack_params(mid))

    def test_stroke_half_width_formula(self):
        p = self.make()
        expect = f32(f32(0.01) + f32(f32(self.FIELDS[0]) * f32(0.08)))
        self.assertEqual(p.stroke_half_width(), expect)

    def test_presets_are_distinct_and_valid(self):
        names = ["sans_regular", "sans_bold", "serif_regular", "serif_italic", "mono_regular", "display_heavy"]
        encodings = {bytes(getattr(MODULE.MetaFontParams, n)().encode()) for n in names}
        self.assertEqual(len(encodings), len(names))
        bold = MODULE.MetaFontParams.sans_bold()
        regular = MODULE.MetaFontParams.sans_regular()
        self.assertGreater(bold.weight, regular.weight)
        self.assertNotEqual(MODULE.MetaFontParams.serif_italic().slant, 0.0)

    def test_repr_names_the_fields(self):
        self.assertTrue(repr(self.make()).startswith("MetaFontParams(weight=0.600, width=1.100"))


class GlyphTests(unittest.TestCase):
    def setUp(self):
        self.gen = MODULE.GlyphGenerator(MODULE.MetaFontParams.sans_regular())

    def test_tile_size_and_data_length(self):
        n = MODULE.glyph_sdf_size()
        g = self.gen.generate(ord("A"))
        self.assertEqual(g.size, n)
        data = g.data()
        self.assertEqual(len(data), n * n)
        self.assertTrue(all(math.isfinite(v) for v in data))

    def test_generate_char_matches_generate_on_the_first_byte(self):
        a = self.gen.generate(ord("A")).data()
        self.assertEqual(self.gen.generate_char("A").data(), a)
        self.assertEqual(self.gen.generate_char("AB").data(), a)
        self.assertNotEqual(self.gen.generate(ord("O")).data(), a)

    def test_generate_char_rejects_empty(self):
        with self.assertRaises(ValueError):
            self.gen.generate_char("")

    def test_inside_agrees_with_the_sign_of_sample(self):
        g = self.gen.generate(ord("H"))
        inside = 0
        for i in range(17):
            for j in range(17):
                u, v = i / 16, j / 16
                d = g.sample(u, v)
                self.assertEqual(g.is_inside(u, v), d < 0.0, (u, v, d))
                inside += d < 0.0
        self.assertGreater(inside, 0)
        self.assertGreater(g.advance, 0.0)


class LicenseTests(unittest.TestCase):
    def setUp(self):
        self.params = MODULE.MetaFontParams.sans_regular()
        self.encoded = bytes(self.params.encode())

    def test_parametric_free_layout(self):
        lic = MODULE.FontLicense.parametric_free(self.params)
        wire = bytes(lic.encode())
        self.assertEqual(len(wire), 32)
        self.assertEqual(struct.unpack_from("<Q", wire, 8)[0], fnv1a64(self.encoded))
        self.assertEqual(struct.unpack_from("<I", wire, 16)[0], 0)
        self.assertEqual(struct.unpack_from("<H", wire, 24)[0], 0x03FF)
        self.assertEqual(wire[28], 4)
        self.assertEqual(wire[29], 0x3F)
        self.assertTrue(lic.is_parametric_free())

    def test_game_title_layout(self):
        lic = MODULE.FontLicense.for_game_title(self.params, 0xDEADBEEF, 0x05)
        wire = bytes(lic.encode())
        self.assertEqual(struct.unpack_from("<Q", wire, 8)[0], fnv1a64(self.encoded))
        self.assertEqual(struct.unpack_from("<I", wire, 16)[0], 0xDEADBEEF)
        self.assertEqual(wire[28], 1)
        self.assertEqual(wire[29], 0x05)
        self.assertFalse(lic.is_parametric_free())


class StyleTests(unittest.TestCase):
    def test_rgba_length_and_effects_differ(self):
        g = MODULE.GlyphGenerator(MODULE.MetaFontParams.sans_bold()).generate(ord("A"))
        n = MODULE.glyph_sdf_size()
        plain = MODULE.style_glyph_default(g)
        neon = MODULE.style_glyph_neon(g)
        self.assertEqual(len(plain), n * n * 4)
        self.assertEqual(len(neon), n * n * 4)
        self.assertNotEqual(plain, neon)
        self.assertTrue(any(v > 0.0 for v in plain[3::4]))


def main() -> int:
    global MODULE
    print(f"python {sys.version.split()[0]} ({sys.executable})", flush=True)
    lib = build_extension()
    with tempfile.TemporaryDirectory() as tmp:
        MODULE = load_module(lib, pathlib.Path(tmp))
        suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
        result = unittest.TextTestRunner(verbosity=2).run(suite)
    if result.testsRun == 0:
        print("no test ran", file=sys.stderr)
        return 1
    print(f"python bindings: {result.testsRun} tests, {len(result.failures)} failures, {len(result.errors)} errors")
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    sys.exit(main())
