//! Follow only internal, typed slide-layout → master → theme relationships.
use super::*;

fn related(parts: &Parts, start: &str, kind: &str, folder: &str) -> Option<String> {
    let (dir, file) = start.rsplit_once('/')?;
    let doc = child_xml(parts, &format!("{dir}/_rels/{file}.rels")).ok()?;
    let mut found = None;
    for r in doc.root_element().children().filter(|r| {
        r.has_tag_name((
            "http://schemas.openxmlformats.org/package/2006/relationships",
            "Relationship",
        ))
    }) {
        let Some((domain, role)) = r.attribute("Type").and_then(|v| v.rsplit_once('/')) else {
            continue;
        };
        if !matches!(
            domain,
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                | "http://purl.oclc.org/ooxml/officeDocument/relationships"
        ) || role != kind
        {
            continue;
        }
        if found.is_some() || r.attribute("TargetMode").is_some_and(|m| m != "Internal") {
            return None;
        }
        let Some(target) = r.attribute("Target") else {
            continue;
        };
        let path = target
            .strip_prefix("../")
            .or_else(|| target.strip_prefix("/ppt/"))?;
        let (container, leaf) = path.split_once('/')?;
        if container != folder
            || leaf.is_empty()
            || leaf.starts_with('.')
            || leaf.len() > 240
            || !leaf.ends_with(".xml")
            || leaf.contains(['/', '\\', ':', '%', '?', '#'])
        {
            return None;
        }
        found = Some(format!("ppt/{container}/{leaf}"));
    }
    found
}
#[derive(Default)]
pub(super) struct Palette {
    scheme: BTreeMap<String, u32>,
    map: BTreeMap<String, String>,
    pub major: Option<String>,
    pub minor: Option<String>,
    table_fill: Vec<ThemeFill>,
}
enum ThemeFill {
    Reference,
    Solid(u32),
    Scheme(String),
    Complex,
}

