//! Apply the saved slide selection before building an editable presentation or a visual PDF.
use super::{artboard_export::Prepared, artboard_settings::Options, document_print::source::Saved};
use serde_json::{Value, json};

pub fn prepare_pdf(
    saved: &Saved,
    options: &Options,
    range: &str,
    encode: impl Fn(&[u8]) -> String,
    inter_css: impl FnOnce() -> String,
) -> Result<Prepared, &'static str> {
    let data = &saved.document["data"];
    let surfaces = visual_surfaces(data, range)?;
    let mut projected: serde_json::Map<_, _> = saved
        .document
        .as_object()
        .ok_or("Invalid saved presentation")?
        .iter()
        .filter(|(k, _)| k.as_str() != "data")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    projected.insert("kind".into(), json!("design"));
    projected.insert("data".into(), json!({"artboards":surfaces}));
    let checked = super::validate_work_document(&Value::Object(projected))
        .map_err(|_| "These slides exceed the Design PDF limits")?;
    let boards = checked["data"]["artboards"]
        .as_array()
        .ok_or("Missing saved slide surfaces")?;
    let w = options
        .width
        .map(f64::from)
        .or_else(|| data["width"].as_f64())
        .ok_or("Missing slide width")?;
    let h = options
        .height
        .map(f64::from)
        .or_else(|| data["height"].as_f64())
        .ok_or("Missing slide height")?;
    if w < 1. || h < 1. || w > 12000. || h > 12000. || w * h > 24_000_000. {
        return Err("Choose slide dimensions up to 12000 pixels and 24 megapixels");
    }
    let sheet = Options {
        width: options.width,
        height: options.height,
        dpi: 96,
        ..Default::default()
    };
    let refs: Vec<_> = boards.iter().collect();
    super::artboard_pdf::prepare_pages(saved, &refs, &sheet, encode, inter_css)
}

pub fn selected<'a>(
    data: &'a Value,
    range: &str,
    visible_only: bool,
) -> Result<Vec<&'a Value>, &'static str> {
    let slides = data["slides"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= super::slides::MAX_SLIDES)
        .ok_or("Invalid saved slide count")?;
    let positions = super::artboard_pdf::indexes(range, slides.len(), true)?;
    let selected: Vec<_> = positions
        .into_iter()
        .map(|i| &slides[i])
        .filter(|s| !visible_only || s["hidden"] != true)
        .collect();
    if selected.is_empty() {
        return Err("This range has no visible slides to render");
    }
    Ok(selected)
}

pub fn visual_surfaces(data: &Value, range: &str) -> Result<Vec<Value>, &'static str> {
    let slides = selected(data, range, true)?;
    // The original visual exporter validates the selected slides as a v2 Design document.
    if slides.len() > 100 {
        return Err("Choose a range with at most 100 visible slides for PDF");
    }
    Ok(slides
        .into_iter()
        .map(|s| {
            json!({
                "id": s["id"], "name": s["name"], "width": data["width"], "height": data["height"],
                "background": s["background"], "nodes": s["nodes"],
            })
        })
        .collect())
}
