//! Standalone light-themed HTML copied from a reviewed private Work v1 artifact.
use super::legacy_artifact::Artifact;
use serde_json::Value;
#[path = "legacy_artifact_chart.rs"]
mod chart;

/// A standalone chart uses the original artifact's normalized geometry and print-independent palette.
pub fn standalone_chart(artifact: &Artifact, index: usize, dark: bool) -> Option<String> {
    let source = artifact.value().get("charts")?.as_array()?.get(index)?;
    let (line, muted, accent, panel) = if dark {
        ("#38383c", "#a5a5aa", "#91aeca", "#242424")
    } else {
        ("#dedfdf", "#666d76", "#52769a", "#fff")
    };
    let css=format!(".grid-line{{stroke:{line};stroke-width:1}}.baseline{{stroke:{muted};stroke-width:.7}}.axis-label{{fill:{muted};font:10px 'Segoe UI',sans-serif}}.chart-bar{{fill:{accent}}}.chart-line{{fill:none;stroke:{accent};stroke-width:3;stroke-linecap:round;stroke-linejoin:round}}.chart-point{{fill:{accent};stroke:{panel};stroke-width:1.5}}");
    let svg = chart::svg(source, false);
    let (start, content) = svg.split_once('>')?;
    Some(format!(
        "{}><style>{css}</style>{content}",
        start.replacen(
            "<svg ",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="292" "#,
            1
        )
    ))
}

pub fn render(artifact: &Artifact, nonce: &str) -> Option<String> {
    if nonce.len() != 32
        || !nonce
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    Some(render_document(
        artifact,
        nonce,
        "light",
        None,
        Some((1280, 720)),
    ))
}

pub(super) fn render_document(
    artifact: &Artifact,
    nonce: &str,
    theme: &str,
    updated: Option<String>,
    size: Option<(u32, u32)>,
) -> String {
    render_template(artifact, Some(nonce), theme, updated, size)
}

