//! Minimal TrueType (`glyf`) subsetter for one page of text
//!
//! Keeps `.notdef`, the glyphs of the given chars and the parts of their composites (renumbered), and
//! writes only `head` / `hhea` / `maxp` / `hmtx` / `loca` (long) / `glyf` / `cmap` (format 12).
//! [`verify_subset`] checks every char's outline and advance against the source.

use alice_sfnt::{Font, OutlineSink};

fn be16(d: &[u8], o: usize) -> Result<u16, String> {
    d.get(o..o + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .ok_or_else(|| format!("read past the end at {o}"))
}
fn be32(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| format!("read past the end at {o}"))
}
fn table<'a>(d: &'a [u8], tag: &[u8; 4]) -> Result<&'a [u8], String> {
    let n = be16(d, 4)? as usize;
    for i in 0..n {
        let r = 12 + 16 * i;
        if d.get(r..r + 4) == Some(&tag[..]) {
            let (o, l) = (be32(d, r + 8)? as usize, be32(d, r + 12)? as usize);
            return d
                .get(o..o + l)
                .ok_or_else(|| format!("table {} out of range", String::from_utf8_lossy(tag)));
        }
    }
    Err(format!("no {} table", String::from_utf8_lossy(tag)))
}
fn glyph(d: &[u8], gid: u16) -> Result<&[u8], String> {
    let (head, loca, glyf) = (table(d, b"head")?, table(d, b"loca")?, table(d, b"glyf")?);
    let g = gid as usize;
    let (a, b) = if be16(head, 50)? == 1 {
        (be32(loca, 4 * g)? as usize, be32(loca, 4 * g + 4)? as usize)
    } else {
        (
            be16(loca, 2 * g)? as usize * 2,
            be16(loca, 2 * g + 2)? as usize * 2,
        )
    };
    glyf.get(a..b)
        .ok_or_else(|| format!("glyph {gid} out of range"))
}
/// (offset of the component's glyph index, the component's glyph id) of a composite glyph
fn components(g: &[u8]) -> Result<Vec<(usize, u16)>, String> {
    let mut v = vec![];
    if g.len() < 10 || (be16(g, 0)? as i16) >= 0 {
        return Ok(v);
    }
    let mut p = 10;
    loop {
        let f = be16(g, p)?;
        v.push((p + 2, be16(g, p + 2)?));
        p += 4
            + if f & 1 != 0 { 4 } else { 2 }
            + if f & 8 != 0 {
                2
            } else if f & 0x40 != 0 {
                4
            } else if f & 0x80 != 0 {
                8
            } else {
                0
            };
        if f & 0x20 == 0 {
            return Ok(v);
        }
    }
}
fn gid_of(font: &Font, ch: char) -> Result<u16, String> {
    font.glyph_index(ch as u32)
        .map_err(|e| format!("{ch}: {e:?}"))?
        .ok_or_else(|| format!("no glyph for {ch:?}"))
}
fn put16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn put32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn checksum(t: &[u8]) -> u32 {
    t.chunks(4).fold(0u32, |s, c| {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        s.wrapping_add(u32::from_be_bytes(w))
    })
}

/// The subset of `src` (TrueType outlines) holding the glyphs of `text`'s distinct chars
///
/// # Errors
/// A malformed source, a char the source has no glyph for, or a font without `glyf` outlines
pub fn subset(src: &[u8], text: &str) -> Result<Vec<u8>, String> {
    subset_with(src, text, |_, b| b)
}

