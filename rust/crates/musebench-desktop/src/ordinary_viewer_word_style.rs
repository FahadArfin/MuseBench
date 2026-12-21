//! Resolve direct and based-on Word styles before laying out the authored runs.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Spacing {
    Multiple(f32),
    Exact(f32),
    AtLeast(f32),
}

impl Spacing {
    pub(super) fn height(self, size: f32) -> f32 {
        match self {
            Self::Multiple(n) => n * size * 1.15,
            Self::Exact(px) => px,
            Self::AtLeast(px) => px.max(size * 1.15),
        }
    }
}

// Highlight is independent of run shading. An explicit 'none' cancels an
// inherited marker without removing the background below it.
fn marker(value: &str) -> Option<Option<u32>> {
    Some(Some(match value {
        "black" => 0x000000, "blue" => 0x0000ff, "cyan" => 0x00ffff,
        "green" => 0x00ff00, "magenta" => 0xff00ff, "red" => 0xff0000,
        "yellow" => 0xffff00, "white" => 0xffffff, "darkBlue" => 0x000080,
        "darkCyan" => 0x008080, "darkGreen" => 0x008000, "darkMagenta" => 0x800080,
        "darkRed" => 0x800000, "darkYellow" => 0x808000, "darkGray" => 0x808080,
        "lightGray" => 0xc0c0c0,
        "none" => return Some(None),
        _ => return None,
    }))
}

pub(super) fn shading(n: Node<'_, '_>) -> Option<Option<u32>> {
    let shade = child(n, "shd")?;
    let color = match attr(shade, "val") {
        Some("nil") => return Some(None),
        Some("solid") => attr(shade, "color"),
        _ => attr(shade, "fill"),
    }?;
    if color == "auto" { Some(None) } else { hex_color(color).map(Some) }
}

