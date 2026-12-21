//! Direct marks override inherited toggles. Hidden text is never guessed visible
//! when an invalid or cyclic style chain prevents resolving visibility.
use super::{attr, child, compat, on, tag, value, xml, Parts, Node, Notes, Result, BAD, LIMIT};
use musebench_core::work::blocks::colors::{RunColors, word_highlight};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default)]
pub(super) struct Marks {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub code: Option<bool>,
    // Conservative provenance flags: inherited or direct properties may be
    // overridden elsewhere, so the report describes possible normalization.
    pub foreground: Option<Option<u32>>,
    pub highlight: Option<Option<u32>>,
    pub shading: Option<Option<u32>>,
    pub color_loss: bool,
    pub highlight_loss: bool,
    pub strike_loss: bool,
    hidden: Option<bool>,
    web_hidden: Option<bool>,
    special: Option<bool>,
    unresolved: bool,
}
impl Marks {
    pub(super) fn write_colors(self, run: &mut serde_json::Value) {
        RunColors { foreground: self.foreground.flatten(), highlight: self.highlight.flatten(), shading: self.shading.flatten() }.write(run);
    }
    pub(super) fn invisible(self) -> bool {
        self.unresolved || [self.hidden, self.web_hidden, self.special].contains(&Some(true))
    }
    pub(super) fn unresolved(self) -> bool {
        self.unresolved
    }
    fn read(props: Option<Node<'_, '_>>) -> Result<Self> {
        let Some(p) = props else { return Ok(Self::default()); };
        let property = |key: &str| child(p, key).map(on);
        for name in ["vanish", "webHidden", "specVanish", "rStyle", "strike", "dstrike", "color", "highlight", "shd"] {
            if compat::children(p).filter(|n| tag(*n) == name).count() > 1 { return Err(BAD); }
        }
        let strike = child(p, "strike");
        let strike_supported = |n: Node<'_, '_>| attr(n, "val").is_none_or(|v| {
            matches!(v.to_ascii_lowercase().as_str(), "true" | "false" | "on" | "off" | "1" | "0")
        });
        let font = child(p, "rFonts").and_then(|n| attr(n, "ascii").or_else(|| attr(n, "hAnsi")));
        let hex = |v: &str| if v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()) { u32::from_str_radix(v, 16).ok() } else { None };
        let color = child(p, "color");
        let highlight = child(p, "highlight");
        let shading = child(p, "shd");
        let fg = color.and_then(|n| attr(n, "val")).and_then(|v| if v.eq_ignore_ascii_case("auto") { Some(None) } else { hex(v).map(Some) });
        let hi = highlight.and_then(|n| attr(n, "val")).and_then(|v| if v.eq_ignore_ascii_case("none") { Some(None) } else { word_highlight(v).map(Some) });
        let shade = shading.and_then(|n| {
            if attr(n, "val") == Some("nil") { return Some(None); }
            if attr(n, "val") != Some("clear") { return None; }
            attr(n, "fill").and_then(|v| if v.eq_ignore_ascii_case("auto") { Some(None) } else { hex(v).map(Some) })
        });
        Ok(Self {
            foreground: fg.or_else(|| color.map(|_| None)),
            highlight: hi.or_else(|| highlight.map(|_| None)),
            shading: shade.or_else(|| shading.map(|_| None)),
            bold: property("b").or_else(|| property("bCs")),
            italic: property("i").or_else(|| property("iCs")),
            underline: property("u"),
            strike: strike.filter(|n| strike_supported(*n)).map(on),
            code: font.map(|s| matches!(s.to_ascii_lowercase().as_str(),
                "courier new" | "courier" | "consolas" | "cascadia code" | "cascadia mono" | "monospace")),
            color_loss: color.is_some_and(|n| fg.is_none() || attr(n, "themeColor").is_some()),
            highlight_loss: (highlight.is_some() && hi.is_none()) || shading.is_some_and(|n| shade.is_none() || attr(n, "themeFill").is_some()),
            strike_loss: strike.is_some_and(|n| !strike_supported(n)) || child(p, "dstrike").is_some(),
            hidden: property("vanish"),
            web_hidden: property("webHidden"),
            special: property("specVanish"),
            unresolved: false,
        })
    }
    fn apply(mut self, layer: Self, toggles: bool) -> Self {
        let apply = |prior: Option<bool>, next: Option<bool>| match next {
            Some(true) if toggles => Some(!prior.unwrap_or(false)),
            Some(false) if toggles => prior,
            _ => next.or(prior),
        };
        self.bold = apply(self.bold, layer.bold);
        self.italic = apply(self.italic, layer.italic);
        self.strike = apply(self.strike, layer.strike);
        self.hidden = apply(self.hidden, layer.hidden);
        self.underline = layer.underline.or(self.underline);
        self.code = layer.code.or(self.code);
        self.web_hidden = layer.web_hidden.or(self.web_hidden);
        self.special = layer.special.or(self.special);
        self.foreground = layer.foreground.or(self.foreground);
        self.highlight = layer.highlight.or(self.highlight);
        self.shading = layer.shading.or(self.shading);
        self.color_loss |= layer.color_loss;
        self.highlight_loss |= layer.highlight_loss;
        self.strike_loss |= layer.strike_loss;
        self.unresolved |= layer.unresolved;
        self
    }
}

