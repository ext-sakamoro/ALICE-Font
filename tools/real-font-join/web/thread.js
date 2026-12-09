// the build on a fresh background thread (web/background.js): resolves with what that thread posts back
export const onBackgroundThread = () => new Promise((res) => {
  const t = new Worker('./background.js', { type: 'module' });
  t.onmessage = (e) => { t.terminate(); res(e.data); };
  t.onerror = (e) => { t.terminate(); res({ ok: false, err: String(e.message) }); };
  t.postMessage(null);
});
