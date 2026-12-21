use super::*;
use crate::work_artboard_capture::{Encoding, Job};
use musebench_core::work::{
    artboard_export,
    artboard_settings::{Options, Target},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// Build the selected saved page as the original scene graph, then fit its independent x/y
/// coordinates at one scale. The source dimensions and object geometry remain unchanged.
pub(crate) fn png(
    saved: &Saved,
    id: &str,
    original_images: bool,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Vec<u8>, String> {
    scene_with_transform(saved, id, original_images, None, current)
}

pub(crate) fn scene_with_transform(
    saved: &Saved,
    id: &str,
    original_images: bool,
    transform: Option<&musebench_core::work::creative_edit::controls::layout::TransformSelection>,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Vec<u8>, String> {
    if !current() {
        return Err("The selected project changed.".into());
    }
    let doc = &saved.document;
    let mut draft;
    let data = if let Some(change) = transform {
        draft = doc["data"].clone();
        let mut context = musebench_core::work::WorkContext { now: String::new(), ids: Vec::new(), next_id: 0 };
        change.apply(doc["kind"].as_str().unwrap_or(""), &mut draft, &mut context)
            .ok_or("The selected canvas layers changed.")?;
        &draft
    } else {
        &doc["data"]
    };
    let projected;
    let board = match doc["kind"].as_str() {
        Some("slides") => {
            let slide = data["slides"]
                .as_array()
                .and_then(|v| v.iter().find(|s| s["id"] == id))
                .ok_or("The selected slide changed.")?;
            projected = json!({"id":slide["id"],"name":slide["name"],"width":data["width"],"height":data["height"],"background":slide["background"],"nodes":slide["nodes"]});
            &projected
        }
        Some("design" | "image") => data["artboards"]
            .as_array()
            .and_then(|v| v.iter().find(|s| s["id"] == id))
            .ok_or("The selected artboard changed.")?,
        _ => return Err("This saved item has no visual surface.".into()),
    };
    if original_images && doc["kind"] != "image" {
        return Err("Original comparison needs an image project.".into());
    }
    // Reuse the same native shape renderer while idle and dragging. It
    // declines mixed scenes, which still need the asset and text layout path.
    if transform.is_some() || matches!(doc["kind"].as_str(), Some("design" | "image")) {
        if let Some(frame) = shape_frame(board, current) {
            return frame;
        }
    }
    if original_images {
        let mut original = board.clone();
        for node in original["nodes"]
            .as_array_mut()
            .ok_or("Missing image layers.")?
        {
            if node["type"] == "image" {
                node.as_object_mut()
                    .ok_or("Invalid image layer.")?
                    .remove("image");
            }
        }
        return board_png(saved, &original, current);
    }
    board_png(saved, board, current)
}
pub(crate) fn timed(
    saved: &Saved,
    tick: u64,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Vec<u8>, String> {
    match saved.document["kind"].as_str() {
        Some("motion") => {
            let board = artboard_export::motion::sampled_board(&saved.document["data"], tick)?;
            if let Some(frame) = shape_frame(&board, current) {
                return frame;
            }
            board_png(saved, &board, current)
        }
        Some("video") => super::video::preview(saved, tick, current),
        _ => Err("The selected project has no saved timeline.".into()),
    }
}
// Build a simple shape frame directly in memory. Mixed-content scenes use the
// same layout and font engine as the document export.
#[path="work_scene_shapes.rs"]
mod shapes;
fn shape_frame(board:&Value,current:&(impl Fn()->bool+Sync))->Option<Result<Vec<u8>,String>>{shapes::render(board,current,None)}
use musebench_core::work::slide_layout::Layouts;

/// Audience-only source; render at the requested physical resolution, never from a thumbnail.
pub(crate) fn presenter_audience_png(saved:&Saved,id:&str,viewport:musebench_core::work::slide_presenter::Viewport,current:&(impl Fn()->bool+Sync))->Result<Vec<u8>,String>{
    presenter_with_layouts(saved, id, viewport, &Layouts::from_saved(saved), current)
}

pub(crate) fn presenter_with_layouts(
    saved: &Saved, id: &str, viewport: musebench_core::work::slide_presenter::Viewport,
    layouts: &Layouts, current: &(impl Fn() -> bool + Sync),
) -> Result<Vec<u8>,String> {
    if !current(){return Err("The selected presentation changed.".into());}
    let board=viewport.board(&saved.document,id)?;
    let (width,height)=viewport.fit(board["width"].as_f64().ok_or("Missing slide width")?,board["height"].as_f64().ok_or("Missing slide height")?)?;
    if let Some(frame)=shapes::render(&board,current,Some(viewport)){return frame;}
    board_png_sized(saved,&board,width,height,musebench_core::work::slide_presenter::Viewport::PNG_LIMIT,layouts,current)
}
pub(crate) fn board_png(
    saved: &Saved,
    board: &Value,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Vec<u8>, String> {
    if !current() {
        return Err("The selected scene changed.".into());
    }
    let dimension = |n: &Value| {
        n.as_f64()
            .filter(|v| v.is_finite() && (1.0..=16384.).contains(v))
            .ok_or("Invalid saved dimensions.")
    };
    let (sw, sh) = (dimension(&board["width"])?, dimension(&board["height"])?);
    let scale = (960. / sw).min(640. / sh).min(1.);
    let options = Options {
        width: Some((sw * scale).round().max(1.) as u32),
        height: Some((sh * scale).round().max(1.) as u32),
        ..Default::default()
    };
    board_png_sized(saved,board,options.width.unwrap(),options.height.unwrap(),4*1024*1024,&Layouts::from_saved(saved),current)
}
fn board_png_sized(saved:&Saved,board:&Value,width:u32,height:u32,output_limit:usize,layouts:&Layouts,current:&(impl Fn()->bool+Sync))->Result<Vec<u8>,String>{
    if !current(){return Err("The selected scene changed.".into());}
    let options=Options{width:Some(width),height:Some(height),..Default::default()};
    let prepared = artboard_export::prepare_board_with_layouts(
        saved,
        board,
        &options,
        Target::AlphaRaster,
        |b| STANDARD.encode(b),
        crate::work_artboard_capture::inter_css,
        layouts,
    )?;
    let job = Job::from_prepared(saved, prepared, Encoding::Png, 90, 96)?;
    let before = Instant::now();
    let result = std::thread::Builder::new()
        .name("Work visual preview".into())
        .spawn(move || {
            let dir = PrivatePrint::create()?;
            crate::work_pdf_render::render_artboard(&dir.path, &job)
        })
        .map_err(|_| "Windows could not open the saved scene reader.")?
        .join()
        .map_err(|_| "The saved scene reader ended early.")??;
    if !current() || before.elapsed() > Duration::from_secs(50) || result.len() > output_limit {
        return Err("The preview expired or exceeded its image limit.".into());
    }
    Ok(result)
}
