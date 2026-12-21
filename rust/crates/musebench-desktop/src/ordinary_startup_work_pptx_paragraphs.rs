//! Work has one style per text object. Plan measured runs or short unwrapped
//! paragraphs first, and only commit optional layers once the original
//! content is present. The fallback retains the whole editable string.
use super::*;
use musebench_core::work::{json::js_json_utf8_len, limits};

#[derive(Default)]
pub(super) struct Plans {
    objects: usize,
    shaper: runs::Shaper,
    by_id: BTreeMap<String, (Vec<Value>, bool)>,
}

// Be conservative about wrapping. Work uses a 1.2 line height. Avoid
// guessing at tab stops, manual breaks or mixed-direction line layout.
fn fits(line: &str, size: f64, width: f64) -> bool {
    if line.is_empty() || line.contains(['\r', '\t']) {
        return false;
    }
    let ems: f64 = line
        .chars()
        .map(|ch| match ch {
            ' ' => 0.4,
            'a'..='z' if ch != 'm' && ch != 'w' => 0.7,
            '0'..='9' => 0.7,
            _ => 1.1,
        })
        .sum();
    ems * size <= width
}

fn bounds(node: &Value) -> Option<Bounds> {
    // The label already contains text rotation and shape insets. Lay out
    // lines along its own vertical axis, keeping mirrored text readable.
    Some(Bounds {
        x: node["x"].as_f64()?,
        y: node["y"].as_f64()?,
        width: node["width"].as_f64()?,
        height: node["height"].as_f64()?,
        rotation: node["rotation"].as_f64()?,
        flip_x: false,
        flip_y: false,
    })
}

