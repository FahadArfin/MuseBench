use super::*;
use musebench_core::work::legacy_output::{Format, Render};

pub(crate) struct Legacy<'a> {
    pub job: &'a Render,
    pub deadline: Instant,
    pub current: &'a dyn Fn() -> bool,
    pub send: &'a dyn Fn(image::RgbaImage) -> Result<(), String>,
}
impl Legacy<'_> {
    fn check(&self) -> Result<(), String> {
        if (self.current)() && Instant::now() < self.deadline {
            Ok(())
        } else {
            Err("Work export expired or was cancelled".into())
        }
    }
    pub(crate) fn prepare(&self, view: &ICoreWebView2) -> Result<(), String> {
        self.check()?;
        cdp(
            view,
            Operation::Viewport,
            json!({"width":1280,"height":720,"deviceScaleFactor":1,"mobile":false}),
            self.deadline,
            8192,
        )?;
        Ok(())
    }
    pub(crate) fn capture(&self, view: &ICoreWebView2) -> Result<Vec<u8>, String> {
        self.check()?;
        if self.job.format == Format::Pdf {
            let settings = json!({"printBackground":true,"displayHeaderFooter":false,"preferCSSPageSize":true,"paperWidth":210./25.4,"paperHeight":297./25.4,"landscape":self.job.landscape,"scale":1,"marginTop":0.35,"marginLeft":0.35,"marginBottom":0.35,"marginRight":0.35});
            let pdf = cdp(
                view,
                Operation::Print,
                settings,
                self.deadline,
                88 * 1024 * 1024,
            )?;
            let bytes = STANDARD
                .decode(pdf["data"].as_str().ok_or("Work print stream missing")?)
                .map_err(|_| "Invalid Work print stream")?;
            if bytes.len() > 64 * 1024 * 1024 || !Format::Pdf.accepts(&bytes) {
                return Err("Incomplete Work PDF".into());
            }
            return Ok(bytes);
        }
        if self.job.format != Format::Mp4 {
            return Err("Unexpected Work export format".into());
        }
        let root = cdp(
            view,
            Operation::Root,
            json!({"depth":0}),
            self.deadline,
            8192,
        )?["root"]["nodeId"]
            .as_u64()
            .ok_or("Work document unavailable")?;
        let body = cdp(
            view,
            Operation::FontNode,
            json!({"nodeId":root,"selector":"body"}),
            self.deadline,
            8192,
        )?["nodeId"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or("Work viewport unavailable")?;
        for n in 0..self.job.frames() {
            self.check()?;
            // The renderer generated this body's sole mutation from bounded, typed timing values.
            let style = self.job.frame(n).ok_or("Missing Motion frame")?;
            cdp(
                view,
                Operation::MotionStyle,
                json!({"nodeId":body,"name":"style","value":style}),
                self.deadline,
                8192,
            )?;
            let pixels = cdp(
                view,
                Operation::Frame,
                json!({"format":"png","fromSurface":true,"captureBeyondViewport":false,"clip":{"x":0,"y":0,"width":1280,"height":720,"scale":1}}),
                self.deadline,
                8 * 1024 * 1024,
            )?;
            let bytes = STANDARD
                .decode(
                    pixels["data"]
                        .as_str()
                        .ok_or("Missing Motion frame capture")?,
                )
                .map_err(|_| "Invalid Motion frame capture")?;
            let dimensions =
                image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Png)
                    .into_dimensions()
                    .map_err(|_| "Missing Motion frame dimensions")?;
            if dimensions != (1280, 720) {
                return Err("Unexpected Motion frame dimensions".into());
            }
            let frame = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .map_err(|_| "Invalid Motion frame")?
                .into_rgba8();
            (self.send)(frame)?;
        }
        Ok(Vec::new())
    }
}