/// [`subset`] with every kept glyph's bytes passed through `edit` (old glyph id, bytes) before writing
pub(crate) fn subset_with(
    src: &[u8],
    text: &str,
    mut edit: impl FnMut(u16, Vec<u8>) -> Vec<u8>,
) -> Result<Vec<u8>, String> {
    let font = Font::parse(src, 0).map_err(|e| format!("parse: {e:?}"))?;
    let mut chars: Vec<char> = text.chars().collect();
    chars.sort_unstable();
    chars.dedup();
    let mut old: Vec<u16> = vec![0];
    let mut stack = chars
        .iter()
        .map(|&c| gid_of(&font, c))
        .collect::<Result<Vec<_>, _>>()?;
    while let Some(g) = stack.pop() {
        if !old.contains(&g) {
            old.push(g);
            stack.extend(components(glyph(src, g)?)?.into_iter().map(|(_, c)| c));
        }
    }
    let newid = |o: u16| -> Result<u16, String> {
        old.iter()
            .position(|&x| x == o)
            .map(|i| i as u16)
            .ok_or_else(|| format!("glyph {o} not kept"))
    };
    let n = u16::try_from(old.len()).map_err(|_| "too many glyphs".to_string())?;
    let (hmtx_src, hhea_src) = (table(src, b"hmtx")?, table(src, b"hhea")?);
    let nh = be16(hhea_src, 34)? as usize;
    let (mut glyf, mut loca, mut hmtx) = (Vec::new(), Vec::new(), Vec::new());
    for &g in &old {
        put32(&mut loca, glyf.len() as u32);
        let mut b = glyph(src, g)?.to_vec();
        for (off, c) in components(&b.clone())? {
            b[off..off + 2].copy_from_slice(&newid(c)?.to_be_bytes());
        }
        glyf.extend_from_slice(&edit(g, b));
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
        let gi = g as usize;
        put16(
            &mut hmtx,
            font.advance(g).map_err(|e| format!("advance {g}: {e:?}"))?,
        );
        put16(
            &mut hmtx,
            if gi < nh {
                be16(hmtx_src, 4 * gi + 2)?
            } else {
                be16(hmtx_src, 4 * nh + 2 * (gi - nh))?
            },
        );
    }
    put32(&mut loca, glyf.len() as u32);
    let mut head = table(src, b"head")?.to_vec();
    head[8..12].copy_from_slice(&[0; 4]);
    head[50..52].copy_from_slice(&1u16.to_be_bytes());
    let mut hhea = hhea_src.to_vec();
    hhea[34..36].copy_from_slice(&n.to_be_bytes());
    let mut maxp = table(src, b"maxp")?.to_vec();
    maxp[4..6].copy_from_slice(&n.to_be_bytes());
    let mut cmap = Vec::new();
    for x in [0u16, 1, 3, 10] {
        put16(&mut cmap, x);
    }
    put32(&mut cmap, 12);
    put16(&mut cmap, 12);
    put16(&mut cmap, 0);
    put32(&mut cmap, 16 + 12 * chars.len() as u32);
    put32(&mut cmap, 0);
    put32(&mut cmap, chars.len() as u32);
    for &c in &chars {
        put32(&mut cmap, c as u32);
        put32(&mut cmap, c as u32);
        put32(&mut cmap, u32::from(newid(gid_of(&font, c)?)?));
    }
    let mut tabs: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
    ];
    tabs.sort_by_key(|t| *t.0);
    let nt = tabs.len() as u16;
    let mut out = Vec::new();
    put32(&mut out, 0x0001_0000);
    for x in [nt, 64, 2, nt * 16 - 64] {
        put16(&mut out, x);
    }
    let mut body = Vec::new();
    for (tag, t) in &tabs {
        out.extend_from_slice(*tag);
        put32(&mut out, checksum(t));
        put32(&mut out, (12 + 16 * tabs.len() + body.len()) as u32);
        put32(&mut out, t.len() as u32);
        body.extend_from_slice(t);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    out.extend_from_slice(&body);
    Ok(out)
}

