//! Read only cached points in the chart XML selected by document.xml.rels.
//! Never resolve chart formulas, externalData, chart relationships or workbooks.
use super::{compat, pictures, Node, Parts, Result, Value, json, xml};

const CHART: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const STRICT_CHART: &str = "http://purl.oclc.org/ooxml/drawingml/chart";

fn chart<'a, 'i>(node: Node<'a, 'i>) -> &'a str {
    if node.is_element() && matches!(node.tag_name().namespace(), Some(CHART | STRICT_CHART)) {
        node.tag_name().name()
    } else { "" }
}

fn drawing<'a, 'i>(node: Node<'a, 'i>) -> &'a str {
    if node.is_element() && matches!(node.tag_name().namespace(),
        Some("http://schemas.openxmlformats.org/drawingml/2006/main"
            | "http://purl.oclc.org/ooxml/drawingml/main"))
    {
        node.tag_name().name()
    } else { "" }
}

pub(super) fn reference<'a, 'i>(object: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    compat::descendants(object).find(|n| {
        chart(*n) == "chart" && pictures::graphic(object, *n) && compat::parent(*n).is_some_and(|p| {
            drawing(p) == "graphicData" && matches!(p.attribute("uri"), Some(CHART | STRICT_CHART))
        })
    })
}

fn child<'a, 'i>(parent: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    let mut nodes = parent.children().filter(|n| chart(*n) == name);
    let node = nodes.next()?;
    nodes.next().is_none().then_some(node)
}

fn plain(node: Node<'_, '_>) -> Option<String> {
    let mut value = String::new();
    for n in node.children() {
        if n.is_element() { return None; }
        if n.is_text() { value.push_str(n.text()?); }
        if value.len() > 4000 { return None; }
    }
    (value.encode_utf16().count() <= 1000).then_some(value)
}

// Keep the original point index. Missing points are not zeroes, and a sparse
// label series must never shift a value to a different category.
fn points(cache: Node<'_, '_>) -> Option<Vec<String>> {
    let count = child(cache, "ptCount")?.attribute("val")?.parse::<usize>().ok()?;
    if !(1..=1000).contains(&count) { return None; }
    let mut points = vec![None; count];
    for pt in cache.children().filter(|n| chart(*n) == "pt") {
        let index = pt.attribute("idx")?.parse::<usize>().ok()?;
        let target = points.get_mut(index)?;
        if target.is_some() { return None; }
        *target = Some(plain(child(pt, "v")?)?);
    }
    points.into_iter().collect()
}

fn series_values(series: Node<'_, '_>, categories: bool) -> Option<Vec<String>> {
    cached_values(series, categories, false)
}

fn cache_node<'a, 'i>(series: Node<'a, 'i>, categories: bool) -> Option<Node<'a, 'i>> {
    let mut sources = series.children().filter(|n| matches!(chart(*n),
        "strRef" | "strLit" | "numRef" | "numLit" | "multiLvlStrRef"));
    let source = sources.next()?;
    if sources.next().is_some() { return None; }
    let cache = match chart(source) {
        "multiLvlStrRef" if categories => child(source, "multiLvlStrCache")?,
        "strRef" if categories => child(source, "strCache")?,
        "strLit" if categories => source,
        "numRef" => child(source, "numCache")?,
        "numLit" => source,
        _ => return None,
    };
    Some(cache)
}

fn title(title: Node<'_, '_>) -> Option<String> {
    let tx = child(title, "tx")?;
    if let Some(reference) = child(tx, "strRef") {
        let mut data = points(child(reference, "strCache")?)?;
        return if data.len() == 1 { data.pop() } else { None };
    }
    let rich = child(tx, "rich")?;
    let mut s = String::new();
    for (index, p) in rich.children().filter(|n| drawing(*n) == "p").enumerate() {
        if index > 0 { s.push('\n'); }
        for run in p.children().filter(|n| n.is_element()) {
            match drawing(run) {
                "br" => s.push('\n'),
                "r" | "fld" => {
                    for t in run.children().filter(|n| drawing(*n) == "t") {
                        s.push_str(&plain(t)?);
                    }
                }
                "pPr" | "endParaRPr" => {}
                _ => return None,
            }
            if s.len() > 4000 { return None; }
        }
        if s.len() > 4000 { return None; }
    }
    (s.encode_utf16().count() <= 1000).then_some(s)
}