// Paragraph properties inherit independently. A direct numId of zero
// explicitly cancels numbering inherited from the paragraph style.
#[derive(Default, Clone, Copy)]
pub(super) struct Paragraph {
    pub num: Option<u32>,
    pub level: Option<u8>,
    pub heading: Option<u8>,
    pub page_before: Option<bool>,
    pub alignment: Option<&'static str>,
    pub bidi: Option<bool>,
    pub spacing: bool,
    before: Option<Option<u32>>,
    after: Option<Option<u32>>,
    line: Option<Option<u32>>,
    line_rule: Option<Option<&'static str>>,
}
impl Paragraph {
    fn apply(mut self, layer: Self) -> Self {
        self.num = layer.num.or(self.num);
        self.level = layer.level.or(self.level);
        self.heading = layer.heading.or(self.heading);
        self.page_before = layer.page_before.or(self.page_before);
        self.alignment = layer.alignment.or(self.alignment);
        self.bidi = layer.bidi.or(self.bidi);
        self.before = layer.before.or(self.before);
        self.after = layer.after.or(self.after);
        self.line = layer.line.or(self.line);
        self.line_rule = layer.line_rule.or(self.line_rule);
        self.spacing |= layer.spacing;
        self
    }
    pub(super) fn export_layout(self) -> (Option<&'static str>, Option<u32>, Option<u32>, Option<(u32, &'static str)>) {
        // Explicit physical alignment survives independently of direction.
        // Logical RTL edges still require the original bidi paragraph model.
        let alignment = match self.alignment {
            Some(edge @ ("left" | "right" | "center")) => Some(edge),
            Some("start") if self.bidi != Some(true) => Some("left"),
            Some("end") if self.bidi != Some(true) => Some("right"),
            Some("justified") if self.bidi != Some(true) => Some("both"),
            _ => None,
        };
        let line = self.line.flatten().zip(self.line_rule.unwrap_or(Some("auto")));
        (alignment, self.before.flatten(), self.after.flatten(), line)
    }
    pub(super) fn alignment_loss(self) -> Option<&'static str> {
        let rtl = self.bidi == Some(true);
        match self.alignment {
            Some("left") | Some("end") if rtl => None,
            Some("left") | Some("start") | None if !rtl => None,
            None => Some("right-to-left default"),
            Some("start") => Some("right-to-left start"),
            Some("end") => Some("end (right)"),
            Some(alignment) => Some(alignment),
        }
    }
    fn read(props: Option<Node<'_, '_>>, style: Option<&str>) -> Result<Self> {
        let num = props.and_then(|p| child(p, "numPr"));
        let integer = |n: Option<Node<'_, '_>>, key: &str| {
            n.and_then(|v| value(v, key)).map(|s| s.parse::<u32>().map_err(|_| BAD)).transpose()
        };
        let level = integer(num, "ilvl")?;
        if level.is_some_and(|n| n > 8) { return Err(BAD); }
        let heading = match integer(props, "outlineLvl")? {
            Some(value) => Some(if value < 6 { value as u8 + 1 } else { 0 }),
            None => style.and_then(|s| {
                s.to_ascii_lowercase().strip_prefix("heading")?.trim().parse::<u8>().ok()
            }).filter(|n| (1..=6).contains(n)),
        };
        let spacing = props.and_then(|p| child(p, "spacing"));
        let dimension = |name: &str, auto: &str| {
            spacing.and_then(|n| {
                let automatic = attr(n, auto);
                if attr(n, if name == "before" { "beforeLines" } else { "afterLines" }).is_some()
                    || automatic.is_some_and(|v| !matches!(v, "0" | "false" | "off")) {
                    Some(None)
                } else {
                    attr(n, name).map(|v| v.parse::<u32>().ok().filter(|v| *v <= 31680))
                }
            })
        };
        let line = spacing.and_then(|n| attr(n, "line").map(|v| v.parse::<u32>().ok().filter(|v| (1..=31680).contains(v))));
        let line_rule = spacing.and_then(|n| attr(n, "lineRule").map(|v| match v {
            "auto" => Some("auto"), "exact" => Some("exact"), "atLeast" => Some("atLeast"), _ => None,
        }));
        Ok(Self {
            before: dimension("before", "beforeAutospacing"),
            after: dimension("after", "afterAutospacing"),
            line,
            line_rule,
            num: integer(num, "numId")?,
            level: level.map(|v| v as u8),
            heading,
            page_before: props.and_then(|p| child(p, "pageBreakBefore")).map(on),
            alignment: props.and_then(|p| child(p, "jc")).map(|jc| match attr(jc, "val") {
                Some("left") => "left",
                Some("start") => "start",
                Some("right") => "right",
                Some("end") => "end",
                Some("center") => "center",
                Some("both") => "justified",
                Some("distribute") => "distributed",
                Some("thaiDistribute") => "Thai distributed",
                Some("mediumKashida") => "medium Kashida",
                Some("lowKashida") => "low Kashida",
                Some("highKashida") => "high Kashida",
                Some("numTab") => "number tab",
                _ => "unrecognized alignment",
            }),
            bidi: props.and_then(|p| child(p, "bidi")).map(on),
            spacing: props.and_then(|p| child(p, "spacing")).is_some(),
        })
    }
}