#[derive(Clone, Default)]
pub(super) struct Format {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub baseline: Option<i8>,
    pub marker: Option<Option<u32>>,
    pub shading: Option<Option<u32>>,
    pub spacing: Option<Spacing>,
    pub hidden: Option<bool>,
    pub color: Option<u32>,
    pub size: Option<f32>,
    pub font: Option<String>,
    pub align: Option<String>,
    pub list_id: Option<u32>,
    pub list_level: Option<u8>,
    pub before: Option<f32>,
    pub after: Option<f32>,
    pub left: Option<f32>,
    pub right: Option<f32>,
    pub first: Option<f32>,
}
impl Format {
    pub(super) fn overlay(&mut self, other: &Self) {
        macro_rules! apply { ($($f:ident),*) => { $(if other.$f.is_some(){self.$f.clone_from(&other.$f);})* }; }
        apply!(
            bold, italic, underline, hidden, color, size, font, align, list_id, list_level, before,
            after, left, right, first, strike, baseline, marker, shading, spacing
        );
    }
    pub(super) fn run(n: Option<Node<'_, '_>>) -> Self {
        let mut out = Self::default();
        if let Some(n) = n {
            out.bold = child(n, "b").map(enabled);
            out.italic = child(n, "i").map(enabled);
            out.hidden = child(n, "vanish").map(enabled);
            out.underline = child(n, "u").map(|v| attr(v, "val") != Some("none") && enabled(v));
            out.strike = child(n, "strike").or_else(|| child(n, "dstrike")).map(enabled);
            out.baseline = child(n, "vertAlign").and_then(|a| match attr(a, "val")? {
                "superscript" => Some(1),
                "subscript" => Some(-1),
                "baseline" => Some(0),
                _ => None,
            });
            out.marker = child(n, "highlight").and_then(|h| marker(attr(h, "val")?));
            out.shading = shading(n);
            out.size = child(n, "sz")
                .and_then(|v| attr(v, "val")?.parse::<u16>().ok())
                .filter(|s| (2..=800).contains(s))
                .map(|half| f32::from(half) * 2. / 3.);
            out.color = child(n, "color")
                .and_then(|v| attr(v, "val"))
                .and_then(hex_color);
            out.font = child(n, "rFonts")
                .and_then(|v| attr(v, "ascii").or_else(|| attr(v, "hAnsi")))
                .filter(|s| s.len() <= 160 && !s.chars().any(char::is_control))
                .map(str::to_owned);
        }
        out
    }
    pub(super) fn para(n: Option<Node<'_, '_>>) -> Self {
        let mut out = Self::default();
        if let Some(n) = n {
            out.shading = shading(n);
            if let Some(reference) = child(n, "numPr") {
                out.list_id = child(reference, "numId").and_then(|n| attr(n, "val")?.parse().ok());
                out.list_level =
                    child(reference, "ilvl").and_then(|n| attr(n, "val")?.parse().ok());
            }
            out.align = child(n, "jc")
                .and_then(|v| attr(v, "val"))
                .map(str::to_owned);
            if let Some(s) = child(n, "spacing") {
                out.before = number(s, "before");
                out.after = number(s, "after");
                out.spacing = attr(s, "line").and_then(|v| v.parse::<u16>().ok())
                    .filter(|n| *n > 0)
                    .map(|n| match attr(s, "lineRule") {
                        Some("exact") => Spacing::Exact((f32::from(n) / 15.).clamp(1., 1200.)),
                        Some("atLeast") => Spacing::AtLeast((f32::from(n) / 15.).clamp(1., 1200.)),
                        _ => Spacing::Multiple((f32::from(n) / 240.).clamp(0.1, 10.)),
                    });
            }
            if let Some(s) = child(n, "ind") {
                out.left = number(s, "start").or_else(|| number(s, "left"));
                out.right = number(s, "end").or_else(|| number(s, "right"));
                out.first = number(s, "firstLine").or_else(|| number(s, "hanging").map(|v| -v));
            }
        }
        out
    }
}
pub(super) fn hex_color(text: &str) -> Option<u32> {
    (text.len() == 6)
        .then(|| u32::from_str_radix(text, 16).ok())
        .flatten()
}
#[derive(Default)]
struct Named {
    parent: Option<String>,
    run: Format,
    para: Format,
    table: Option<Box<table::Theme>>,
}
#[derive(Default)]
pub(super) struct Styles {
    named: BTreeMap<String, Named>,
    default_para: Option<String>,
    default_table: Option<String>,
    text: Format,
    paragraph: Format,
}
impl Styles {
    pub fn open(parts: &Parts, path: Option<&str>) -> Result<Self> {
        let mut s = Self::default();
        let Some(path) = path else { return Ok(s) };
        let doc = child_xml(parts, path)?;
        let root = doc.root_element();
        if let Some(d) = child(root, "docDefaults") {
            s.text = Format::run(child(d, "rPrDefault").and_then(|n| child(n, "rPr")));
            s.paragraph = Format::para(child(d, "pPrDefault").and_then(|n| child(n, "pPr")));
        }
        for n in root.children().filter(|n| is(*n, W, "style")) {
            let Some(id) = attr(n, "styleId").filter(|s| s.len() <= 256) else {
                continue;
            };
            if s.named.len() >= 4096 {
                return Err(LAYOUT_LIMIT);
            }
            if attr(n, "type") == Some("paragraph")
                && matches!(attr(n, "default"), Some("1" | "on" | "true"))
            {
                s.default_para = Some(id.into());
            }
            if attr(n, "type") == Some("table")
                && matches!(attr(n, "default"), Some("1" | "on" | "true"))
            {
                s.default_table = Some(id.into());
            }
            let parent = child(n, "basedOn")
                .and_then(|v| attr(v, "val"))
                .map(str::to_owned);
            s.named.insert(
                id.into(),
                Named {
                    parent,
                    run: Format::run(child(n, "rPr")),
                    para: Format::para(child(n, "pPr")),
                    table: (attr(n, "type") == Some("table")).then(|| Box::new(table::Theme::parse(n))),
                },
            );
        }
        Ok(s)
    }
    fn chain(&self, id: Option<&str>) -> Vec<&Named> {
        let mut next = id.and_then(|id| self.named.get(id));
        let mut out: Vec<&Named> = Vec::new();
        while let Some(style) = next {
            if out.len() >= 32 || out.iter().any(|s| std::ptr::eq(*s, style)) {
                break;
            }
            out.push(style);
            next = style.parent.as_deref().and_then(|id| self.named.get(id));
        }
        out.reverse();
        out
    }
    pub(super) fn table(&self, id: Option<&str>) -> table::Theme {
        let mut theme = table::Theme::default();
        for named in self.chain(id.or(self.default_table.as_deref())) {
            if let Some(t) = &named.table {
                theme.overlay(t);
            }
        }
        theme
    }
    pub fn paragraph(&self, props: Option<Node<'_, '_>>, cell: Option<&table::Paint>) -> (Format, Format) {
        let id = props
            .and_then(|n| child(n, "pStyle"))
            .and_then(|v| attr(v, "val"))
            .or(self.default_para.as_deref());
        let mut para = self.paragraph.clone();
        let mut run = self.text.clone();
        if let Some(cell) = cell {
            para.overlay(&cell.para);
            run.overlay(&cell.run);
        }
        for style in self.chain(id) {
            para.overlay(&style.para);
            run.overlay(&style.run);
        }
        para.overlay(&Format::para(props));
        (para, run)
    }
    pub fn run(&self, mut base: Format, props: Option<Node<'_, '_>>) -> Format {
        let id = props
            .and_then(|n| child(n, "rStyle"))
            .and_then(|v| attr(v, "val"));
        for style in self.chain(id) {
            base.overlay(&style.run);
        }
        base.overlay(&Format::run(props));
        base
    }
}