pub(super) type Palette = std::collections::BTreeMap<String, String>;

fn drawing_child<'a, 'i>(parent: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    let mut nodes = parent.children().filter(|n| drawing(*n) == name);
    let node = nodes.next()?;
    nodes.next().is_none().then_some(node)
}

fn literal_rgb(node: Node<'_, '_>) -> Option<String> {
    if drawing(node) != "srgbClr" || node.children().any(|n| n.is_element()) { return None; }
    let value = node.attribute("val")?;
    (value.len() == 6 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", value.to_ascii_uppercase()))
}

// No filesystem/network access or inferred theme paths. Reject ambiguous themes,
// system colors, transformations and aliases that require color-map resolution.
pub(super) fn local_theme(parts: &Parts, links: &super::Links) -> Palette {
    let mut themes = links.values().filter(|(kind, _)| kind == "theme");
    let Some((_, path)) = themes.next() else { return Palette::new(); };
    if themes.next().is_some() || !parts.get(path).is_some_and(|b| b.len() <= 1024 * 1024) {
        return Palette::new();
    }
    let resolve = || -> Option<Palette> {
        let doc = xml(parts, path).ok()?;
        let root = doc.root_element();
        if drawing(root) != "theme" { return None; }
        let elements = drawing_child(root, "themeElements")?;
        let scheme = drawing_child(elements, "clrScheme")?;
        let mut colors = Palette::new();
        for name in ["dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3",
            "accent4", "accent5", "accent6", "hlink", "folHlink"] {
            let Some(entry) = drawing_child(scheme, name) else { continue; };
            let mut children = entry.children().filter(|n| n.is_element());
            let Some(color) = children.next() else { continue; };
            if children.next().is_some() { continue; }
            if let Some(rgb) = literal_rgb(color) { colors.insert(name.to_owned(), rgb); }
        }
        Some(colors)
    };
    resolve().unwrap_or_default()
}

// A missing optional setting may use the default. A duplicate setting or
// one without a value must not silently acquire that same default.
fn setting<'a>(parent: Node<'a, '_>, name: &str) -> Option<Option<&'a str>> {
    let mut nodes = parent.children().filter(|n| chart(*n) == name);
    let Some(node) = nodes.next() else { return Some(None); };
    if nodes.next().is_some() { return None; }
    Some(Some(node.attribute("val")?))
}

fn project_series(
    series: Node<'_, '_>,
    kind: &str,
    colors: &Palette,
) -> Option<(Vec<String>, Value)> {
    if series.children().any(|n| matches!(chart(n), "dPt" | "dLbls" | "trendline" | "errBars"))
        || !matches!(setting(series, "smooth")?, None | Some("0" | "false"))
    { return None; }
    let labels = series_values(child(series, "cat")?, true)?;
    let raw = series_values(child(series, "val")?, false)?;
    if labels.len() != raw.len() { return None; }
    let mut values = Vec::with_capacity(raw.len());
    for text in raw {
        let value = text.trim().parse::<f64>().ok()?;
        if !value.is_finite() || value.abs() > 1e12 { return None; }
        values.push(value);
    }
    let mut data = json!({"values":values});
    if let Some(name) = series_name(series) { data["seriesName"] = name.into(); }
    if let Some(color) = series_color(series, kind, colors) { data["color"] = color.into(); }
    Some((labels, data))
}

// A slide layer has one opacity. Only recover the tint if all series
// have the same literal alpha and no other DrawingML color transforms.
fn slide_paint(series: Node<'_, '_>, line: bool) -> Option<(u32, String)> {
    let shape = child(series, "spPr")?;
    let shape = if line { drawing_child(shape, "ln")? } else { shape };
    let fill = drawing_child(shape, "solidFill")?;
    let color = drawing_child(fill, "srgbClr")?;
    let alpha = drawing_child(color, "alpha")?;
    if fill.children().filter(Node::is_element).count() != 1
        || color.children().filter(Node::is_element).count() != 1
        || alpha.children().any(|n| n.is_element()) { return None; }
    let rgb = color.attribute("val")?;
    let coverage = alpha.attribute("val")?.parse::<u32>().ok()?;
    (coverage <= 100_000 && rgb.len() == 6 && rgb.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| (coverage, format!("#{}", rgb.to_ascii_uppercase())))
}

pub(in super::super) fn project_data(root: Node<'_, '_>, palette: &Palette, slide: bool) -> Option<(Value, f64)> {
    if chart(root) != "chartSpace" { return None; }
    let content = child(root, "chart")?;
    let plot = child(content, "plotArea")?;
    let mut plots = plot.children().filter(|n| chart(*n).ends_with("Chart"));
    let graph = plots.next()?;
    if plots.next().is_some() { return None; }
    let grouping = setting(graph, "grouping")?;
    let kind = match chart(graph) {
        "barChart" if matches!(grouping, None | Some("clustered" | "stacked")) => {
            match setting(graph, "barDir")? {
                None | Some("col") => "bar",
                Some("bar") => "horizontalBar",
                _ => return None,
            }
        }
        "lineChart" if matches!(grouping, None | Some("standard")) => "line",
        _ => return None,
    };
    if !matches!(setting(graph, "smooth")?, None | Some("0" | "false")) { return None; }

    // Series identifiers are not display positions. Honor explicit plotting
    // order (especially for stacks), or use document order if all are absent.
    let mut series = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    let mut orders = std::collections::BTreeSet::new();
    for node in graph.children().filter(|n| chart(*n) == "ser") {
        if series.len() == 8 { return None; }
        if let Some(id) = setting(node, "idx")? {
            if !ids.insert(id.parse::<u32>().ok()?) { return None; }
        }
        let order = match setting(node, "order")? {
            Some(raw) => {
                let index = raw.parse::<u32>().ok()?;
                if !orders.insert(index) { return None; }
                index
            }
            None => series.len() as u32,
        };
        series.push((order, node));
    }
    if [ids.len(), orders.len()].iter().any(|&count| count != 0 && count != series.len()) {
        return None;
    }
    series.sort_by_key(|(order, _)| *order);
    // A chart-specific color map can change scheme names. Only resolve
    // theme colors when the chart has no override.
    let empty = Palette::new();
    let colors = if root.children().any(|n| chart(n) == "clrMapOvr") { &empty } else { palette };
    let paints = if slide {
        series.iter().map(|(_, node)| slide_paint(*node, kind == "line")).collect::<Option<Vec<_>>>()
            .filter(|v| !v.is_empty() && v.iter().all(|(alpha, _)| *alpha == v[0].0))
    } else { None };
    let mut series = series.into_iter();
    let (labels, mut spec) = project_series(series.next()?.1, kind, colors)?;
    let mut extra = Vec::new();
    for (_, node) in series {
        let (categories, data) = project_series(node, kind, colors)?;
        if categories != labels { return None; }
        extra.push(data);
    }
    spec["type"] = kind.into();
    spec["labels"] = Value::Array(labels.into_iter().map(Value::String).collect());
    let mut opacity = 1.;
    if let Some(paints) = paints {
        opacity = f64::from(paints[0].0) / 100_000.;
        for (data, (_, color)) in std::iter::once(&mut spec).chain(&mut extra).zip(paints) {
            data["color"] = color.into();
        }
    }
    if !extra.is_empty() { spec["additionalSeries"] = Value::Array(extra); }
    if grouping == Some("stacked") { spec["grouping"] = "stacked".into(); }
    if let Some(text) = child(content, "title").and_then(title) {
        spec["title"] = text.into();
    }
    Some((spec, opacity))
}


// DrawingML lists the most specific level first. Parent labels span
// following categories until the next explicit label (including a blank).
// Never carry a missing leaf label forward to a different value.
fn hierarchy(cache: Node<'_, '_>) -> Option<Vec<String>> {
    let count = child(cache, "ptCount")?.attribute("val")?.parse::<usize>().ok()?;
    if !(1..=1000).contains(&count) { return None; }
    let mut labels = vec![String::new(); count];
    let mut levels = 0;
    for level in cache.children().filter(|n| chart(*n) == "lvl") {
        levels += 1;
        if levels > 16 { return None; }
        let mut cells = vec![None; count];
        for point in level.children().filter(|n| chart(*n) == "pt") {
            let cell = cells.get_mut(point.attribute("idx")?.parse::<usize>().ok()?)?;
            if cell.is_some() { return None; }
            *cell = Some(plain(child(point, "v")?)?);
        }
        let mut parent = "";
        for (label, cell) in labels.iter_mut().zip(&cells) {
            if let Some(text) = cell { parent = text; }
            else if levels == 1 { parent = ""; }
            if parent.is_empty() { continue; }
            if label.is_empty() { label.push_str(parent); }
            else { *label = format!("{parent} / {label}"); }
            if label.encode_utf16().count() > 1000 { return None; }
        }
    }
    (levels > 0).then_some(labels)
}

fn cached_values(parent: Node<'_, '_>, categories: bool, sparse: bool) -> Option<Vec<String>> {
    let cache = cache_node(parent, categories)?;
    if chart(cache) == "multiLvlStrCache" { return hierarchy(cache); }
    if !sparse { return points(cache); }
    sparse_values(cache, categories)
}

// Keep cached data editable when a Work chart cannot express the original
// plot. Series can have unrelated category axes, so share a column only when
// the complete label vectors match. Empty points retain their row indices.
fn table_values(parent: Node<'_, '_>, strings: bool) -> Option<Vec<String>> {
    cached_values(parent, strings, true)
}

fn sparse_values(cache: Node<'_, '_>, strings: bool) -> Option<Vec<String>> {
    let count = child(cache, "ptCount")?.attribute("val")?.parse::<usize>().ok()?;
    if !(1..=1000).contains(&count) { return None; }
    let mut out = vec![None; count];
    for point in cache.children().filter(|n| chart(*n) == "pt") {
        let slot = out.get_mut(point.attribute("idx")?.parse::<usize>().ok()?)?;
        if slot.is_some() { return None; }
        let raw = plain(child(point, "v")?)?;
        if !strings && !raw.is_empty() && !raw.trim().parse::<f64>().ok()?.is_finite() {
            return None;
        }
        *slot = Some(raw);
    }
    Some(out.into_iter().map(Option::unwrap_or_default).collect())
}

fn series_color(series: Node<'_, '_>, kind: &str, palette: &Palette) -> Option<String> {
    let shape = child(series, "spPr")?;
    let shape = if kind == "line" { drawing_child(shape, "ln")? } else { shape };
    let fill = drawing_child(shape, "solidFill")?;
    let mut colors = fill.children().filter(|n| n.is_element());
    let color = colors.next()?;
    if colors.next().is_some() || color.children().any(|n| n.is_element()) { return None; }
    match drawing(color) {
        "srgbClr" => literal_rgb(color),
        "schemeClr" => palette.get(color.attribute("val")?).cloned(),
        _ => None,
    }
}

fn series_name(series: Node<'_, '_>) -> Option<String> {
    let tx = child(series, "tx")?;
    if let Some(value) = child(tx, "v") { return plain(value); }
    let mut labels = points(child(child(tx, "strRef")?, "strCache")?)?;
    if labels.len() != 1 { return None; }
    labels.pop()
}

pub(in super::super) fn cached_table(root: Node<'_, '_>, max_columns: usize) -> Option<Value> {
    if chart(root) != "chartSpace" { return None; }
    let content = child(root, "chart")?;
    let plot = child(content, "plotArea")?;
    let caption = child(content, "title").and_then(title).filter(|v| !v.trim().is_empty());
    let mut columns: Vec<String> = Vec::new();
    let mut values: Vec<Vec<String>> = Vec::new();
    let mut categories: Option<usize> = None;
    let mut series_count = 0;
    let mut remaining = 4_usize * 1024 * 1024;
    for graph in plot.children().filter(|n| chart(*n).ends_with("Chart")) {
        for series in graph.children().filter(|n| chart(*n) == "ser") {
            series_count += 1;
            let name = series_name(series).filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| format!("Series {series_count}"));
            let xy = matches!(chart(graph), "scatterChart" | "bubbleChart");
            let raw = table_values(child(series, if xy { "yVal" } else { "val" })?, false)?;
            let mut add = |values: &mut Vec<Vec<String>>, label: String, data: Vec<String>| -> Option<()> {
                if columns.len() >= max_columns || label.encode_utf16().count() > 1000 { return None; }
                remaining = remaining.checked_sub(data.iter().map(String::len).sum::<usize>() + label.len())?;
                columns.push(label);
                values.push(data);
                Some(())
            };
            if xy {
                let x = table_values(child(series, "xVal")?, false)?;
                if x.len() != raw.len() { return None; }
                add(&mut values, format!("{name} X"), x)?;
                let count = raw.len();
                add(&mut values, format!("{name} Y"), raw)?;
                if chart(graph) == "bubbleChart" {
                    let size = table_values(child(series, "bubbleSize")?, false)?;
                    if size.len() != count { return None; }
                    add(&mut values, format!("{name} size"), size)?;
                }
            } else {
                let mut cats = series.children().filter(|n| chart(*n) == "cat");
                let labels = match cats.next() {
                    Some(cat) => table_values(cat, true)?,
                    None => (1..=raw.len()).map(|n| n.to_string()).collect(),
                };
                if cats.next().is_some() || labels.len() != raw.len() { return None; }
                if categories.is_none_or(|i| values[i] != labels) {
                    let label = if categories.is_none() { "Category".to_owned() } else { format!("{name} categories") };
                    categories = Some(values.len());
                    add(&mut values, label, labels)?;
                }
                add(&mut values, name, raw)?;
            }
        }
    }
    if let Some(caption) = caption {
        let first = columns.first_mut()?;
        let heading = format!("{caption} · {first}");
        if heading.encode_utf16().count() <= 1000 { *first = heading; }
    }
    let height = values.iter().map(Vec::len).max()?;
    let mut rows = vec![Vec::with_capacity(columns.len()); height];
    for mut data in values {
        data.resize_with(height, String::new);
        for (row, cell) in rows.iter_mut().zip(data) { row.push(cell); }
    }
    Some(json!({"columns":columns,"rows":rows}))
}

