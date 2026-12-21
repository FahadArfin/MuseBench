use super::*;
use musebench_core::work::{
    artboard_settings::Options,
    document_print::source::{Format, Saved},
    slide_presenter::{Deck, Slide, Viewport},
};

/// The only payload intended for an audience window. Notes are not part of this type.
pub struct PresenterAudienceFrame {
    pub slide: Slide,
    pub width: f64,
    pub height: f64,
    pub png: Vec<u8>,
}
/// Private controller result. Do not forward this envelope to an audience window.
pub struct PresenterSlidePage {
    pub audience: PresenterAudienceFrame,
    pub private_notes: String,
}
impl OrdinaryWorkLibrary {
    pub fn presenter_deck(
        &self,
        id: &str,
        revision: u64,
        start_source_index: usize,
        current: impl Fn() -> bool,
    ) -> Result<Deck, WorkSaveError> {
        self.with_saved_content(
            id,
            revision,
            Format::Pptx,
            &Options::default(),
            "presenter",
            true,
            &current,
            |saved| {
                let deck = Deck::from_saved(&saved.document, start_source_index)
                    .map_err(|_| WorkSaveError::Compatibility)?;
                if !current() {
                    return Err(WorkSaveError::Rejected);
                }
                self.roots.revalidate()?;
                Ok(deck)
            },
        )
    }
    pub fn presenter_slide(
        &self,
        deck: &Deck,
        source_index: usize,
        current: impl Fn() -> bool,
        paint: impl FnOnce(&Saved, &str) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<PresenterSlidePage, WorkSaveError> {
        self.with_presenter_source(
            deck,
            source_index,
            &current,
            |saved, selected, private_notes| {
                let png = self.checked_preview(paint(saved, &selected.id)?, &current)?;
                Ok(PresenterSlidePage {
                    audience: PresenterAudienceFrame {
                        slide: selected,
                        width: deck.width(),
                        height: deck.height(),
                        png,
                    },
                    private_notes,
                })
            },
        )
    }
    pub fn presenter_audience_frame(
        &self,
        deck: &Deck,
        source_index: usize,
        viewport: Viewport,
        current: impl Fn() -> bool,
        paint: impl FnOnce(&Saved, &str, Viewport) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<PresenterAudienceFrame, WorkSaveError> {
        let expected = viewport
            .fit(deck.width(), deck.height())
            .map_err(|_| WorkSaveError::Rejected)?;
        self.with_presenter_source(
            deck,
            source_index,
            &current,
            |saved, selected, _private_notes| {
                viewport
                    .board(&saved.document, &selected.id)
                    .map_err(|_| WorkSaveError::Rejected)?;
                let png = paint(saved, &selected.id, viewport)?;
                if !current()
                    || png.len() > Viewport::PNG_LIMIT
                    || !Format::ArtboardPng.accepts(&png)
                {
                    return Err(WorkSaveError::Rejected);
                }
                let dimensions = image::ImageReader::with_format(
                    std::io::Cursor::new(&png),
                    image::ImageFormat::Png,
                )
                .into_dimensions()
                .map_err(|_| WorkSaveError::Rejected)?;
                if dimensions != expected {
                    return Err(WorkSaveError::Rejected);
                }
                self.roots.revalidate()?;
                Ok(PresenterAudienceFrame {
                    slide: selected,
                    width: deck.width(),
                    height: deck.height(),
                    png,
                })
            },
        )
    }
    fn with_presenter_source<T>(
        &self,
        deck: &Deck,
        source_index: usize,
        current: &impl Fn() -> bool,
        consume: impl FnOnce(&Saved, Slide, String) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        let selected = deck
            .slide(source_index)
            .ok_or(WorkSaveError::Rejected)?
            .clone();
        self.with_saved_content(
            deck.item(),
            deck.revision(),
            Format::Pptx,
            &Options::default(),
            &format!("presenter:{source_index}"),
            true,
            &current,
            |saved| {
                if !deck.matches_saved(&saved.document) {
                    return Err(WorkSaveError::Rejected);
                }
                let slide = saved.document["data"]["slides"]
                    .get(source_index)
                    .filter(|s| s["id"] == selected.id && s["hidden"] != true)
                    .ok_or(WorkSaveError::Rejected)?;
                let private_notes = slide["notes"]
                    .as_str()
                    .ok_or(WorkSaveError::Rejected)?
                    .to_owned();
                // Supply the existing renderer one visible surface and its exact managed bytes only.
                // Neither speaker notes nor hidden-node data enters the audience render callback.
                let mut visible = slide.clone();
                visible["notes"] = "".into();
                visible["nodes"] = serde_json::Value::Array(
                    slide["nodes"]
                        .as_array()
                        .ok_or(WorkSaveError::Rejected)?
                        .iter()
                        .filter(|n| n["hidden"] != true)
                        .cloned()
                        .collect(),
                );
                let mut document = saved.document.clone();
                document["data"]["slides"] = serde_json::Value::Array(vec![visible]);
                document["assets"] = serde_json::Value::Array(
                    document["assets"]
                        .as_array()
                        .ok_or(WorkSaveError::Rejected)?
                        .iter()
                        .filter(|a| {
                            a["id"]
                                .as_str()
                                .is_some_and(|id| saved.assets.contains_key(id))
                        })
                        .cloned()
                        .collect(),
                );
                let assets = saved
                    .assets
                    .iter()
                    .map(|(id, a)| {
                        (
                            id.clone(),
                            musebench_core::work::document_print::source::Media {
                                name: a.name.clone(),
                                media_type: a.media_type.clone(),
                                bytes: a.bytes.clone(),
                            },
                        )
                    })
                    .collect();
                consume(&Saved { document, assets }, selected, private_notes)
            },
        )
    }
}
