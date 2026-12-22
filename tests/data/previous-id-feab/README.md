# Forms stamped under feab51ef…

The five files here were written by the 0.12.0 build (commit d867b81, `FONT_SEMANTICS_ID` feab51ef…), from the tree of
that commit with the test file below added as `tests/zz_write_prev.rs`:

```sh
mkdir /tmp/font-d867b81 && git archive d867b81 | tar -x -C /tmp/font-d867b81
cp write_prev.rs /tmp/font-d867b81/tests/zz_write_prev.rs   # the source below
cd /tmp/font-d867b81
OUT=<dir> cargo test -q --locked --test zz_write_prev
```

The test asserts the id is feab51ef… before writing, so it refuses to run on another build. A build of a later
commit writes different stamps (its own id), which
`forms_stamped_by_0_12_0_still_read` and `a_skeleton_string_stamped_by_0_12_0_still_reads` do not accept as the feab forms.

```rust
use alice_font::law_stamp::StampedForm;
use alice_font::outline::{pack_outline_for_shader, pack_outline_string, OutlineGlyph};
use alice_font::semantics::FONT_SEMANTICS_ID;
use alice_font::shader::{pack_glyph_for_shader, pack_string_for_shader};
use alice_font::skeleton_shader::{pack_skeleton_string, skeleton_lookup};
use alice_font::MetaFontParams;

fn star_over_box() -> OutlineGlyph {
    const STAR: [[f32; 2]; 10] = [[0.5, 0.78], [0.58, 0.47], [0.9, 0.46], [0.63, 0.29], [0.74, -0.03], [0.5, 0.17], [0.26, -0.03], [0.37, 0.29], [0.1, 0.46], [0.42, 0.47]];
    const BOX: [f32; 4] = [0.25, 0.0625, 0.75, 0.6875];
    OutlineGlyph { codepoint: 'x', contours: vec![STAR.to_vec(), vec![[BOX[0], BOX[1]], [BOX[2], BOX[1]], [BOX[2], BOX[3]], [BOX[0], BOX[3]]]], advance: 0.75 }
}

#[test]
fn write() {
    let out = std::env::var("OUT").expect("OUT");
    let id: String = FONT_SEMANTICS_ID.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(id, "feab51ef385de11ef0a1b74e5a418ee49b755e486623900ed2cdc429e8c636b7");
    let sans = MetaFontParams::sans_regular();
    let w = |n: &str, b: Vec<u8>| std::fs::write(format!("{out}/{n}"), b).unwrap();
    w("analytical.bin", pack_glyph_for_shader('森', &sans).unwrap().stamped());
    w("multi-analytical.bin", pack_string_for_shader("森林", &sans).unwrap().stamped());
    w("outline.bin", pack_outline_for_shader(&star_over_box()).unwrap().stamped());
    w("multi-outline.bin", pack_outline_string("ab", |_ch| Some(star_over_box())).unwrap().stamped());
    w("skeleton.bin", pack_skeleton_string("あ森A", skeleton_lookup(&sans)).unwrap().stamped());
}
```
