//! Measure styled DrawingML runs against the available system fonts. The
//! original text remains authoritative, including list labels, fields,
//! whitespace and manual line breaks. Never load fonts from the archive.
use super::*;
use cosmic_text::{Align, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, Weight, Wrap};

const MAX_SPANS: usize = 256;
const MAX_LINES: usize = 128;

#[derive(Default)]
pub(super) struct Shaper {
    system: Option<Box<FontSystem>>,
    bytes: usize,
    families: BTreeSet<String>,
}

#[derive(Clone, PartialEq)]
struct Face {
    family: String,
    bold: bool,
    italic: bool,
    color: String,
    size: f64,
    opacity: f64,
    align: &'static str,
}

impl Face {
    fn from_font(font: TextStyle, scale: f64) -> Self {
        Self {
            family: font.family,
            bold: font.bold,
            italic: font.italic,
            color: font.color,
            size: (font.size * scale * font.layout.font_scale.unwrap_or(1.)).clamp(1., 2000.),
            opacity: font.alpha.unwrap_or(1.),
            align: font.align,
        }
    }

    fn attrs(&self, index: usize) -> Attrs<'_> {
        Attrs::new()
            .family(Family::Name(&self.family))
            .weight(if self.bold { Weight::BOLD } else { Weight::NORMAL })
            .style(if self.italic { Style::Italic } else { Style::Normal })
            .metrics(Metrics::new(self.size as f32, (self.size * 1.2) as f32))
            .metadata(index)
    }
}

struct Span {
    face: Face,
    text: String,
}

type Line = Vec<Span>;

fn push(lines: &mut Vec<Line>, face: &Face, text: &str) -> Option<()> {
    for (index, part) in text.split('\n').enumerate() {
        if index > 0 {
            if lines.len() >= MAX_LINES {
                return None;
            }
            lines.push(Vec::new());
        }
        if part.is_empty() {
            continue;
        }
        let line = lines.last_mut()?;
        // Only coalesce identical styles. Spaces can carry a distinct
        // color and may be replaced with text during a later edit.
        if let Some(last) = line.last_mut().filter(|s| s.face == *face) {
            last.text.push_str(part);
        } else {
            line.push(Span { face: face.clone(), text: part.to_owned() });
        }
    }
    Some(())
}

fn content(
    body: Node<'_, '_>,
    text: &str,
    base: &TextStyle,
    palette: &Palette,
    scale: f64,
) -> Option<Vec<Line>> {
    if text.len() > 16_384 || text.contains(['\t', '\r']) {
        return None;
    }
    let mut lines = Vec::new();
    let mut runs = 0;
    for p in super::compat::elements(body).filter(|n| is(*n, A, "p")) {
        if lines.len() >= MAX_LINES || child(p, A, "pPr").is_some_and(|v| yes(v, "rtl")) {
            return None;
        }
        lines.push(Vec::new());
        let mut defaults = base.clone();
        defaults.apply_paragraph(body, Some(p), palette, false);
        for run in super::compat::elements(p) {
            if is(run, A, "br") {
                if lines.len() >= MAX_LINES {
                    return None;
                }
                lines.push(Vec::new());
                continue;
            }
            if !is(run, A, "r") && !is(run, A, "fld") {
                continue;
            }
            runs += 1;
            if runs > MAX_SPANS {
                return None;
            }
            let mut font = defaults.clone();
            if let Some(props) = child(run, A, "rPr") {
                font.run(props, palette);
            }
            let face = Face::from_font(font, scale);
            for piece in super::compat::elements(run).filter(|n| is(*n, A, "t")) {
                for raw in piece.children().filter(Node::is_text) {
                    push(&mut lines, &face, raw.text()?)?;
                }
            }
        }
    }
    // The canonical text may include a list marker added by editable_text.
    // Match it against the entire paragraph rather than guessing a prefix.
    let mut canonical = text.split('\n');
    for line in &mut lines {
        let original = canonical.next()?;
        let raw: String = line.iter().map(|s| s.text.as_str()).collect();
        let prefix = original.strip_suffix(raw.as_str())?;
        if raw.trim().is_empty() {
            return None;
        }
        line.first_mut()?.text.insert_str(0, prefix);
    }
    canonical.next().is_none().then_some(lines)
}