// The portable HTML file is an interchange format. Only that output needs
// standalone browser controls. Native printing and movie frames never build
// a script element and run with script-src 'none'.
pub(super) fn render_template(
    artifact: &Artifact,
    export_nonce: Option<&str>,
    theme: &str,
    updated: Option<String>,
    size: Option<(u32, u32)>,
) -> String {
    let value = artifact.value();
    let kind = artifact.kind();
    let label = match kind {
        "dashboard" => "Dashboard",
        "document" => "Document",
        "slides" => "Presentation",
        "motion" => "Motion",
        _ => unreachable!("validated artifact kind"),
    };
    let title = escape(artifact.title());
    let updated = updated
        .map(|date| format!("<span>Updated {}</span>", escape(&date)))
        .unwrap_or_default();
    let scripts = export_nonce.map_or_else(|| "'none'".to_owned(), |nonce| format!("'nonce-{nonce}'"));
    let policy = escape(&format!(
        r##"default-src 'none'; script-src {scripts}; style-src 'unsafe-inline'; connect-src 'none'; img-src 'none'; font-src 'none'; media-src 'none'; object-src 'none'; frame-src 'none'; worker-src 'none'; base-uri 'none'; form-action 'none'"##
    ));
    let styles = include_str!("artifact_site_assets/artifact.css").replace("\r\n", "\n");
    let playback = export_nonce.map(|nonce| {
        let js = include_str!("artifact_site_assets/playback.js").replace("\r\n", "\n");
        format!(r#"<script nonce="{nonce}">{js}</script>"#)
    }).unwrap_or_default();
    let summary = optional(field(value, "summary"), paragraph);
    let capture = if let Some((width, height)) = size.filter(|_| kind == "motion") {
        format!(
            r##"html,body{{width:{width}px;height:{height}px;overflow:hidden}}main{{padding:0;margin:0;width:100%;height:100%;max-width:none}}main>:not(.motion),.motion-controls,.playback-hint{{display:none!important}}.motion{{width:100%;height:100%;margin:0}}.motion-stage{{width:100%;height:100%;min-height:0;aspect-ratio:auto;border:0;border-radius:0}}"##
        )
    } else {
        String::new()
    };
    let source_rows = rows(&value["sources"]);
    let count = source_rows.len();
    let source_open = if count == 0 { " open" } else { "" };
    let source_label = if count == 1 { "source" } else { "sources" };
    let sources = if count == 0 {
        r#"<p class="muted">No sources provided. Treat unsourced claims as unverified.</p>"#
            .to_owned()
    } else {
        let items = source_rows
            .iter()
            .map(|s| {
                format!(
                    "<li><strong>{}</strong>{}</li>",
                    escape(field(s, "name")),
                    paragraph(field(s, "detail"))
                )
            })
            .collect::<String>();
        format!(r#"<ul class="source-list">{items}</ul>"#)
    };
    let metrics = metrics(value);
    let table = table(&value["table"]);
    let charts = if kind == "motion" {
        String::new()
    } else {
        charts(value)
    };
    let motion = if kind == "motion" {
        motion(value)
    } else {
        String::new()
    };
    let slides = if kind == "slides" {
        sections(value, true)
    } else {
        String::new()
    };
    let report = if matches!(kind, "dashboard" | "document") {
        sections(value, false)
    } else {
        String::new()
    };
    format!(
        r##"<!doctype html><html lang="en" data-theme="{theme}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="{policy}"><title>{title}</title><style>{styles}{capture}</style></head><body><main><header class="artifact-header"><div class="topline"><span class="brand eyebrow"><span class="brand-mark" aria-hidden="true"></span>MuseBench Work</span><span class="tag">{label}</span><span class="tag">Local snapshot</span></div><h1>{title}</h1>{summary}</header>{motion}{slides}{metrics}{charts}{table}{report}<details class="sources"{source_open}><summary>Sources &amp; provenance · {count} {source_label}</summary>{sources}</details><footer><span>Created with MuseBench · Local, standalone artifact</span>{updated}</footer></main>{playback}</body></html>"##
    )
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn optional(s: &str, apply: impl FnOnce(&str) -> String) -> String {
    if s.is_empty() {
        String::new()
    } else {
        apply(s)
    }
}
fn fallback<'a>(s: &'a str, default: &'a str) -> &'a str {
    if s.is_empty() {
        default
    } else {
        s
    }
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn paragraph(s: &str) -> String {
    format!(r#"<p class="prose">{}</p>"#, escape(s))
}
fn number(n: f64) -> String {
    ryu_js::Buffer::new().format(n).to_owned()
}
fn metrics(artifact: &Value) -> String {
    let metrics = rows(&artifact["metrics"]);
    if metrics.is_empty() {
        return String::new();
    }
    let source_rows = rows(&artifact["sources"]);
    let sources = if source_rows.is_empty() {
        r#"<p class="muted">No source attached.</p>"#.to_owned()
    } else {
        let list = source_rows
            .iter()
            .map(|s| {
                format!(
                    "<li>{} — {}</li>",
                    escape(field(s, "name")),
                    escape(field(s, "detail"))
                )
            })
            .collect::<String>();
        format!(r#"<span class="eyebrow">Artifact sources</span><ul>{list}</ul>"#)
    };
    let items=metrics.iter().map(|m|{let label=escape(field(m,"label"));let value=escape(field(m,"value"));
        let change=optional(field(m,"change"),|s|format!(r#"<span class="metric-change">{}</span>"#,escape(s)));
        let detail=paragraph(fallback(field(m,"detail"),"Calculation and source have not been provided for this metric."));
        format!(r##"<details class="metric panel"><summary><span class="eyebrow">{label}</span><strong class="metric-value">{value}</strong>{change}<span class="detail-hint">View calculation &amp; source <span aria-hidden="true">↗</span></span></summary><div class="metric-detail">{detail}{sources}</div></details>"##)
    }).collect::<String>();
    format!(r##"<section class="metrics" aria-label="Key metrics">{items}</section>"##)
}
fn charts(artifact: &Value) -> String {
    let charts = rows(&artifact["charts"]);
    if charts.is_empty() {
        return String::new();
    }
    let items=charts.iter().map(|c|{
        let title=escape(field(c,"title"));let unit=escape(field(c,"unit"));
        let unit_tag=optional(&unit,|s|format!(r#"<span class="tag">{s}</span>"#));
        let unit_header=optional(&unit,|s|format!(" ({s})"));
        let svg=chart::svg(c,false);
        let calculation=paragraph(fallback(field(c,"calculation"),"Calculation not provided."));
        let source=paragraph(fallback(field(c,"source"),"Source not provided."));
        let rows=rows(&c["labels"]).iter().zip(rows(&c["values"])).map(|(label,v)|
            format!("<tr><td>{}</td><td>{}</td></tr>",escape(label.as_str().unwrap_or_default()),number(v.as_f64().unwrap()))).collect::<String>();
        format!(r##"<article class="chart panel"><div class="panel-heading"><h2>{title}</h2>{unit_tag}</div>{svg}<details class="chart-details"><summary>Calculation, source &amp; values</summary>{calculation}{source}<div class="table-scroll"><table><thead><tr><th>Label</th><th>Value{unit_header}</th></tr></thead><tbody>{rows}</tbody></table></div></details></article>"##)
    }).collect::<String>();
    format!(r##"<section class="charts" aria-label="Charts">{items}</section>"##)
}
fn table(value: &Value) -> String {
    if value.is_null() {
        return String::new();
    }
    let header = rows(&value["columns"])
        .iter()
        .map(|col| {
            format!(
                r#"<th scope="col">{}</th>"#,
                escape(col.as_str().unwrap_or_default())
            )
        })
        .collect::<String>();
    let data = rows(&value["rows"]);
    let count = data.len();
    let hidden = if count > 0 { " hidden" } else { "" };
    let body = data
        .iter()
        .map(|r| {
            let cells = rows(r)
                .iter()
                .map(|v| {
                    format!(
                        "<td>{}</td>",
                        v.as_f64()
                            .map(number)
                            .unwrap_or_else(|| escape(v.as_str().unwrap_or_default()))
                    )
                })
                .collect::<String>();
            format!("<tr>{cells}</tr>")
        })
        .collect::<String>();
    format!(
        r##"<section class="data-panel panel" aria-label="Data table"><div class="panel-heading"><h2>Underlying data</h2><span class="tag" id="row-count" aria-live="polite">{count} rows</span></div><label class="search-label">Search table<input type="search" class="table-search" aria-label="Search table" placeholder="Filter any column…" autocomplete="off"></label><div class="table-scroll"><table class="data-table"><thead><tr>{header}</tr></thead><tbody>{body}</tbody></table></div><p class="no-results muted"{hidden}>No matching rows.</p></section>"##
    )
}
fn sections(artifact: &Value, slides: bool) -> String {
    let sections = rows(&artifact["sections"]);
    let count = sections.len();
    if count == 0 {
        return String::new();
    }
    let total = format!("{count:02}");
    let items=sections.iter().enumerate().map(|(i,s)|{
        let number=i+1;let serial=format!("{number:02}");let hidden=if i>0{" hidden"}else{""};
        let heading=escape(field(s,"heading"));let body=paragraph(field(s,"body"));
        if slides{format!(r##"<article class="slide panel"{hidden} aria-label="Slide {number} of {count}"><span class="eyebrow">{serial} / {total}</span><h2>{heading}</h2>{body}</article>"##)}else{format!(r##"<article class="report-section"><span class="section-index">{serial}</span><div><h2>{heading}</h2>{body}</div></article>"##)}
    }).collect::<String>();
    if slides {
        format!(
            r##"<section class="presentation" aria-label="Presentation"><div class="slides">{items}</div><nav class="playback" aria-label="Slide controls"><button type="button" class="slide-prev" aria-label="Previous slide">← Previous</button><output class="slide-position" aria-live="polite">1 / {count}</output><button type="button" class="slide-next" aria-label="Next slide">Next →</button></nav></section>"##
        )
    } else {
        format!(r##"<section class="report" aria-label="Report sections">{items}</section>"##)
    }
}
fn motion(artifact: &Value) -> String {
    let scenes = rows(&artifact["scenes"]);
    let count = scenes.len();
    let charts = rows(&artifact["charts"]);
    let duration = scenes
        .iter()
        .map(|s| s["duration"].as_f64().unwrap())
        .sum::<f64>();
    let seconds = number(duration);
    let time = format!("{}:{:02}", duration as u64 / 60, duration as u64 % 60);
    let items=scenes.iter().enumerate().map(|(i,s)|{
        let number=i+1;let seconds=super::legacy_artifact_site::number(s["duration"].as_f64().unwrap());
        let hidden=if i>0{" hidden"}else{""};let title=escape(field(s,"title"));let body=paragraph(field(s,"body"));
        let kicker=escape(fallback(field(s,"kicker"),&format!("Scene {number:02}")));
        let decoration=if charts.is_empty(){r#"<div class="motion-decoration" aria-hidden="true"><span></span><span></span><span></span></div>"#.into()}
            else{format!(r#"<div class="motion-chart">{}</div>"#,chart::svg(&charts[i%charts.len()],true))};
        format!(r##"<article class="motion-scene" data-duration="{seconds}"{hidden}><svg class="motion-orbit" viewBox="0 0 800 450" aria-hidden="true"><circle cx="620" cy="170" r="130" class="orbit-ring"/><circle cx="620" cy="170" r="90" class="orbit-ring"/><g data-motion-orbit><circle cx="750" cy="170" r="10" class="orbit-dot"/><circle cx="620" cy="80" r="6" class="orbit-dot secondary"/></g><path d="M0 390H800M0 410H800M0 430H800" class="grid-line"/></svg><div class="motion-copy" data-motion-copy><span class="eyebrow">{kicker}</span><h2>{title}</h2>{body}</div>{decoration}<span class="scene-count">{number} / {count}</span></article>"##)
    }).collect::<String>();
    format!(
        r##"<section class="motion" aria-label="Animated explainer"><div class="motion-stage" data-duration="{seconds}">{items}</div><div class="playback motion-controls"><button type="button" class="motion-toggle" aria-label="Play motion">▶ Play</button><input type="range" class="motion-timeline" aria-label="Motion timeline in seconds" min="0" max="{seconds}" step="0.01" value="0"><output class="motion-time">0:00 / {time}</output><button type="button" class="motion-restart" aria-label="Restart motion">↺</button></div><p class="playback-hint">Space to play or pause · Arrow keys to seek · Animated text, shapes and charts</p></section>"##
    )
}
