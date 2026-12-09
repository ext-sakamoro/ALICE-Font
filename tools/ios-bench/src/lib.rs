//! One C entry that times real-font-join's page build (the 76 distinct chars of the letter fixture from
//! its outline subset) and its field loop natively, for the same numbers the browser page reports.
//!
//! `alice_font_bench_page(takes, reps, out, out_len)` writes, per take, 7 doubles:
//! `[parse_ms, first_glyph_ms, total_ms, glyphs, checksum, field_ms, field_sum]`, so `out_len` must be at
//! least `7 * takes`. Returns 0, -1 for a bad argument, -2 when the page does not build, -3 when the
//! checksum is not the one every other target gives (real_font_join::LETTER_CHECKSUM).

use std::time::Instant;

const FONT: &[u8] = include_bytes!("../../real-font-join/fixtures/letter-subset.ttf");
const LETTER: &str = include_str!("../../real-font-join/fixtures/letter.txt");

/// the values of one take, or the code the C entry returns
pub fn take(reps: u32) -> Result<[f64; 7], i32> {
    let t0 = Instant::now();
    let b = real_font_join::build_page(FONT, LETTER, || t0.elapsed().as_secs_f64() * 1000.0)
        .map_err(|_| -2)?;
    if b.checksum != real_font_join::LETTER_CHECKSUM {
        return Err(-3);
    }
    let t = Instant::now();
    let sum = real_font_join::bench_field(reps);
    let field_ms = t.elapsed().as_secs_f64() * 1000.0;
    Ok([
        b.parse_ms,
        b.first_glyph_ms,
        b.total_ms,
        f64::from(b.glyphs),
        b.checksum as f64,
        field_ms,
        f64::from(sum),
    ])
}

/// # Safety
/// `out` must point to `out_len` writable doubles
#[no_mangle]
pub unsafe extern "C" fn alice_font_bench_page(takes: u32, reps: u32, out: *mut f64, out_len: usize) -> i32 {
    if out.is_null() || takes == 0 || (takes as usize).saturating_mul(7) > out_len {
        return -1;
    }
    // SAFETY: the caller gives out_len writable doubles at out, checked non-null above
    let out = unsafe { std::slice::from_raw_parts_mut(out, out_len) };
    for k in 0..takes as usize {
        match take(reps) {
            Ok(v) => out[k * 7..k * 7 + 7].copy_from_slice(&v),
            Err(code) => return code,
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_take_builds_the_letter_to_the_shared_checksum() {
        let v = take(1).unwrap();
        assert_eq!(v[3], 76.0);
        assert_eq!(v[4], real_font_join::LETTER_CHECKSUM as f64);
        assert!(v[2] > 0.0 && v[5] > 0.0);
    }

    #[test]
    fn bad_arguments_are_refused_without_writing() {
        let mut buf = [0.0f64; 7];
        unsafe {
            assert_eq!(alice_font_bench_page(1, 1, std::ptr::null_mut(), 7), -1);
            assert_eq!(alice_font_bench_page(0, 1, buf.as_mut_ptr(), 7), -1);
            assert_eq!(alice_font_bench_page(2, 1, buf.as_mut_ptr(), 7), -1);
        }
        assert_eq!(buf, [0.0; 7]);
        assert_eq!(unsafe { alice_font_bench_page(1, 1, buf.as_mut_ptr(), 7) }, 0);
        assert_eq!(buf[3], 76.0);
    }
}
