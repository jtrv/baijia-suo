//! Glyph outlines from fonts/LiberationSans-Regular.ttf, decoded from
//! `glyphs.bin`. Regenerate the blob with `mise run gen-glyphs`. A binary blob
//! instead of Rust constants keeps ~30k outline commands out of rustc and
//! drops a relocation per glyph.
//!
//! Layout, all little-endian:
//! - header: u16 units per em, u16 glyph count `N`;
//! - `N + 1` records of 12 bytes: u32 char, i16 advance, u32 outline offset,
//!   u16 outline length. `.notdef` comes first; the rest are sorted by char;
//! - outlines: an opcode byte (0 move, 1 line, 2 quad, 3 cubic, 4 close),
//!   then that command's i16 coordinates.

static DATA: &[u8] = include_bytes!("glyphs.bin");
const HEADER: usize = 4;
const RECORD: usize = 12;

pub const UNITS_PER_EM: u16 = u16::from_le_bytes([DATA[0], DATA[1]]);

#[derive(Clone, Copy)]
pub enum Cmd {
    MoveTo(i16, i16),
    LineTo(i16, i16),
    QuadTo(i16, i16, i16, i16),
    CubicTo(i16, i16, i16, i16, i16, i16),
    Close,
}

#[derive(Clone, Copy)]
pub struct Glyph {
    pub advance: i16,
    outline: &'static [u8],
}

impl Glyph {
    pub fn outline(self) -> Outline {
        Outline(self.outline)
    }
}

pub struct Outline(&'static [u8]);

impl Iterator for Outline {
    type Item = Cmd;

    fn next(&mut self) -> Option<Cmd> {
        let (&op, rest) = self.0.split_first()?;
        let arity = match op {
            0 | 1 => 2,
            2 => 4,
            3 => 6,
            _ => 0,
        };
        let (args, rest) = rest.split_at_checked(arity * 2)?;
        self.0 = rest;
        let a = |i: usize| i16::from_le_bytes([args[2 * i], args[2 * i + 1]]);
        Some(match op {
            0 => Cmd::MoveTo(a(0), a(1)),
            1 => Cmd::LineTo(a(0), a(1)),
            2 => Cmd::QuadTo(a(0), a(1), a(2), a(3)),
            3 => Cmd::CubicTo(a(0), a(1), a(2), a(3), a(4), a(5)),
            _ => Cmd::Close,
        })
    }
}

fn count() -> usize {
    usize::from(u16::from_le_bytes([DATA[2], DATA[3]]))
}

fn record(index: usize) -> (u32, Glyph) {
    let r = &DATA[HEADER + index * RECORD..][..RECORD];
    let outlines = HEADER + (count() + 1) * RECORD;
    let offset = u32::from_le_bytes([r[6], r[7], r[8], r[9]]) as usize;
    let len = usize::from(u16::from_le_bytes([r[10], r[11]]));
    let glyph = Glyph {
        advance: i16::from_le_bytes([r[4], r[5]]),
        outline: &DATA[outlines + offset..][..len],
    };
    (u32::from_le_bytes([r[0], r[1], r[2], r[3]]), glyph)
}

pub fn notdef() -> Glyph {
    record(0).1
}

pub fn lookup(c: char) -> Option<Glyph> {
    let (mut lo, mut hi) = (1, count() + 1);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let (key, glyph) = record(mid);
        match key.cmp(&u32::from(c)) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return Some(glyph),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arity(command: Cmd) -> usize {
        match command {
            Cmd::MoveTo(..) | Cmd::LineTo(..) => 2,
            Cmd::QuadTo(..) => 4,
            Cmd::CubicTo(..) => 6,
            Cmd::Close => 0,
        }
    }

    /// Every outline decodes to exactly its bytes, keys are strictly
    /// ascending, and the outlines end where the blob does.
    #[test]
    fn blob_is_well_formed() {
        let mut outline_bytes = 0;
        let mut previous = None;
        for index in 0..=count() {
            let (key, glyph) = record(index);
            let decoded: usize = glyph.outline().map(|c| 1 + 2 * arity(c)).sum();
            assert_eq!(decoded, glyph.outline.len(), "glyph record {index}");
            outline_bytes += glyph.outline.len();
            if index > 0 {
                assert!(previous < Some(key), "glyph record {index} out of order");
                previous = Some(key);
            }
        }
        assert_eq!(HEADER + (count() + 1) * RECORD + outline_bytes, DATA.len());
    }
}
