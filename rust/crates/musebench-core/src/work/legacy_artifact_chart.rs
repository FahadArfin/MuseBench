use super::{escape, field, number, optional, rows};
use serde_json::Value;

/// The chart labels use en-US compact notation for thousands/millions and
/// round decimal magnitudes to hundredths as Intl.NumberFormat does.
fn axis_label(n: f64) -> String {
    let sign = if n.is_sign_negative() { "-" } else { "" };
    let abs = n.abs();
    if abs >= 1e9 || abs > 0. && abs < 0.001 {
        // An f64 has at most 767 significant decimal digits. JS toExponential
        // rounds the exact binary value, choosing the greater digit on ties.
        let raw = format!("{abs:.767e}");
        let (mantissa, exponent) = raw.split_once('e').unwrap();
        let d = mantissa.as_bytes();
        let mut digits = (d[0] - b'0') * 10 + (d[2] - b'0') + u8::from(d[3] >= b'5');
        let mut exponent = exponent.parse::<i32>().unwrap();
        if digits == 100 {
            digits = 10;
            exponent += 1;
        }
        return format!("{sign}{}.{}e{exponent:+}", digits / 10, digits % 10);
    }
    let shift = if abs >= 1e6 {
        6
    } else if abs >= 10000. {
        3
    } else {
        0
    };
    let s = number(abs);
    let (integer, frac) = s.split_once('.').unwrap_or((&s, ""));
    let digits = format!("{integer}{frac}000");
    let cut = integer.len().saturating_sub(shift) + 2;
    let mut v = digits[..cut].parse::<u64>().unwrap_or(0);
    if digits.as_bytes().get(cut).is_some_and(|c| *c >= b'5') {
        v += 1;
    }
    let (v, suffix) = match shift {
        3 if v >= 100000 => (100, "M"),
        3 => (v, "K"),
        6 if v >= 100000 => (100, "B"),
        6 => (v, "M"),
        _ => (v, ""),
    };
    let whole = v / 100;
    let rendered = if shift == 0 && whole >= 1000 {
        format!("{},{:03}", whole / 1000, whole % 1000)
    } else {
        whole.to_string()
    };
    let frac = match v % 100 {
        0 => String::new(),
        i if i % 10 == 0 => format!(".{}", i / 10),
        i => format!(".{i:02}"),
    };
    format!("{sign}{rendered}{frac}{suffix}")
}
pub(super) fn svg(chart: &Value, motion: bool) -> String {
    let values = rows(&chart["values"])
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect::<Vec<_>>();
    let labels = rows(&chart["labels"]);
    let magnitude = values.iter().fold(0_f64, |a, n| a.max(n.abs()));
    let magnitude = if magnitude == 0. { 1. } else { magnitude };
    let normalized = values.iter().map(|n| n / magnitude).collect::<Vec<_>>();
    let min = normalized.iter().copied().fold(0_f64, f64::min);
    let max = normalized.iter().copied().fold(0_f64, f64::max);
    let max = if max == 0. { 1. } else { max };
    let span = max - min;
    let y = |n: f64| 20. + (max - n) / span * 226.;
    let baseline = y(0.);
    let base = number(baseline);
    let step = 564. / values.len() as f64;
    let x = |i: usize| 58. + step * (i as f64 + 0.5);
    let ticks=(0..5).map(|i|{let ratio=i as f64/4.;let scaled=max*(1.-ratio)+min*ratio;
        let pos=20.+ratio*226.;let y=number(pos);let ty=number(pos+4.);let label=axis_label(scaled*magnitude);
        format!(r#"<line x1="58" x2="622" y1="{y}" y2="{y}" class="grid-line"/><text x="48" y="{ty}" text-anchor="end" class="axis-label">{label}</text>"#)
    }).collect::<String>();
    let stride = labels.len().div_ceil(7).max(1);
    let axis=labels.iter().enumerate().filter(|(i,_)|i%stride==0 || i+1==labels.len()).map(|(i,l)|{
        let s=l.as_str().unwrap_or_default();let units=s.encode_utf16().collect::<Vec<_>>();
        let short=if units.len()>12{String::from_utf16_lossy(&units[..11])+"…"}else{s.to_owned()};
        format!(r#"<text x="{}" y="275" text-anchor="middle" class="axis-label"><title>{}</title>{}</text>"#,number(x(i)),escape(s),escape(&short))
    }).collect::<String>();
    let unit = optional(field(chart, "unit"), |s| format!(" {}", escape(s)));
    let title = escape(field(chart, "title"));
    let kind = field(chart, "type");
    let marks = if kind == "bar" {
        let width = (step * 0.66).clamp(0.8, 60.);
        values.iter().enumerate().map(|(i,v)|{
            let value_y=y(normalized[i]);let height=number((baseline-value_y).abs().max(0.7));let top=number(baseline.min(value_y));
            let attrs=if motion{format!(r#" data-motion-bar data-top="{top}" data-height="{height}" data-base="{base}" data-negative="{}""#,v<&0.)}else{String::new()};
            format!(r#"<rect class="chart-bar" x="{}" y="{top}" width="{}" height="{height}" rx="{}"{attrs}><title>{}: {}{unit}</title></rect>"#,
                number(x(i)-width/2.),number(width),number((width/4.).min(4.)),escape(labels[i].as_str().unwrap_or_default()),number(*v))
        }).collect::<String>()
    } else {
        let path = normalized
            .iter()
            .enumerate()
            .map(|(i, value)| {
                format!(
                    "{}{},{}",
                    if i == 0 { "M" } else { "L" },
                    number(x(i)),
                    number(y(*value))
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        let path_attr = if motion {
            r#" pathLength="1" data-motion-line"#
        } else {
            ""
        };
        let point = if motion { " data-motion-point" } else { "" };
        let points=values.iter().enumerate().map(|(i,value)|format!(r#"<circle class="chart-point" cx="{}" cy="{}" r="3"{point}><title>{}: {}{unit}</title></circle>"#,
            number(x(i)),number(y(normalized[i])),escape(labels[i].as_str().unwrap_or_default()),number(*value))).collect::<String>();
        format!(r#"<path class="chart-line" d="{path}"{path_attr}/>{points}"#)
    };
    format!(
        r#"<svg viewBox="0 0 640 292" role="img" aria-label="{title} — {kind} chart"><title>{title}</title>{ticks}<line x1="58" x2="622" y1="{base}" y2="{base}" class="baseline"/>{marks}{axis}</svg>"#
    )
}
