//! Fixed script-free WebView2 viewport capture for a reviewed Work artboard.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use musebench_core::work::{
    artboard_export::{self, Prepared},
    document_print::{escape, source::Saved},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    io::Cursor,
    rc::Rc,
    time::{Duration, Instant},
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2,
};
use windows::core::{HSTRING, PCWSTR, w};
#[derive(Clone, Copy)]
pub(crate) enum Encoding {
    Png,
    Jpeg,
    Webp,
    Pdf,
}
impl Encoding {
    fn format(self) -> Option<image::ImageFormat> {
        Some(match self {
            Self::Png => image::ImageFormat::Png,
            Self::Jpeg => image::ImageFormat::Jpeg,
            Self::Webp => image::ImageFormat::WebP,
            Self::Pdf => return None,
        })
    }
    fn code(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Webp => "webp",
            Self::Pdf => "pdf",
        }
    }
}
pub(crate) struct Job {
    prepared: Prepared,
    quality: u8,
    dpi: u32,
    encoding: Encoding,
    pub(crate) html: String,
    probes: Vec<String>,
    capture_limit: usize,
}
pub(crate) fn inter_css() -> String {
    [
        ("normal",include_bytes!("work_artboard_fonts/inter-latin-wght-normal.woff2").as_slice()),
        ("italic",include_bytes!("work_artboard_fonts/inter-latin-wght-italic.woff2").as_slice()),
    ].into_iter().map(|(style,font)|format!(r"@font-face{{font-family:Inter;font-style:{style};font-weight:100 900;src:url(data:font/woff2;base64,{}) format('woff2');}}",STANDARD.encode(font))).collect()
}
const CAPTURE_LIMIT: usize = 64 * 1024 * 1024;

// Largest padded base64 representation of an allowed 64 MiB payload.
fn capture_base64_length_allowed(length: usize) -> bool {
    capture_base64_within(length, CAPTURE_LIMIT)
}
fn capture_base64_within(length: usize, limit: usize) -> bool {
    length <= limit.div_ceil(3) * 4
}

