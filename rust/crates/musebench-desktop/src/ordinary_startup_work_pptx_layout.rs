//! Resolve one internal slide → layout → master → theme chain. Copy real
//! artwork behind the slide's own nodes without copying placeholder prompts.
use super::*;

use super::compat::{MC, select};

struct Part<'a> {
    doc: Document<'a>,
    links: Links,
}

fn common<'a, 'b>(root: Node<'a, 'b>) -> Option<Node<'a, 'b>> {
    child(root, P, "cSld")
}

fn shapes<'a, 'b>(root: Node<'a, 'b>) -> Option<Node<'a, 'b>> {
    child(common(root)?, P, "spTree")
}

fn master_visible(root: Node<'_, '_>) -> bool {
    !disabled(root, "showMasterSp")
}

fn placeholder<'a, 'b>(shape: Node<'a, 'b>) -> Option<Node<'a, 'b>> {
    let meta = compat::elements(shape).find(|n| n.tag_name().name().starts_with("nv"))?;
    child(child(meta, P, "nvPr")?, P, "ph")
}

fn role<'a>(ph: Node<'a, '_>) -> &'a str {
    match ph.attribute("type").filter(|s| s.len() <= 32) {
        Some("ctrTitle") => "title",
        Some(value) => value,
        None => "obj",
    }
}

fn index(ph: Node<'_, '_>) -> Option<u32> {
    ph.attribute("idx").unwrap_or("0").parse().ok()
}

#[derive(Clone)]
struct Slot {
    kind: String,
    bounds: Option<Bounds>,
    font: TextStyle,
}

#[derive(Default)]
pub(super) struct Template {
    pub palette: Palette,
    by_index: BTreeMap<u32, Slot>,
    by_role: BTreeMap<String, Slot>,
    styles: BTreeMap<&'static str, TextStyle>,
}

impl Template {
    fn presentation_defaults(&mut self, style: Option<Node<'_, '_>>) {
        let Some(style) = style else { return; };
        // Resolve the presentation-wide baseline before master role styles,
        // layout placeholders and the slide's own paragraph properties.
        let mut defaults = TextStyle::default();
        defaults.inherit_list(style, &self.palette);
        for key in ["titleStyle", "bodyStyle", "otherStyle"] {
            self.styles.insert(key, defaults.clone());
        }
    }

    pub fn defaults(&self, shape: Node<'_, '_>) -> (Option<Bounds>, TextStyle) {
        let Some(ph) = placeholder(shape) else {
            return (None, self.styles.get("otherStyle").cloned().unwrap_or_default());
        };
        let kind = role(ph);
        // A slide placeholder with only an index inherits its role (even
        // title) from the matching layout. Treat an untyped, unindexed
        // placeholder as index zero only if that slot is available.
        let slot = index(ph)
            .and_then(|i| self.by_index.get(&i))
            .filter(|s| !ph.has_attribute("type") || kind == s.kind || kind == "obj" && s.kind != "title")
            .or_else(|| self.by_role.get(kind))
            .or_else(|| matches!(kind, "obj" | "subTitle").then(|| self.by_role.get("body")).flatten());
        if let Some(slot) = slot {
            return (slot.bounds, slot.font.clone());
        }
        let style = match kind {
            "title" => "titleStyle",
            "body" | "subTitle" | "obj" => "bodyStyle",
            _ => "otherStyle",
        };
        (None, self.styles.get(style).cloned().unwrap_or_default())
    }

    fn inherit(&mut self, root: Node<'_, '_>, import: &mut Import<'_, '_, '_>) -> Result<()> {
        if let Some(styles) = child(root, P, "txStyles") {
            for key in ["titleStyle", "bodyStyle", "otherStyle"] {
                if let Some(style) = child(styles, P, key) {
                    let defaults = self.styles.entry(key).or_default();
                    defaults.inherit_list(style, &self.palette);
                }
            }
        }
        let Some(tree) = shapes(root) else { return Ok(()) };
        // Resolve the entire level against its parent before adding siblings.
        // Two body placeholders in one layout may have different bounds.
        let mut slots = Vec::new();
        let mut remaining = 12_000;
        self.collect_slots(tree, Transform::root(), 0, &mut remaining, &mut slots, import)?;
        for (i, slot) in slots {
            if let Some(i) = i {
                self.by_index.insert(i, slot.clone());
            }
            self.by_role.insert(slot.kind.clone(), slot);
        }
        Ok(())
    }

