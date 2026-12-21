//! Resolve the parts of a PowerPoint theme expressible by a Work scene style.
use super::{child, is, lists, number, yes, BTreeMap, Node, A, P};

fn family(value: &str) -> Option<String> {
    (!value.trim().is_empty()
        && value.encode_utf16().count() <= 200
        && !value.chars().any(|c| c.is_control() || "<>;{}\\".contains(c))
        && !value.starts_with('+')
        && !value.to_ascii_lowercase().contains("url("))
    .then(|| value.to_owned())
}

fn rgb(n: Node<'_, '_>) -> Option<u32> {
    let raw = if is(n, A, "srgbClr") {
        n.attribute("val")?
    } else if is(n, A, "sysClr") {
        n.attribute("lastClr")?
    } else {
        return None;
    };
    if raw.len() != 6 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(raw, 16).ok()
}

fn tint(channel: f64, weight: f64, white: bool) -> f64 {
    let linear = if channel <= 0.04045 { channel / 12.92 } else { ((channel + 0.055) / 1.055).powf(2.4) };
    let value = linear * weight + if white { 1. - weight } else { 0. };
    if value <= 0.0031308 {
        12.92 * value
    } else {
        1.055 * value.powf(1. / 2.4) - 0.055
    }
}

fn luminance(channels: &mut [f64; 3], factor: f64, offset: f64) {
    // Preserve the hue and saturation while changing HSL lightness.
    let low = channels.iter().copied().fold(1., f64::min);
    let high = channels.iter().copied().fold(0., f64::max);
    let before = (low + high) * 0.5;
    let after = (factor * before + offset).clamp(0., 1.);
    let range = before.min(1. - before);
    let scale = if range > 0. { after.min(1. - after) / range } else { 0. };
    for value in channels {
        *value = (after + (*value - before) * scale).clamp(0., 1.);
    }
}

#[derive(Default)]
pub(super) struct Palette {
    scheme: BTreeMap<String, u32>,
    aliases: BTreeMap<String, String>,
    major: Option<String>,
    minor: Option<String>,
}

impl Palette {
    pub fn load(root: Option<Node<'_, '_>>) -> Self {
        let mut palette = Self::default();
        let Some(elements) = root.and_then(|r| child(r, A, "themeElements")) else { return palette };
        if let Some(scheme) = child(elements, A, "clrScheme") {
            for slot in super::compat::elements(scheme).take(32) {
                let key = slot.tag_name().name();
                if key.len() > 24 || !is(slot, A, key) {
                    continue;
                }
                if let Some(color) = super::compat::elements(slot).find_map(rgb) {
                    palette.scheme.insert(key.into(), color);
                }
            }
        }
        let font = |key| {
            child(elements, A, "fontScheme")
                .and_then(|n| child(n, A, key))
                .and_then(|f| child(f, A, "latin"))
                .and_then(|n| n.attribute("typeface"))
                .and_then(family)
        };
        palette.major = font("majorFont");
        palette.minor = font("minorFont");
        palette
    }

    pub fn map(&mut self, root: Node<'_, '_>) {
        let map = child(root, P, "clrMap")
            .or_else(|| child(root, P, "clrMapOvr").and_then(|n| child(n, A, "overrideClrMapping")));
        let Some(map) = map else { return };
        for key in [
            "bg1", "bg2", "tx1", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
            "hlink", "folHlink",
        ] {
            if let Some(v) = map.attribute(key).filter(|v| v.len() <= 24) {
                self.aliases.insert(key.into(), v.into());
            }
        }
    }

    fn scheme_color(&self, key: &str) -> Option<u32> {
        let mapped = self.aliases.get(key).map(String::as_str).unwrap_or(match key {
            "bg1" => "lt1",
            "bg2" => "lt2",
            "tx1" => "dk1",
            "tx2" => "dk2",
            _ => key,
        });
        self.scheme.get(mapped).copied()
    }

    pub fn resolves(&self, color: Node<'_, '_>) -> bool {
        color.attribute("val").and_then(|key| self.scheme_color(key)).is_some()
    }

