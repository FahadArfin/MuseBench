//! Translate a frozen local export into a proposal for a fresh save dialog.
//! The platform binds this proposal to the verified revision and job catalog.
use super::{revision, SavedJob};
use crate::work::{
    artboard_pdf,
    artboard_settings::{Boards, Options, Target},
    blocks,
    document_print::source::Format,
    slide_export, validate_work_document,
    video_export::{Plan, Quality},
};
use serde_json::Value;

#[derive(Clone, PartialEq, Eq)]
pub struct HistoricalExport {
    pub id: String,
    pub catalog: [u8; 32],
    pub history_sha: [u8; 32],
    pub item: String,
    pub revision: u64,
    pub head: u64,
    pub title: String,
    pub format: Format,
    pub options: Options,
    pub range: String,
    pub summary: String,
}

impl SavedJob {
    pub fn historical_export(&self, record: &Value, head: u64) -> Option<HistoricalExport> {
        if self.revision? >= head { return None; }
        self.review_export_copy(record, head)
    }
    pub fn review_export_copy(&self, record: &Value, head: u64) -> Option<HistoricalExport> {
        let rev = self.revision?;
        if !self.can_prepare_export() || rev > head || head > 9_007_199_254_740_991 {
            return None;
        }
        // Recheck the selected record as well as the bounded list projection.
        let selected = Self::from_record(&format!("{}.json", self.id), record)?;
        if !selected.can_prepare_export()
            || selected.state != self.state
            || selected.item != self.item
            || selected.source_kind != self.source_kind
            || selected.revision != self.revision
            || selected.title != self.title
            || selected.format != self.format
        {
            return None;
        }
        let doc = validate_work_document(&record["document"]).ok()?;
        let format = match (doc["kind"].as_str()?, record["format"].as_str()?) {
            ("document", "docx") => Format::Docx,
            ("document", "pdf") => Format::Pdf,
            ("slides", "pptx") => Format::Pptx,
            ("slides", "pdf") => Format::SlidePdf,
            ("image" | "design", "pdf") => Format::ArtboardPdf,
            ("image" | "design", "png") => Format::ArtboardPng,
            ("image" | "design", "jpg" | "jpeg") => Format::ArtboardJpeg,
            ("image" | "design", "webp") => Format::ArtboardWebp,
            ("motion", "gif") => Format::MotionGif,
            ("motion", "mp4") => Format::MotionMp4,
            ("video", "mp4") => Format::VideoMp4,
            _ => return None,
        };
        let settings = &record["settings"];
        if !settings.is_null() && !settings.is_object() {
            return None;
        }
        let mut options = Options::default();
        let mut range = String::new();
        let data = &doc["data"];
        let details = match format {
            Format::Docx => {
                if settings.get("range").is_some() {
                    return None;
                }
                "Full document".to_owned()
            }
            Format::Pdf | Format::SlidePdf | Format::Pptx => {
                let count = if format == Format::Pdf {
                    blocks::pagination::paginate(data).ok()?.as_array()?.len()
                } else {
                    data["slides"].as_array()?.len()
                };
                range = page_range(settings, count)?;
                let label = if format == Format::Pdf {
                    "pages"
                } else {
                    "slides"
                };
                let mut message = selection_label(label, &range, count);
                if format != Format::Pdf {
                    let slides =
                        slide_export::selected(data, &range, format == Format::SlidePdf).ok()?;
                    if format == Format::SlidePdf {
                        if slides.len() > 100 {
                            return None;
                        }
                        let (w, h) = dimensions(
                            settings,
                            data["width"].as_u64()?.try_into().ok()?,
                            data["height"].as_u64()?.try_into().ok()?,
                        )?;
                        if w > 12000 || h > 12000 || u64::from(w) * u64::from(h) > 24_000_000 {
                            return None;
                        }
                        options.width = Some(w);
                        options.height = Some(h);
                        message.push_str(&format!(", {} visible, {w} × {h} px", slides.len()));
                    }
                }
                message
            }
            Format::VideoMp4 => video(&doc, settings, &mut options)?,
            Format::MotionGif | Format::MotionMp4 => motion(format, settings, &mut options)?,
            _ if format.artboard() => artboard(format, data, settings, &mut options, &mut range)?,
            _ => return None,
        };
        Some(HistoricalExport {
            id: self.id.clone(),
            catalog: self.catalog,
            history_sha: [0; 32],
            item: self.item.clone(),
            revision: rev,
            head,
            title: selected.title,
            format,
            options,
            range,
            summary: format!("{details}. Other settings use native defaults."),
        })
    }
}

