// serves web/ (and fixtures/) to a phone on the same network and checks what web/phone.html posts back:
// each take must build all glyphs on the thread it was asked for and give LETTER_CHECKSUM (src/lib.rs)
// usage: node phone_serve.mjs [port]   (run ./build_web.sh first; open http://<this machine>:<port>/phone.html)
// exit 0 when 3 main + 3 background takes all pass, 1 on any failure, 2 when no result arrives in 10 min
import { createServer } from 'node:http';
import { readFileSync, existsSync, writeFileSync } from 'node:fs';
import { join, extname } from 'node:path';
const ROOT = new URL('./', import.meta.url).pathname;
const EXPECT = Number(readFileSync(join(ROOT, 'src/lib.rs'), 'utf8').match(/LETTER_CHECKSUM: u64 = ([0-9_]+)/)[1].replaceAll('_', ''));
// what build_page builds: each distinct char that is not white space (Rust char::is_whitespace; \s covers the letter's)
const GLYPHS = new Set([...readFileSync(join(ROOT, 'fixtures/letter.txt'), 'utf8')].filter((c) => !/\s/u.test(c))).size;
const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.wasm': 'application/wasm', '.ttf': 'font/ttf', '.txt': 'text/plain; charset=utf-8' };
const takes = [];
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
  const n = (t) => takes.filter((v) => v.thread === t).length;
  if (n('main') !== 3 || n('background') !== 3) { console.error(`takes: main ${n('main')}, background ${n('background')} (want 3 + 3)`); bad++; }
  if (process.env.PHONE_RESULTS) writeFileSync(process.env.PHONE_RESULTS, JSON.stringify(takes));
  console.log(bad ? `FAIL: ${bad} failing` : `PASS: 6 takes, checksum ${EXPECT}, ${GLYPHS} glyphs each`);
  process.exit(bad ? 1 : 0);
}
setTimeout(() => { console.error('no complete result in 10 min'); process.exit(2); }, 600000).unref();
server.listen(Number(process.argv[2] ?? 8765), '0.0.0.0', () => console.log(`serving on port ${server.address().port}`));