    pub fn color(&self, parent: Node<'_, '_>) -> Option<(String, Option<f64>)> {
        let base = super::compat::elements(parent)
            .find(|c| is(*c, A, "schemeClr") || is(*c, A, "sysClr") || is(*c, A, "srgbClr"))?;
        let value =
            if is(base, A, "schemeClr") { self.scheme_color(base.attribute("val")?)? } else { rgb(base)? };
        let mut channels = [value >> 16, (value >> 8) & 255, value & 255].map(|v| f64::from(v) / 255.);
        let mut alpha = None;
        for adjust in super::compat::elements(base) {
            let Some(factor) = adjust.attribute("val").and_then(super::pictures::fraction) else { continue };
            match adjust.tag_name().name() {
                "shade" | "tint" => {
                    for channel in &mut channels {
                        *channel = tint(*channel, factor.clamp(0., 1.), is(adjust, A, "tint"));
                    }
                }
                "lumMod" => luminance(&mut channels, factor, 0.),
                "lumOff" => luminance(&mut channels, 1., factor),
                "alpha" => alpha = Some(factor.clamp(0., 1.)),
                "alphaMod" => alpha = Some((alpha.unwrap_or(1.) * factor).clamp(0., 1.)),
                "alphaOff" => alpha = Some((alpha.unwrap_or(1.) + factor).clamp(0., 1.)),
                _ => {}
            }
        }
        if alpha == Some(0.) {
            return Some(("transparent".into(), None));
        }
        let [r, g, b] = channels.map(|v| (v * 255.).round() as u8);
        Some((format!("#{r:02X}{g:02X}{b:02X}"), alpha))
    }

    pub fn paint(
        &self,
        parent: Option<Node<'_, '_>>,
        reference: Option<Node<'_, '_>>,
    ) -> (String, Option<f64>) {
        let blank = || ("transparent".into(), None);
        if let Some(n) = parent {
            if child(n, A, "noFill").is_some() {
                return blank();
            }
            if let Some(solid) = child(n, A, "solidFill") {
                return self.color(solid).unwrap_or_else(blank);
            }
            // Work styles store one color. Keep representative ink instead
            // of losing a whole gradient or patterned object.
            if let Some(stops) = child(n, A, "gradFill").and_then(|g| child(g, A, "gsLst")) {
                let stop = super::compat::elements(stops)
                    .filter(|s| is(*s, A, "gs"))
                    .filter_map(|s| Some(((number(s, "pos")? - 50_000.).abs(), self.color(s)?)))
                    .min_by(|(a, _), (b, _)| a.total_cmp(b));
                if let Some((_, color)) = stop {
                    return color;
                }
            }
            if let Some(ink) =
                child(n, A, "pattFill").and_then(|p| child(p, A, "fgClr")).and_then(|c| self.color(c))
            {
                return ink;
            }
        }
        reference
            .filter(|r| r.attribute("idx") != Some("0"))
            .and_then(|r| self.color(r))
            .unwrap_or_else(blank)
    }
}

#[derive(Clone)]
pub(super) struct TextStyle {
    // Levels 2 through 9 are resolved independently. Entries never contain
    // nested alternates. Cloning a base for each run shares these defaults.
    levels: Option<std::sync::Arc<[TextStyle; 8]>>,
    pub markers: lists::Defaults,
    pub layout: super::text_frames::TextLayout,
    pub family: String,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    pub align: &'static str,
    pub color: String,
    pub alpha: Option<f64>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            levels: None,
            markers: lists::Defaults::default(),
            layout: Default::default(),
            family: "Arial".into(),
            size: 24.,
            bold: false,
            italic: false,
            align: "left",
            color: "#172033".into(),
            alpha: None,
        }
    }
}

impl TextStyle {
    pub(super) fn run(&mut self, run: Node<'_, '_>, palette: &Palette) {
        if let Some(size) = number(run, "sz").map(|s| s / 100.).filter(|s| (1.0..=2000.0).contains(s)) {
            self.size = size;
        }
        if run.has_attribute("b") {
            self.bold = yes(run, "b");
        }
        if run.has_attribute("i") {
            self.italic = yes(run, "i");
        }
        if child(run, A, "noFill").is_some() {
            self.color = "transparent".into();
            self.alpha = None;
        } else if let Some(ink) = child(run, A, "solidFill").and_then(|n| palette.color(n)) {
            (self.color, self.alpha) = ink;
        }
        let face = child(run, A, "latin").and_then(|n| n.attribute("typeface"));
        if let Some(font) = match face {
            Some("+mj-lt") => palette.major.clone(),
            Some("+mn-lt") => palette.minor.clone(),
            Some(text) => family(text),
            None => None,
        } {
            self.family = font;
        }
    }

    pub fn paragraph(&mut self, node: Node<'_, '_>, palette: &Palette) {
        self.align = match node.attribute("algn") {
            Some("ctr") => "center",
            Some("r") => "right",
            Some("l") => "left",
            Some("just" | "justLow" | "dist") => "justify",
            _ => self.align,
        };
        if let Some(props) = child(node, A, "defRPr") {
            self.run(props, palette);
        }
    }