fn mix_linear(component: f32, weight: f32, target: f32) -> f32 {
    // DrawingML tint and shade mix linear intensities, then return an 8-bit sRGB channel.
    let linear = if component <= 0.04045 {
        component / 12.92
    } else {
        ((component + 0.055) / 1.055).powf(2.4)
    };
    let mixed = linear * weight + target * (1. - weight);
    let srgb = if mixed <= 0.0031308 {
        12.92 * mixed
    } else {
        1.055 * mixed.powf(1. / 2.4) - 0.055
    };
    (srgb.clamp(0., 1.) * 255.).round() / 255.
}
fn hex(value: &str) -> Option<u32> {
    (value.len() == 6 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(value, 16).ok())
        .flatten()
}
impl Palette {
    fn read(theme: Node<'_, '_>) -> Self {
        let mut palette = Self::default();
        let Some(elements) = child(theme, A, "themeElements") else {
            return palette;
        };
        if let Some(scheme) = child(elements, A, "clrScheme") {
            for slot in scheme.children().filter(Node::is_element) {
                if let Some(value) = child(slot, A, "srgbClr")
                    .and_then(|c| c.attribute("val"))
                    .and_then(hex)
                    .or_else(|| {
                        child(slot, A, "sysClr")
                            .and_then(|c| c.attribute("lastClr"))
                            .and_then(hex)
                    })
                {
                    palette.scheme.insert(slot.tag_name().name().into(), value);
                }
            }
        }
        if let Some(fonts) = child(elements, A, "fontScheme") {
            let latin = |name| {
                child(fonts, A, name)
                    .and_then(|f| child(f, A, "latin"))
                    .and_then(|f| f.attribute("typeface"))
                    .filter(|s| !s.is_empty() && s.len() <= 80 && !s.chars().any(char::is_control))
                    .map(str::to_owned)
            };
            palette.major = latin("majorFont");
            palette.minor = latin("minorFont");
        }
        if let Some(fills) =
            child(elements, A, "fmtScheme").and_then(|f| child(f, A, "fillStyleLst"))
        {
            for fill in fills.children().filter(Node::is_element).take(100) {
                let rule = if is(fill, A, "solidFill") {
                    if let Some(c) = fill
                        .children()
                        .find(Node::is_element)
                        .filter(|c| !c.children().any(|n| n.is_element()))
                    {
                        if is(c, A, "schemeClr") {
                            match c.attribute("val") {
                                Some("phClr") => ThemeFill::Reference,
                                Some(key) => ThemeFill::Scheme(key.to_owned()),
                                _ => ThemeFill::Complex,
                            }
                        } else {
                            palette
                                .color(fill)
                                .map(ThemeFill::Solid)
                                .unwrap_or(ThemeFill::Complex)
                        }
                    } else {
                        ThemeFill::Complex
                    }
                } else {
                    ThemeFill::Complex
                };
                palette.table_fill.push(rule);
            }
        }
        palette
    }
    pub(super) fn table_background(&self, reference: Node<'_, '_>) -> Option<u32> {
        let index = reference.attribute("idx")?.parse::<usize>().ok()?;
        match index.checked_sub(1).and_then(|i| self.table_fill.get(i)) {
            None | Some(ThemeFill::Reference) => self.color(reference),
            Some(ThemeFill::Solid(value)) => Some(*value),
            Some(ThemeFill::Scheme(key)) => {
                self.scheme.get(self.map.get(key).unwrap_or(key)).copied()
            }
            Some(ThemeFill::Complex) => None,
        }
    }
    fn add_map(&mut self, n: Option<Node<'_, '_>>) {
        if let Some(n) = n {
            for a in n.attributes().filter(|a| a.namespace().is_none()) {
                if self.scheme.contains_key(a.value()) {
                    self.map.insert(a.name().into(), a.value().into());
                }
            }
        }
    }
    pub(super) fn chart_accent(&self, index: usize) -> u32 {
        const OFFICE: [u32; 6] = [0x4472c4, 0xed7d31, 0xa5a5a5, 0xffc000, 0x5b9bd5, 0x70ad47];
        let slot = index % OFFICE.len();
        self.scheme
            .get(&format!("accent{}", slot + 1))
            .copied()
            .unwrap_or(OFFICE[slot])
    }
    pub(super) fn color(&self, n: Node<'_, '_>) -> Option<u32> {
        let node = n
            .children()
            .find(|c| is(*c, A, "srgbClr") || is(*c, A, "schemeClr") || is(*c, A, "sysClr"))?;
        let raw = if is(node, A, "srgbClr") {
            hex(node.attribute("val")?)?
        } else if is(node, A, "sysClr") {
            hex(node.attribute("lastClr")?)?
        } else {
            let key = node.attribute("val")?;
            *self
                .scheme
                .get(self.map.get(key).map(String::as_str).unwrap_or(key))?
        };
        let mut rgba = rgb(raw);
        for transform in node.children().filter(Node::is_element) {
            let factor = (number(transform, "val")? / 100000.).clamp(0., 1.);
            match transform.tag_name().name() {
                "tint" | "shade" => {
                    let target = if is(transform, A, "tint") { 1. } else { 0. };
                    rgba.r = mix_linear(rgba.r, factor, target);
                    rgba.g = mix_linear(rgba.g, factor, target);
                    rgba.b = mix_linear(rgba.b, factor, target);
                }
                "lumMod" | "lumOff" => {
                    let mut hsl: Hsla = rgba.into();
                    hsl.l = if is(transform, A, "lumMod") {
                        hsl.l * factor
                    } else {
                        (hsl.l + factor).min(1.)
                    };
                    rgba = hsl.to_rgb();
                }
                _ => {}
            }
        }
        Some(
            ((rgba.r * 255.).round() as u32) << 16
                | ((rgba.g * 255.).round() as u32) << 8
                | (rgba.b * 255.).round() as u32,
        )
    }
    pub(super) fn solid_alpha(&self, n: Node<'_, '_>) -> Option<(u32, f32)> {
        let fill = child(n, A, "solidFill")?;
        let color = self.color(fill)?;
        let base = fill.children().find(Node::is_element)?;
        let mut alpha = 1.;
        for effect in base.children().filter(Node::is_element) {
            let v = number(effect, "val").unwrap_or(100000.) / 100000.;
            match effect.tag_name().name() {
                "alpha" => alpha = v,
                "alphaMod" => alpha *= v,
                "alphaOff" => alpha += v,
                _ => {}
            }
        }
        Some((color, alpha.clamp(0., 1.)))
    }
    pub(super) fn solid(&self, n: Node<'_, '_>) -> Option<u32> {
        child(n, A, "solidFill").and_then(|fill| self.color(fill))
    }
}
#[derive(Clone)]
struct Placeholder {
    index: String,
    kind: String,
    rect: Option<Rect>,
    def: Style,
}
pub(super) struct Templates {
    pub palette: Palette,
    shapes: Vec<Placeholder>,
    pub background: Option<u32>,
}
pub(super) fn key(shape: Node<'_, '_>) -> Option<(String, String)> {
    let ph = child(shape, P, "nvSpPr")
        .and_then(|n| child(n, P, "nvPr"))
        .and_then(|n| child(n, P, "ph"))?;
    Some((
        ph.attribute("idx").unwrap_or("0").into(),
        ph.attribute("type").unwrap_or("obj").into(),
    ))
}
pub(super) fn role_style<'a, 'i>(master: Node<'a, 'i>, kind: &str) -> Option<Node<'a, 'i>> {
    let family = match kind {
        "title" | "ctrTitle" => "titleStyle",
        "body" | "obj" | "subTitle" => "bodyStyle",
        _ => "otherStyle",
    };
    child(master, P, "txStyles")
        .and_then(|n| child(n, P, family))
        .and_then(|n| child(n, A, "lvl1pPr"))
        .and_then(|n| child(n, A, "defRPr"))
}
impl Templates {
    pub fn load(parts: &Parts, path: &str, slide: Node<'_, '_>) -> Self {
        let layout_path = related(parts, path, "slideLayout", "slideLayouts");
        let master_path = layout_path
            .as_deref()
            .and_then(|p| related(parts, p, "slideMaster", "slideMasters"));
        let theme_path = master_path
            .as_deref()
            .and_then(|p| related(parts, p, "theme", "theme"));
        let layout = layout_path
            .as_deref()
            .and_then(|p| child_xml(parts, p).ok());
        let master = master_path
            .as_deref()
            .and_then(|p| child_xml(parts, p).ok());
        let theme = theme_path.as_deref().and_then(|p| child_xml(parts, p).ok());
        let mut palette = theme
            .as_ref()
            .map(|d| Palette::read(d.root_element()))
            .unwrap_or_default();
        let master = master.as_ref().map(|d| d.root_element());
        let layout = layout.as_ref().map(|d| d.root_element());
        palette.add_map(master.and_then(|m| child(m, P, "clrMap")));
        for n in [layout, Some(slide)].into_iter().flatten() {
            palette
                .add_map(child(n, P, "clrMapOvr").and_then(|c| child(c, A, "overrideClrMapping")));
        }
        let mut out = Self {
            palette,
            shapes: Vec::new(),
            background: None,
        };
        for n in [master, layout].into_iter().flatten() {
            let Some(common) = child(n, P, "cSld") else {
                continue;
            };
            if let Some(bg) = child(common, P, "bg")
                .and_then(|b| child(b, P, "bgPr"))
                .and_then(|p| out.palette.solid(p))
            {
                out.background = Some(bg);
            }
            let Some(tree) = child(common, P, "spTree") else {
                continue;
            };
            for shape in tree.children().filter(|n| is(*n, P, "sp")).take(256) {
                let Some((index, kind)) = key(shape) else {
                    continue;
                };
                let earlier = out.find(&index, &kind).cloned();
                let rect = child(shape, P, "spPr")
                    .and_then(|p| child(p, A, "xfrm"))
                    .and_then(|x| Transform::root().rect(x))
                    .or_else(|| earlier.as_ref().and_then(|b| b.rect));
                let default = earlier.map(|b| b.def).unwrap_or_else(|| {
                    Style::default()
                        .overlay(master.and_then(|m| role_style(m, &kind)), &out.palette)
                });
                let extra = child(shape, P, "txBody")
                    .and_then(|t| child(t, A, "lstStyle"))
                    .and_then(|s| child(s, A, "lvl1pPr"))
                    .and_then(|p| child(p, A, "defRPr"));
                out.shapes.push(Placeholder {
                    index,
                    kind,
                    rect,
                    def: default.overlay(extra, &out.palette),
                });
            }
        }
        out
    }
    fn find(&self, index: &str, kind: &str) -> Option<&Placeholder> {
        self.shapes
            .iter()
            .rev()
            .find(|p| p.index == index && (p.kind == kind || kind == "obj"))
            .or_else(|| self.shapes.iter().rev().find(|p| p.kind == kind))
    }
    pub fn original(&self, n: Node<'_, '_>) -> Option<(Option<Rect>, Style)> {
        let (index, kind) = key(n)?;
        self.find(&index, &kind).map(|p| (p.rect, p.def.clone()))
    }
}