    fn collect_slots(
        &self,
        tree: Node<'_, '_>,
        transform: Transform,
        depth: usize,
        remaining: &mut usize,
        slots: &mut Vec<(Option<u32>, Slot)>,
        import: &mut Import<'_, '_, '_>,
    ) -> Result<()> {
        for shape in tree.children().filter(Node::is_element) {
            *remaining = remaining.checked_sub(1).ok_or(LIMIT)?;
            import.budget.check()?;
            if is(shape, MC, "AlternateContent") {
                if depth < 16 {
                    if let Some(branch) = select(shape) {
                        self.collect_slots(branch, transform, depth + 1, remaining, slots, import)?;
                    }
                }
                continue;
            }
            if is(shape, P, "grpSp") {
                if depth >= 16 {
                    import.warn("Deeply nested placeholder groups omitted");
                } else if let Some(next) = transform.descend(shape, 0) {
                    self.collect_slots(shape, next, depth + 1, remaining, slots, import)?;
                } else {
                    import.warn("Invalid placeholder group transforms omitted");
                }
                continue;
            }
            let Some(ph) = placeholder(shape) else { continue };
            if slots.len() >= 2000 {
                return Err(LIMIT);
            }
            let (earlier, mut font) = self.defaults(shape);
            font.overlay_base(shape, &self.palette);
            if let Some(body) = child(shape, P, "txBody") {
                font.inherit_placeholder(body, &self.palette);
            }
            // Master geometry already lives in slide coordinates. Only
            // transform a complete local box from the nested drawing group.
            let grouped = transform.group.is_some();
            let bounds = match geometry(shape, if grouped { None } else { earlier }) {
                Ok(Some(local)) if grouped => match transform.place(local, false) {
                    Some(placement) => {
                        if placement.shear {
                            import.warn("Grouped placeholder skew approximated");
                        }
                        font.size = (font.size * placement.font_scale).clamp(1., 2000.);
                        Some(placement.bounds)
                    }
                    None => {
                        import.warn("Invalid placeholder positions ignored");
                        earlier
                    }
                },
                Ok(None) if grouped => {
                    import.warn("Grouped placeholders without full positions use master defaults");
                    earlier
                }
                Ok(value) => value,
                Err(_) => {
                    import.warn("Invalid placeholder positions ignored");
                    earlier
                }
            };
            let parent = index(ph).and_then(|i| self.by_index.get(&i));
            let kind = if ph.has_attribute("type") {
                role(ph).to_owned()
            } else {
                parent.map_or_else(|| role(ph).to_owned(), |s| s.kind.clone())
            };
            slots.push((index(ph), Slot { kind, bounds, font }));
        }
        Ok(())
    }
}

struct Layer<'a> {
    links: &'a Links,
    template: &'a Template,
    inherited: bool,
}

