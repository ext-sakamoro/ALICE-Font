import init, { build_page } from './pkg/real_font_join.js';
export async function run() {
  const t0 = performance.now();
  await init();
  const init_ms = performance.now() - t0;
  const [font, text] = await Promise.all([
    fetch('./fixtures/letter-subset.ttf').then((r) => r.arrayBuffer()),
    fetch('./fixtures/letter.txt').then((r) => r.text()),
  ]);
  const r = build_page(new Uint8Array(font), text);
  return { on_main_thread: typeof document !== "undefined", init_ms, font_bytes: font.byteLength, parse_ms: r[0], first_glyph_ms: r[1], total_ms: r[2], glyphs: r[3], inside_texels: r[4], checksum: r[5], min_em: r[6] };
}
