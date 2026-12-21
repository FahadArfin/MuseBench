use super::*;

#[test]
fn pptx_unequal_table_grid_survives_editable_import_and_export() {
    use crate::work_docx::archive::Archive;
    use musebench_core::work::{
        document_print::source::{Media, Saved},
        office_conversion_report::Report,
        slide_layout,
    };
    use serde_json::json;
    use sha2::{Digest, Sha256};
    const MIME: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
    let presentation = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rSlide"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#;
    let links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rSlide" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    let slide = br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>
      <p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="Table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
      <p:xfrm><a:off x="127000" y="127000"/><a:ext cx="5080000" cy="2540000"/></p:xfrm>
      <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="1270000"/><a:gridCol w="3810000"/></a:tblGrid>
      <a:tr h="635000"><a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>First</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Second</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr>
      <a:tr h="1905000"><a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Old</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Value</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr>
      </a:tbl></a:graphicData></a:graphic></p:graphicFrame>
    </p:spTree></p:cSld></p:sld>"#;
    let parts = BTreeMap::from([
        ("ppt/presentation.xml".into(), presentation.to_vec()),
        ("ppt/_rels/presentation.xml.rels".into(), links.to_vec()),
        ("ppt/slides/slide1.xml".into(), slide.to_vec()),
    ]);
    let budget = Deadline {
        until: Instant::now() + Duration::from_secs(15),
        current: &|| true,
    };
    let draft = pptx::parse(&parts, &budget).unwrap();
    assert_eq!(draft.table_grids.len(), 1);
    let mut original = Archive::new();
    for (path, bytes) in &parts {
        original.add(path, bytes).unwrap();
    }
    let original = original.finish().unwrap();
    let digest = format!("{:x}", Sha256::digest(&original));
    let report = Report::new(&digest, MIME, &draft.summary)
        .unwrap()
        .with_table_grids(draft.table_grids.clone())
        .unwrap()
        .encode()
        .unwrap();
    let report_digest = format!("{:x}", Sha256::digest(&report));
    let mut document = json!({"id":"synthetic-project","title":"Grid fixture","data":draft.data,
    "assets":[
        {"id":"source","name":"source.pptx","hash":digest,"bytes":original.len(),"mediaType":MIME,"origin":"import"},
        {"id":"report","name":musebench_core::work::office_conversion_report::NAME,"hash":report_digest,"bytes":report.len(),"mediaType":"application/zip","origin":"import"}
    ]});
    assert!(slide_layout::bind_tables(&mut document, &draft.table_grids));
    let nodes = document["data"]["slides"][0]["nodes"]
        .as_array_mut()
        .unwrap();
    let table = nodes
        .iter_mut()
        .find(|node| node["type"] == "table")
        .unwrap();
    assert_eq!(table["table"]["rows"][0][0], "Old");
    table["table"]["rows"][0][0] = json!("Edited");
    let saved = Saved {
        document,
        assets: BTreeMap::from([
            (
                "source".into(),
                Media {
                    name: "source.pptx".into(),
                    media_type: MIME.into(),
                    bytes: original,
                },
            ),
            (
                "report".into(),
                Media {
                    name: musebench_core::work::office_conversion_report::NAME.into(),
                    media_type: "application/zip".into(),
                    bytes: report,
                },
            ),
        ]),
    };
    let output = crate::work_pptx::render(&saved, "").unwrap();
    let exported = archive::collect(&output, true, &budget, true).unwrap();
    let xml = std::str::from_utf8(&exported["ppt/slides/slide1.xml"]).unwrap();
    let doc = roxmltree::Document::parse(xml).unwrap();
    let values = |tag: &str, attribute: &str| -> Vec<u64> {
        doc.descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == tag)
            .map(|n| n.attribute(attribute).unwrap().parse().unwrap())
            .collect()
    };
    let columns = values("gridCol", "w");
    let rows = values("tr", "h");
    assert_eq!(columns.len(), 2);
    assert_eq!(rows.len(), 2);
    assert_eq!(columns[1], columns[0] * 3);
    assert_eq!(rows[1], rows[0] * 3);
    assert!(xml.contains("Edited"));
    assert!(!xml.contains(">Old<"));

    // A second export requires fresh consent. The normal path must still
    // omit hidden table contents even after creating an editable copy.
    let mut hidden = saved;
    hidden.document["data"]["slides"][0]["hidden"] = json!(true);
    hidden.document["data"]["slides"][0]["notes"] = json!("Retained notes");
    let warnings = crate::work_pptx::warnings(&hidden, "").unwrap();
    assert!(warnings.iter().any(|w| w.contains("retains 1 hidden slide")));
    let table = hidden.document["data"]["slides"][0]["nodes"]
        .as_array_mut().unwrap().iter_mut().find(|n| n["type"] == "table").unwrap();
    table["hidden"] = json!(true);
    let editable = crate::work_pptx::render_with_hidden(&hidden, "").unwrap();
    let parts = archive::collect(&editable, true, &budget, true).unwrap();
    let content = std::str::from_utf8(&parts["ppt/slides/slide1.xml"]).unwrap();
    let parsed = roxmltree::Document::parse(content).unwrap();
    let frame = parsed.descendants().find(|n| n.has_tag_name("graphicFrame")
        && n.descendants().any(|t| t.is_text() && t.text() == Some("Edited"))).unwrap();
    assert!(frame.descendants().any(|n| n.has_tag_name("cNvPr") && n.attribute("hidden") == Some("1")));
    let normal = crate::work_pptx::render(&hidden, "").unwrap();
    let parts = archive::collect(&normal, true, &budget, true).unwrap();
    let content = std::str::from_utf8(&parts["ppt/slides/slide1.xml"]).unwrap();
    assert!(!content.contains("Edited"));
    let slide = roxmltree::Document::parse(content).unwrap();
    assert_eq!(slide.root_element().attribute("show"), Some("0"));
    let notes = std::str::from_utf8(&parts["ppt/notesSlides/notesSlide1.xml"]).unwrap();
    assert!(notes.contains("Retained notes"));
}

