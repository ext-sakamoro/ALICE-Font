// C entry of tools/ios-bench (see src/lib.rs): per take 7 doubles
// [parse_ms, first_glyph_ms, total_ms, glyphs, checksum, field_ms, field_sum]
#include <stddef.h>
#include <stdint.h>
int32_t alice_font_bench_page(uint32_t takes, uint32_t reps, double *out, size_t out_len);
