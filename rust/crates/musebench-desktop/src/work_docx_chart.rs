//! Word charts with shared category labels and up to eight data series.
//! Store category text as literal cells, even when
//! it starts with '='. All range references are generated from row counts.
use super::{DRAW, R, REL, XML, archive::Archive, arr, js_stringify, txt, xml};
use serde_json::Value;
use std::fmt::Write as _;

const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

pub(super) fn workbook(sheet: &str, mut book: Archive) -> Result<Vec<u8>, &'static str> {
    book.add("[Content_Types].xml", format!(
        r#"{XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#
    ).as_bytes())?;
    book.add("_rels/.rels", format!(
        r#"{XML}<Relationships xmlns="{REL}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
    ).as_bytes())?;
    book.add("xl/workbook.xml", format!(
        r#"{XML}<workbook xmlns="{SHEET}" xmlns:r="{R}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    ).as_bytes())?;
    book.add("xl/_rels/workbook.xml.rels", format!(
        r#"{XML}<Relationships xmlns="{REL}"><Relationship Id="rId1" Type="{R}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
    ).as_bytes())?;
    book.add("xl/worksheets/sheet1.xml", sheet.as_bytes())?;
    book.finish()
}

// SpreadsheetML interprets a literal _xHHHH_ as a UTF-16 escape sequence.
fn cell_label(label: &str) -> String {
    let mut out = String::new();
    for (i, ch) in label.char_indices() {
        if ch == '_' && label.as_bytes().get(i + 1..i + 7).is_some_and(|s| {
            s[0] == b'x' && s[1..5].iter().all(u8::is_ascii_hexdigit) && s[5] == b'_'
        }) {
            out.push_str("_x005F_");
        } else {
            out.push(ch);
        }
    }
    out
}

const COLORS: [&str; 8] = [
    "#2866B4", "#D97706", "#15803D", "#9333EA", "#BE123C", "#0E7490", "#854D0E", "#475569",
];

pub(super) fn chart_parts(chart: &Value, opacity: i64) -> Result<(String, String), &'static str> {
    let labels = arr(&chart["labels"]);
    let n = labels.len();
    let end = n + 1;
    let extra = match chart.get("additionalSeries") {
        None => &[][..],
        Some(value) => value.as_array().filter(|a| !a.is_empty() && a.len() < COLORS.len())
            .ok_or("Invalid Word chart series count")?.as_slice(),
    };
    let series: Vec<_> = std::iter::once(chart).chain(extra).collect();
    if !(1..=1000).contains(&n) || series.iter().any(|s| s["values"].as_array().is_none_or(|a| a.len() != n)) {
        return Err("Word chart categories and values do not match");
    }
    let stacked = match chart.get("grouping") {
        None => false,
        Some(group) if group == "stacked" && chart["type"] != "line" => true,
        _ => return Err("Unsupported Word chart grouping"),
    };
    let (kind, settings, options) = match txt(&chart["type"]) {
        "bar" | "horizontalBar" => {
            let direction = if chart["type"] == "bar" { "col" } else { "bar" };
            let grouping = if stacked { "stacked" } else { "clustered" };
            let options = if stacked {
                r#"<c:gapWidth val="55"/><c:overlap val="100"/>"#
            } else { r#"<c:gapWidth val="55"/>"# };
            ("barChart", format!(r#"<c:barDir val="{direction}"/><c:grouping val="{grouping}"/>"#), options)
        }
        "line" => ("lineChart", r#"<c:grouping val="standard"/>"#.to_owned(),
            r#"<c:marker val="1"/><c:smooth val="0"/>"#),
        _ => return Err("Unsupported Word chart type"),
    };

    // Build both representations from the same values. Columns B through I
    // are generated locally, never taken from imported formula text.
    let column = |i: usize| char::from(b'B' + i as u8);
    let mut rows = String::new();
    let mut cats = String::new();
    let mut caches = vec![String::new(); series.len()];
    for (i, label) in labels.iter().enumerate() {
        let row = i + 2;
        let label = xml(txt(label))?.replace('\r', "&#13;");
        write!(cats, r#"<c:pt idx="{i}"><c:v xml:space="preserve">{label}</c:v></c:pt>"#).unwrap();
        write!(rows, r#"<row r="{row}"><c r="A{row}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#, cell_label(&label)).unwrap();
        for (j, data) in series.iter().enumerate() {
            let col = column(j);
            let value = &data["values"][i];
            if !value.is_number() { return Err("Invalid Word chart number"); }
            let number = js_stringify(value).expect("validated chart number");
            write!(caches[j], r#"<c:pt idx="{i}"><c:v>{number}</c:v></c:pt>"#).unwrap();
            write!(rows, r#"<c r="{col}{row}"><v>{number}</v></c>"#).unwrap();
        }
        rows.push_str("</row>");
    }

    let mut headers = String::new();
    let mut plots = String::new();
    for (i, (data, nums)) in series.iter().zip(caches).enumerate() {
        let col = column(i);
        let default_name = if i == 0 { "Value".to_owned() } else { format!("Series {}", i + 1) };
        let name = xml(data["seriesName"].as_str().unwrap_or(&default_name))?.replace('\r', "&#13;");
        write!(headers, r#"<c r="{col}1" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#, cell_label(&name)).unwrap();
        let color = data["color"].as_str().unwrap_or(COLORS[i]);
        let rgb = color.strip_prefix('#').filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("Invalid Word chart color")?;
        let paint = if opacity >= 100_000 {
            format!(r#"<a:srgbClr val="{rgb}"/>"#)
        } else {
            format!(r#"<a:srgbClr val="{rgb}"><a:alpha val="{}"/></a:srgbClr>"#, opacity.max(0))
        };
        let shape = if kind == "lineChart" {
            format!(r#"<c:spPr><a:ln w="28575"><a:solidFill>{paint}</a:solidFill></a:ln></c:spPr><c:marker><c:symbol val="circle"/><c:size val="5"/></c:marker>"#)
        } else {
            format!(r#"<c:spPr><a:solidFill>{paint}</a:solidFill></c:spPr>"#)
        };
        write!(plots, r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/>
<c:tx><c:strRef><c:f>Data!${col}$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v xml:space="preserve">{name}</c:v></c:pt></c:strCache></c:strRef></c:tx>
{shape}<c:cat><c:strRef><c:f>Data!$A$2:$A${end}</c:f><c:strCache><c:ptCount val="{n}"/>{cats}</c:strCache></c:strRef></c:cat>
<c:val><c:numRef><c:f>Data!${col}$2:${col}${end}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{n}"/>{nums}</c:numCache></c:numRef></c:val>
</c:ser>"#).unwrap();
    }
    let last = column(extra.len());
    let count = series.len() + 1;
    let sheet = format!(r#"{XML}<worksheet xmlns="{SHEET}"><dimension ref="A1:{last}{end}"/><cols><col min="1" max="1" width="28" customWidth="1"/><col min="2" max="{count}" width="18" customWidth="1"/></cols><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Label</t></is></c>{headers}</row>{rows}</sheetData></worksheet>"#);
    let legend = if extra.is_empty() { "" } else {
        r#"<c:legend><c:legendPos val="b"/><c:overlay val="0"/></c:legend>"#
    };
    let title = match chart["title"].as_str() {
        None => r#"<c:autoTitleDeleted val="1"/>"#.to_owned(),
        Some(title) => format!(
            r#"<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t xml:space="preserve">{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title><c:autoTitleDeleted val="0"/>"#,
            xml(title)?.replace('\r', "&#13;")
        ),
    };
    let (category_position, value_position) = if chart["type"] == "horizontalBar" {
        ("l", "b")
    } else { ("b", "l") };
    let part = format!(r#"{XML}<c:chartSpace xmlns:c="{DRAW}/chart" xmlns:a="{DRAW}/main" xmlns:r="{R}">
<c:chart>{title}<c:plotArea><c:layout/>
<c:{kind}>{settings}{plots}{options}<c:axId val="1"/><c:axId val="2"/></c:{kind}>
<c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="{category_position}"/><c:tickLblPos val="low"/><c:crossAx val="2"/><c:crosses val="autoZero"/></c:catAx>
<c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="{value_position}"/><c:majorGridlines/><c:numFmt formatCode="General" sourceLinked="1"/><c:crossAx val="1"/><c:crosses val="autoZero"/><c:crossBetween val="between"/></c:valAx>
</c:plotArea>{legend}<c:plotVisOnly val="1"/></c:chart>
<c:externalData r:id="rId1"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#);
    Ok((part, sheet))
}

pub(super) fn add(package: &mut Archive, index: usize, chart: &Value) -> Result<(), &'static str> {
    let (part, sheet) = chart_parts(chart, 100_000)?;
    package.add(&format!("word/charts/chart{index}.xml"), part.as_bytes())?;
    package.add(&format!("word/charts/_rels/chart{index}.xml.rels"), format!(
        r#"{XML}<Relationships xmlns="{REL}"><Relationship Id="rId1" Type="{R}/package" Target="../embeddings/ChartData{index}.xlsx"/></Relationships>"#
    ).as_bytes())?;
    package.add(&format!("word/embeddings/ChartData{index}.xlsx"), &workbook(&sheet, Archive::new())?)
}

pub(super) fn drawing(
    body: &mut String, chart: &Value, id: usize, index: usize, width: i64, height: i64,
) -> Result<(), &'static str> {
    let cx = width.min(12_960) * 635;
    let cy = (cx * 9 / 16).min(height * 635);
    let alt = xml(chart["title"].as_str().unwrap_or("Chart"))?;
    write!(body, r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{id}" name="Chart {index}" descr="{alt}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="{DRAW}/chart"><c:chart xmlns:c="{DRAW}/chart" r:id="rChart{index}"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#).unwrap();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[::core::prelude::v1::test]
    fn docx_chart_matches_signed_stacks_to_literal_workbook_columns() {
        let data = json!({
            "type": "horizontalBar", "grouping": "stacked",
            "labels": ["A", "=B"], "values": [-1, 2],
            "additionalSeries": [
                {"seriesName": "=A & _x0041_", "color": "#B4152D", "values": [3.5, -4]},
                {"values": [0, 5]}
            ]
        });
        let (plot, sheet) = chart_parts(&data, 100_000).unwrap();
        assert!(plot.contains(r#"<c:barDir val="bar"/><c:grouping val="stacked"/>"#));
        assert!(plot.contains(r#"<c:overlap val="100"/>"#));
        assert!(plot.contains(r#"<c:legendPos val="b"/>"#));
        assert_eq!(plot.matches("<c:ser>").count(), 3);
        assert!(plot.contains(r#"<a:srgbClr val="B4152D"/>"#));
        assert!(plot.contains("Data!$C$2:$C$3"));
        assert!(plot.contains("Data!$D$1"));
        assert!(plot.contains("=A &amp; _x0041_"));
        assert!(sheet.contains("=A &amp; _x005F_x0041_"));
        assert!(sheet.contains("Series 3"));
        assert!(sheet.contains(r#"<dimension ref="A1:D3"/>"#));
        assert!(sheet.contains(r#"<c r="B3"><v>2</v></c><c r="C3"><v>-4</v></c><c r="D3"><v>5</v></c>"#));
        assert!(!sheet.contains("<f>"));
    }

    #[::core::prelude::v1::test]
    fn docx_chart_rejects_invalid_extra_series_and_line_stacking() {
        let mut data = json!({"type":"line", "labels":["A"], "values":[2],
            "additionalSeries":[{"values":[-1]}]});
        let (plot, _) = chart_parts(&data, 100_000).unwrap();
        assert_eq!(plot.matches("<a:ln ").count(), 2);
        assert!(!plot.contains("<c:overlap"));
        data["grouping"] = json!("stacked");
        assert!(chart_parts(&data, 100_000).is_err());
        data["type"] = json!("bar");
        data["additionalSeries"][0]["values"] = json!([]);
        assert!(chart_parts(&data, 100_000).is_err());
        data["additionalSeries"] = Value::Array(vec![json!({"values":[3]}); 8]);
        assert!(chart_parts(&data, 100_000).is_err());
    }
}
