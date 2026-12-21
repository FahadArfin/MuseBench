// Master and slide-layout definitions emitted by the original Work PPTX exporter.
pub(super) const FIXED: &[(&str,&str)]=&[
    ("_rels/.rels",include_str!("work_pptx_parts/root.rels")),
    ("ppt/presProps.xml",include_str!("work_pptx_parts/presProps.xml")),
    ("ppt/viewProps.xml",include_str!("work_pptx_parts/viewProps.xml")),
    ("ppt/tableStyles.xml",include_str!("work_pptx_parts/tableStyles.xml")),
    ("ppt/slideLayouts/slideLayout1.xml",include_str!("work_pptx_parts/slideLayout1.xml")),
    ("ppt/slideLayouts/_rels/slideLayout1.xml.rels",include_str!("work_pptx_parts/slideLayout1.xml.rels")),
    ("ppt/slideMasters/slideMaster1.xml",include_str!("work_pptx_parts/slideMaster1.xml")),
    ("ppt/slideMasters/_rels/slideMaster1.xml.rels",include_str!("work_pptx_parts/slideMaster1.xml.rels")),
    ("ppt/notesMasters/notesMaster1.xml",include_str!("work_pptx_parts/notesMaster1.xml")),
    ("ppt/notesMasters/_rels/notesMaster1.xml.rels",include_str!("work_pptx_parts/notesMaster1.xml.rels")),
];

/// Work applies theme changes to existing nodes. Also carry the scheme into
/// PowerPoint so newly inserted content uses the saved colors and typeface.
pub(super) fn theme(value: &serde_json::Value) -> Result<String, &'static str> {
    let name = super::xml(value["name"].as_str().unwrap_or("Office"))?;
    let family = super::font(&value["fontFamily"])?;
    let (major, minor) = if value["fontFamily"].is_string() {
        (family.as_str(), family.as_str())
    } else {
        ("Calibri Light", "Calibri")
    };
    Ok(super::template(
        include_str!("work_pptx_parts/theme1.xml"),
        &[
            ("NAME", &name),
            ("MAJOR", major),
            ("MINOR", minor),
            ("ACCENT", super::color(&value["accent"], "4472C4")),
            ("TEXT", super::color(&value["color"], "000000")),
            ("BACKGROUND", super::color(&value["background"], "FFFFFF")),
        ],
    ))
}
