//! Emit editable picture cropping, frame fitting and blip effects while
//! keeping each managed image's original bytes in the package.
use super::*;

// DrawingML relative rectangles store insets in thousandths of a percent.
// Quantize opposite edges together so a narrow crop never becomes empty.
fn edges(start: f64, size: f64) -> (i64, i64) {
    let first = round(start * 100_000.).clamp(0, 99_999);
    let end = round((start + size) * 100_000.).clamp(first + 1, 100_000);
    (first, 100_000 - end)
}

fn fit(node: &Value, meta: Option<&Value>) -> Result<String, &'static str> {
    let image = &node["image"];
    let crop = &image["crop"];
    let mut x = crop["x"].as_f64().unwrap_or(0.);
    let mut y = crop["y"].as_f64().unwrap_or(0.);
    let mut w = crop["width"].as_f64().unwrap_or(1.);
    let mut h = crop["height"].as_f64().unwrap_or(1.);
    let dimension = |key: &str| node[key].as_f64()
        .filter(|v| v.is_finite() && *v > 0.)
        .ok_or("Invalid PowerPoint picture dimensions");
    let frame = dimension("width")? / dimension("height")?;
    if !frame.is_finite() || frame <= 0. {
        return Err("Invalid PowerPoint picture dimensions");
    }
    // Match the scene renderer when legacy assets lack dimensions.
    let source = meta.and_then(|m| {
        let (width, height) = (m["width"].as_f64()?, m["height"].as_f64()?);
        (width > 0. && height > 0.).then_some(width / height)
    }).unwrap_or(frame);
    let ratio = source * w / (frame * h);
    if !ratio.is_finite() || ratio <= 0. {
        return Err("Invalid PowerPoint picture crop");
    }
    let (mut dx, mut dy) = (0., 0.);
    if image["fit"] == "cover" {
        // The visible area is the centered slice of the chosen source crop.
        if ratio > 1. {
            let visible = w / ratio;
            x += (w - visible) * 0.5;
            w = visible;
        } else {
            let visible = h * ratio;
            y += (h - visible) * 0.5;
            h = visible;
        }
    } else if ratio > 1. {
        dy = (1. - 1. / ratio) * 0.5;
    } else {
        dx = (1. - ratio) * 0.5;
    }
    let (l, r) = edges(x, w);
    let (t, b) = edges(y, h);
    let mut out = String::new();
    if (l, r, t, b) != (0, 0, 0, 0) {
        write!(out, r#"<a:srcRect l="{l}" t="{t}" r="{r}" b="{b}"/>"#).unwrap();
    }
    let (l, r) = edges(dx, 1. - 2. * dx);
    let (t, b) = edges(dy, 1. - 2. * dy);
    write!(out, r#"<a:stretch><a:fillRect l="{l}" t="{t}" r="{r}" b="{b}"/></a:stretch>"#).unwrap();
    Ok(out)
}

fn adjustments(image: &Value) -> (i64, i64, i64) {
    let percent = |key: &str, normal: f64| {
        round((image[key].as_f64().unwrap_or(normal) - normal) * 100_000.)
            .clamp(-100_000, 100_000)
    };
    (percent("brightness", 0.), percent("contrast", 1.), percent("saturation", 1.))
}

pub(super) fn color_adjusted(node: &Value) -> bool {
    node["type"] == "image" && adjustments(&node["image"]) != (0, 0, 0)
}

fn effects(image: &Value, alpha: i64) -> String {
    let (bright, contrast, saturation) = adjustments(image);
    let mut out = String::new();
    if bright != 0 || contrast != 0 {
        write!(out, r#"<a:lum bright="{bright}" contrast="{contrast}"/>"#).unwrap();
    }
    if saturation == -100_000 {
        out.push_str("<a:grayscl/>");
    } else if saturation != 0 {
        write!(out, r#"<a:hsl sat="{saturation}"/>"#).unwrap();
    }
    if alpha != 100_000 {
        write!(out, r#"<a:alphaModFix amt="{alpha}"/>"#).unwrap();
    }
    out
}

pub(super) fn render(
    node: &Value, meta: Option<&Value>, id: usize, index: usize,
    rel: &str, geom: &str, alpha: i64,
) -> Result<String, &'static str> {
    let (shape, guides) = match node["image"]["mask"].as_str() {
        Some("ellipse") => ("ellipse", "<a:avLst/>"),
        Some("rounded") => ("roundRect", r#"<a:avLst><a:gd name="adj" fmla="val 12000"/></a:avLst>"#),
        _ => ("rect", "<a:avLst/>"),
    };
    let fill = fit(node, meta)?;
    let effects = effects(&node["image"], alpha);
    Ok(format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="Image {index}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{rel}">{effects}</a:blip>{fill}</p:blipFill><p:spPr>{geom}<a:prstGeom prst="{shape}">{guides}</a:prstGeom></p:spPr></p:pic>"#
    ))
}
