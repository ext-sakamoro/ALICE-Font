// the same loop as bench_field (src/lib.rs) in plain JS (f64), timed next to the wasm one
import init, { bench_field } from './pkg/real_font_join.js';
function benchFieldJs(reps) {
  const N = 64, S = 64, pts = [];
  for (let k = 0; k <= S; k++) { const a = (k * 2 * Math.PI) / S; pts.push([0.5 + 0.35 * Math.cos(a), 0.5 + 0.35 * Math.sin(a)]); }
  let sum = 0;
  for (let rep = 0; rep < reps; rep++) {
    for (let r = 0; r < N; r++) {
      for (let c = 0; c < N; c++) {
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
    }
  }
  return sum;
}
export async function bench(reps) {
  await init();
  bench_field(1); benchFieldJs(1); // compile and tier up once before timing
  let t = performance.now(); const wasm_sum = bench_field(reps); const wasm_ms = performance.now() - t;
  t = performance.now(); const js_sum = benchFieldJs(reps); const js_ms = performance.now() - t;
  return { reps, wasm_ms, js_ms, wasm_sum, js_sum };
}
