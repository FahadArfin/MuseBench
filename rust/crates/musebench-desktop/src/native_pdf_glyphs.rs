//! Per-character PDF geometry in the viewport shared by the Windows raster and the original PDF.js viewer.
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

pub(crate) const MAX_INPUT: usize = 40 * 1024 * 1024;
pub(crate) const MAX_REPLY: usize = 4 * 1024 * 1024;
const MAX_GLYPHS: usize = 24_000;
pub(crate) const ERROR: &str = "The PDF text layer is unavailable for this page.";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Glyph {
    pub ch: char,
    pub bounds: [f32; 4],
    pub(crate) new_line: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Page {
    pub width: f32,
    pub height: f32,
    pub glyphs: Vec<Glyph>,
}
struct PreviousGlyph {
    origin: [f32; 2],
    direction: [f32; 2],
    advance: f32,
    font_size: f32,
    whitespace: bool,
}
impl Page {
    pub(crate) fn extract(
        bytes: Vec<u8>,
        index: usize,
        expected_pages: usize,
    ) -> Result<Self, &'static str> {
        if bytes.is_empty()
            || bytes.len() > MAX_INPUT
            || index >= expected_pages
            || expected_pages > 1000
        {
            return Err(ERROR);
        }
        let doc = pdf_oxide::PdfDocument::from_bytes(bytes).map_err(|_| ERROR)?;
        // Windows may display a restricted encrypted file; release text only from unencrypted originals.
        if doc.is_encrypted() || doc.page_count().map_err(|_| ERROR)? != expected_pages {
            return Err(ERROR);
        }
        Self::read_doc(&doc, index)
    }
    pub(crate) fn request(
        bytes: Vec<u8>,
        page: usize,
        count: usize,
        query: &str,
        after: Option<usize>,
    ) -> Result<Option<Found>, &'static str> {
        if bytes.is_empty()
            || bytes.len() > MAX_INPUT
            || page >= count
            || count > 1000
            || query.len() > 1024
        {
            return Err(ERROR);
        }
        let doc = pdf_oxide::PdfDocument::from_bytes(bytes).map_err(|_| ERROR)?;
        if doc.is_encrypted() || doc.page_count().map_err(|_| ERROR)? != count {
            return Err(ERROR);
        }
        let current = Self::read_doc(&doc, page)?;
        if query.is_empty() {
            return Ok(Some(Found {
                index: page,
                page: current,
                selection: None,
            }));
        }
        if let Some(selection) = current.find(query, after) {
            return Ok(Some(Found {
                index: page,
                page: current,
                selection: Some(selection),
            }));
        }
        for offset in 1..count {
            let index = (page + offset) % count;
            let candidate = Self::read_doc(&doc, index)?;
            if let Some(selection) = candidate.find(query, None) {
                return Ok(Some(Found {
                    index,
                    page: candidate,
                    selection: Some(selection),
                }));
            }
        }
        if after.is_some() {
            if let Some(selection) = current.find(query, None) {
                return Ok(Some(Found {
                    index: page,
                    page: current,
                    selection: Some(selection),
                }));
            }
        }
        Ok(None)
    }
    fn read_doc(doc: &pdf_oxide::PdfDocument, index: usize) -> Result<Self, &'static str> {
        let (x0, y0, x1, y1) = doc.get_page_visible_box(index).map_err(|_| ERROR)?;
        let rotation = doc
            .get_page_rotation(index)
            .map_err(|_| ERROR)?
            .rem_euclid(360);
        let (raw_w, raw_h) = (x1 - x0, y1 - y0);
        if ![x0, y0, x1, y1].iter().all(|p| p.is_finite())
            || raw_w <= 0.
            || raw_h <= 0.
            || ![0, 90, 180, 270].contains(&rotation)
        {
            return Err(ERROR);
        }
        let (width, height) = if rotation % 180 == 0 {
            (raw_w, raw_h)
        } else {
            (raw_h, raw_w)
        };
        let project = |x: f32, y: f32| match rotation {
            0 => [(x - x0) / width, (y1 - y) / height],
            90 => [(y - y0) / width, (x - x0) / height],
            180 => [(x1 - x) / width, (y - y0) / height],
            _ => [(y1 - y) / width, (x1 - x) / height],
        };
        let originals = doc
            .extract_chars_filtered(index, Default::default(), Default::default())
            .map_err(|_| ERROR)?;
        if originals.len() > MAX_GLYPHS {
            return Err(ERROR);
        }
        let mut glyphs = Vec::with_capacity(originals.len());
        let mut last = None::<PreviousGlyph>;
        for c in originals {
            if c.char.is_control() {
                continue;
            }
            let Some([a, b, m, n, _, _]) = c.matrix else {
                return Err(ERROR);
            };
            let (alen, mlen) = (a.hypot(b), m.hypot(n));
            if ![
                alen,
                mlen,
                c.origin_x,
                c.origin_y,
                c.advance_width,
                c.rendered_advance,
                c.font_size,
                c.ascent,
                c.descent,
            ]
            .into_iter()
            .all(f32::is_finite)
                || alen < 1e-6
                || mlen < 1e-6
            {
                return Err(ERROR);
            }
            let (dx, dy, ux, uy) = (a / alen, b / alen, m / mlen, n / mlen);
            let glyph_area =
                |x: f32, y: f32, width: f32| -> Result<Option<[f32; 4]>, &'static str> {
                    let mut area = [
                        f32::INFINITY,
                        f32::INFINITY,
                        f32::NEG_INFINITY,
                        f32::NEG_INFINITY,
                    ];
                    for advance in [0., width] {
                        for vertical in [c.descent, c.ascent] {
                            let [x, y] = project(
                                x + dx * advance + ux * vertical,
                                y + dy * advance + uy * vertical,
                            );
                            if !x.is_finite() || !y.is_finite() {
                                return Err(ERROR);
                            }
                            area = [
                                area[0].min(x),
                                area[1].min(y),
                                area[2].max(x),
                                area[3].max(y),
                            ];
                        }
                    }
                    for v in &mut area {
                        *v = v.clamp(0., 1.)
                    }
                    Ok((area[2] > area[0] && area[3] > area[1]).then_some(area))
                };
            let Some(area) = glyph_area(c.origin_x, c.origin_y, c.advance_width)? else {
                continue;
            };
            let new_line = last.as_ref().is_some_and(|previous| {
                ((c.origin_x - previous.origin[0]) * dy - (c.origin_y - previous.origin[1]) * dx)
                    .abs()
                    > previous.font_size.max(c.font_size) * 0.45
            });
            // PDF.js treats a same-line positioning gap above 0.102 em as a word space.
            // Some generators emit separate text matrices instead of a space character.
            if let Some(previous) = last.as_ref().filter(|p| {
                !new_line
                    && !p.whitespace
                    && !c.char.is_whitespace()
                    && p.direction[0] * dx + p.direction[1] * dy > 0.999
            }) {
                let x = previous.origin[0] + previous.direction[0] * previous.advance;
                let y = previous.origin[1] + previous.direction[1] * previous.advance;
                let gap = (c.origin_x - x) * dx + (c.origin_y - y) * dy;
                if gap > previous.font_size.abs() * 0.102 {
                    if let Some(bounds) = glyph_area(x, y, gap)? {
                        glyphs.push(Glyph {
                            ch: ' ',
                            bounds,
                            new_line: false,
                        });
                    }
                }
            }
            last = Some(PreviousGlyph {
                origin: [c.origin_x, c.origin_y],
                direction: [dx, dy],
                advance: c.rendered_advance,
                font_size: c.font_size,
                whitespace: c.char.is_whitespace(),
            });
            glyphs.push(Glyph {
                ch: c.char,
                bounds: area,
                new_line,
            });
            if glyphs.len() > MAX_GLYPHS {
                return Err(ERROR);
            }
        }
        Ok(Self {
            width,
            height,
            glyphs,
        })
    }
    pub(crate) fn matches_raster(&self, w: f32, h: f32) -> bool {
        self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.
            && self.height > 0.
            && ((self.width / self.height) / (w / h) - 1.).abs() < 0.006
            && self.glyphs.len() <= MAX_GLYPHS
            && self.glyphs.iter().all(|g| {
                let [l, t, r, b] = g.bounds;
                g.bounds.iter().all(|v| (0.0..=1.0).contains(v))
                    && l < r
                    && t < b
                    && !g.ch.is_control()
            })
    }
    pub(crate) fn hit(&self, x: f32, y: f32) -> Option<usize> {
        self.glyphs
            .iter()
            .enumerate()
            .filter(|(_, g)| {
                let [l, t, r, b] = g.bounds;
                x >= l && x <= r && y >= t && y <= b
            })
            .min_by(|(_, a), (_, b)| {
                let area = |g: &Glyph| (g.bounds[2] - g.bounds[0]) * (g.bounds[3] - g.bounds[1]);
                area(a).total_cmp(&area(b))
            })
            .map(|(i, _)| i)
    }
    pub(crate) fn text(&self, r: RangeInclusive<usize>) -> String {
        let mut out = String::new();
        for glyph in self.glyphs.get(r).unwrap_or_default() {
            if glyph.new_line && !out.is_empty() {
                out.push('\n')
            }
            out.push(glyph.ch);
        }
        out
    }
    pub(crate) fn find(&self, needle: &str, after: Option<usize>) -> Option<(usize, usize)> {
        if needle.trim().is_empty() || needle.len() > 1024 || self.glyphs.is_empty() {
            return None;
        }
        let mut txt = String::new();
        let mut bytes = Vec::new();
        for (i, g) in self.glyphs.iter().enumerate() {
            if g.new_line && !txt.is_empty() {
                txt.push('\n');
                bytes.push(i)
            }
            for c in g.ch.to_lowercase() {
                txt.push(c);
                bytes.extend(std::iter::repeat_n(i, c.len_utf8()));
            }
        }
        let q = needle.to_lowercase();
        let at = after
            .map(|n| bytes.partition_point(|i| *i <= n))
            .unwrap_or(0);
        let found = txt[at..].find(&q).map(|n| at + n)?;
        Some((*bytes.get(found)?, *bytes.get(found + q.len() - 1)?))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Found {
    pub index: usize,
    pub page: Page,
    pub selection: Option<(usize, usize)>,
}

#[cfg(test)]
pub(crate) fn compare_pdfjs_fixtures(dir: &std::path::Path) {
    let expected: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("pdfjs-geometry.json")).unwrap()).unwrap();
    let file = std::fs::read(dir.join("geometry.pdf")).unwrap();
    for i in 0..2 {
        let page = Page::extract(file.clone(), i, 2).unwrap();
        let original = &expected[i];
        assert!(page.matches_raster(
            original["width"].as_f64().unwrap() as f32,
            original["height"].as_f64().unwrap() as f32
        ));
        assert_eq!(page.text(0..=page.glyphs.len() - 1), "P\ng");
        for (j, expected) in original["glyphs"].as_array().unwrap().iter().enumerate() {
            let glyph = &page.glyphs[j];
            assert_eq!(glyph.ch.to_string(), expected["ch"].as_str().unwrap());
            for (axis, v) in expected["bounds"].as_array().unwrap().iter().enumerate() {
                // PDF.js uses the substitute font's line ascent for unembedded Helvetica.
                // Its original line width and tracking along the text baseline must still match.
                let cross_axis = axis % 2 != i;
                let tolerance = if cross_axis { 4.6 } else { 0.1 };
                assert!(
                    ((glyph.bounds[axis] - v.as_f64().unwrap() as f32)
                        * if axis % 2 == 0 {
                            page.width
                        } else {
                            page.height
                        })
                    .abs()
                        < tolerance,
                    "page {i} char {j} axis {axis} actual {:?}, expected {:?}",
                    glyph.bounds,
                    expected["bounds"]
                );
            }
            let [l, t, r, b] = glyph.bounds;
            assert_eq!(page.hit((l + r) / 2., (t + b) / 2.), Some(j));
        }
    }
    let original = std::fs::read(dir.join("fixture.pdf")).unwrap();
    let positioned = std::fs::read(dir.join("positioned.pdf")).unwrap();
    let expected: Vec<String> =
        serde_json::from_slice(&std::fs::read(dir.join("pdfjs-positioned-text.json")).unwrap())
            .unwrap();
    for (index, text) in expected.iter().enumerate() {
        let page = Page::extract(positioned.clone(), index, expected.len()).unwrap();
        assert_eq!(page.text(0..=page.glyphs.len() - 1), *text);
        let (start, end) = page.find("alpha betas", None).unwrap();
        assert_eq!(page.text(start..=end), "Alpha Betas");
        let gap = &page.glyphs[start + 5];
        assert_eq!(gap.ch, ' ');
        let [l, t, r, b] = gap.bounds;
        assert_eq!(page.hit((l + r) / 2., (t + b) / 2.), Some(start + 5));
    }
    let found = Page::request(original.clone(), 0, 2, "PAGE 2", None)
        .unwrap()
        .unwrap();
    assert_eq!(found.index, 1);
    let (a, b) = found.selection.unwrap();
    assert_eq!(found.page.text(a..=b), "page 2");
    assert!(
        Page::request(original, 0, 2, "No such title", None)
            .unwrap()
            .is_none()
    );
}