impl<'a> Import<'a, '_, '_> {
    fn part(&mut self, from: &Links, kind: &str) -> Result<Option<Part<'a>>> {
        let Some(path) = from.single(kind) else {
            if from.paths.values().any(|(k, _)| *k == kind) {
                self.warn("Ambiguous layout or theme ignored");
            }
            return Ok(None);
        };
        let doc = match self.document(path) {
            Ok(doc) => doc,
            Err(INVALID) => {
                self.warn("Missing layout, master or theme omitted");
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let root = doc.root_element();
        let valid = match kind {
            "slideLayout" => is(root, P, "sldLayout"),
            "slideMaster" => is(root, P, "sldMaster"),
            "theme" => is(root, A, "theme"),
            _ => false,
        };
        if !valid {
            self.warn("Invalid layout, master or theme omitted");
            return Ok(None);
        }
        let links = match self.links(path) {
            Ok(links) => links,
            Err(INVALID) => {
                self.warn("Invalid template links ignored");
                Links::default()
            }
            Err(e) => return Err(e),
        };
        if links.external {
            self.warn("External links ignored");
        }
        Ok(Some(Part { doc, links }))
    }

    fn append(&mut self, nodes: &mut Vec<Value>, node: Value, inherited: bool) -> Result<()> {
        if nodes.len() >= 2000 || self.nodes >= 10_000 {
            return Err(LIMIT);
        }
        self.count_bytes(&node)?;
        self.nodes += 1;
        self.inherited += usize::from(inherited);
        nodes.push(node);
        Ok(())
    }

    fn draw(
        &mut self,
        tree: Node<'_, '_>,
        layer: &Layer<'_>,
        transform: Transform,
        depth: usize,
        nodes: &mut Vec<Value>,
    ) -> Result<()> {
        for (i, object) in tree.children().filter(Node::is_element).enumerate() {
            self.scanned += 1;
            if i >= 2010 || self.scanned > 12_000 {
                return Err(LIMIT);
            }
            self.budget.check()?;
            if is(object, P, "nvGrpSpPr") || is(object, P, "grpSpPr") || is(object, P, "extLst") {
                continue;
            }
            if layer.inherited && placeholder(object).is_some() {
                continue;
            }
            if is(object, MC, "AlternateContent") {
                if let Some(branch) = select(object).filter(|_| depth < 16) {
                    self.warn("Alternate content imported from the selected drawing");
                    self.draw(branch, layer, transform, depth + 1, nodes)?;
                } else {
                    self.warn("Unsupported alternate content omitted");
                }
                continue;
            }
            if is(object, P, "grpSp") {
                if depth >= 16 {
                    self.warn("Deeply nested groups omitted");
                    continue;
                }
                let group = match transform.group {
                    Some(group) => {
                        self.warn("Nested groups combined into outer groups");
                        group
                    }
                    None => {
                        self.groups += 1;
                        self.groups
                    }
                };
                if let Some(next) = transform.descend(object, group) {
                    self.draw(object, layer, next, depth + 1, nodes)?;
                } else {
                    self.warn("Invalid group transforms omitted");
                }
                continue;
            }
            if !["sp", "pic", "graphicFrame", "cxnSp"].iter().any(|name| is(object, P, name)) {
                self.warn("Unsupported slide objects omitted");
                continue;
            }
            if layer.inherited {
                self.limitations(object, &layer.template.palette);
            }
            let room = 2000usize.saturating_sub(nodes.len())
                .min(10_000usize.saturating_sub(self.nodes));
            if let Some(lines) = self.connector(object, transform, layer.template, room)? {
                for line in lines {
                    self.append(nodes, line, layer.inherited)?;
                }
                continue;
            }
            // A picture-filled text box has two editable representations in
            // Work. Keep its text above its picture, even if the image fails.
            let overlay = is(object, P, "sp")
                && child(object, P, "spPr").and_then(|p| child(p, A, "blipFill")).is_some()
                && child(object, P, "txBody").is_some_and(|body| {
                    compat::descendants(body).any(|n| {
                        is(n, A, "t")
                            && n.children().any(|c| c.is_text() && c.text().is_some_and(|s| !s.is_empty()))
                    })
                });
            // Group only successfully imported layers. A synthetic group
            // must never affect geometry inheritance or error handling.
            let mut overlay_group = None;
            if overlay && (nodes.len() + 2 > 2000 || self.nodes + 2 > 10_000) {
                self.warn("Picture fills omitted to retain text within document limits");
            } else if let Some(mut node) =
                self.object(object, layer.links, layer.template, transform, false, layer.inherited)?
            {
                if overlay && transform.group.is_none() {
                    self.groups += 1;
                    let group = format!("office-group-{}", self.groups);
                    node["groupId"] = group.clone().into();
                    overlay_group = Some(group);
                }
                self.append(nodes, node, layer.inherited)?;
            }
            if overlay {
                if let Some(mut text) =
                    self.object(object, layer.links, layer.template, transform, true, layer.inherited)?
                {
                    if let Some(group) = overlay_group {
                        text["groupId"] = group.into();
                    }
                    self.append(nodes, text, layer.inherited)?;
                }
            }
        }
        Ok(())
    }

    fn background(
        &mut self,
        bg: Node<'_, '_>,
        layer: &Layer<'_>,
        dimensions: (f64, f64),
        nodes: &mut Vec<Value>,
    ) -> Result<String> {
        let props = child(bg, P, "bgPr");
        if let Some(fill) = props.and_then(|p| child(p, A, "blipFill")) {
            let blip = child(fill, A, "blip");
            let image = layer.links.target(blip.and_then(|b| ref_id(b, "embed")), "image");
            let index = match image {
                Some(path) => self.image(path)?,
                None => None,
            };
            if let Some(index) = index {
                let mut node = json!({
                    "id":format!("office-node-{}", self.nodes + 1), "type":"image",
                    "assetId":format!("office-image-{index}"), "x":0, "y":0,
                    "width":dimensions.0, "height":dimensions.1,
                    "rotation":0, "opacity":1, "hidden":false, "locked":false,
                });
                let bounds = Bounds {
                    x: 0.,
                    y: 0.,
                    width: dimensions.0,
                    height: dimensions.1,
                    rotation: 0.,
                    flip_x: false,
                    flip_y: false,
                };
                self.picture_settings(&mut node, fill, json!({}), bounds, index)?;
                self.append(nodes, node, layer.inherited)?;
            } else {
                self.warn("Missing or unsupported backgrounds omitted");
            }
            return Ok("#FFFFFF".into());
        }
        let (color, _) = layer.template.palette.paint(props, child(bg, P, "bgRef"));
        if color != "transparent" {
            if props.is_some_and(|p| child(p, A, "solidFill").is_none()) {
                self.warn("Complex backgrounds approximated");
            }
            return Ok(color);
        }
        self.warn("Complex backgrounds approximated");
        Ok("#FFFFFF".into())
    }

    fn limitations(&mut self, root: Node<'_, '_>, palette: &Palette) {
        for n in std::iter::once(root).chain(compat::descendants(root)) {
            match n.tag_name().name() {
                "oleObj" => self.warn("Embedded files and linked applications omitted"),
                "audioFile" | "videoFile" | "contentPart" | "media" => {
                    self.warn("Media or embedded objects omitted")
                }
                "timing" | "transition" => self.warn("Animations or transitions omitted"),
                "gradFill" | "pattFill" | "grpFill" => self.warn("Complex fills approximated"),
                "schemeClr" if !palette.resolves(n) => self.warn("Theme colors approximated"),
                "effectLst" | "effectDag" if n.children().any(|e| e.is_element()) => self.warn("Effects omitted"),
                "scene3d" | "sp3d" => self.warn("Three-dimensional effects omitted"),
                "custDash" | "prstDash" if n.ancestors().any(|e| is(e, P, "cxnSp")) => {}
                "custDash" => self.warn("Custom dashed outlines may be approximated by solid lines"),
                "prstDash" if n.attribute("val") != Some("solid") => self.warn("Dashed outlines may be approximated by solid lines"),
                "buBlip" => self.warn("Picture bullets simplified to text markers"),
                _ => {}
            }
        }
    }

    pub(super) fn scenery(
        &mut self,
        slide: Node<'_, '_>,
        links: &Links,
        dimensions: (f64, f64),
        presentation_style: Option<Node<'_, '_>>,
    ) -> Result<(String, Vec<Value>)> {
        let layout = self.part(links, "slideLayout")?;
        let master = match &layout {
            Some(part) => self.part(&part.links, "slideMaster")?,
            None => None,
        };
        let theme = match &master {
            Some(part) => self.part(&part.links, "theme")?,
            None => None,
        };
        let mut template = Template {
            palette: Palette::load(theme.as_ref().map(|part| part.doc.root_element())),
            ..Default::default()
        };
        let inherited = [master.as_ref(), layout.as_ref()];
        for part in inherited.into_iter().flatten() {
            template.palette.map(part.doc.root_element());
        }
        template.palette.map(slide);
        template.presentation_defaults(presentation_style);
        for part in inherited.into_iter().flatten() {
            template.inherit(part.doc.root_element(), self)?;
        }
        let mut nodes = Vec::new();
        let mut background = "#FFFFFF".to_owned();
        let own = Layer { links, template: &template, inherited: false };
        // Only the closest defined background participates. An explicit
        // slide background must never leave an earlier image underneath.
        if let Some(bg) = common(slide).and_then(|s| child(s, P, "bg")) {
            background = self.background(bg, &own, dimensions, &mut nodes)?;
        } else {
            for part in inherited.into_iter().rev().flatten() {
                if let Some(bg) = common(part.doc.root_element()).and_then(|s| child(s, P, "bg")) {
                    let layer = Layer { links: &part.links, template: &template, inherited: true };
                    background = self.background(bg, &layer, dimensions, &mut nodes)?;
                    break;
                }
            }
        }
        if master_visible(slide) {
            for (level, part) in inherited.into_iter().enumerate() {
                let Some(part) = part else { continue };
                if level == 0 && layout.as_ref().is_some_and(|l| !master_visible(l.doc.root_element())) {
                    continue;
                }
                let root = part.doc.root_element();
                let Some(tree) = shapes(root) else {
                    self.warn("Missing layout or master drawing omitted");
                    continue;
                };
                let layer = Layer { links: &part.links, template: &template, inherited: true };
                self.draw(tree, &layer, Transform::tree(tree), 0, &mut nodes)?;
                self.limitations(root, &template.palette);
            }
        }
        let tree = shapes(slide).ok_or(INVALID)?;
        self.draw(tree, &own, Transform::tree(tree), 0, &mut nodes)?;
        self.limitations(slide, &template.palette);
        Ok((background, nodes))
    }
}
