// runs the same build off the page's main thread and posts the result back
import { run } from './run.js';
self.onmessage = async () => { try { self.postMessage({ ok: true, r: await run() }); } catch (err) { self.postMessage({ ok: false, err: String(err) }); } };
