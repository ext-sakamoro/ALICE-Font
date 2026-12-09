// serves web/ (and fixtures/) to a phone on the same network and checks what web/phone.html posts back:
// each take must build all glyphs on the thread it was asked for and give LETTER_CHECKSUM (src/lib.rs)
// usage: node phone_serve.mjs [port]   (run ./build_web.sh first; open http://<this machine>:<port>/phone.html,
//   or /tier.html for the engine-tier variants of the field loop: web/pkg and web/pkg-simd)
// exit 0 when 3 main + 3 background takes and 3 bench takes (same sum in wasm and JS) all pass, 1 on any failure, 2 when no result arrives in 10 min
import { createServer } from 'node:http';
import { readFileSync, existsSync, writeFileSync } from 'node:fs';
import { join, extname } from 'node:path';
const ROOT = new URL('./', import.meta.url).pathname;
const EXPECT = Number(readFileSync(join(ROOT, 'src/lib.rs'), 'utf8').match(/LETTER_CHECKSUM: u64 = ([0-9_]+)/)[1].replaceAll('_', ''));
// what build_page builds: each distinct char that is not white space (Rust char::is_whitespace; \s covers the letter's)
const GLYPHS = new Set([...readFileSync(join(ROOT, 'fixtures/letter.txt'), 'utf8')].filter((c) => !/\s/u.test(c))).size;
const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.wasm': 'application/wasm', '.ttf': 'font/ttf', '.txt': 'text/plain; charset=utf-8' };
const takes = [];
const benches = [];
const tiers = [];
let bad = 0;
const server = createServer((q, s) => {
  const p = new URL(q.url, 'http://x').pathname;
  if (q.method === 'POST' && p === '/result') {
    let body = '';
    q.on('data', (c) => { body += c; });
    q.on('end', () => {
      s.writeHead(204); s.end();
      const v = JSON.parse(body);
      if (v.ua) { console.log(JSON.stringify({ ua: v.ua })); return; }
      if (v.done) { finish(); return; }
      if (v.tier) {
        // web/tier.html: every variant computes the same total; one far from the others skipped work
        const all = v.rows ? Object.entries(v.rows).flatMap(([k, r]) => r.map((x) => [k, x.sum])) : [];
        const ref = all.length ? all[0][1] : NaN;
        const off = all.filter(([, x]) => !(Math.abs(x - ref) <= 1e-3 * Math.abs(ref)));
        const why = v.err ?? (all.length !== 15 ? `rows ${all.length} != 15` : off.length ? `sums differ: ${JSON.stringify(off)}` : null);
        if (why) bad++;
        tiers.push(v);
        const ms = v.rows ? Object.fromEntries(Object.entries(v.rows).map(([k, r]) => [k, r.map((x) => Math.round(x.ms * 10) / 10)])) : {};
        console.log(JSON.stringify({ tier: v.pkg, pass: !why, ...(why ? { why } : {}), reps: v.reps, ms }));
        return;
      }
      if (v.bench) {
        // the two loops compute the same sum (f32 in wasm, f64 in JS): a different sum means one skipped work
        const why = !(Math.abs(v.wasm_sum - v.js_sum) <= 1e-3 * v.js_sum) ? `sums differ: wasm ${v.wasm_sum}, js ${v.js_sum}` : null;
        if (why) bad++;
        benches.push(v);
        console.log(JSON.stringify({ bench: v.take, pass: !why, ...(why ? { why } : {}), reps: v.reps, wasm_ms: v.wasm_ms, js_ms: v.js_ms, wasm_over_js: v.wasm_ms / v.js_ms }));
        return;
      }
      const why = !v.ok ? v.err : v.r.checksum !== EXPECT ? `checksum ${v.r.checksum} != ${EXPECT}` : v.r.glyphs !== GLYPHS ? `glyphs ${v.r.glyphs} != ${GLYPHS}`
        : v.r.on_main_thread !== (v.thread === 'main') ? `asked for ${v.thread}, ran ${v.r.on_main_thread ? 'on' : 'off'} the main thread` : null;
      if (why) bad++;
      takes.push(v);
      console.log(JSON.stringify({ thread: v.thread, take: v.take, pass: !why, ...(why ? { why } : {}), ...(v.r ?? {}) }));
    });
    return;
  }
  const f = p.startsWith('/fixtures/') ? join(ROOT, p) : join(ROOT, 'web', p === '/' ? '/phone.html' : p);
  if (!existsSync(f)) { s.writeHead(404); s.end(); return; }
  s.writeHead(200, { 'content-type': MIME[extname(f)] ?? 'application/octet-stream', 'cache-control': 'no-store' });
  s.end(readFileSync(f));
});
function finish() {
  if (tiers.length) {
    if (tiers.length !== 2) { console.error(`tier posts ${tiers.length} (want 2: pkg, pkg-simd)`); bad++; }
    if (process.env.PHONE_RESULTS) writeFileSync(process.env.PHONE_RESULTS, JSON.stringify({ tiers }));
    console.log(bad ? `FAIL: ${bad} failing` : 'PASS: 2 tier posts, 5 variants x 3 runs each, sums agree');
    process.exit(bad ? 1 : 0);
  }
  const n = (t) => takes.filter((v) => v.thread === t).length;
  if (n('main') !== 3 || n('background') !== 3 || benches.length !== 3) { console.error(`takes: main ${n('main')}, background ${n('background')}, bench ${benches.length} (want 3 + 3 + 3)`); bad++; }
  if (process.env.PHONE_RESULTS) writeFileSync(process.env.PHONE_RESULTS, JSON.stringify({ takes, benches }));
  console.log(bad ? `FAIL: ${bad} failing` : `PASS: 6 takes, checksum ${EXPECT}, ${GLYPHS} glyphs each; 3 bench takes`);
  process.exit(bad ? 1 : 0);
}
setTimeout(() => { console.error('no complete result in 10 min'); process.exit(2); }, 600000).unref();
server.listen(Number(process.argv[2] ?? 8765), '0.0.0.0', () => console.log(`serving on port ${server.address().port}`));
