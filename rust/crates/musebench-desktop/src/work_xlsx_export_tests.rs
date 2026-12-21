use super::*;
use super::super::{Archive, Saved, escape, render, render_edited};
use musebench_core::work::document_print::source::Media;

fn imported() -> Saved {
    imported_with_tab("Q1 Data")
}

fn imported_with_tab(tab: &str) -> Saved {
    imported_fixture(tab, None)
}

fn imported_fixture(tab: &str, first_sheet: Option<&str>) -> Saved {
    let tab_name = escape(tab);
    let prefix = escape(&format!("'{}'!", tab.replace('\'', "''")));
    let mut zip = Archive::new();
    let mut add = |part: &str, xml: String| zip.add(part, xml.as_bytes()).unwrap();
    let pkg = "http://schemas.openxmlformats.org/package/2006/relationships";
    add("[Content_Types].xml", format!(r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.xml" ContentType="{}.sheet.main+xml"/></Types>"#, super::super::MIME));
    add("_rels/.rels", format!(r#"<Relationships xmlns="{pkg}"><Relationship Id="book" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#));
    add("xl/workbook.xml", format!(r#"<workbook xmlns="{NS}" xmlns:r="{REL}"><sheets><sheet name="Review" sheetId="1" r:id="s1"/><sheet name="{tab_name}" sheetId="2" r:id="s2"/></sheets></workbook>"#));
    add("xl/_rels/workbook.xml.rels", format!(r#"<Relationships xmlns="{pkg}"><Relationship Id="s1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="s2" Type="{REL}/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#));
    let sheet = |body: &str| format!(r#"<worksheet xmlns="{NS}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Value</t></is></c></row>{body}</sheetData></worksheet>"#);
    let default_sheet = format!(r#"<row r="2"><c r="A2"><f t="shared" si="0" ref="A2:A3">{prefix}$A2+1</f><v>999</v></c></row>
        <row r="3"><c r="A3"><f t="shared" si="0"/></c></row>
        <row r="4"><c r="A4"><f>'[External.xlsx]Q1 Data'!A2</f></c></row>
        <row r="5"><c r="A5"><f>A4+1</f></c></row>"#);
    add("xl/worksheets/sheet1.xml", sheet(first_sheet.unwrap_or(&default_sheet)));
    add("xl/worksheets/sheet2.xml", sheet(r#"<row r="2"><c r="A2"><v>6</v></c></row><row r="3"><c r="A3"><v>8</v></c></row>"#));
    let bytes = zip.finish().unwrap();
    let mut data = retained(&bytes, &|| true).unwrap().data;
    use sha2::{Digest, Sha256};
    let digest = format!("{:x}", Sha256::digest(&bytes));
    for (i, block) in data["blocks"].as_array_mut().unwrap().iter_mut().filter(|b| b["type"] == "table").enumerate() {
        block["id"] = json!(workbook::table_id("doc", &digest, i + 1));
    }
    Saved {
        document: json!({"id":"doc","data":data,"assets":[{"id":"book","mediaType":workbook::MIME,"origin":"import","hash":digest,"bytes":bytes.len()}]}),
        assets: BTreeMap::from([("book".into(), Media { name:"input.xlsx".into(),media_type:workbook::MIME.into(),bytes })]),
    }
}

fn formulas(saved: &Saved, enabled: bool) -> Vec<String> {
    let bytes = render(saved, enabled, &|| true).unwrap();
    exported_formulas(&bytes, 1)
}

fn edited_formulas(saved: &Saved, sheet: usize) -> Vec<String> {
    let bytes = render_edited(saved, &|| true).unwrap();
    exported_formulas(&bytes, sheet)
}

fn exported_formulas(bytes: &[u8], sheet: usize) -> Vec<String> {
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let parts = archive::workbook(bytes, &budget).unwrap();
    let name = format!("xl/worksheets/sheet{sheet}.xml");
    let doc = xml(&parts, &name).unwrap();
    doc.descendants().filter(|n| n.has_tag_name((NS,"f"))).map(|f| {
        let v = child(f.parent().unwrap(),"v").unwrap().unwrap();
        format!("{}={}",f.text().unwrap(),v.text().unwrap())
    }).collect()
}

#[test]
fn hidden_inputs_keep_formulas_inert_across_excel_export() {
    let source = r#"<row r="2" hidden="1"><c r="B2"><v>5</v></c></row>
        <row r="3"><c r="A3"><f>B2*2</f><v>10</v></c></row>
        <row r="4"><c r="A4"><f>A3+1</f><v>11</v></c></row>"#;
    let saved = imported_fixture("Other", Some(source));
    assert_eq!(saved.document["data"]["blocks"][1]["rows"][1][0], "'=B2*2");
    assert_eq!(saved.document["data"]["blocks"][1]["rows"][2][0], "'=A3+1");
    let bytes = render(&saved, true, &|| true).unwrap();
    assert!(exported_formulas(&bytes, 1).is_empty());
    let reopened = retained(&bytes, &|| true).unwrap();
    assert_eq!(reopened.data["blocks"][1]["rows"][1][0], "'=B2*2");
    assert_eq!(reopened.data["blocks"][1]["rows"][2][0], "'=A3+1");
}

#[test]
fn qualified_export_recalculates_shared_rows_and_rejects_external_chains() {
    let mut saved = imported();
    assert!(formulas(&saved, false).is_empty());
    assert_eq!(formulas(&saved, true), ["'Q1 Data'!$A2+1=7","'Q1 Data'!$A3+1=9"]);
    saved.document["data"]["blocks"][4]["rows"][0][0] = json!("14");
    saved.document["data"]["blocks"][1]["rows"][1][0] = json!("='Q1 Data'!$A3+2");
    assert_eq!(formulas(&saved, true), ["'Q1 Data'!$A2+1=15"]);
    saved.document["data"]["blocks"][3]["runs"][0]["text"] = json!("Other");
    assert!(formulas(&saved, true).is_empty());
}

#[test]
fn qualified_export_preserves_unicode_worksheet_names() {
    let name = "Résumé O'月";
    let mut saved = imported_with_tab(name);
    assert!(formulas(&saved, false).is_empty());
    assert_eq!(formulas(&saved, true), ["'Résumé O''月'!$A2+1=7", "'Résumé O''月'!$A3+1=9"]);
    saved.document["data"]["blocks"][4]["rows"][1][0] = json!("12");
    assert_eq!(formulas(&saved, true), ["'Résumé O''月'!$A2+1=7", "'Résumé O''月'!$A3+1=13"]);
    saved.document["data"]["blocks"][3]["runs"][0]["text"] = json!("Résumé O'火");
    assert!(formulas(&saved, true).is_empty());
}

#[test]
fn existing_and_local_exports_reject_subnormal_intermediate_dependencies() {
    let original = r#"<row r="2"><c r="A2"><f>1e-200*1e-110*1e200</f><v>0</v></c></row>
        <row r="3"><c r="A3"><f>A2+1</f><v>1</v></c></row>
        <row r="4"><c r="A4"><f>2+2</f><v>4</v></c></row>"#;
    let mut saved = imported_fixture("Q1 Data", Some(original));
    assert_eq!(formulas(&saved, true), ["2+2=4"]);

    // A locally authored table takes the separate local export path.
    saved.assets.clear();
    saved.document["assets"] = json!([]);
    saved.document["data"]["blocks"].as_array_mut().unwrap().truncate(2);
    saved.document["data"]["blocks"][1]["id"] = json!("local-table");
    assert_eq!(formulas(&saved, true), ["2+2=4"]);
}

#[test]
fn reviewed_edited_formula_export_activates_only_exact_same_sheet_numeric_results() {
    let mut saved = imported();
    saved.document["data"]["blocks"][1]["rows"] = json!([["4"], ["=A2*2"], ["=SUM(A2:A3)"], ["=A4+1"]]);
    saved.document["data"]["blocks"][4]["rows"][1][0] = json!("=A2+2");
    assert!(formulas(&saved, false).is_empty());
    assert!(formulas(&saved, true).is_empty());
    assert_eq!(edited_formulas(&saved, 1), ["A2*2=8", "SUM(A2:A3)=12", "A4+1=13"]);
    assert_eq!(edited_formulas(&saved, 2), ["A2+2=8"]);
    assert!(render_edited(&saved, &|| false).is_err());

    // Exact source identity and emitted sheet name are checked anew.
    let source_id = saved.document["data"]["blocks"][1]["id"].clone();
    saved.document["data"]["blocks"][1]["id"] = json!("substituted-table");
    assert!(edited_formulas(&saved, 1).is_empty());
    saved.document["data"]["blocks"][1]["id"] = source_id;
    saved.document["data"]["blocks"][0]["runs"][0]["text"] = json!("Renamed");
    assert!(edited_formulas(&saved, 1).is_empty());
    saved.document["data"]["blocks"][0]["runs"][0]["text"] = json!("Review?");
    assert!(edited_formulas(&saved, 1).is_empty());
    saved.document["data"]["blocks"][0]["runs"][0]["text"] = json!("Review");
    saved.document["data"]["blocks"][1]["rows"].as_array_mut().unwrap().push(json!(["=1+2"]));
    assert!(edited_formulas(&saved, 1).is_empty());
    saved.document["data"]["blocks"][1]["rows"].as_array_mut().unwrap().pop();
    saved.document["id"] = json!("recovered-copy");
    assert!(render_edited(&saved, &|| true).is_err());
    assert!(formulas(&saved, false).is_empty());
    saved.document["id"] = json!("doc");
    saved.assets.clear();
    assert!(render_edited(&saved, &|| true).is_err());
    assert!(formulas(&saved, false).is_empty());
}

#[test]
fn edited_export_retains_safe_leading_decimal_and_absolute_range() {
    let mut saved = imported();
    saved.document["data"]["blocks"][1]["rows"] = json!([["4"], ["=.5+1"], ["=SUM($A$2:A3)"], ["=A4+1"]]);
    assert_eq!(edited_formulas(&saved, 1), [".5+1=1.5", "SUM($A$2:A3)=5.5", "A4+1=6.5"]);
    saved.document["data"]["blocks"][1]["rows"][1][0] = json!("=.1234567890123456+1");
    assert!(edited_formulas(&saved, 1).is_empty());
}

#[::core::prelude::v1::test]
fn edited_export_accepts_safe_small_fraction_and_guards_dependents() {
    let mut saved = imported();
    saved.document["data"]["blocks"][1]["rows"] = json!([["4"], ["=.0000000000000001"], ["=A3*2"], ["=A4+1"]]);
    let formulas = edited_formulas(&saved, 1);
    assert_eq!(formulas.len(), 3);
    assert!(formulas[0].starts_with(".0000000000000001="));
    saved.document["data"]["blocks"][1]["rows"][1][0] = json!("=.0000000000000001234567890123456");
    assert!(edited_formulas(&saved, 1).is_empty());
}

#[test]
fn edited_export_rejects_divergent_aggregate_cache_and_dependents() {
    let mut saved = imported();
    saved.document["data"]["blocks"][1]["rows"] = json!([
        ["4"], ["=SUM(100000000000000,0.01,-100000000000000)"],
        ["=A3+1"], ["=SUM(1,2)"]
    ]);
    assert_eq!(edited_formulas(&saved, 1), ["SUM(1,2)=3"]);
    saved.document["data"]["blocks"][1]["rows"][1][0] =
        json!("=AVERAGE(100000000000000,0.01,-100000000000000)");
    assert_eq!(edited_formulas(&saved, 1), ["SUM(1,2)=3"]);
}

#[test]
fn edited_export_quotient_keeps_numeric_results_and_rejects_errors() {
    let mut saved = imported();
    saved.document["data"]["blocks"][1]["rows"] = json!([
        ["7"], ["=QUOTIENT(A2,-3)"], ["=QUOTIENT(A2,0)"], ["=A4+1"]
    ]);
    assert_eq!(edited_formulas(&saved, 1), ["QUOTIENT(A2,-3)=-2"]);
    saved.document["data"]["blocks"][1]["rows"][0][0] = json!("text");
    assert!(edited_formulas(&saved, 1).is_empty());
}

#[test]
fn edited_export_rounddown_uses_strict_numeric_results() {
    let mut saved = imported();
    saved.document["data"]["blocks"][1]["rows"] = json!([["-125"], ["=ROUNDDOWN(A2,-1)"], ["=ROUNDDOWN(-1.999,2)"], ["=A3+A4"]]);
    assert_eq!(edited_formulas(&saved, 1), ["ROUNDDOWN(A2,-1)=-120", "ROUNDDOWN(-1.999,2)=-1.99", "A3+A4=-121.99"]);
    saved.document["data"]["blocks"][1]["rows"] = json!([["text"], ["=ROUNDDOWN(A2,1)"], ["=A3+1"], ["4"]]);
    assert!(edited_formulas(&saved, 1).is_empty());
}

#[test]
fn edited_export_even_and_odd_preserve_safe_results_and_inert_errors() {
    let mut saved = imported();
    saved.document["data"]["blocks"][1]["rows"] = json!([
        ["-2.1"], ["=EVEN(A2)"], ["=ODD(A2)"], ["=EVEN(A3)+ODD(A4)"]
    ]);
    assert_eq!(edited_formulas(&saved, 1), ["EVEN(A2)=-4", "ODD(A2)=-3", "EVEN(A3)+ODD(A4)=-7"]);
    assert!(formulas(&saved, false).is_empty());
    assert!(formulas(&saved, true).is_empty());
    for expression in ["=ODD(1e308)", "=EVEN(1e-320)", "=EVEN(A2)", "=ODD(A3)", "=EVEN(1,2)"] {
        saved.document["data"]["blocks"][1]["rows"] = json!([["text"], [expression], ["=A3+1"], ["4"]]);
        assert!(edited_formulas(&saved, 1).is_empty(), "unexpected live expression: {expression}");
    }
}

#[test]
fn edited_export_trunc_is_bounded_and_old_modes_remain_unchanged() {
    let mut saved = imported();
    saved.document["data"]["blocks"][1]["rows"] = json!([
        ["-125"], ["=TRUNC(A2,-1)"], ["=TRUNC(-1.999,2)"], ["=TRUNC(A3)+A4"]
    ]);
    assert_eq!(edited_formulas(&saved, 1), ["TRUNC(A2,-1)=-120", "TRUNC(-1.999,2)=-1.99", "TRUNC(A3)+A4=-121.99"]);
    assert!(formulas(&saved, false).is_empty());
    assert!(formulas(&saved, true).is_empty());
    for expression in ["=TRUNC()", "=TRUNC(1,2,3)", "=TRUNC('Q1 Data'!A2)",
        "=TRUNC(1e-320)", "=TRUNC(1e308*1e308)", "=TRUNC(A3)"] {
        saved.document["data"]["blocks"][1]["rows"] = json!([["text"], [expression], ["=A3+1"], ["4"]]);
        assert!(edited_formulas(&saved, 1).is_empty(), "unexpected live expression: {expression}");
    }
    saved.document["data"]["blocks"][1]["rows"] = json!([["text"], ["=TRUNC(A2)"], ["=A3+1"], ["4"]]);
    assert!(edited_formulas(&saved, 1).is_empty());
}

#[test]
fn reviewed_edited_formula_export_keeps_qualified_and_unsupported_chains_inert() {
    let mut saved = imported();
    for expression in ["='Q1 Data'!A2", "='Review'!A2", "='[External.xlsx]Q1 Data'!A2", "=IF(1,2,3)", "=1000000000000001+1", "=1e-320*1e308", "=ROUNDUP(1,1)", "=CUSTOM(A2)", "=XLOOKUP(4,A2:A2,A2:A2)", "=A4+1", "=1/0", "=1e-320*1e308", "=PRODUCT(1e-200,1e-110,1e200)"] {
        saved.document["data"]["blocks"][1]["rows"] = json!([["4"], [expression], ["=A3+1"], ["=A4+1"]]);
        assert!(edited_formulas(&saved, 1).is_empty(), "unexpected live expression: {expression}");
    }
    saved.document["data"]["blocks"][1]["rows"] = json!([["4"], ["=IF(1,2,3)"], ["=A3+1"], ["=A4+1"]]);
    let bytes = render_edited(&saved, &|| true).unwrap();
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let parts = archive::workbook(&bytes, &budget).unwrap();
    let strings = xml(&parts, "xl/sharedStrings.xml").unwrap();
    assert!(strings.descendants().any(|n| n.has_tag_name((NS, "t")) && n.text() == Some("=IF(1,2,3)")));
}

#[test]
fn reviewed_edited_formula_export_never_activates_unchanged_original_text() {
    let mut saved = imported_fixture("Q1 Data", Some(r#"
        <row r="2"><c r="A2" t="inlineStr"><is><t>=2+3</t></is></c></row>
        <row r="3"><c r="A3"><f>A2+1</f></c></row>
        <row r="4"><c r="A4"><v>7</v></c></row>"#));
    saved.document["data"]["blocks"][1]["rows"][2][0] = json!("=2+3");
    assert_eq!(edited_formulas(&saved, 1), ["2+3=5"]);
    let bytes = render_edited(&saved, &|| true).unwrap();
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let parts = archive::workbook(&bytes, &budget).unwrap();
    let doc = xml(&parts, "xl/worksheets/sheet1.xml").unwrap();
    let text = doc.descendants().find(|n| n.has_tag_name((NS, "c")) && n.attribute("r") == Some("A2")).unwrap();
    assert_eq!(text.attribute("t"), Some("s"));
    assert!(child(text, "f").unwrap().is_none());
}

#[::core::prelude::v1::test]
fn formula_literal_precision_guard_skips_references_and_sheet_names() {
    assert!(!super::super::compatible("=xLookup (4,A2:A2,A2:A2)"));
    assert!(super::super::compatible("='XLOOKUP(4)'!A2"));
    assert!(super::super::compatible("=SUM(A123,1.25,1e3)"));
    assert!(super::super::compatible("=.5+0.25"));
    assert!(super::super::compatible("=.0000000000000001+1"));
    assert!(super::super::compatible("=0.000000000000000123456789012345+1"));
    assert!(!super::super::compatible("=0.0000000000000001234567890123456+1"));
    assert!(!super::super::compatible("=0.0000000000000001e-320+1"));
    assert!(!super::super::compatible("=.1234567890123456+1"));
    assert!(!super::super::compatible("=.00000000000000000000000000000000000000000000000000000000000000000000001"));
    assert!(super::super::compatible("='Budget 2026'!A123+1"));
    assert!(!super::super::compatible("=1000000000000001+1"));
    assert!(!super::super::compatible("=1e-320+1"));
}

#[test]
fn lookup_export_preserves_formula_text_and_disables_dependent_cache() {
    let saved = imported_fixture("Other", Some(r#"<row r="2"><c r="A2"><v>5</v></c></row>
        <row r="3"><c r="A3"><f>INDEX(A2:A2,1)</f><v>999</v></c></row>
        <row r="4"><c r="A4"><f>A3+1</f><v>1000</v></c></row>"#));
    for bytes in [render(&saved, true, &|| true).unwrap(), render_edited(&saved, &|| true).unwrap()] {
        assert!(exported_formulas(&bytes, 1).is_empty());
        let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
        let parts = archive::workbook(&bytes, &budget).unwrap();
        let doc = xml(&parts, "xl/worksheets/sheet1.xml").unwrap();
        let strings = xml(&parts, "xl/sharedStrings.xml").unwrap();
        for (address, expected) in [("A3", "=INDEX(A2:A2,1)"), ("A4", "=A3+1")] {
            let cell = doc.descendants().find(|node| node.has_tag_name((NS, "c"))
                && node.attribute("r") == Some(address)).unwrap();
            assert_eq!(cell.attribute("t"), Some("s"));
            let index = child(cell, "v").unwrap().unwrap().text().unwrap().parse::<usize>().unwrap();
            let item = strings.descendants().filter(|n| n.has_tag_name((NS, "si"))).nth(index).unwrap();
            assert_eq!(child(item, "t").unwrap().unwrap().text(), Some(expected));
        }
    }
}
