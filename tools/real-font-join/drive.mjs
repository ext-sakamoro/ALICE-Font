// usage: node drive.mjs <main|background> <cpu throttle rate> [browser]  (or REAL_FONT_JOIN_BROWSER)  -> one JSON line, exit 1 unless the
// build passed and gave LETTER_CHECKSUM (src/lib.rs); run ./build_web.sh first. `background` runs the build
// off the page's main thread; CDP's CPU throttling applies to pages only, so that run takes rate 1 only
import { createServer } from 'node:http'; import { spawn } from 'node:child_process';
import { readFileSync, existsSync, mkdtempSync, rmSync } from 'node:fs'; import { join, extname } from 'node:path'; import { tmpdir, homedir } from 'node:os';
const [thread, rate] = [process.argv[2], Number(process.argv[3])];
if (!['main', 'background'].includes(thread) || !(rate >= 1) || (thread === 'background' && rate !== 1)) {
  console.error('usage: node drive.mjs <main|background> <cpu throttle rate >= 1; 1 for background> [browser]'); process.exit(2);
}
const ROOT = new URL('./', import.meta.url).pathname;
const EXPECT = Number(readFileSync(join(ROOT, 'src/lib.rs'), 'utf8').match(/LETTER_CHECKSUM: u64 = ([0-9_]+)/)[1].replaceAll('_', ''));
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm', '.ttf': 'font/ttf', '.txt': 'text/plain; charset=utf-8' };
const server = createServer((q, s) => { const p = new URL(q.url, 'http://x').pathname; const f = p.startsWith('/fixtures/') ? join(ROOT, p) : join(ROOT, 'web', p); if (!existsSync(f)) { s.writeHead(404); s.end(); return; } s.writeHead(200, { 'content-type': MIME[extname(f)] ?? 'application/octet-stream', 'cache-control': 'no-store' }); s.end(readFileSync(f)); });
await new Promise((r) => server.listen(0, '127.0.0.1', r));
// the browser: the argument, else REAL_FONT_JOIN_BROWSER, else a playwright headless shell (mac arm64 cache)
const BROWSER = process.argv[4] ?? process.env.REAL_FONT_JOIN_BROWSER ?? join(homedir(), 'Library/Caches/ms-playwright/chromium_headless_shell-1248/chrome-headless-shell-mac-arm64/chrome-headless-shell');
if (!existsSync(BROWSER)) { console.error(`no browser at ${BROWSER} (pass it as the 3rd argument or REAL_FONT_JOIN_BROWSER)`); process.exit(2); }
const profile = mkdtempSync(join(tmpdir(), 'real-font-join-'));
const child = spawn(BROWSER, ['--remote-debugging-port=0', `--user-data-dir=${profile}`, '--no-first-run', 'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'] });
process.on('exit', () => { try { child.kill('SIGKILL'); } catch {} try { rmSync(profile, { recursive: true, force: true }); } catch {} });
setTimeout(() => { console.log(JSON.stringify({ thread, rate, ok: false, err: 'hang' })); process.exit(1); }, 180000).unref();
const wsUrl = await new Promise((res) => { let b = ''; child.stderr.on('data', (d) => { b += d; const m = b.match(/DevTools listening on (ws:\/\/\S+)/); if (m) res(m[1]); }); });
const ws = new WebSocket(wsUrl); await new Promise((r) => (ws.onopen = r));
let id = 1; const pend = new Map(); const ev = [];
ws.onmessage = (e) => { const m = JSON.parse(e.data); if (m.id && pend.has(m.id)) { const p = pend.get(m.id); pend.delete(m.id); m.error ? p.j(new Error(m.error.message)) : p.r(m.result); } else ev.push(m); };
const send = (method, params = {}, sessionId) => new Promise((r, j) => { const i = id++; pend.set(i, { r, j }); ws.send(JSON.stringify({ id: i, method, params, sessionId })); });
const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
const { sessionId: S } = await send('Target.attachToTarget', { targetId, flatten: true });
await send('Emulation.setCPUThrottlingRate', { rate }, S);
await send('Page.navigate', { url: `http://127.0.0.1:${server.address().port}/index.html?thread=${thread}` }, S);
await new Promise((r) => setTimeout(r, 300));
const out = await send('Runtime.evaluate', { expression: 'window.result', awaitPromise: true, returnByValue: true }, S);
const v = out.result.value;
console.log(JSON.stringify({ thread, rate, ...(v?.ok ? v.r : { ok: false, err: v?.err }) }));
if (v?.ok && v.r.on_main_thread !== (thread === 'main')) { console.error(`asked for the ${thread} thread, the build ran ${v.r.on_main_thread ? 'on' : 'off'} the main thread`); process.exit(1); }
if (v?.ok && v.r.checksum !== EXPECT) { console.error(`checksum ${v.r.checksum} != LETTER_CHECKSUM ${EXPECT}`); process.exit(1); }
process.exit(v?.ok && v.r.glyphs > 0 ? 0 : 1);
