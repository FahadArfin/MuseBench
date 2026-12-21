//! Import SmartArt as one editable, ordered outline within its original frame.
//! Only author data points carry labels. Presentation points, transitions,
//! layout templates, external resources and cached drawing copies stay out.
use super::*;

const MAX_POINTS: usize = 4096;
const MAX_LINKS: usize = 8192;
const MAX_TEXT: usize = 100_000;

fn unique<'a, 'i>(parent: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    let mut matches = compat::elements(parent).filter(|n| is(*n, DGM, name));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn key<'a>(point: Node<'a, '_>, name: &str) -> Option<&'a str> {
    point
        .attribute(name)
        .filter(|id| !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control))
}

struct Point {
    label: String,
    parent: Option<usize>,
    children: Vec<(u32, usize, usize)>,
}

// Missing and malformed hierarchies can still have good labels. In that
// case use the original data order, never recursive graph traversal.
fn hierarchy(
    root: Node<'_, '_>,
    ids: &BTreeMap<&str, usize>,
    points: &mut [Point],
) -> Option<Vec<(usize, usize)>> {
    let list = unique(root, "cxnLst")?;
    for (i, edge) in compat::elements(list)
        .filter(|n| is(*n, DGM, "cxn"))
        .enumerate()
    {
        if i >= MAX_LINKS {
            return None;
        }
        if edge.attribute("type").unwrap_or("parOf") != "parOf" {
            continue;
        }
        let &source = ids.get(key(edge, "srcId")?)?;
        let &target = ids.get(key(edge, "destId")?)?;
        if points[target].parent.replace(source).is_some() {
            return None;
        }
        let order = edge
            .attribute("srcOrd")
            .unwrap_or("0")
            .parse::<u32>()
            .ok()?;
        points[source].children.push((order, i, target));
    }

    let mut stack = Vec::new();
    for (index, point) in points.iter_mut().enumerate().rev() {
        point.children.sort_unstable();
        if point.parent.is_none() {
            stack.push((index, 0));
        }
    }
    let mut order = Vec::with_capacity(points.len());
    while let Some((index, level)) = stack.pop() {
        let point = &points[index];
        order.push((index, level));
        let nested = level + usize::from(!point.label.is_empty());
        for &(_, _, child) in point.children.iter().rev() {
            stack.push((child, nested));
        }
    }
    // Every vertex has at most one parent. A cycle is unreachable from
    // any root and makes the ordered forest incomplete.
    (order.len() == points.len()).then_some(order)
}

impl Import<'_, '_, '_> {
    pub(super) fn diagram_outline(
        &mut self,
        link: Node<'_, '_>,
        links: &Links,
    ) -> Result<Option<String>> {
        let Some(path) = links.target(ref_id(link, "dm"), "diagramData") else {
            return Ok(None);
        };
        let doc = match self.document(path) {
            Ok(doc) => doc,
            Err(INVALID) => return Ok(None),
            Err(e) => return Err(e),
        };
        let root = doc.root_element();
        if !is(root, DGM, "dataModel") {
            return Ok(None);
        }
        let Some(list) = unique(root, "ptLst") else {
            return Ok(None);
        };
        let mut ids = BTreeMap::new();
        let mut points = Vec::new();
        let mut remaining = MAX_TEXT;
        for (i, point) in compat::elements(list)
            .filter(|n| is(*n, DGM, "pt"))
            .enumerate()
        {
            self.budget.check()?;
            if i >= MAX_POINTS {
                return Err(LIMIT);
            }
            let kind = point.attribute("type").unwrap_or("node");
            if !matches!(kind, "doc" | "node" | "asst") {
                continue;
            }
            let Some(id) = key(point, "modelId") else {
                return Ok(None);
            };
            if ids.insert(id, points.len()).is_some() {
                return Ok(None);
            }
            let mut label = String::new();
            if kind != "doc" && !child(point, DGM, "prSet").is_some_and(|pr| yes(pr, "phldr")) {
                if let Some(body) = unique(point, "t") {
                    let text = self.editable_text(body, MAX_TEXT, lists::Defaults::default(), false)?;
                    if !text.trim().is_empty() {
                        remaining = remaining
                            .checked_sub(text.encode_utf16().count())
                            .ok_or(LIMIT)?;
                        label = text;
                    }
                }
            }
            points.push(Point {
                label,
                parent: None,
                children: Vec::new(),
            });
        }

        self.budget.check()?;
        let order = hierarchy(root, &ids, &mut points).unwrap_or_else(|| {
            self.warn("SmartArt labels retained in data order where hierarchy was unavailable");
            (0..points.len()).map(|i| (i, 0)).collect()
        });
        let mut outline = String::new();
        for (index, depth) in order {
            let label = &points[index].label;
            if label.is_empty() {
                continue;
            }
            let indent = depth.min(16) * 2;
            let separator = usize::from(!outline.is_empty());
            remaining = remaining.checked_sub(indent + separator).ok_or(LIMIT)?;
            if separator != 0 {
                outline.push('\n');
            }
            outline.push_str(&" ".repeat(indent));
            outline.push_str(label);
        }
        self.budget.check()?;
        Ok((!outline.is_empty()).then_some(outline))
    }
}