#[derive(Default)]
struct Category {
    default: Option<String>,
    resolved: BTreeMap<String, Marks>,
    properties: BTreeMap<String, Paragraph>,
}
impl Category {
    fn parse(root: Node<'_, '_>, kind: &str) -> Result<Self> {
        let mut set = Self::default();
        let mut entries = BTreeMap::new();
        for style in compat::children(root).filter(|n| tag(*n) == "style" && attr(*n, "type") == Some(kind)) {
            for key in ["rPr", "basedOn"] {
                if compat::children(style).filter(|n| tag(*n) == key).count() > 1 { return Err(BAD); }
            }
            let Some(id) = attr(style, "styleId") else { continue; };
            let parent = value(style, "basedOn");
            if id.is_empty() || id.len() > 512 || parent.is_some_and(|s| s.len() > 512)
                || entries.len() >= 4096
                || entries.contains_key(id)
            {
                return Err(BAD);
            }
            let props = if matches!(kind, "paragraph" | "numbering") {
                let mut props = Paragraph::read(child(style, "pPr"), Some(id))?;
                // Localized Word installations often store an opaque style ID
                // and the built-in heading name separately.
                if props.heading.is_none() {
                    props.heading = Paragraph::read(None, value(style, "name"))?.heading;
                }
                props
            } else { Paragraph::default() };
            entries.insert(id, (parent, Marks::read(child(style, "rPr"))?, props));
            if attr(style, "default").is_some_and(|v| {
                v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on")
            }) {
                if set.default.replace(id.into()).is_some() { return Err(BAD); }
            }
        }
        let other_concealment = entries.values().any(|(_, marks, _)| {
            marks.web_hidden == Some(true) || marks.special == Some(true)
        });
        for &id in entries.keys() {
            let mut queue = Vec::new();
            let mut seen = BTreeSet::new();
            let mut cursor = Some(id);
            let mut unresolved = false;
            while let Some(name) = cursor {
                if queue.len() >= 256 || !seen.insert(name) {
                    unresolved = true;
                    break;
                }
                let Some(&(parent, marks, props)) = entries.get(name) else { break; };
                queue.push((marks, props));
                cursor = parent;
            }
            let mut combined = Marks::default();
            let mut properties = Paragraph::default();
            // A damaged or unused chain should not discard unrelated text.
            // Do not guess at visibility or inherit properties from a cycle.
            if unresolved {
                combined.unresolved = true;
                // A direct vanish=off can resolve the ordinary visibility
                // toggle. It cannot resolve independent concealment flags.
                // Keep those conservative if a chain is cyclic or truncated.
                if queue.len() >= 256 && other_concealment {
                    combined.web_hidden = Some(true);
                    combined.special = Some(true);
                } else {
                    for (marks, _) in queue {
                        if marks.web_hidden == Some(true) { combined.web_hidden = Some(true); }
                        if marks.special == Some(true) { combined.special = Some(true); }
                    }
                }
            } else {
                for (marks, props) in queue.into_iter().rev() {
                    combined = combined.apply(marks, true);
                    properties = properties.apply(props);
                }
            }
            set.resolved.insert(id.into(), combined);
            if matches!(kind, "paragraph" | "numbering") { set.properties.insert(id.into(), properties); }
        }
        Ok(set)
    }
    fn get(&self, style: Option<&str>) -> Marks {
        style.or(self.default.as_deref()).and_then(|id| self.resolved.get(id)).copied().unwrap_or_default()
    }
}