fn number(settings: &Value, name: &str, default: u32) -> Option<u32> {
    match settings.get(name) {
        None => Some(default),
        Some(value) => value.as_u64()?.try_into().ok(),
    }
}

fn dimensions(settings: &Value, w: u32, h: u32) -> Option<(u32, u32)> {
    let width = number(settings, "width", w)?;
    let height = number(settings, "height", h)?;
    (width > 0 && height > 0).then_some((width, height))
}

// Never fall back from an invalid subset to exporting the whole source.
fn page_range(settings: &Value, count: usize) -> Option<String> {
    let raw = settings.get("range").map_or(Some(""), Value::as_str)?;
    let indexes = artboard_pdf::indexes(raw, count, true).ok()?;
    if raw.is_empty() {
        return Some(String::new());
    }
    let mut parts = Vec::new();
    let mut pages = indexes.into_iter().map(|index| index + 1).peekable();
    while let Some(first) = pages.next() {
        let mut last = first;
        while pages.next_if_eq(&(last + 1)).is_some() {
            last += 1;
        }
        parts.push(if first == last {
            first.to_string()
        } else {
            format!("{first}-{last}")
        });
    }
    Some(parts.join(","))
}

fn selection_label(kind: &str, range: &str, count: usize) -> String {
    if range.is_empty() {
        format!("All {kind} ({count})")
    } else if range.len() <= 60 {
        format!("Selected {kind} {range}")
    } else {
        let selected = artboard_pdf::indexes(range, count, true).map_or(0, |v| v.len());
        format!("{selected} of {count} {kind}")
    }
}

fn artboard(
    format: Format,
    data: &Value,
    s: &Value,
    options: &mut Options,
    range: &mut String,
) -> Option<String> {
    let boards = data["artboards"].as_array()?;
    let pdf = format == Format::ArtboardPdf;
    if pdf {
        *range = page_range(s, boards.len())?;
    } else if s.get("range").is_some() {
        return None;
    }
    let mut description = if let Some(value) = s.get("artboardId") {
        let id = value.as_str()?;
        if !range.is_empty()
            || id.is_empty()
            || id.len() > 200
            || matches!(id, "." | "..")
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return None;
        }
        let index = boards.iter().position(|b| b["id"] == id)?;
        options.boards = Boards::One(id.to_owned());
        format!("Artboard {}", index + 1)
    } else if pdf {
        options.boards = Boards::All;
        selection_label("artboards", range, boards.len())
    } else {
        "Active artboard".to_owned()
    };
    if options.boards != Boards::All {
        if s.get("width").is_some() {
            options.width = Some(number(s, "width", 0)?);
        }
        if s.get("height").is_some() {
            options.height = Some(number(s, "height", 0)?);
        }
    }
    let target = if pdf {
        options.dpi = number(s, "dpi", options.dpi)?;
        options.margin = number(s, "margin", 0)?;
        options.bleed = number(s, "bleed", 0)?;
        options.crop_marks = s.get("cropMarks").map_or(Some(false), Value::as_bool)?;
        Target::Pdf
    } else if format == Format::ArtboardJpeg {
        if let Some(color) = s.get("background") {
            let hex = color.as_str()?.strip_prefix('#')?;
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            options.background = format!("#{}", hex.to_ascii_lowercase());
        }
        Target::OpaqueRaster
    } else {
        options.transparent = s.get("transparent").map_or(Some(false), Value::as_bool)?;
        Target::AlphaRaster
    };
    if matches!(format, Format::ArtboardJpeg | Format::ArtboardWebp) {
        if let Some(quality) = s["quality"].as_f64().filter(|v| (0.1..=1.).contains(v)) {
            options.quality = (100. * quality).round() as u8;
        }
        description.push_str(&format!(", {}% quality", options.quality));
    }
    let selection = if range.is_empty() {
        options.selection(data, pdf).ok()?
    } else {
        artboard_pdf::selection(data, range).ok()?
    };
    for board in &selection {
        let sheet = options.sheet(board, target).ok()?;
        if selection.len() == 1 {
            description.push_str(&format!(", {} × {} px", sheet.width, sheet.height));
        }
    }
    if pdf {
        description.push_str(&format!(
            ", {} DPI, {} px margin, {} px bleed, crop marks {}",
            options.dpi,
            options.margin,
            options.bleed,
            if options.crop_marks { "on" } else { "off" }
        ));
    } else if target == Target::OpaqueRaster {
        description.push_str(&format!(", {} background", options.background));
    } else {
        description.push_str(if options.transparent {
            ", transparent background"
        } else {
            ", saved background"
        });
    }
    Some(description)
}

