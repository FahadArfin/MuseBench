use super::{PrintHtml, WorkError};
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Pdf,
    Docx,
    Xlsx,
    XlsxFormulas,
    XlsxEditedFormulas,
    Pptx,
    ArtboardPdf,
    SlidePdf,
    MotionGif,
    MotionMp4,
    VideoMp4,
    ArtboardPng,
    ArtboardJpeg,
    ArtboardWebp,
}
impl Format {
    pub fn artboard(self) -> bool {
        matches!(
            self,
            Self::ArtboardPdf | Self::ArtboardPng | Self::ArtboardJpeg | Self::ArtboardWebp
        )
    }
    pub fn supports(self, kind: &str) -> bool {
        match self {
            Self::Pdf | Self::Docx | Self::Xlsx | Self::XlsxFormulas | Self::XlsxEditedFormulas => {
                kind == "document"
            }
            Self::Pptx | Self::SlidePdf => kind == "slides",
            Self::MotionGif | Self::MotionMp4 => kind == "motion",
            Self::VideoMp4 => kind == "video",
            _ => matches!(kind, "design" | "image"),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Docx => "Word document",
            Self::Xlsx => "Excel tables",
            Self::XlsxFormulas => "Excel with local formulas",
            Self::XlsxEditedFormulas => "Excel with edited same-sheet formulas",
            Self::Pptx => "PowerPoint presentation",
            Self::ArtboardPng => "PNG image",
            Self::ArtboardPdf => "artboard PDF",
            Self::SlidePdf => "slide PDF",
            Self::MotionGif => "animated GIF",
            Self::MotionMp4 | Self::VideoMp4 => "MP4 video",
            Self::ArtboardJpeg => "JPEG image",
            Self::ArtboardWebp => "WebP image",
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Pdf | Self::ArtboardPdf | Self::SlidePdf => "pdf",
            Self::Docx => "docx",
            Self::Xlsx | Self::XlsxFormulas | Self::XlsxEditedFormulas => "xlsx",
            Self::Pptx => "pptx",
            Self::MotionGif => "gif",
            Self::MotionMp4 | Self::VideoMp4 => "mp4",
            Self::ArtboardPng => "png",
            Self::ArtboardJpeg => "jpeg",
            Self::ArtboardWebp => "webp",
        }
    }
    pub fn accepts(self, bytes: &[u8]) -> bool {
        (32..=128 * 1024 * 1024).contains(&bytes.len())
            && match self {
                Self::Pdf | Self::ArtboardPdf | Self::SlidePdf => bytes.starts_with(b"%PDF-"),
                Self::MotionMp4 | Self::VideoMp4 => bytes.get(4..8) == Some(b"ftyp"),
                Self::MotionGif => {
                    (bytes.starts_with(b"GIF89a") || bytes.starts_with(b"GIF87a"))
                        && bytes.last() == Some(&0x3b)
                }
                Self::ArtboardPng => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                Self::ArtboardJpeg => {
                    bytes.starts_with(&[255, 216]) && bytes.ends_with(&[255, 217])
                }
                Self::ArtboardWebp => bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP",
                Self::Docx | Self::Pptx => bytes.starts_with(b"PK\x03\x04"),
                Self::Xlsx | Self::XlsxFormulas | Self::XlsxEditedFormulas => {
                    bytes.len() <= 32 * 1024 * 1024 && bytes.starts_with(b"PK\x03\x04")
                }
            }
    }
}
pub struct Media {
    pub name: String,
    pub media_type: String,
    pub bytes: Vec<u8>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParagraphAlignment {
    Left,
    Center,
    Right,
    Justify,
}

/// Retained source values only. Absolute distances are twentieths of a
/// point. Word automatic line spacing uses 240 units per natural line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineSpacing {
    Auto(u32),
    Exact(u32),
    AtLeast(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParagraphLayout {
    pub alignment: Option<ParagraphAlignment>,
    pub before: Option<u32>,
    pub after: Option<u32>,
    pub line: Option<LineSpacing>,
}

pub struct Saved {
    pub document: Value,
    pub assets: BTreeMap<String, Media>,
}
impl Saved {
    pub fn html(&self, encode: impl Fn(&[u8]) -> String) -> Result<PrintHtml, WorkError> {
        self.html_with_layout(encode, None)
    }
    pub fn html_with_alignment(
        &self,
        encode: impl Fn(&[u8]) -> String,
        alignment: Option<&BTreeMap<String, ParagraphAlignment>>,
    ) -> Result<PrintHtml, WorkError> {
        let layouts = alignment.map(|rows| {
            rows.iter()
                .map(|(id, &alignment)| {
                    (
                        id.clone(),
                        ParagraphLayout {
                            alignment: Some(alignment),
                            ..Default::default()
                        },
                    )
                })
                .collect()
        });
        self.html_with_layout(encode, layouts.as_ref())
    }

    pub fn html_with_layout(
        &self,
        encode: impl Fn(&[u8]) -> String,
        layouts: Option<&BTreeMap<String, ParagraphLayout>>,
    ) -> Result<PrintHtml, WorkError> {
        super::render_for(
            &self.document["data"],
            self.document["title"]
                .as_str()
                .ok_or_else(|| super::invalid("Missing document title"))?,
            |id| {
                let a = self
                    .assets
                    .get(id)
                    .ok_or_else(|| super::invalid("Missing managed document image"))?;
                Ok(Some(format!(
                    "data:{};base64,{}",
                    a.media_type,
                    encode(&a.bytes)
                )))
            },
            super::Presentation::Native,
            layouts,
        )
    }
}