#[test]
fn pptx_preset_shapes_and_text_backgrounds_remain_editable() {
    let presentation = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rSlide"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#;
    let links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rSlide" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    let presets = ["roundRect", "diamond", "hexagon", "octagon"];
    let mut shapes = String::new();
    for (i, preset) in presets.iter().enumerate() {
        for text in [false, true] {
            let id = 2 + i * 2 + usize::from(text);
            let adjustments = if *preset == "roundRect" { r#"<a:gd name="adj" fmla="val 20000"/>"# } else { "" };
            let body = if text {
                format!(r#"<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{preset} label</a:t></a:r></a:p></p:txBody>"#)
            } else { String::new() };
            shapes.push_str(&format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Shape {id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="127000" y="127000"/><a:ext cx="1270000" cy="635000"/></a:xfrm><a:prstGeom prst="{preset}"><a:avLst>{adjustments}</a:avLst></a:prstGeom><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></p:spPr>{body}</p:sp>"#));
        }
    }
    let slide = format!(r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>{shapes}</p:spTree></p:cSld></p:sld>"#);
    let parts = BTreeMap::from([
        ("ppt/presentation.xml".into(), presentation.to_vec()),
        ("ppt/_rels/presentation.xml.rels".into(), links.to_vec()),
        ("ppt/slides/slide1.xml".into(), slide.into_bytes()),
    ]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(15), current: &|| true };
    let draft = pptx::parse(&parts, &budget).unwrap();
    let nodes = draft.data["slides"][0]["nodes"].as_array().unwrap();
    for preset in presets {
        assert_eq!(nodes.iter().filter(|n| n["type"] == "shape" && n["shape"] == preset).count(), 2, "{preset}");
        assert!(nodes.iter().any(|n| n["type"] == "text" && n["text"] == format!("{preset} label")), "{preset} label");
    }
    assert_eq!(nodes.iter().filter(|n| n["type"] == "shape").count(), 8);
    assert_eq!(nodes.iter().filter(|n| n["type"] == "text").count(), 4);
    let warnings = &draft.slide_warnings[&1];
    assert!(warnings.iter().any(|w| w.contains("Shape preset adjustments replaced with defaults")));
    assert!(!warnings.iter().any(|w| w.contains("Unsupported shapes omitted") || w.contains("Unsupported text shape outlines")));
}

#[test]
fn pptx_uniform_merged_table_round_trip_and_edited_follower_unmerges() {
    use crate::work_docx::archive::Archive;
    use musebench_core::work::{document_print::source::{Media, Saved}, office_conversion_report::Report, slide_layout};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    const MIME: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
    let presentation = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rSlide"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#;
    let links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rSlide" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    let slide = br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>
      <p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="Table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="127000" y="127000"/><a:ext cx="5080000" cy="2540000"/></p:xfrm>
      <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="2540000"/><a:gridCol w="2540000"/></a:tblGrid>
      <a:tr h="1270000"><a:tc gridSpan="2"><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Heading</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc hMerge="1"><a:txBody><a:bodyPr/><a:lstStyle/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr>
      <a:tr h="1270000"><a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Left</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Right</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr>
      </a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree></p:cSld></p:sld>"#;
    let parts = BTreeMap::from([("ppt/presentation.xml".into(), presentation.to_vec()), ("ppt/_rels/presentation.xml.rels".into(), links.to_vec()), ("ppt/slides/slide1.xml".into(), slide.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(15), current: &|| true };
    let draft = pptx::parse(&parts, &budget).unwrap();
    assert_eq!(draft.table_grids.len(), 1);
    let merge = &draft.table_grids[0].merges[0];
    assert_eq!((merge.row, merge.col, merge.width, merge.height), (0, 0, 2, 1));
    let mut original = Archive::new();
    for (path, bytes) in &parts { original.add(path, bytes).unwrap(); }
    let original = original.finish().unwrap();
    let digest = format!("{:x}", Sha256::digest(&original));
    let report = Report::new(&digest, MIME, &draft.summary).unwrap().with_table_grids(draft.table_grids.clone()).unwrap().encode().unwrap();
    let report_digest = format!("{:x}", Sha256::digest(&report));
    let mut document = json!({"id":"merged-project","title":"Merged table","data":draft.data,"assets":[
        {"id":"source","name":"source.pptx","hash":digest,"bytes":original.len(),"mediaType":MIME,"origin":"import"},
        {"id":"report","name":musebench_core::work::office_conversion_report::NAME,"hash":report_digest,"bytes":report.len(),"mediaType":"application/zip","origin":"import"}
    ]});
    assert!(slide_layout::bind_tables(&mut document, &draft.table_grids));
    let mut saved = Saved { document, assets: BTreeMap::from([
        ("source".into(), Media { name:"source.pptx".into(), media_type:MIME.into(), bytes:original }),
        ("report".into(), Media { name:musebench_core::work::office_conversion_report::NAME.into(), media_type:"application/zip".into(), bytes:report })
    ]) };
    let output = crate::work_pptx::render(&saved, "").unwrap();
    let exported = archive::collect(&output, true, &budget, true).unwrap();
    let xml = std::str::from_utf8(&exported["ppt/slides/slide1.xml"]).unwrap();
    let doc = roxmltree::Document::parse(xml).unwrap();
    let cells: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("tc")).collect();
    assert_eq!(cells.len(), 4);
    assert_eq!(cells[0].attribute("gridSpan"), Some("2"));
    assert_eq!(cells[1].attribute("hMerge"), Some("1"));
    let reimport = pptx::parse(&exported, &budget).unwrap();
    assert_eq!(reimport.table_grids[0].merges.len(), 1);
    let merge = &reimport.table_grids[0].merges[0];
    assert_eq!((merge.row, merge.col, merge.width, merge.height), (0, 0, 2, 1));
    let table = saved.document["data"]["slides"][0]["nodes"].as_array_mut().unwrap().iter_mut().find(|n| n["type"] == "table").unwrap();
    assert_eq!(table["table"]["columns"][1], "");
    table["table"]["columns"][1] = json!("Follower edited");
    let output = crate::work_pptx::render(&saved, "").unwrap();
    let exported = archive::collect(&output, true, &budget, true).unwrap();
    let xml = std::str::from_utf8(&exported["ppt/slides/slide1.xml"]).unwrap();
    let doc = roxmltree::Document::parse(xml).unwrap();
    let cells: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("tc")).collect();
    assert_eq!(cells.len(), 4);
    assert!(cells.iter().all(|n| n.attribute("gridSpan").is_none() && n.attribute("hMerge").is_none()));
    assert!(xml.contains("Follower edited"));
    let reimport = pptx::parse(&exported, &budget).unwrap();
    assert!(reimport.table_grids.iter().all(|grid| grid.merges.is_empty()));
    let table = reimport.data["slides"][0]["nodes"].as_array().unwrap().iter().find(|n| n["type"] == "table").unwrap();
    assert_eq!(table["table"]["columns"][1], "Follower edited");
}


#[::core::prelude::v1::test]
fn pptx_picture_masks_round_trip_and_warn_for_unsupported_geometry() {
    use crate::work_docx::archive::Archive;
    use musebench_core::work::document_print::source::{Media, Saved};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::io::Cursor;

    const MIME: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
    let presentation = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rSlide"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#;
    let links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rSlide" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    let slide_links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rImage" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/image1.png"/></Relationships>"#;
    let mut pictures = String::new();
    for (i, (preset, guides)) in [
        ("ellipse", ""),
        ("roundRect", r#"<a:gd name="adj" fmla="val 12000"/>"#),
        ("star5", ""),
        ("roundRect", r#"<a:gd name="adj" fmla="val 30000"/>"#),
    ].into_iter().enumerate() {
        pictures.push_str(&format!(r#"<p:pic><p:nvPicPr><p:cNvPr id="{}" name="Picture"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rImage"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="{}" y="127000"/><a:ext cx="1270000" cy="1270000"/></a:xfrm><a:prstGeom prst="{preset}"><a:avLst>{guides}</a:avLst></a:prstGeom></p:spPr></p:pic>"#, i + 2, 127000 + i * 1400000));
    }
    let slide = format!(r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree>{pictures}</p:spTree></p:cSld></p:sld>"#);
    let pixels = image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 80, 40, 255]));
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(pixels).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let parts = BTreeMap::from([
        ("ppt/presentation.xml".into(), presentation.to_vec()),
        ("ppt/_rels/presentation.xml.rels".into(), links.to_vec()),
        ("ppt/slides/slide1.xml".into(), slide.into_bytes()),
        ("ppt/slides/_rels/slide1.xml.rels".into(), slide_links.to_vec()),
        ("ppt/media/image1.png".into(), png.clone()),
    ]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(15), current: &|| true };
    let mut draft = pptx::parse(&parts, &budget).unwrap();
    let nodes = draft.data["slides"][0]["nodes"].as_array_mut().unwrap();
    assert_eq!(nodes.len(), 4);
    assert_eq!(nodes[0]["image"]["mask"], "ellipse");
    assert_eq!(nodes[1]["image"]["mask"], "rounded");
    assert!(nodes[2]["image"]["mask"].is_null() || nodes[2]["image"]["mask"] == "none");
    nodes[0]["x"] = json!(42.);
    let warnings = &draft.slide_warnings[&1];
    assert!(warnings.iter().any(|w| w.contains("Unsupported picture masks omitted")));
    assert!(warnings.iter().any(|w| w.contains("Rounded picture corners")));
    let mut assets = BTreeMap::new();
    let mut metadata = Vec::new();
    for (i, (ext, bytes)) in draft.images.into_iter().enumerate() {
        let id = format!("office-image-{i}");
        let media_type = if ext == "png" { "image/png" } else { "image/jpeg" };
        metadata.push(json!({"id":id,"name":format!("image.{ext}"),"hash":format!("{:x}", Sha256::digest(&bytes)),"bytes":bytes.len(),"mediaType":media_type,"origin":"import"}));
        assets.insert(id, Media { name:format!("image.{ext}"), media_type:media_type.into(), bytes });
    }
    let saved = Saved { document:json!({"id":"fixture","title":"Picture fixture","data":draft.data,"assets":metadata}), assets };
    let output = crate::work_pptx::render(&saved, "").unwrap();
    let exported = archive::collect(&output, true, &budget, true).unwrap();
    let xml = std::str::from_utf8(&exported["ppt/slides/slide1.xml"]).unwrap();
    let doc = roxmltree::Document::parse(xml).unwrap();
    let presets: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("prstGeom"))
        .filter_map(|n| n.attribute("prst")).collect();
    assert_eq!(presets, ["ellipse", "roundRect", "rect", "roundRect"]);
    let reopened = pptx::parse(&exported, &budget).unwrap();
    let nodes = reopened.data["slides"][0]["nodes"].as_array().unwrap();
    assert_eq!(nodes[0]["image"]["mask"], "ellipse");
    assert_eq!(nodes[1]["image"]["mask"], "rounded");
    assert_eq!(nodes[3]["image"]["mask"], "rounded");
    assert!((nodes[0]["x"].as_f64().unwrap() - 42.).abs() < 0.01);
    assert_eq!(reopened.images[0].1, png);
}
