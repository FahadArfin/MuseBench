use super::*;
const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
// SpreadsheetML treats literal _xHHHH_ sequences as UTF-16 escapes.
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
fn workbook(c: &Value, series: &str) -> Result<Vec<u8>, &'static str> {
    let mut p = Archive::for_presentation();
    let types = format!(
        r#"{XML}<Types xmlns="{TYPES}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#
    );
    p.add("[Content_Types].xml", types.as_bytes())?;
    p.add(
        "_rels/.rels",
        relationships(&[rel("rId1", "officeDocument", "xl/workbook.xml")]).as_bytes(),
    )?;
    p.add("xl/workbook.xml",format!(r#"{XML}<workbook xmlns="{SHEET}" xmlns:r="{R}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#).as_bytes())?;
    p.add(
        "xl/_rels/workbook.xml.rels",
        relationships(&[rel("rId1", "worksheet", "worksheets/sheet1.xml")]).as_bytes(),
    )?;
    let mut sheet = format!(
        r#"{XML}<worksheet xmlns="{SHEET}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t></t></is></c><c r="B1" t="inlineStr"><is><t xml:space="preserve">{series}</t></is></c></row>"#
    );
    for (i, (label, value)) in arr(&c["labels"]).iter().zip(arr(&c["values"])).enumerate() {
        let row = i + 2;
        write!(sheet,r#"<row r="{row}"><c r="A{row}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c><c r="B{row}"><v>{}</v></c></row>"#,xml(&cell_label(string(label)))?,numeric(value)?).unwrap();
    }
    sheet.push_str("</sheetData></worksheet>");
    p.add("xl/worksheets/sheet1.xml", sheet.as_bytes())?;
    p.finish()
}
pub(super) fn add(p: &mut Archive, n: usize, node: &Value) -> Result<(), &'static str> {
    let c = &node["chart"];
    // Legacy slide charts take their title and color from the node style.
    // Only switch formats for charts carrying explicit series metadata.
    if musebench_core::work::blocks::has_chart_series_metadata(c) {
        let (chart, sheet) = crate::work_docx::slide_chart_parts(c, opacity(node))?;
        return add_parts(p, n, &chart, &sheet);
    }
    let style = &node["style"];
    let alpha = opacity(node);
    let ink = nodes::paint(&style["fill"], "7554E8", alpha);
    let text = nodes::paint(&style["color"], "172033", alpha);
    let axis = nodes::paint(&Value::Null, "888888", alpha);
    let font = font(&style["fontFamily"])?;
    let supplied = c["title"].as_str().unwrap_or("");
    let series = xml(if supplied.is_empty() {
        "Series"
    } else {
        supplied
    })?;
    let title = if supplied.is_empty() {
        String::new()
    } else {
        template(
            include_str!("work_pptx_parts/chart-title.xml"),
            &[("TITLE", &series), ("TEXT", &text), ("FONT", &font)],
        )
    };
    let labels = arr(&c["labels"]);
    let count = labels.len();
    let last = count + 1;
    let mut cat = format!(
        r#"<c:cat><c:strRef><c:f>Sheet1!$A$2:$A${last}</c:f><c:strCache><c:ptCount val="{count}"/>"#
    );
    let mut vals = format!(
        r#"<c:val><c:numRef><c:f>Sheet1!$B$2:$B${last}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{count}"/>"#
    );
    for (i, (label, value)) in labels.iter().zip(arr(&c["values"])).enumerate() {
        write!(
            cat,
            r#"<c:pt idx="{i}"><c:v>{}</c:v></c:pt>"#,
            xml(string(label))?
        )
        .unwrap();
        write!(
            vals,
            r#"<c:pt idx="{i}"><c:v>{}</c:v></c:pt>"#,
            numeric(value)?
        )
        .unwrap();
    }
    cat.push_str("</c:strCache></c:strRef></c:cat>");
    vals.push_str("</c:numCache></c:numRef></c:val>");
    let source = if c["type"] == "line" {
        include_str!("work_pptx_parts/chart-line.xml")
    } else {
        include_str!("work_pptx_parts/chart-bar.xml")
    };
    let horizontal;
    let source = if c["type"] == "horizontalBar" {
        horizontal = source.replace(r#"<c:barDir val="col"/>"#, r#"<c:barDir val="bar"/>"#)
            .replace(r#"<c:axPos val="b"/>"#, "@@CATEGORY_AXIS_POSITION@@")
            .replace(r#"<c:axPos val="l"/>"#, r#"<c:axPos val="b"/>"#)
            .replace("@@CATEGORY_AXIS_POSITION@@", r#"<c:axPos val="l"/>"#);
        horizontal.as_str()
    } else { source };
    let chart = template(
        source,
        &[
            ("OPTIONAL_TITLE", &title),
            ("HIDE_TITLE", if supplied.is_empty() { "1" } else { "0" }),
            ("CATEGORIES", &cat),
            ("VALUES", &vals),
            ("SERIES", &series),
            ("INK", &ink),
            ("TEXT", &text),
            ("FONT", &font),
            ("AXIS", &axis),
        ],
    );
    add_parts(p, n, &chart, &workbook(c, &series)?)
}

fn add_parts(p: &mut Archive, n: usize, chart: &str, sheet: &[u8]) -> Result<(), &'static str> {
    p.add(&format!("ppt/charts/chart{n}.xml"), chart.as_bytes())?;
    let embed = format!("../embeddings/Microsoft_Excel_Worksheet{n}.xlsx");
    p.add(
        &format!("ppt/charts/_rels/chart{n}.xml.rels"),
        relationships(&[rel("rId1", "package", &embed)]).as_bytes(),
    )?;
    p.add(
        &format!("ppt/embeddings/Microsoft_Excel_Worksheet{n}.xlsx"),
        sheet,
    )
}

#[cfg(test)]
mod label_tests {
    use super::cell_label;

    #[test]
    fn spreadsheet_escape_sequences_remain_literal() {
        assert_eq!(cell_label("_x0041_ _x005f_"), "_x005F_x0041_ _x005F_x005f_");
        assert_eq!(cell_label("é_x0041_ _X0041_ _x00G1_"), "é_x005F_x0041_ _X0041_ _x00G1_");
        assert_eq!(cell_label("_x0041__x0042_"), "_x005F_x0041__x005F_x0042_");
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pptx_chart_exports_all_series_and_embedded_sheet() {
    // Generated Office fixtures use complete local ZIP headers, no data descriptors.
    fn part(mut zip: &[u8], name: &str) -> Vec<u8> {
        use std::io::Read;
        while zip.starts_with(b"PK\x03\x04") {
            let size = u32::from_le_bytes(zip[18..22].try_into().unwrap()) as usize;
            let end = 30 + u16::from_le_bytes(zip[26..28].try_into().unwrap()) as usize;
            let start = end + u16::from_le_bytes(zip[28..30].try_into().unwrap()) as usize;
            if &zip[30..end] == name.as_bytes() {
                let data = &zip[start..start+size];
                match u16::from_le_bytes(zip[8..10].try_into().unwrap()) {
                    0 => return data.to_vec(),
                    8 => {
                        let mut bytes = Vec::new();
                        flate2::read::DeflateDecoder::new(data).read_to_end(&mut bytes).unwrap();
                        return bytes;
                    }
                    _ => panic!("unknown compression"),
                }
            }
            zip = &zip[start+size..];
        }
        panic!("missing {name}");
    }

    let node = serde_json::json!({"opacity":0.6, "chart":{
        "type":"horizontalBar", "grouping":"stacked", "labels":["A","B"],
        "seriesName":"Sales","values":[12,8],
        "additionalSeries":[{"seriesName":"Costs & fees", "color":"#AB2345", "values":[-1,-4]}]
    }});
    let mut package = Archive::for_presentation();
    add(&mut package, 2, &node).unwrap();
    let bytes = package.finish().unwrap();
    let plot = String::from_utf8(part(&bytes, "ppt/charts/chart2.xml")).unwrap();
    assert_eq!(plot.matches("<c:ser>").count(), 2);
    assert!(plot.contains(r#"<c:barDir val="bar"/><c:grouping val="stacked"/>"#));
    assert!(plot.contains(r#"<a:srgbClr val="AB2345"><a:alpha val="60000"/>"#));
    assert!(plot.contains("Data!$C$2:$C$3"));
    let rels = String::from_utf8(part(&bytes, "ppt/charts/_rels/chart2.xml.rels")).unwrap();
    assert!(rels.contains("../embeddings/Microsoft_Excel_Worksheet2.xlsx"));
    let book = part(&bytes, "ppt/embeddings/Microsoft_Excel_Worksheet2.xlsx");
    let sheet = String::from_utf8(part(&book, "xl/worksheets/sheet1.xml")).unwrap();
    assert!(sheet.contains("Costs &amp; fees"));
    assert!(sheet.contains(r#"<c r="B3"><v>8</v></c><c r="C3"><v>-4</v></c>"#));
}
