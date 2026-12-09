// variants of the field loop for the engine-tier questions: each runs 3 times and every time is kept
// (1st vs 3rd = warm-up), the wasm loop as one function and as a small kernel, many short calls,
// and the JS loop with nested arrays and with typed arrays; pkg picks the wasm build (with / without simd128)
function jsNested(reps) {
  const N = 64, S = 64, pts = [];
  for (let k = 0; k <= S; k++) { const a = (k * 2 * Math.PI) / S; pts.push([0.5 + 0.35 * Math.cos(a), 0.5 + 0.35 * Math.sin(a)]); }
  let sum = 0;
  for (let rep = 0; rep < reps; rep++) for (let r = 0; r < N; r++) for (let c = 0; c < N; c++) {
    const px = (c + 0.5) / N, py = (r + 0.5) / N;
    let best = Infinity;
    for (let k = 0; k < S; k++) {
      const [ax, ay] = pts[k], [bx, by] = pts[k + 1], dx = bx - ax, dy = by - ay;
      const t = Math.min(1, Math.max(0, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)));
      const qx = ax + t * dx - px, qy = ay + t * dy - py;
      best = Math.min(best, qx * qx + qy * qy);
    }
    sum += Math.sqrt(best);
  }
  return sum;
}
function jsTyped(reps) {
  const N = 64, S = 64, xs = new Float64Array(S + 1), ys = new Float64Array(S + 1);
  for (let k = 0; k <= S; k++) { const a = (k * 2 * Math.PI) / S; xs[k] = 0.5 + 0.35 * Math.cos(a); ys[k] = 0.5 + 0.35 * Math.sin(a); }
  let sum = 0;
  for (let rep = 0; rep < reps; rep++) for (let r = 0; r < N; r++) for (let c = 0; c < N; c++) {
    const px = (c + 0.5) / N, py = (r + 0.5) / N;
    let best = Infinity;
    for (let k = 0; k < S; k++) {
      const ax = xs[k], ay = ys[k], dx = xs[k + 1] - ax, dy = ys[k + 1] - ay;
      let t = ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy);
      t = t < 0 ? 0 : t > 1 ? 1 : t;
      const qx = ax + t * dx - px, qy = ay + t * dy - py, d = qx * qx + qy * qy;
      if (d < best) best = d;
    }
    sum += Math.sqrt(best);
  }
  return sum;
}
const time = (f) => { const t = performance.now(); const v = f(); return [performance.now() - t, v]; };
export async function tiers(pkg, reps) {
  const m = await import(`./${pkg}/real_font_join.js`);
  await m.default();
  const rows = {};
  const run = (name, f) => { rows[name] = []; for (let i = 0; i < 3; i++) { const [ms, v] = time(f); rows[name].push({ ms, sum: v }); } };
  run('wasm_one_function', () => m.bench_field(reps));
  run('wasm_kernel', () => m.bench_field_kernel(reps));
  run('wasm_short_calls', () => { let s = 0; for (let i = 0; i < reps; i++) s += m.bench_field(1); return s; });
  run('js_nested_arrays', () => jsNested(reps));
  run('js_typed_arrays', () => jsTyped(reps));
  return { pkg, reps, rows };
}