pub(super) fn read(parts: &Parts, path: &str, palette: &Palette) -> Result<Option<Value>> {
    let document = xml(parts, path)?;
    let root = document.root_element();
    Ok(project_data(root, palette, false).map(|(spec, _)| json!({"type":"chart","chart":spec})).or_else(|| {
        let mut table = cached_table(root, 30)?;
        table["type"] = "table".into();
        Some(table)
    }))
}

#[cfg(test)]
mod cached_chart_tests {
    use super::*;

    fn parse(graph: &str) -> Option<Value> {
        let xml = format!(r#"<chartSpace xmlns="{CHART}"><chart><plotArea>{graph}</plotArea></chart></chartSpace>"#);
        read(&Parts::from([("chart.xml".into(), xml.into_bytes())]), "chart.xml", &Palette::new()).unwrap()
    }

    fn bar_series(order: u32, name: &str, label: &str, amount: i32) -> String {
        format!(r#"<ser><idx val="{order}"/><order val="{order}"/><tx><v>{name}</v></tx>
            <spPr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
                <a:solidFill><a:srgbClr val="288bff"/></a:solidFill>
            </spPr>
            <cat><strLit><ptCount val="1"/><pt idx="0"><v>{label}</v></pt></strLit></cat>
            <val><numLit><ptCount val="1"/><pt idx="0"><v>{amount}</v></pt></numLit></val>
        </ser>"#)
    }

    #[test]
    fn word_chart_preserves_signed_series_in_plot_order() {
        let east = bar_series(0, "East", "Feb", 7);
        let west = bar_series(1, "West", "Feb", -2);
        for (element, settings, kind, stacked) in [
            ("barChart", r#"<barDir val="bar"/><grouping val="stacked"/>"#, "horizontalBar", true),
            ("barChart", r#"<grouping val="stacked"/>"#, "bar", true),
            ("barChart", r#"<grouping val="clustered"/>"#, "bar", false),
            ("lineChart", r#"<grouping val="standard"/>"#, "line", false),
        ] {
            let block = parse(&format!("<{element}>{settings}{west}{east}</{element}>")).unwrap();
            let data = &block["chart"];
            assert_eq!(data["type"], kind);
            assert_eq!(data["grouping"] == "stacked", stacked);
            assert_eq!(data["labels"], json!(["Feb"]));
            assert_eq!(data["seriesName"], "East");
            assert_eq!(data["values"], json!([7.0]));
            let extra = &data["additionalSeries"][0];
            assert_eq!(extra["seriesName"], "West");
            assert_eq!(extra["values"], json!([-2.0]));
            assert!(extra.get("labels").is_none());
            if kind != "line" { assert_eq!(extra["color"], "#288BFF"); }
        }
    }

    #[test]
    fn word_chart_ambiguous_series_fall_back_without_dropping_data() {
        let east = bar_series(0, "East", "Feb", 7);
        let west = bar_series(1, "West", "Feb", -2);
        let graph = format!(r#"<barChart><grouping val="stacked"/>{east}{west}</barChart>"#);
        for ambiguous in [
            graph.replace("stacked", "percentStacked"),
            graph.replace("<barChart>", r#"<barChart><grouping val="clustered"/>"#),
            graph.replace(r#"<order val="1"/>"#, r#"<order val="0"/>"#),
            graph.replace(r#"<idx val="1"/>"#, ""),
            graph.replace(&west, &west.replace("<val>", "<trendline/><val>")),
        ] {
            assert_eq!(parse(&ambiguous).unwrap()["rows"], json!([["Feb", "7", "-2"]]));
        }
        let different = graph.replace(&west, &west.replace("Feb", "Mar"));
        assert_eq!(parse(&different).unwrap()["rows"], json!([["Feb", "7", "Mar", "-2"]]));
        let series: String = (0..9).map(|i| bar_series(i, "Metric", "Feb", i as i32)).collect();
        let table = parse(&format!("<barChart>{series}</barChart>")).unwrap();
        assert_eq!(table["rows"][0].as_array().unwrap().len(), 10);
    }

    #[test]
    fn keeps_sparse_multiseries_and_xy_coordinates_without_opening_links() {
        let labels = r#"<cat><strLit><ptCount val="2"/><pt idx="0"><v>A</v></pt><pt idx="1"><v>B</v></pt></strLit></cat>"#;
        let data = r#"<numRef><f>Sheet1!$A$1:$A$2</f><numCache><ptCount val="2"/><pt idx="1"><v>2.5</v></pt></numCache></numRef>"#;
        let first = format!("<ser><tx><v>East</v></tx>{labels}<val>{data}</val></ser>");
        let second = first.replace("East","West").replace("2.5","-8");
        let graph = format!("<lineChart>{first}{second}</lineChart>");
        let table = parse(&graph).unwrap();
        assert_eq!(table["columns"], json!(["Category","East","West"]));
        assert_eq!(table["rows"], json!([["A","",""],["B","2.5","-8"]]));
        assert!(parse(&graph.replace("<pt idx=\"1\">","<pt idx=\"0\">")).is_none());
        let scatter = format!("<scatterChart><ser><xVal>{data}</xVal><yVal>{data}</yVal></ser></scatterChart>");
        assert_eq!(parse(&scatter).unwrap()["rows"], json!([["",""],["2.5","2.5"]]));
        let hierarchy = r#"<cat><multiLvlStrRef><multiLvlStrCache><ptCount val="2"/><lvl><pt idx="0"><v>A</v></pt><pt idx="1"><v>B</v></pt></lvl><lvl><pt idx="0"><v>Q1</v></pt></lvl></multiLvlStrCache></multiLvlStrRef></cat>"#;
        assert_eq!(parse(&graph.replace(labels, hierarchy)).unwrap()["rows"],
            json!([["Q1 / A","",""],["Q1 / B","2.5","-8"]]));
        let full = data.replace("<ptCount val=\"2\"/>","<ptCount val=\"2\"/><pt idx=\"0\"><v>3</v></pt>");
        let single = format!("<barChart>{first}</barChart>").replace(data, &full);
        assert_eq!(parse(&single).unwrap()["chart"]["values"], json!([3.0,2.5]));
    }
}


#[cfg(test)]
#[::core::prelude::v1::test]
fn word_chart_unsupported_layouts_remain_cached_tables() {
    let xml = format!(r#"<chartSpace xmlns="{CHART}"><chart><plotArea><barChart>
        <barDir val="bar"/><grouping val="percentStacked"/><ser><tx><v>Revenue</v></tx>
        <cat><strLit><ptCount val="1"/><pt idx="0"><v>A</v></pt></strLit></cat>
        <val><numLit><ptCount val="1"/><pt idx="0"><v>5</v></pt></numLit></val>
        </ser></barChart></plotArea></chart></chartSpace>"#);
    let block = read(&Parts::from([("chart.xml".into(), xml.into_bytes())]), "chart.xml", &Palette::new()).unwrap().unwrap();
    assert_eq!(block["type"], "table");
    assert_eq!(block["columns"], json!(["Category","Revenue"]));
    assert_eq!(block["rows"], json!([["A","5"]]));
}