impl Import<'_, '_, '_> {
    pub(super) fn plan_paragraphs(
        &mut self,
        body: Node<'_, '_>,
        node: &mut Value,
        base: &TextStyle,
        palette: &Palette,
        scale: f64,
        inherited: bool,
    ) -> Result<()> {
        let paragraphs = super::compat::elements(body).filter(|n| is(*n, A, "p")).take(65).collect::<Vec<_>>();
        if paragraphs.is_empty() || paragraphs.len() > 64 {
            return Ok(());
        }
        let multiple = paragraphs
            .iter()
            .any(|p| super::compat::elements(*p).filter(|n| is(*n, A, "r") || is(*n, A, "fld")).nth(1).is_some());
        let anchor = base.layout.anchor;
        if paragraphs.len() == 1 && anchor == 0. && !multiple {
            return Ok(());
        }
        let frame = bounds(node).ok_or(INVALID)?;
        self.budget.check()?;
        // Style snapshots protect subsequent edits to the single text box.
        if paragraphs.len() == 1 {
            if let Some(runs) = runs::rich_runs(body, node["text"].as_str().ok_or(INVALID)?, base, palette, scale) {
                node["richText"] = json!({"baseStyle":node["style"],"baseOpacity":node["opacity"],"runs":runs});
            }
        }
        let measured = self.paragraphs.shaper.measure(body, node, base, palette, scale, frame, self.budget);
        self.budget.check()?;
        match measured {
            Some(runs::Measured::Uniform) => return Ok(()),
            Some(runs::Measured::Aligned(placed)) => {
                placed.write(node);
                self.warn("Vertical text alignment approximated using editable text bounds");
                return Ok(());
            }
            Some(runs::Measured::Styled(layers)) => {
                return self.keep_paragraphs(node, layers, inherited);
            }
            None if multiple => self.warn("Some mixed text uses a single style per paragraph"),
            None => {}
        }
        // If the system cannot shape a run, keep readable, short paragraphs
        // in their own styles where they fit without measured wrapping.
        let text = node["text"].as_str().ok_or(INVALID)?;
        let lines = text.split('\n').take(65).collect::<Vec<_>>();
        if lines.len() != paragraphs.len() || lines.iter().any(|line| line.trim().is_empty()) {
            return Ok(());
        }
        let mut height = 0.;
        let mut split = false;
        let mut can_fit = true;
        let mut layers = Vec::<Value>::with_capacity(lines.len());
        for (paragraph, line) in paragraphs.into_iter().zip(lines) {
            self.budget.check()?;
            let mut font = base.clone();
            font.apply_paragraph(body, Some(paragraph), palette, true);
            let size = (font.size * scale * font.layout.font_scale.unwrap_or(1.)).clamp(1., 2000.);
            let opacity = font.alpha.unwrap_or(1.);
            let style = json!({
                "fontSize":size, "fontFamily":font.family, "color":font.color,
                "fontWeight":if font.bold { 700 } else { 400 },
                "fontStyle":if font.italic { "italic" } else { "normal" },
                "textAlign":font.align,
            });
            if let Some(first) = layers.first() {
                split |= first["style"] != style || first["opacity"].as_f64() != Some(opacity);
            }
            can_fit &= fits(line, size, frame.width);
            height += size * 1.2;
            layers.push(json!({
                "type":"text", "text":line, "style":style, "opacity":opacity,
                "hidden":node["hidden"], "locked":node["locked"],
            }));
        }
        if !split && anchor == 0. {
            return Ok(());
        }
        if !can_fit || height > frame.height {
            if split {
                self.warn("Paragraphs that may wrap share the first style");
            }
            return Ok(());
        }
        let mut top = (frame.height - height) * anchor;
        if !split {
            if let Some(placed) = frame.inset([0., top, 0., 0.]) {
                placed.write(node);
                self.warn("Vertical text alignment approximated using editable text bounds");
            }
            return Ok(());
        }
        for layer in &mut layers {
            let line_height = layer["style"]["fontSize"].as_f64().ok_or(INVALID)? * 1.2;
            let Some(placed) = frame.inset([0., top, 0., (frame.height - top - line_height).max(0.)]) else {
                self.warn("Paragraphs outside position limits share the first style");
                return Ok(());
            };
            placed.write(layer);
            top += line_height;
        }
        self.keep_paragraphs(node, layers, inherited)
    }

    fn keep_paragraphs(&mut self, node: &Value, layers: Vec<Value>, inherited: bool) -> Result<()> {
        if self.paragraphs.objects + layers.len() > limits::MAX_NODES {
            self.warn("Additional paragraph styles omitted to stay within document limits");
            return Ok(());
        }
        let id = node["id"].as_str().ok_or(INVALID)?.to_owned();
        self.paragraphs.objects += layers.len();
        self.paragraphs.by_id.insert(id, (layers, inherited));
        Ok(())
    }

    pub(super) fn add_styled_paragraphs(&mut self, data: &mut Value) -> Result<()> {
        if self.paragraphs.by_id.is_empty() {
            return Ok(());
        }
        self.budget.check()?;
        let mut bytes = js_json_utf8_len(data).map_err(|_| LIMIT)? + 4096 + 1024 * self.images.len();
        let mut count = text_frames::values(data) + 64 + 24 * self.images.len();
        for (i, slide) in data["slides"].as_array_mut().ok_or(INVALID)?.iter_mut().enumerate() {
            self.slide_number = i + 1;
            let nodes = slide["nodes"].as_array_mut().ok_or(INVALID)?;
            let mut room = limits::MAX_NODES_PER_SURFACE.saturating_sub(nodes.len());
            for label in std::mem::take(nodes) {
                let id = label["id"].as_str().ok_or(INVALID)?;
                let Some((mut layers, inherited)) = self.paragraphs.by_id.remove(id) else {
                    nodes.push(label);
                    continue;
                };
                self.budget.check()?;
                let existing = label["groupId"].as_str();
                let group = existing
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("office-group-{}", self.groups + 1));
                let extra = layers.len() - 1;
                let mut size = 0;
                let mut values = 0;
                for (j, layer) in layers.iter_mut().enumerate() {
                    let key = if j == 0 { id.to_owned() } else { format!("office-node-{}", self.nodes + j) };
                    layer["id"] = key.into();
                    layer["groupId"] = group.clone().into();
                    size += js_json_utf8_len(layer).map_err(|_| LIMIT)? + 1;
                    values += text_frames::values(layer);
                }
                let next_bytes = bytes - js_json_utf8_len(&label).map_err(|_| LIMIT)? + size;
                let next_count = count - text_frames::values(&label) + values;
                if extra > room
                    || self.nodes + extra > limits::MAX_NODES
                    || next_bytes > limits::MAX_DOCUMENT_BYTES
                    || next_count > limits::MAX_VALUES
                {
                    self.warn("Additional paragraph styles omitted to stay within document limits");
                    nodes.push(label);
                    continue;
                }
                if label.get("richText").is_some() {
                    // Keep the measured editable layers on the canvas. Export
                    // can recombine them only while every layer is unchanged.
                    let parts = layers.iter().map(|layer| super::rich::fingerprint(layer).ok_or(INVALID))
                        .collect::<Result<Vec<_>>>()?;
                    let mut source = label.clone();
                    source.as_object_mut().ok_or(INVALID)?.remove("richText");
                    let mut rich = label["richText"].clone();
                    rich["source"] = source;
                    rich["parts"] = json!(parts);
                    let extra_bytes = js_json_utf8_len(&rich).map_err(|_| LIMIT)?;
                    let extra_values = text_frames::values(&rich);
                    if next_bytes.saturating_add(extra_bytes) > limits::MAX_DOCUMENT_BYTES
                        || next_count.saturating_add(extra_values) > limits::MAX_VALUES
                    {
                        bytes = next_bytes;
                        count = next_count;
                        self.warn("Additional rich text metadata omitted to stay within document limits");
                    } else {
                        bytes = next_bytes.saturating_add(extra_bytes);
                        count = next_count.saturating_add(extra_values);
                        layers[0]["richText"] = rich;
                    }
                } else {
                    bytes = next_bytes;
                    count = next_count;
                }
                room -= extra;
                self.nodes += extra;
                self.groups += usize::from(existing.is_none());
                if inherited {
                    self.inherited += extra;
                }
                nodes.extend(layers);
                self.warn(
                    "Styled text kept as grouped editable objects. Line and run positions are approximate",
                );
            }
        }
        Ok(())
    }
}
