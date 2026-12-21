use super::*;

pub(super) const COMBINATION: &str =
    "Only clustered columns and straight lines on the same category and value axes are supported together";
const STOCK: &str =
    "Stock chart needs complete high, low and close values with optional open values";

pub(super) fn check_axes(group: Node<'_, '_>, cat: Node<'_, '_>, val: Node<'_, '_>) -> Result<()> {
    let id = |axis| {
        field(axis, "axId")
            .and_then(|v| v.parse::<u32>().ok())
            .ok_or(OPTIONS)
    };
    let (x, y) = (id(cat)?, id(val)?);
    let mut axes = group
        .children()
        .filter(|n| is(*n, C, "axId"))
        .map(|n| n.attribute("val").and_then(|v| v.parse::<u32>().ok()));
    let pair = (axes.next().flatten(), axes.next().flatten());
    if x == y || axes.next().is_some() || (pair != (Some(x), Some(y)) && pair != (Some(y), Some(x)))
    {
        return Err(OPTIONS);
    }
    Ok(())
}

pub(super) fn combine(
    columns: Node<'_, '_>,
    lines: Node<'_, '_>,
    palette: &Palette,
    labels: &[String],
    series: &mut Vec<Series>,
    budget: usize,
) -> Result<()> {
    if field(columns, "barDir") != Some("col")
        || field(columns, "grouping").unwrap_or("clustered") != "clustered"
        || field(lines, "grouping").unwrap_or("standard") != "standard"
        || enabled(lines, "smooth")
        || child(lines, C, "upDownBars").is_some()
        || child(lines, C, "hiLowLines").is_some()
    {
        return Err(COMBINATION);
    }
    let mut ids = BTreeSet::new();
    for s in columns
        .children()
        .chain(lines.children())
        .filter(|n| is(*n, C, "ser"))
    {
        let idx = field(s, "idx")
            .and_then(|v| v.parse::<u32>().ok())
            .ok_or(CACHE)?;
        if !ids.insert(idx) {
            return Err(CACHE);
        }
    }
    if ids.len() > 16 {
        return Err(LIMIT);
    }
    let remaining = budget
        .checked_sub(labels.len() * series.len())
        .ok_or(LIMIT)?;
    let (other, rows) = read_series(lines, palette, remaining)?;
    if other != labels {
        return Err("Column and line categories do not match");
    }
    series.extend(rows);
    Ok(())
}

pub(super) fn stock(series: &mut [Series]) -> Result<()> {
    let offset = match series.len() {
        3 => 0,
        4 => 1,
        _ => return Err(STOCK),
    };
    for i in 0..series[0].points.len() {
        let price = |slot: usize| series[slot].points[i].ok_or(STOCK);
        let high = price(offset)?;
        let low = price(offset + 1)?;
        if high < low
            || !(low..=high).contains(&price(offset + 2)?)
            || (offset != 0 && !(low..=high).contains(&price(0)?))
        {
            return Err(STOCK);
        }
    }
    for (index, row) in series.iter_mut().enumerate() {
        let role = ["Open", "High", "Low", "Close"][index + 1 - offset];
        if row.name == format!("Series {}", index + 1) || row.name.is_empty() {
            row.name = role.into();
        } else if !role.eq_ignore_ascii_case(&row.name) {
            row.name = format!("{role} · {}", row.name);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::plot::Mark;
    use super::*;

    fn row(id: usize, a: i32, b: i32) -> String {
        format!("<ser><idx val='{id}'/><order val='{id}'/><cat><strLit><ptCount val='2'/><pt idx='0'><v>West</v></pt><pt idx='1'><v>East</v></pt></strLit></cat><val><numLit><ptCount val='2'/><pt idx='0'><v>{a}</v></pt><pt idx='1'><v>{b}</v></pt></numLit></val></ser>")
    }

    fn read(groups: &str, limit: usize) -> Result<Plot> {
        let xml = format!("<chartSpace xmlns='http://schemas.openxmlformats.org/drawingml/2006/chart'><chart><plotArea>{groups}<catAx><axId val='7'/></catAx><valAx><axId val='8'/></valAx></plotArea></chart></chartSpace>");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        match parse(doc.root_element(), &Palette::default(), limit)? {
            Chart::Plot(p) => Ok(p),
            _ => Err(CACHE),
        }
    }

    const AXES: &str = "<axId val='7'/><axId val='8'/>";

    #[::core::prelude::v1::test]
    fn shared_axis_overlay_aligns_with_column_centers_and_obeys_global_budget() {
        let bars = format!(
            "<barChart><barDir val='col'/>{}{AXES}</barChart>",
            row(0, 3, 7)
        );
        let line = format!("<lineChart>{}{AXES}</lineChart>", row(1, -4, 12));
        for groups in [format!("{bars}{line}"), format!("{line}{bars}")] {
            let p = read(&groups, 4).unwrap();
            assert_eq!(p.kind, Kind::ColumnLine(1));
            assert_eq!((p.min, p.max), (-4., 12.));
            let marks = p.marks(600., 320.);
            let centers: Vec<_> = marks
                .iter()
                .filter_map(|m| match m {
                    Mark::Bar(b, _) => Some(b.x + b.w / 2.),
                    _ => None,
                })
                .collect();
            assert_eq!(centers.len(), 2);
            let line = marks
                .iter()
                .find_map(|m| match m {
                    Mark::Line(s) if s.weight == 3. => Some(s),
                    _ => None,
                })
                .unwrap();
            assert!((line.a.0 - centers[0]).abs() < 0.001 && (line.b.0 - centers[1]).abs() < 0.001);
            assert_eq!(read(&groups, 3).unwrap_err(), LIMIT);
        }
        for invalid in [
            line.replace("val='8'", "val='9'"),
            line.replace("East", "North"),
            line.replace("idx val='1'", "idx val='0'"),
            line.replace("<lineChart>", "<lineChart><smooth val='1'/>"),
        ] {
            assert!(read(&format!("{bars}{invalid}"), 4).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn stock_validates_prices_and_draws_range_and_ticks() {
        let stock = |open: String, close: i32| {
            format!(
                "<stockChart>{open}{}{}{}{AXES}</stockChart>",
                row(1, 12, 15),
                row(2, 5, 8),
                row(3, close, 10)
            )
        };
        for (open, expected) in [(String::new(), 4), (row(0, 8, 9), 6)] {
            let p = read(&stock(open, 7), 8).unwrap();
            assert_eq!(p.kind, Kind::Stock);
            assert!(p.min < 5. && p.max > 15.);
            assert_eq!(
                p.marks(600., 320.)
                    .iter()
                    .filter(|m| matches!(m, Mark::Line(s) if s.weight>1.))
                    .count(),
                expected
            );
        }
        assert!(read(&stock(String::new(), 15), 8).is_err());
        assert!(read(&stock(row(0, 0, 0), 7), 8).is_err());
    }
}