fn motion(format: Format, s: &Value, options: &mut Options) -> Option<String> {
    if s.get("range").is_some() {
        return None;
    }
    let gif = format == Format::MotionGif;
    let (w, h, fps, max) = if gif {
        (720, 404, 15, 720)
    } else {
        (1280, 720, 30, 1920)
    };
    let (width, height) = dimensions(s, w, h)?;
    let rate = number(s, "fps", fps)?;
    if ![width, height]
        .iter()
        .all(|v| (16..=max).contains(v) && v % 2 == 0)
        || !matches!(rate, 12 | 15 | 24 | 30)
        || gif && rate == 30
    {
        return None;
    }
    options.width = Some(width);
    options.height = Some(height);
    options.motion_fps = Some(rate);
    Some(format!(
        "Full animation, {width} × {height} px at {rate} fps"
    ))
}

fn video(doc: &Value, s: &Value, options: &mut Options) -> Option<String> {
    let data = &doc["data"];
    let (width, height) = if s.get("width").is_some() || s.get("height").is_some() {
        if s.get("resolution").is_some() || s.get("aspectRatio").is_some() {
            return None;
        }
        dimensions(s, 0, 0)?
    } else {
        let size = number(s, "resolution", 720)?;
        let long = match size {
            720 => 1280,
            1080 => 1920,
            _ => return None,
        };
        let aspect = match data["width"]
            .as_f64()?
            .partial_cmp(&data["height"].as_f64()?)?
        {
            std::cmp::Ordering::Equal => "1:1",
            std::cmp::Ordering::Less => "9:16",
            std::cmp::Ordering::Greater => "16:9",
        };
        match s.get("aspectRatio").map_or(Some(aspect), Value::as_str)? {
            "16:9" => (long, size),
            "9:16" => (size, long),
            "1:1" => (size, size),
            _ => return None,
        }
    };
    let rate = &data["frameRate"];
    let fps = number(
        s,
        "fps",
        if rate["numerator"].as_f64()? / rate["denominator"].as_f64()? == 24. {
            24
        } else {
            30
        },
    )?;
    options.width = Some(width);
    options.height = Some(height);
    options.motion_fps = Some(fps);
    let (quality, label) = match s["quality"].as_str() {
        Some("draft") => (Quality::Draft, "draft"),
        Some("high") => (Quality::High, "high"),
        _ => (Quality::Balanced, "balanced"),
    };
    options.video.quality = quality;
    options.video.omit_captions = !s.get("burnCaptions").map_or(Some(true), Value::as_bool)?;
    if let Some(ticks) = s.get("range") {
        options.video.start_tick = Some(revision(&ticks["start"])?);
        options.video.end_tick = Some(revision(&ticks["end"])?);
    }
    let plan = Plan::from_saved(doc, &options.video, width, height, fps).ok()?;
    let captions = if options.video.omit_captions {
        "off"
    } else {
        "on"
    };
    let seconds = |tick: u64| tick as f64 / plan.timebase as f64;
    Some(format!(
        "{width} × {height} px at {fps} fps, {label} quality, captions {captions}, {:.3}–{:.3} s",
        seconds(plan.start),
        seconds(plan.end)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::{create_work_document, WorkContext};
    use serde_json::json;

    const JOB: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";

    fn record(kind: &str, format: &str, settings: Value) -> Value {
        let mut context = WorkContext {
            now: "2026-01-01T00:00:00Z".into(),
            ids: (0..16).map(|i| format!("part-{i}")).collect(),
            next_id: 0,
        };
        let item = "11111111-1111-1111-1111-111111111111";
        let doc = create_work_document(kind, Some(&json!({"id":item})), &mut context).unwrap();
        json!({"id":JOB, "itemId":item, "document":doc, "revision":0, "kind":"export",
            "state":"failed", "format":format, "settings":settings, "remote":false,
            "destinationPath":"C:/private/result", "error":"private failure"})
    }

    fn project(row: &Value) -> SavedJob {
        SavedJob::project(&format!("{JOB}.json"), &serde_json::to_vec(row).unwrap()).unwrap()
    }

    #[test]
    fn historical_requires_the_same_failed_local_export_and_a_later_head() {
        let row = record("document", "pdf", json!({"range":"1, 1"}));
        let mut job = project(&row);
        job.catalog = [4; 32];
        let export = job.historical_export(&row, 1).unwrap();
        assert_eq!(export.catalog, [4; 32]);
        assert_eq!(export.history_sha, [0; 32]);
        assert_eq!(export.range, "1");
        assert!(!export.summary.contains("private"));
        assert!(job.historical_export(&row, 0).is_none());
        let current=job.review_export_copy(&row,0).unwrap();
        assert_eq!(current.options, export.options);
        assert_eq!(current.range, export.range);
        assert_eq!(current.head,current.revision);
        for (key, value) in [
            ("id", json!("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb")),
            ("itemId", json!("other")),
            ("remote", json!(true)),
            ("uncertainOutcome", json!(true)),
            ("persistenceError", json!(true)),
            ("privateStage", json!({})),
            ("kind", json!("mediaDerivative")),
            ("format", json!("docx")),
            ("receipt", json!({})),
            ("state", json!("completed")),
            ("revision", json!(1)),
            ("settings", json!({"range":"C:/private"})),
            (
                "error",
                json!("Retained render outcome unknown; private output requires recovery."),
            ),
        ] {
            let mut changed = row.clone();
            changed[key] = value;
            assert!(job.historical_export(&changed, 1).is_none(), "{key}");
        }
        job.render_session = true;
        assert!(job.historical_export(&row, 1).is_none());
    }

    #[test]
    fn historical_settings_use_only_native_values() {
        let row = record(
            "design",
            "jpg",
            json!({"width":600, "height":400, "quality":0.84,
            "background":"#AAFF11", "artboardId":"part-0", "path":"private"}),
        );
        let review = project(&row).historical_export(&row, 2).unwrap();
        assert_eq!(review.format, Format::ArtboardJpeg);
        assert_eq!(review.options.quality, 84);
        assert_eq!(review.options.background, "#aaff11");
        assert_eq!(review.options.boards, Boards::One("part-0".into()));
        assert!(!review.summary.contains("private"));
        let row = record(
            "image",
            "pdf",
            json!({"margin":8,"cropMarks":true,"dpi":300}),
        );
        let review = project(&row).historical_export(&row, 2).unwrap();
        assert_eq!(review.options.boards, Boards::All);
        assert!(review.options.crop_marks);
        assert_eq!(review.options.dpi, 300);
        let row = record("motion", "gif", json!({"width":404,"height":720,"fps":12}));
        let review = project(&row).historical_export(&row, 2).unwrap();
        assert_eq!(review.options.motion_fps, Some(12));
        let row = record("slides", "pptx", json!({"range":"1"}));
        assert_eq!(project(&row).historical_export(&row, 2).unwrap().range, "1");
    }

    #[test]
    fn historical_video_range_is_in_ticks_and_never_expands_on_error() {
        let mut row = record(
            "video",
            "mp4",
            json!({"aspectRatio":"9:16","resolution":1080,
            "fps":24,"quality":"high","burnCaptions":false,"range":{"start":500,"end":30000}}),
        );
        row["document"]["data"]["captions"] = json!([{"id":"c","start":0,"end":30000,"text":"Title",
            "style":{"fontSize":24,"color":"#ffffff","background":"#000000","position":"bottom","safeArea":0.1}}]);
        let job = project(&row);
        let review = job.historical_export(&row, 2).unwrap();
        assert_eq!(
            (review.options.width, review.options.height),
            (Some(1080), Some(1920))
        );
        assert_eq!(review.options.video.quality, Quality::High);
        assert!(review.options.video.omit_captions);
        assert_eq!(review.options.video.start_tick, Some(500));
        assert_eq!(review.options.video.end_tick, Some(30000));
        row["settings"]["range"]["end"] = json!(30001);
        assert!(job.historical_export(&row, 2).is_none());
    }
}