#[derive(Default)]
pub(super) struct Styles {
    defaults: Marks,
    paragraph_defaults: Paragraph,
    paragraphs: Category,
    characters: Category,
    numbering: Category,
}
impl Styles {
    pub(super) fn numbering_id(&self, name: &str) -> Option<u32> {
        self.numbering.properties.get(name)?.num.filter(|id| *id != 0)
    }

    pub(super) fn paragraph_style<'a>(&'a self, p: Node<'a, '_>) -> Option<&'a str> {
        child(p, "pPr").and_then(|v| value(v, "pStyle")).or(self.paragraphs.default.as_deref())
    }

    pub(super) fn properties(&self, p: Node<'_, '_>) -> Result<Paragraph> {
        let props = child(p, "pPr");
        let id = self.paragraph_style(p);
        if id.is_some_and(|s| s.len() > 512) { return Err(LIMIT); }
        let inherited = id.and_then(|s| self.paragraphs.properties.get(s)).copied().unwrap_or_default();
        Ok(self.paragraph_defaults.apply(inherited).apply(Paragraph::read(props, id)?))
    }

    pub(super) fn read(parts: &Parts, path: &str, notes: &mut Notes) -> Result<Self> {
        if !parts.contains_key(path) { return Ok(Self::default()); }
        let doc = xml(parts, path)?;
        let root = doc.root_element();
        if tag(root) != "styles" { return Err(BAD); }
        compat::check(root, notes)?;
        // A selected branch may introduce a second default. Picking the
        // first one would make hidden runs depend on XML order.
        let mut defaults = Some(root);
        for name in ["docDefaults", "rPrDefault", "rPr"] {
            let Some(parent) = defaults else { break; };
            let mut matches = compat::children(parent).filter(|n| tag(*n) == name);
            defaults = matches.next();
            if matches.next().is_some() { return Err(BAD); }
        }
        let paragraphs = child(root, "docDefaults")
            .and_then(|v| child(v, "pPrDefault")).and_then(|v| child(v, "pPr"));
        Ok(Self {
            defaults: Marks::read(defaults)?,
            paragraph_defaults: Paragraph::read(paragraphs, None)?,
            paragraphs: Category::parse(root, "paragraph")?,
            characters: Category::parse(root, "character")?,
            numbering: Category::parse(root, "numbering")?,
        })
    }
    pub(super) fn paragraph(&self, p: Node<'_, '_>) -> Result<Marks> {
        let props = child(p, "pPr");
        if compat::children(p).filter(|n| tag(*n) == "pPr").count() > 1
            || props.is_some_and(|n| compat::children(n).filter(|c| tag(*c) == "pStyle").count() > 1)
        {
            return Err(BAD);
        }
        Ok(self.defaults.apply(self.paragraphs.get(props.and_then(|n| value(n, "pStyle"))), true))
    }
    pub(super) fn run(&self, run: Node<'_, '_>, paragraph: Marks) -> Result<Marks> {
        if compat::children(run).filter(|n| tag(*n) == "rPr").count() > 1 { return Err(BAD); }
        let props = child(run, "rPr");
        let id = props.and_then(|p| value(p, "rStyle"));
        if id.is_some_and(|s| s.len() > 512) { return Err(LIMIT); }
        let direct = Marks::read(props)?;
        let mut resolved = paragraph.apply(self.characters.get(id), true).apply(direct, false);
        // Direct Word run formatting is absolute. An unresolved toggle
        // chain still hides runs with no explicit visibility instruction.
        if direct.hidden == Some(false) && resolved.unresolved {
            let visible = props.and_then(|p| child(p, "vanish")).is_some_and(|flag| {
                let mut values = flag.attributes()
                    .filter(|a| a.name() == "val" && super::word(a.namespace()));
                values.next().is_some_and(|a| {
                    let v = a.value();
                    v == "0" || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off")
                }) && values.next().is_none()
            });
            if visible { resolved.unresolved = false; }
        }
        Ok(resolved)
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn logical_ltr_alignment_is_preserved_for_docx_export() {
    let start = Paragraph { alignment: Some("start"), bidi: Some(false), ..Default::default() };
    let end = Paragraph { alignment: Some("end"), bidi: Some(false), ..Default::default() };
    assert_eq!(start.export_layout().0, Some("left"));
    assert_eq!(end.export_layout().0, Some("right"));
    // The editor still normalizes end alignment and must disclose it.
    assert!(end.alignment_loss().is_some());
    let rtl = Paragraph { alignment: Some("end"), bidi: Some(true), ..Default::default() };
    assert_eq!(rtl.export_layout().0, None);
    for edge in ["left", "right", "center"] {
        let explicit = Paragraph { alignment: Some(edge), bidi: Some(true), ..Default::default() };
        assert_eq!(explicit.export_layout().0, Some(edge));
    }
}