    fn level_mut(&mut self, level: usize) -> &mut Self {
        if level == 0 { return self; }
        if self.levels.is_none() {
            self.levels=Some(std::sync::Arc::new(std::array::from_fn(|_|self.clone())));
        }
        &mut std::sync::Arc::make_mut(self.levels.as_mut().unwrap())[level-1]
    }

    pub fn inherit_list(&mut self, style: Node<'_, '_>, palette: &Palette) {
        self.markers.overlay(style);
        if let Some(p)=child(style,A,"defPPr") {
            self.paragraph(p,palette);
            if let Some(levels)=self.levels.as_mut() {
                for level in std::sync::Arc::make_mut(levels) { level.paragraph(p,palette); }
            }
        }
        // Establish the other levels before applying level one's overrides.
        let mut seen=[false;9];
        for props in super::compat::elements(style) {
            if props.tag_name().namespace()!=Some(A) { continue; }
            let Some(level)=props.tag_name().name().strip_prefix("lvl")
                .and_then(|s|s.strip_suffix("pPr")).filter(|s|s.len()==1)
                .and_then(|s|s.parse::<usize>().ok()).filter(|i|(1..=9).contains(i)) else {continue;};
            if std::mem::replace(&mut seen[level-1],true) {continue;}
            if level==1 {let _=self.level_mut(1);}
            self.level_mut(level-1).paragraph(props,palette);
            if seen.iter().all(|v|*v){break;}
        }
    }

    pub fn inherit_placeholder(&mut self, body: Node<'_, '_>, palette: &Palette) {
        let mut seen=[false;9];
        for p in super::compat::elements(body).filter(|n|is(*n,A,"p")).take(64) {
            let Some(props)=child(p,A,"pPr") else {continue;};
            let Some(level)=props.attribute("lvl").unwrap_or("0").parse::<usize>().ok().filter(|l|*l<9) else {continue;};
            if std::mem::replace(&mut seen[level],true){continue;}
            if level==0 {let _=self.level_mut(1);}
            self.level_mut(level).paragraph(props,palette);
        }
    }

    pub fn overlay_base(&mut self, shape: Node<'_, '_>, palette: &Palette) {
        if let Some(reference) = child(shape, P, "style").and_then(|s| child(s, A, "fontRef")) {
            let font = match reference.attribute("idx") {
                Some("major") => palette.major.as_ref(),
                Some("minor") => palette.minor.as_ref(),
                _ => None,
            };
            let ink=palette.color(reference);
            let apply=|target:&mut Self| {
                if let Some(name)=font {target.family=name.clone();}
                if let Some(color)=&ink {(target.color,target.alpha)=color.clone();}
            };
            apply(self);
            if let Some(levels)=self.levels.as_mut() {
                for level in std::sync::Arc::make_mut(levels) {apply(level);}
            }
        }
        let Some(body) = child(shape, P, "txBody") else { return };
        if let Some(props) = child(body, A, "bodyPr") {
            self.layout.overlay(props);
        }
        if let Some(style)=child(body,A,"lstStyle") {self.inherit_list(style,palette);}
    }

    pub fn apply_paragraph(
        &mut self,
        _body: Node<'_, '_>,
        p: Option<Node<'_, '_>>,
        palette: &Palette,
        runs: bool,
    ) {
        let props = p.and_then(|p| child(p, A, "pPr"));
        let level = props
            .and_then(|n| n.attribute("lvl"))
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|v| *v < 9)
            .unwrap_or(0);
        if level > 0 {
            if let Some(levels)=self.levels.take() {
                let (markers,layout)=(self.markers,self.layout.clone());
                *self=levels[level-1].clone();
                self.markers=markers;
                self.layout=layout;
            }
        }
        if let Some(props) = props {
            self.paragraph(props, palette);
        }
        if runs {
            // Ignore formatting metadata on the break or a blank run.
            // It must not recolor the whole visible paragraph.
            if let Some(run) = p.and_then(|p| {
                super::compat::elements(p).find(|n| {
                    (is(*n, A, "r") || is(*n, A, "fld"))
                        && child(*n, A, "t").and_then(|t| t.text()).is_some_and(|t| !t.is_empty())
                })
            }) {
                if let Some(props) = child(run, A, "rPr") {
                    self.run(props, palette);
                }
            }
        }
    }
}