fn decode(
    bytes: &[u8],
    format: image::ImageFormat,
    budget: &mut u64,
) -> Result<image::DynamicImage, String> {
    let reader = || image::ImageReader::with_format(Cursor::new(bytes), format);
    let (w, h) = reader()
        .into_dimensions()
        .map_err(|_| "Artboard raster dimensions unavailable")?;
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err("Artboard raster dimensions exceed limit".into());
    }
    *budget = budget
        .checked_sub(u64::from(w) * u64::from(h))
        .ok_or("Artboard raster pixel budget exceeded")?;
    let mut source = reader();
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    limits.max_alloc = Some(256 * 1024 * 1024);
    source.limits(limits);
    source
        .decode()
        .map_err(|_| "Artboard raster data could not be decoded".into())
}
impl Job {
    pub(crate) fn prepare(
        saved: &Saved,
        encoding: Encoding,
        options: &musebench_core::work::artboard_settings::Options,
        range: &str,
    ) -> Result<Self, String> {
        use musebench_core::work::{artboard_pdf, artboard_settings::Target};
        let slide_pdf = matches!(encoding, Encoding::Pdf) && saved.document["kind"] == "slides";
        let encode = |b: &[u8]| STANDARD.encode(b);
        let prepared = if slide_pdf {
            musebench_core::work::slide_export::prepare_pdf(
                saved, options, range, encode, inter_css,
            )?
        } else if matches!(encoding, Encoding::Pdf) {
            artboard_pdf::prepare(saved, options, range, encode, inter_css)?
        } else {
            let board = options.selection(&saved.document["data"], false)?[0];
            artboard_export::prepare_board(
                saved,
                board,
                options,
                if matches!(encoding, Encoding::Jpeg) {
                    Target::OpaqueRaster
                } else {
                    Target::AlphaRaster
                },
                encode,
                inter_css,
            )?
        };
        Self::from_prepared(saved, prepared, encoding, options.quality, if slide_pdf {96} else {options.dpi})
    }
    pub(crate) fn from_prepared(saved:&Saved,mut prepared:Prepared,encoding:Encoding,quality:u8,dpi:u32)->Result<Self,String>{
        let mut budget = 64_000_000;
        for id in &prepared.raster_assets {
            let media = saved
                .assets
                .get(id)
                .ok_or("Managed artboard image missing")?;
            let fmt = match media.media_type.as_str() {
                "image/png" => image::ImageFormat::Png,
                "image/jpeg" => image::ImageFormat::Jpeg,
                "image/webp" => image::ImageFormat::WebP,
                _ => {
                    return Err(
                        "Convert this artboard image to PNG, JPEG or WebP before exporting".into(),
                    );
                }
            };
            decode(&media.bytes, fmt, &mut budget)?;
        }
        let mut probes = Vec::new();
        let mut html = prepared
            .html
            .strip_suffix("</body></html>")
            .ok_or("Artboard document template unavailable")?
            .to_owned();
        if matches!(encoding, Encoding::Pdf) {
            html.push_str(
                "<style>@media print{[data-work-font-probe]{display:none!important}}</style>",
            );
        }
        for family in &prepared.fonts {
            let name = family
                .split(',')
                .next()
                .unwrap_or_default()
                .replace(['\'', '"'], "")
                .trim()
                .to_owned();
            if ["serif", "sans-serif", "monospace", "system-ui"].contains(&name.as_str()) {
                continue;
            }
            if probes
                .iter()
                .any(|prior: &String| prior.eq_ignore_ascii_case(&name))
            {
                continue;
            }
            if probes.len() >= 64 {
                return Err("Artboard uses more than 64 distinct font families".into());
            }
            // Offscreen, unpainted text lets Chromium identify the actual face, including its loaded bundled fonts.
            html.push_str(&format!(r#"<span data-work-font-probe="" aria-hidden="true" id="work-font-{}" style="position:absolute;left:-10000px;top:0;font-family:{};font-size:72px">Wim12345@</span>"#,probes.len(),escape(family)));
            probes.push(name);
        }
        html.push_str("</body></html>");
        if html.len() > artboard_export::HTML_LIMIT {
            return Err("Artboard exceeds viewport input limit".into());
        }
        prepared.html.clear();
        Ok(Self {
            html,
            prepared,
            quality,
            dpi,
            probes,
            encoding,
            capture_limit: CAPTURE_LIMIT,
        })
    }
    pub(crate) fn with_capture_limit(mut self, limit: usize) -> Self {
        self.capture_limit = self.capture_limit.min(limit);
        self
    }
    pub(crate) fn configure(&self, view: &ICoreWebView2, deadline: Instant) -> Result<(), String> {
        let p = &self.prepared;
        cdp(
            view,
            Operation::Viewport,
            json!({"width":p.width,"height":p.height,"deviceScaleFactor":1,"mobile":false}),
            deadline,
            8192,
        )?;
        cdp(
            view,
            Operation::Background,
            json!({"color":{"r":0,"g":0,"b":0,"a":0}}),
            deadline,
            8192,
        )?;
        Ok(())
    }
    fn check_fonts(&self, view: &ICoreWebView2, deadline: Instant) -> Result<(), String> {
        if self.probes.is_empty() {
            return Ok(());
        }
        cdp(view, Operation::Dom, json!({}), deadline, 8192)?;
        cdp(view, Operation::Css, json!({}), deadline, 8192)?;
        let tree = cdp(
            view,
            Operation::Root,
            json!({"depth":0}),
            deadline,
            64 * 1024,
        )?;
        let root = tree["root"]["nodeId"]
            .as_u64()
            .ok_or("Artboard document unavailable")?;
        for (i, name) in self.probes.iter().enumerate() {
            let q = cdp(
                view,
                Operation::FontNode,
                json!({"nodeId":root,"selector":format!("#work-font-{i}")}),
                deadline,
                8192,
            )?;
            let node = q["nodeId"]
                .as_u64()
                .filter(|&v| v != 0)
                .ok_or("Artboard font review unavailable")?;
            let until = deadline.min(Instant::now() + Duration::from_secs(2));
            loop {
                let f = cdp(
                    view,
                    Operation::FontFace,
                    json!({"nodeId":node}),
                    deadline,
                    64 * 1024,
                )?;
                let matched = f["fonts"].as_array().is_some_and(|fonts| {
                    fonts.iter().any(|face| {
                        face["glyphCount"].as_u64().unwrap_or(0) > 0
                            && (face["familyName"]
                                .as_str()
                                .is_some_and(|n| n.eq_ignore_ascii_case(name))
                                || name.eq_ignore_ascii_case("Inter")
                                    && face["isCustomFont"] == true)
                    })
                });
                if matched {
                    break;
                }
                if Instant::now() >= until {
                    return Err(format!("Required artboard font unavailable: {name}"));
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        Ok(())
    }
    pub(crate) fn capture(
        &self,
        view: &ICoreWebView2,
        deadline: Instant,
    ) -> Result<Vec<u8>, String> {
        self.check_fonts(view, deadline)?;
        let (w, h) = (self.prepared.width, self.prepared.height);
        if matches!(self.encoding, Encoding::Pdf) {
            let settings = json!({"printBackground":true,"displayHeaderFooter":false,"preferCSSPageSize":true,"paperWidth":f64::from(w)/f64::from(self.dpi),"paperHeight":f64::from(h)/f64::from(self.dpi),"scale":1,"marginTop":0,"marginLeft":0,"marginBottom":0,"marginRight":0});
            let answer = cdp(view, Operation::Print, settings, deadline, 90 * 1024 * 1024)?;
            let encoded = answer["data"].as_str().ok_or("Artboard print returned no file")?;
            if !capture_base64_length_allowed(encoded.len()) {
                return Err("Encoded artboard exceeds 64 MiB".into());
            }
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| "Artboard print returned incomplete data")?;
            if bytes.len() > 64 * 1024 * 1024
                || !bytes.starts_with(b"%PDF-")
                || !bytes.trim_ascii_end().ends_with(b"%%EOF")
            {
                return Err("Artboard print returned an invalid PDF".into());
            }
            return Ok(bytes);
        }
        let mut args = json!({"format":self.encoding.code(),"fromSurface":true,"captureBeyondViewport":true,"clip":{"x":0,"y":0,"width":w,"height":h,"scale":1}});
        if !matches!(self.encoding, Encoding::Png) {
            args["quality"] = json!(self.quality);
        }
        // Limit the protocol response before allocating the decoded payload. JSON
        // framing has a small allowance beyond the padded base64 data.
        let response_limit = self.capture_limit.div_ceil(3) * 4 + 1024;
        let result = cdp(view, Operation::Frame, args, deadline, response_limit)?;
        let encoded = result["data"].as_str().ok_or("Artboard capture unavailable")?;
        if !capture_base64_within(encoded.len(), self.capture_limit) {
            return Err("Encoded artboard exceeds the capture budget".into());
        }
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| "Artboard capture was incomplete")?;
        if bytes.len() > self.capture_limit {
            return Err("Encoded artboard exceeds the capture budget".into());
        }
        let decoded = decode(
            &bytes,
            self.encoding.format().ok_or("Unsupported raster format")?,
            &mut 64_000_000,
        )?;
        if (decoded.width(), decoded.height()) != (w, h) {
            return Err("Artboard capture returned unexpected dimensions".into());
        }
        Ok(bytes)
    }
}
#[path="work_legacy_capture.rs"]
pub(crate) mod legacy;
enum Operation {
    MotionStyle,
    Viewport,
    Background,
    Dom,
    Css,
    Root,
    FontNode,
    FontFace,
    Frame,
    Print,
}
impl Operation {
    fn method(self) -> (&'static str, PCWSTR) {
        match self {
            Self::MotionStyle=>("DOM.setAttributeValue",w!("DOM.setAttributeValue")),
            Self::Print => ("Page.printToPDF", w!("Page.printToPDF")),
            Self::Viewport => (
                "Emulation.setDeviceMetricsOverride",
                w!("Emulation.setDeviceMetricsOverride"),
            ),
            Self::Background => (
                "Emulation.setDefaultBackgroundColorOverride",
                w!("Emulation.setDefaultBackgroundColorOverride"),
            ),
            Self::Dom => ("DOM.enable", w!("DOM.enable")),
            Self::Css => ("CSS.enable", w!("CSS.enable")),
            Self::Root => ("DOM.getDocument", w!("DOM.getDocument")),
            Self::FontNode => ("DOM.querySelector", w!("DOM.querySelector")),
            Self::FontFace => (
                "CSS.getPlatformFontsForNode",
                w!("CSS.getPlatformFontsForNode"),
            ),
            Self::Frame => ("Page.captureScreenshot", w!("Page.captureScreenshot")),
        }
    }
}
fn cdp(
    view: &ICoreWebView2,
    op: Operation,
    params: Value,
    deadline: Instant,
    max: usize,
) -> Result<Value, String> {
    let (name, method) = op.method();
    let answer = Rc::new(RefCell::new(None));
    // WebView2 invokes this completion on its owning STA. The COM handler
    // owns the cloned cell and its response, so a deadline return leaves no
    // borrowed stack data for a late callback. wait_until pumps that STA.
    let done = answer.clone();
    unsafe {
        view.CallDevToolsProtocolMethod(
            method,
            &HSTRING::from(params.to_string()),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, data| {
                *done.borrow_mut() = Some(status.is_ok().then_some(data));
                Ok(())
            })),
        )
        .map_err(|_| "Artboard rendering operation unavailable")?;
    }
    let raw = crate::work_pdf_render::wait_until(deadline, || answer.borrow_mut().take())
        .map_err(|_| format!("Timed out during artboard {name}"))?
        .ok_or_else(|| format!("Artboard {name} failed"))?;
    if raw.len() > max {
        return Err("Artboard rendering response exceeds limit".into());
    }
    serde_json::from_str(&raw).map_err(|_| "Artboard rendering response unavailable".into())
}

#[cfg(test)]
mod capture_limit_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn capture_budget_bounds_padded_data_before_decode() {
        assert!(capture_base64_within(4, 3));
        assert!(!capture_base64_within(8, 3));
        assert!(capture_base64_within(4, 2));
        assert!(!capture_base64_within(4, 0));
        // The decoded byte count is separately checked for padded boundary cases.
    }

    #[::core::prelude::v1::test]
    fn capture_base64_limit_allows_boundary_and_rejects_larger_encoding() {
        let limit = 64 * 1024 * 1024_usize;
        let encoded_limit = ((limit + 2) / 3) * 4;
        assert!(capture_base64_length_allowed(encoded_limit));
        assert!(!capture_base64_length_allowed(encoded_limit + 1));
    }
}
