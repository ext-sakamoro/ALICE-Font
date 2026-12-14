// ALICE-Font — runs a page written by the `lattice_texture_parity` example in headless Chromium and checks it
//
//   node examples/lattice_texture_parity/run.mjs <page.html> [swiftshader|vulkan|gl-egl] [--hardware]
//
// The page is loaded once as written, which must log `parity: … PASS`, then once per mutant (`?mutant=per-row+1`,
// `per-row-1`, `row`, `contour-block`: a wrong uLatticePerRow, the row term of the block address dropped, and a
// glyph's first contour taken as glyphIdx x 24, the old per-glyph block), each of which must
// log `parity: mutant …, … FAIL`. A page that logs no `parity:` line, an error, or a result other than the one
// required fails the run (exit 1). `--hardware` also fails the run when the renderer is a software one
// (SwiftShader, llvmpipe), so a GPU run cannot pass on a fallback. The back end is ANGLE's (`--use-angle=`),
// SwiftShader by default.
//
// Playwright is not a dependency of the crate: install it where the runner is run (`npm i playwright` and
// `npx playwright install chromium`), or point PLAYWRIGHT at its `index.mjs`.
//
// SPDX-License-Identifier: LicenseRef-Proprietary
// Author: Moroya Sakamoto

import { pathToFileURL } from "node:url";
import { resolve } from "node:path";

const args = process.argv.slice(2);
const hardware = args.includes("--hardware");
const [page, backend = "swiftshader"] = args.filter((a) => a !== "--hardware");
if (!page) {
  console.error("usage: run.mjs <page.html> [swiftshader|vulkan|gl-egl] [--hardware]");
  process.exit(2);
}
const { chromium } = await import(process.env.PLAYWRIGHT || "playwright");
const flags =
  backend === "swiftshader"
    ? ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"]
    : [`--use-angle=${backend}`, "--ignore-gpu-blocklist", "--enable-gpu"];
if (backend === "vulkan") flags.push("--enable-features=Vulkan", "--use-vulkan");

const url = pathToFileURL(resolve(page)).href;
const runs = [
  ["", "PASS"],
  ["per-row+1", "FAIL"],
  ["per-row-1", "FAIL"],
  ["row", "FAIL"],
  ["contour-block", "FAIL"],
];
const browser = await chromium.launch({ args: flags });
let bad = 0;
for (const [mutant, want] of runs) {
  const tab = await browser.newPage();
  let line = "";
  let error = "";
  tab.on("console", (m) => {
    const t = m.text();
    if (!t.startsWith("parity:")) return;
    if (m.type() === "error") error = t;
    else line = t;
  });
  tab.on("pageerror", (e) => (error = error || String(e)));
  await tab.goto(mutant ? `${url}?mutant=${encodeURIComponent(mutant)}` : url);
  for (let i = 0; i < 1200 && !line && !error; i++) await tab.waitForTimeout(500);
  const renderer = await tab.evaluate(() => {
    const gl = document.createElement("canvas").getContext("webgl2");
    const ext = gl && gl.getExtension("WEBGL_debug_renderer_info");
    return (ext && gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)) || "";
  });
  await tab.close();
  const m = /, (PASS|FAIL)/.exec(line);
  const named = mutant ? line.startsWith(`parity: mutant ${mutant},`) : !line.startsWith("parity: mutant");
  // an unnamed renderer counts as software: a GPU run must show which GPU drew it
  const software = !renderer || /swiftshader|llvmpipe|software/i.test(renderer);
  const ok = !error && m && named && m[1] === want && !(hardware && software);
  console.log(`${ok ? "ok  " : "BAD "} ${mutant || "page"} (want ${want}): ${error || line.split(" first at")[0] || "no parity line"} | ${renderer}`);
  if (!ok) bad++;
}
await browser.close();
process.exit(bad ? 1 : 0);
