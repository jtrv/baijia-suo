use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider};

#[derive(Debug)]
enum Cmd {
    MoveTo(i16, i16),
    LineTo(i16, i16),
    QuadTo(i16, i16, i16, i16),
    CubicTo(i16, i16, i16, i16, i16, i16),
    Close,
}

struct Extractor {
    commands: Vec<Cmd>,
    largest_coordinate: i16,
    cubic_segments: usize,
}

impl Extractor {
    fn coordinate(&mut self, value: f32) -> i16 {
        self.largest_coordinate = self.largest_coordinate.max(value.abs().ceil() as i16);
        let value = value * 2.0;
        assert_eq!(
            value.fract(),
            0.0,
            "outline coordinate was not half-integral: {value}"
        );
        assert!(
            value >= i16::MIN as f32 && value <= i16::MAX as f32,
            "outline coordinate did not fit i16: {value}"
        );
        value.round() as i16
    }
}

impl OutlinePen for Extractor {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = (self.coordinate(x), self.coordinate(y));
        self.commands.push(Cmd::MoveTo(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = (self.coordinate(x), self.coordinate(y));
        self.commands.push(Cmd::LineTo(x, y));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (cx, cy, x, y) = (
            self.coordinate(cx),
            self.coordinate(cy),
            self.coordinate(x),
            self.coordinate(y),
        );
        self.commands.push(Cmd::QuadTo(cx, cy, x, y));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (cx0, cy0, cx1, cy1, x, y) = (
            self.coordinate(cx0),
            self.coordinate(cy0),
            self.coordinate(cx1),
            self.coordinate(cy1),
            self.coordinate(x),
            self.coordinate(y),
        );
        self.cubic_segments += 1;
        self.commands.push(Cmd::CubicTo(cx0, cy0, cx1, cy1, x, y));
    }

    fn close(&mut self) {
        self.commands.push(Cmd::Close);
    }
}

/// Layout documented in src/render/indicator/glyphs.rs, which decodes it.
fn encode(ops: &mut Vec<u8>, commands: &[Cmd]) {
    for command in commands {
        let (op, args): (u8, Vec<i16>) = match *command {
            Cmd::MoveTo(x, y) => (0, vec![x, y]),
            Cmd::LineTo(x, y) => (1, vec![x, y]),
            Cmd::QuadTo(cx, cy, x, y) => (2, vec![cx, cy, x, y]),
            Cmd::CubicTo(cx0, cy0, cx1, cy1, x, y) => (3, vec![cx0, cy0, cx1, cy1, x, y]),
            Cmd::Close => (4, vec![]),
        };
        ops.push(op);
        for arg in args {
            ops.extend_from_slice(&arg.to_le_bytes());
        }
    }
}

fn push_record(records: &mut Vec<u8>, ops: &mut Vec<u8>, c: u32, advance: i16, commands: &[Cmd]) {
    let start = ops.len();
    encode(ops, commands);
    records.extend_from_slice(&c.to_le_bytes());
    records.extend_from_slice(&advance.to_le_bytes());
    records.extend_from_slice(&u32::try_from(start).unwrap().to_le_bytes());
    records.extend_from_slice(&u16::try_from(ops.len() - start).unwrap().to_le_bytes());
}

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output_path = std::env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("src/render/indicator/glyphs.bin"));
    let font_bytes = std::fs::read(root.join("fonts/LiberationSans-Regular.ttf")).unwrap();
    let font = FontRef::new(&font_bytes).unwrap();
    let units_per_em = font
        .metrics(Size::unscaled(), LocationRef::default())
        .units_per_em
        * 2;
    let charmap = font.charmap();
    // pen.rs lays text out as a plain left-to-right advance per char, with no
    // shaping, bidi or mark composition. Emitting every codepoint the font
    // maps would ship Hebrew that renders backwards and combining accents that
    // float beside their letter instead of over it — wrong output costs more
    // than a .notdef box, and the whole font is 5x this table's size.
    fn is_renderable(codepoint: u32) -> bool {
        matches!(codepoint,
            0x0020..=0x007E   // ASCII
            | 0x00A0..=0x024F // Latin-1 Supplement, Extended-A, Extended-B
            | 0x0370..=0x03FF // Greek
            | 0x0400..=0x04FF // Cyrillic
            | 0x1E00..=0x1EFF // Latin Extended Additional (precomposed Vietnamese)
            | 0x2010..=0x205E // general punctuation
            | 0x20A0..=0x20BF // currency symbols
            | 0x2100..=0x214F // letterlike symbols
        )
    }

    let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
    let outlines = font.outline_glyphs();
    let mut largest_coordinate = 0;
    let mut cubic_segments = 0;
    let mut glyphs = Vec::new();
    for (codepoint, glyph_id) in charmap.mappings() {
        let Some(c) = char::from_u32(codepoint) else {
            continue;
        };
        if !is_renderable(codepoint) {
            continue;
        }
        let advance = metrics.advance_width(glyph_id).unwrap() * 2.0;
        assert_eq!(
            advance.fract(),
            0.0,
            "advance was not half-integral: {advance}"
        );
        assert!(
            advance >= i16::MIN as f32 && advance <= i16::MAX as f32,
            "advance did not fit i16: {advance}"
        );
        let advance = advance.round() as i16;
        let mut extractor = Extractor {
            commands: Vec::new(),
            largest_coordinate: 0,
            cubic_segments: 0,
        };
        outlines
            .get(glyph_id)
            .unwrap()
            .draw(
                DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
                &mut extractor,
            )
            .unwrap();
        largest_coordinate = largest_coordinate.max(extractor.largest_coordinate);
        cubic_segments += extractor.cubic_segments;
        glyphs.push((c, advance, extractor.commands));
    }
    let mut notdef = Extractor {
        commands: Vec::new(),
        largest_coordinate: 0,
        cubic_segments: 0,
    };
    let notdef_id = GlyphId::NOTDEF;
    outlines
        .get(notdef_id)
        .unwrap()
        .draw(
            DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
            &mut notdef,
        )
        .unwrap();
    largest_coordinate = largest_coordinate.max(notdef.largest_coordinate);
    cubic_segments += notdef.cubic_segments;
    let notdef_advance = metrics.advance_width(notdef_id).unwrap() * 2.0;
    assert_eq!(notdef_advance.fract(), 0.0);
    assert!(notdef_advance >= i16::MIN as f32 && notdef_advance <= i16::MAX as f32);
    let mut records = Vec::new();
    let mut ops = Vec::new();
    push_record(
        &mut records,
        &mut ops,
        u32::MAX,
        notdef_advance.round() as i16,
        &notdef.commands,
    );
    for (c, advance, commands) in &glyphs {
        push_record(&mut records, &mut ops, *c as u32, *advance, commands);
    }
    let mut output = Vec::new();
    output.extend_from_slice(&units_per_em.to_le_bytes());
    output.extend_from_slice(&u16::try_from(glyphs.len()).unwrap().to_le_bytes());
    output.extend_from_slice(&records);
    output.extend_from_slice(&ops);
    std::fs::write(output_path, output).unwrap();
    eprintln!("glyphs: {}, largest absolute coordinate: {largest_coordinate}, cubic segments: {cubic_segments}", glyphs.len());
}