#[derive(PartialEq, Debug)]
enum Seg {
    M(f32, f32),
    L(f32, f32),
    Q(f32, f32, f32, f32),
    C(f32, f32, f32, f32, f32, f32),
    Z,
}
#[derive(Default)]
struct Rec(Vec<Seg>);
impl OutlineSink for Rec {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(Seg::M(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(Seg::L(x, y));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.push(Seg::Q(a, b, x, y));
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.push(Seg::C(a, b, c, d, x, y));
    }
    fn close(&mut self) {
        self.0.push(Seg::Z);
    }
}

/// Checks that every distinct char of `text` has, in `sub`, the same outline (every segment) and the
/// same advance as in `src`; returns the number of chars compared (0 is an error)
///
/// # Errors
/// The first char whose glyph is missing or differs, or 0 chars compared
pub fn verify_subset(src: &[u8], sub: &[u8], text: &str) -> Result<usize, String> {
    let (a, b) = (
        Font::parse(src, 0).map_err(|e| format!("source: {e:?}"))?,
        Font::parse(sub, 0).map_err(|e| format!("subset: {e:?}"))?,
    );
    let mut chars: Vec<char> = text.chars().collect();
    chars.sort_unstable();
    chars.dedup();
    for &c in &chars {
        let (ga, gb) = (
            gid_of(&a, c)?,
            gid_of(&b, c).map_err(|e| format!("subset: {e}"))?,
        );
        let (mut ra, mut rb) = (Rec::default(), Rec::default());
        a.outline(ga, &mut ra).map_err(|e| format!("{c}: {e:?}"))?;
        b.outline(gb, &mut rb)
            .map_err(|e| format!("{c}: subset {e:?}"))?;
        if ra.0 != rb.0 {
            return Err(format!(
                "{c:?}: outline differs ({} segments in the source, {} in the subset)",
                ra.0.len(),
                rb.0.len()
            ));
        }
        if a.advance(ga).ok() != b.advance(gb).ok() {
            return Err(format!("{c:?}: advance differs"));
        }
    }
    if chars.is_empty() {
        return Err("compared 0 chars".into());
    }
    Ok(chars.len())
}

/// A simple glyph with its last contour removed (a composite or an empty glyph is returned unchanged)
#[cfg(test)]
pub(crate) fn drop_last_contour(g: Vec<u8>) -> Vec<u8> {
    let n = if g.len() >= 10 {
        be16(&g, 0).unwrap() as i16
    } else {
        0
    };
    if n <= 0 {
        return g;
    }
    if n == 1 {
        return Vec::new();
    }
    let n = n as usize;
    let ends: Vec<usize> = (0..n)
        .map(|i| be16(&g, 10 + 2 * i).unwrap() as usize)
        .collect();
    let npts = ends[n - 1] + 1;
    let keep = ends[n - 2] + 1;
    let il = be16(&g, 10 + 2 * n).unwrap() as usize;
    let mut p = 12 + 2 * n + il;
    let mut flags = Vec::with_capacity(npts);
    while flags.len() < npts {
        let f = g[p];
        p += 1;
        flags.push(f & !8);
        if f & 8 != 0 {
            let r = g[p];
            p += 1;
            flags.extend(std::iter::repeat_n(f & !8, r as usize));
        }
    }
    let size = |f: u8, short: u8, same: u8| {
        if f & short != 0 {
            1
        } else if f & same != 0 {
            0
        } else {
            2
        }
    };
    let xs: Vec<usize> = flags.iter().map(|&f| size(f, 2, 16)).collect();
    let ys: Vec<usize> = flags.iter().map(|&f| size(f, 4, 32)).collect();
    let xlen: usize = xs[..keep].iter().sum();
    let xall: usize = xs.iter().sum();
    let ylen: usize = ys[..keep].iter().sum();
    let mut out = Vec::new();
    out.extend_from_slice(&((n - 1) as u16).to_be_bytes());
    out.extend_from_slice(&g[2..10]);
    for e in &ends[..n - 1] {
        out.extend_from_slice(&(*e as u16).to_be_bytes());
    }
    out.extend_from_slice(&g[10 + 2 * n..12 + 2 * n + il]);
    out.extend_from_slice(&flags[..keep]);
    out.extend_from_slice(&g[p..p + xlen]);
    out.extend_from_slice(&g[p + xall..p + xall + ylen]);
    out
}