struct Fragment {
    text: String,
    face: Face,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

impl Fragment {
    fn node(self, frame: Bounds, dy: f64, source: &Value) -> Option<Value> {
        let top = self.top + dy;
        let bounds = frame.inset([
            self.left,
            top,
            frame.width - self.left - self.width,
            frame.height - top - self.height,
        ])?;
        let mut node = json!({
            "type":"text", "text":self.text, "opacity":self.face.opacity,
            "hidden":source["hidden"], "locked":source["locked"],
            "style":{
                "fontSize":self.face.size, "fontFamily":self.face.family, "color":self.face.color,
                "fontWeight":if self.face.bold { 700 } else { 400 },
                "fontStyle":if self.face.italic { "italic" } else { "normal" },
                "textAlign":self.face.align,
            }
        });
        bounds.write(&mut node);
        Some(node)
    }
}

#[derive(Default)]
struct Layout {
    items: Vec<Fragment>,
    height: f64,
}

impl Layout {
    fn line(&mut self, line: &Line, width: f64, wrap: bool, system: &mut FontSystem) -> Option<()> {
        let first = line.first()?;
        let size = first.face.size as f32;
        let mut buffer = Buffer::new_empty(Metrics::new(size, size * 1.2));
        buffer.set_size(Some(width as f32), None);
        buffer.set_wrap(if wrap { Wrap::Word } else { Wrap::None });
        let rich = line.iter().enumerate().map(|(i, s)| (s.text.as_str(), s.face.attrs(i)));
        buffer.set_rich_text(rich, &first.face.attrs(0), Shaping::Advanced, Some(Align::Left));
        buffer.shape_until_scroll(system, false);
        let rows = buffer.layout_runs().take(MAX_LINES + 1).collect::<Vec<_>>();
        if rows.is_empty()
            || rows.len() > MAX_LINES
            || rows.iter().any(|row| {
                row.line_w as f64 > width + 0.01
                    || row.glyphs.is_empty()
                    || row.glyphs.iter().any(|g| g.glyph_id == 0)
            })
        {
            return None;
        }
        if line.len() == 1 {
            // Keep a uniform paragraph intact, letting Work reflow it on edits.
            let height = first.face.size * 1.2 * rows.len() as f64;
            self.items.push(Fragment {
                text: first.text.clone(),
                face: first.face.clone(),
                left: 0.,
                top: self.height,
                width,
                height,
            });
            self.height += height;
            return Some(());
        }
        if first.face.align == "justify" {
            return None;
        }

        let text: String = line.iter().map(|s| s.text.as_str()).collect();
        let mut end = 0;
        let spans = line
            .iter()
            .map(|s| {
                let start = end;
                end += s.text.len();
                start..end
            })
            .collect::<Vec<_>>();
        let mut start = 0;
        for (i, row) in rows.iter().enumerate() {
            // For right-to-left, reordered, or cross-style glyph clusters,
            // keep a paragraph-level style instead of moving source bytes.
            if row.rtl || row.glyphs.windows(2).any(|pair| pair[0].start > pair[1].start) {
                return None;
            }
            let line_end = match rows.get(i + 1) {
                Some(next) => next.glyphs.first()?.start,
                None => text.len(),
            };
            if line_end <= start || row.text != text.as_str() {
                return None;
            }
            let gap = (width - f64::from(row.line_w)).max(0.);
            let offset = match first.face.align {
                "center" => gap * 0.5,
                "right" => gap,
                _ => 0.,
            };
            let largest = row.glyphs.iter().map(|g| f64::from(g.font_size)).fold(0., f64::max);
            let height = largest * 1.2;
            let mut accounted = start;
            for (index, span) in spans.iter().enumerate() {
                let a = span.start.max(start);
                let b = span.end.min(line_end);
                if b <= a {
                    continue;
                }
                if a != accounted || self.items.len() >= MAX_SPANS {
                    return None;
                }
                let mut glyphs = row.glyphs.iter().filter(|g| (a..b).contains(&g.start));
                let head = glyphs.next()?;
                let tail = glyphs.next_back().unwrap_or(head);
                if tail.end > b || head.metadata != index || tail.metadata != index {
                    return None;
                }
                let mut face = line[index].face.clone();
                face.align = "left";
                let left = offset + f64::from(head.x);
                let advance = f64::from(tail.x + tail.w - head.x);
                // Allow a small amount of ink overhang and renderer rounding.
                // The next run's origin always uses the measured advance.
                let extent = (advance + face.size * 0.1 + 0.5).min(width - left);
                if extent <= 0. || advance <= 0. {
                    return None;
                }
                let top = self.height + (largest - face.size).max(0.) * 0.92;
                self.items.push(Fragment {
                    text: text.get(a..b)?.to_owned(),
                    left,
                    top,
                    width: extent,
                    height: face.size * 1.2,
                    face,
                });
                accounted = b;
            }
            if accounted != line_end {
                return None;
            }
            self.height += height;
            start = line_end;
        }
        (start == text.len()).then_some(())
    }
}

pub(super) enum Measured {
    Uniform,
    Aligned(Bounds),
    Styled(Vec<Value>),
}

impl Shaper {
    pub(super) fn measure(
        &mut self,
        body: Node<'_, '_>,
        source: &Value,
        base: &TextStyle,
        palette: &Palette,
        scale: f64,
        frame: Bounds,
        budget: &Deadline<'_>,
    ) -> Option<Measured> {
        let text = source["text"].as_str()?;
        if self.bytes + text.len() > 512 * 1024 {
            return None;
        }
        let lines = content(body, text, base, palette, scale)?;
        let first = &lines.first()?.first()?.face;
        let split = lines.iter().flatten().any(|s| s.face != *first);
        if !split && base.layout.anchor == 0. {
            return Some(Measured::Uniform);
        }
        // Bound system font matching independently of the scene node cap.
        for span in lines.iter().flatten() {
            if !self.families.contains(&span.face.family) {
                if self.families.len() >= 128 {
                    return None;
                }
                self.families.insert(span.face.family.clone());
            }
        }
        self.bytes += text.len();
        let system = self.system.get_or_insert_with(|| Box::new(FontSystem::new()));
        let mut layout = Layout::default();
        for line in &lines {
            budget.check().ok()?;
            layout.line(line, frame.width, !base.layout.no_wrap, system)?;
            if layout.height > frame.height + 0.01 || layout.items.len() > MAX_SPANS {
                return None;
            }
        }
        let dy = (frame.height - layout.height).max(0.) * base.layout.anchor;
        if !split {
            return Some(Measured::Aligned(frame.inset([0., dy, 0., 0.])?));
        }
        let layers =
            layout.items.into_iter().map(|s| s.node(frame, dy, source)).collect::<Option<Vec<_>>>()?;
        (layers.len() > 1).then_some(Measured::Styled(layers))
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn pptx_styled_whitespace_keeps_its_run_color() {
        let xml = format!(r#"<a:txBody xmlns:a="{A}"><a:p>
            <a:r><a:rPr><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:rPr><a:t>Red</a:t></a:r>
            <a:r><a:rPr><a:solidFill><a:srgbClr val="0000FF"/></a:solidFill></a:rPr><a:t> </a:t></a:r>
            <a:r><a:rPr><a:solidFill><a:srgbClr val="0000FF"/></a:solidFill></a:rPr><a:t>Blue</a:t></a:r>
        </a:p></a:txBody>"#);
        let doc = Document::parse(&xml).unwrap();
        let lines = content(doc.root_element(), "Red Blue", &TextStyle::default(), &Palette::default(), 1.).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].len(), 2);
        assert_eq!(lines[0][0].text, "Red");
        assert_eq!(lines[0][1].text, " Blue");
        assert_ne!(lines[0][0].face.color, lines[0][1].face.color);
    }
}

/// Preserve supported single-paragraph formatting in an editable text box.
pub(super) fn rich_runs(
    body: Node<'_, '_>, text: &str, base: &TextStyle, palette: &Palette, scale: f64,
) -> Option<Vec<Value>> {
    if text.contains(['\n', '\r', '\t']) { return None; }
    let lines = content(body, text, base, palette, scale)?;
    if lines.len() != 1 || lines[0].len() < 2 { return None; }
    let mut result = Vec::new();
    for span in &lines[0] {
        let face = &span.face;
        let color = if face.color.len() == 7 && face.color.starts_with('#') && face.opacity < 1. {
            format!("{}{:02X}", face.color, (face.opacity.clamp(0., 1.) * 255.).round() as u8)
        } else { face.color.clone() };
        result.push(json!({"text":span.text,"style":{
            "fontFamily":face.family,"fontSize":face.size,
            "fontWeight":if face.bold { 700 } else { 400 },
            "fontStyle":if face.italic { "italic" } else { "normal" },
            "color":color
        }}));
    }
    Some(result)
}

#[cfg(test)]
mod rich_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn pptx_rich_runs_preserve_mixed_styles_in_one_paragraph() {
        let xml = format!(r#"<a:txBody xmlns:a="{A}"><a:p>
          <a:r><a:rPr b="1"/><a:t>Bold</a:t></a:r>
          <a:r><a:rPr i="1"/><a:t> italic</a:t></a:r>
        </a:p></a:txBody>"#);
        let doc = Document::parse(&xml).unwrap();
        let runs = rich_runs(doc.root_element(), "Bold italic", &TextStyle::default(), &Palette::default(), 1.).unwrap();
        assert_eq!(runs[0]["text"], "Bold");
        assert_eq!(runs[0]["style"]["fontWeight"], 700);
        assert_eq!(runs[1]["text"], " italic");
        assert_eq!(runs[1]["style"]["fontStyle"], "italic");
        assert!(rich_runs(doc.root_element(), "different", &TextStyle::default(), &Palette::default(), 1.).is_none());
    }
}
