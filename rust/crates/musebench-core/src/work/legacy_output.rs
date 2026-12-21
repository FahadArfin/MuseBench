//! Render the original v1 artifact and reproduce its native export timeline.
use super::{legacy_artifact::Artifact, legacy_artifact_site::render_template};
use regex::Regex;
use std::sync::LazyLock;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Html,
    Pdf,
    Mp4,
}
impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Pdf => "pdf",
            Self::Mp4 => "mp4",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Html => "Interactive HTML",
            Self::Pdf => "PDF",
            Self::Mp4 => "Motion MP4",
        }
    }
    pub fn accepts(self, b: &[u8]) -> bool {
        match self {
            Self::Html => b.starts_with(b"<!doctype html>") && b.ends_with(b"</html>"),
            Self::Pdf => b.starts_with(b"%PDF-") && b.trim_ascii_end().ends_with(b"%%EOF"),
            Self::Mp4 => b.len() >= 32 && &b[4..8] == b"ftyp",
        }
    }
}
pub struct Render {
    pub html: String,
    pub landscape: bool,
    durations: Vec<f64>,
    pub format: Format,
}
const FRAME_CSS: &str = r#"
[data-motion-copy]{opacity:var(--reveal);transform:translateY(var(--offset))}
[data-motion-orbit]{transform-box:view-box;transform-origin:620px 170px;transform:rotate(var(--orbit))}
[data-motion-line]{stroke-dasharray:1;stroke-dashoffset:var(--dash)}
[data-motion-point]{opacity:var(--reveal)}
.motion-decoration span:nth-child(1){transform:scaleY(var(--shape)) translateY(var(--dy0))}
.motion-decoration span:nth-child(2){transform:scaleY(var(--shape)) translateY(var(--dy1))}
.motion-decoration span:nth-child(3){transform:scaleY(var(--shape)) translateY(var(--dy2))}
@media(prefers-reduced-motion: reduce){body{--reveal:1!important;--offset:0px!important;--orbit:0deg!important;--dash:0!important;--shape:1!important;--dy0:0px!important;--dy1:0px!important;--dy2:0px!important}}
"#;
impl Render {
    pub fn prepare(
        a: &Artifact,
        format: Format,
        dark: bool,
        updated: Option<String>,
        nonce: &str,
    ) -> Option<Self> {
        if nonce.len() != 32
            || !nonce.bytes().all(|b| b.is_ascii_hexdigit())
            || format == Format::Mp4 && a.kind() != "motion"
        {
            return None;
        }
        let mut html = render_template(
            a,
            (format == Format::Html).then_some(nonce),
            if dark { "dark" } else { "light" },
            updated,
            (format == Format::Mp4).then_some((1280, 720)),
        );
        let durations = a.value()["scenes"]
            .as_array()?
            .iter()
            .map(|v| v["duration"].as_f64())
            .collect::<Option<Vec<_>>>()?;
        let landscape = matches!(a.kind(), "slides" | "motion");
        if format != Format::Html {
            if format == Format::Pdf {
                html = html
                    .replace("<details ", "<details open ")
                    .replace(" open open ", " open ");
            }
            if !durations.is_empty() && a.kind() == "motion" {
                static BARS: LazyLock<Regex> = LazyLock::new(|| {
                    Regex::new("data-motion-bar data-top=\"[^\"]+\" data-height=\"([^\"]+)\" data-base=\"([^\"]+)\" data-negative=\"(true|false)\"").expect("bar geometry")
                });
                html = BARS
                    .replace_all(&html, |c: &regex::Captures<'_>| {
                        let top = if &c[3] == "true" {
                            format!("{}px", &c[2])
                        } else {
                            format!("calc({}px - {}px * var(--reveal))", &c[2], &c[1])
                        };
                        format!(
                            r#"{} style="height:calc({}px * var(--reveal));y:{top}""#,
                            &c[0], &c[1]
                        )
                    })
                    .into_owned();
                let mut css = FRAME_CSS.to_owned();
                for i in 0..durations.len() {
                    css.push_str(&format!(
                        ".motion-scene:nth-child({}){{display:var(--scene{i},none)!important}}",
                        i + 1
                    ));
                }
                html = html.replacen("</style>", &format!("{css}</style>"), 1);
                let first = frame_style(&durations, 0)?;
                html = html.replacen("<body>", &format!(r#"<body style="{first}">"#), 1);
            }
        }
        if html.len() > 2 * 1024 * 1024 {
            return None;
        }
        Some(Self {
            html,
            landscape,
            durations,
            format,
        })
    }
    pub fn frames(&self) -> usize {
        (self.durations.iter().sum::<f64>() * 12.).ceil() as usize
    }
    pub fn frame(&self, n: usize) -> Option<String> {
        (self.format == Format::Mp4 && n < self.frames())
            .then(|| frame_style(&self.durations, n))
            .flatten()
    }
}
fn frame_style(durations: &[f64], n: usize) -> Option<String> {
    let seconds = n as f64 / 12.;
    let mut start = 0.;
    for (i, &duration) in durations.iter().enumerate() {
        if seconds < start + duration || i + 1 == durations.len() {
            let local = (seconds - start).max(0.);
            let progress = local / duration;
            let reveal = (0.14 + local * 1.7).min(1.);
            let mut style=format!("--scene{i}:block;--reveal:{reveal};--offset:{}px;--orbit:{}deg;--dash:{};--shape:{}",(1.-reveal)*18.,progress*120.,1.-reveal,0.3+reveal*0.7);
            for j in 0..3 {
                style.push_str(&format!(
                    ";--dy{j}:{}px",
                    (progress * std::f64::consts::TAU + j as f64).sin() * 8.
                ));
            }
            return Some(style);
        }
        start += duration;
    }
    None
}
