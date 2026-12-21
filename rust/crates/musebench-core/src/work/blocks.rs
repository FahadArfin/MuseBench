//! Structured document schema, immutable edits and print rendering.
use super::{
    json::{js_json_utf16_len, js_object_keys, utf16_len},
    scene::{js_number, js_text, spread, truthy},
    ValidationContext, WorkContext, WorkError,
};
use serde_json::{json, Value};
#[path="document_pagination.rs"]
pub mod pagination;
#[path="document_run_colors.rs"]
pub mod colors;
fn fail(path: &str, message: &str) -> WorkError {
    WorkError::plain("TypeError", format!("Document {path}: {message}"))
}
fn keys(v: &Value, allowed: &[&str], path: &str) -> Result<(), WorkError> {
    let m = v.as_object().ok_or_else(|| fail(path, "expected object"))?;
    for k in js_object_keys(m) {
        if !allowed.contains(&k) {
            return Err(fail(path, &format!("unknown field {k}")));
        }
    }
    Ok(())
}
fn string(v: &Value, path: &str, max: usize) -> Result<(), WorkError> {
    if !v.as_str().is_some_and(|s| utf16_len(s) <= max) {
        return Err(fail(path, &format!("expected text up to {max} characters")));
    }
    Ok(())
}
fn number(v: &Value, path: &str, min: f64, max: f64) -> Result<(), WorkError> {
    if !v.as_f64().is_some_and(|n| n >= min && n <= max) {
        return Err(fail(path, &format!("expected number {min}–{max}")));
    }
    Ok(())
}
fn id(v: &Value, path: &str) -> Result<(), WorkError> {
    string(v, path, 200)?;
    if v.as_str()
        .unwrap()
        .trim_matches(super::document::js_whitespace)
        .is_empty()
    {
        return Err(fail(path, "ID cannot be empty"));
    }
    Ok(())
}
/// Supported language tags include a language and optional script and region.
pub fn valid_language(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let Some(language) = parts.next() else { return false; };
    if !(2..=3).contains(&language.len()) || !language.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let mut next = parts.next();
    if next.is_some_and(|s| s.len() == 4 && s.as_bytes()[0].is_ascii_uppercase()
        && s.as_bytes()[1..].iter().all(u8::is_ascii_lowercase)) {
        next = parts.next();
    }
    if let Some(region) = next {
        if !((region.len() == 2 && region.bytes().all(|b| b.is_ascii_uppercase()))
            || (region.len() == 3 && region.bytes().all(|b| b.is_ascii_digit()))) {
            return false;
        }
    }
    parts.next().is_none()
}
fn boolean(v: &Value, path: &str) -> Result<(), WorkError> {
    if !v.is_boolean() {
        return Err(fail(path, "expected boolean"));
    }
    Ok(())
}
fn unique(
    v: &Value,
    path: &str,
    ctx: &mut ValidationContext,
    invalid: bool,
) -> Result<(), WorkError> {
    id(v, path)?;
    if invalid {
        return Err(WorkError::plain("TypeError", "ids.has is not a function"));
    }
    if !ctx.ids.insert(v.as_str().unwrap().into()) {
        return Err(fail(path, "duplicate ID"));
    }
    Ok(())
}
fn runs(v: &Value, path: &str) -> Result<(), WorkError> {
    let values = v
        .as_array()
        .filter(|a| a.len() <= 10000)
        .ok_or_else(|| fail(path, "expected bounded inline runs"))?;
    for (i, r) in values.iter().enumerate() {
        let p = format!("{path}.{i}");
        keys(r, &["text", "bold", "italic", "underline", "code", "strike",
            "color", "highlight", "shading"], &p)?;
        for field in colors::ColorField::ALL {
            if r.get(field.key()).is_some_and(|v| field.parse(v).is_none()) {
                return Err(fail(&format!("{p}.{}", field.key()), "invalid run color"));
            }
        }
        string(&r["text"], &format!("{p}.text"), 100000)?;
        for k in ["bold", "italic", "underline", "code", "strike"] {
            if let Some(v) = r.get(k) {
                boolean(v, &format!("{p}.{k}"))?;
            }
        }
    }
    Ok(())
}
pub fn presets() -> Value {
    json!({"A4":{"width":595.28,"height":841.89},"Letter":{"width":612,"height":792}})
}
pub fn create(_options: Option<&Value>, context: &mut WorkContext) -> Result<Value, WorkError> {
    Ok(
        json!({"page":{"width":595.28,"height":841.89,"marginTop":54,"marginRight":54,"marginBottom":54,"marginLeft":54,"header":"","footer":"","pageNumbers":true},"blocks":[{"id":context.take_id()?,"type":"paragraph","runs":[{"text":""}]}]}),
    )
}
/// Extended Office charts carry series metadata separately from the layer style.
pub fn has_chart_series_metadata(chart: &Value) -> bool {
    ["additionalSeries", "grouping", "seriesName", "color"].iter().any(|key| chart.get(*key).is_some())
}

pub(super) fn validate_chart(c: &Value, path: &str) -> Result<(), WorkError> {
    keys(
        c,
        &["type", "labels", "values", "title", "seriesName", "color", "grouping", "additionalSeries"],
        &format!("{path}.chart"),
    )?;
    let labels = c["labels"].as_array();
    let values = c["values"].as_array();
    if !c["type"]
        .as_str()
        .is_some_and(|s| ["bar", "horizontalBar", "line"].contains(&s))
        || !labels.is_some_and(|a| !a.is_empty() && a.len() <= 1000)
        || !values.is_some_and(|a| a.len() == labels.map_or(0, Vec::len))
    {
        return Err(fail(path, "chart needs matched bounded labels and values"));
    }
    for l in labels.unwrap() {
        string(l, path, 1000)?;
    }
    if c.get("grouping").is_some_and(|g| g != "stacked" || c["type"] == "line") {
        return Err(fail(path, "only bar charts support stacked grouping"));
    }
    if let Some(title) = c.get("title") { string(title, path, 1000)?; }
    let extra = match c.get("additionalSeries") {
        None => &[][..],
        Some(v) => v.as_array().filter(|a| (1..=7).contains(&a.len()))
            .ok_or_else(|| fail(path, "chart supports up to eight series"))?.as_slice(),
    };
    for (index, series) in std::iter::once(c).chain(extra).enumerate() {
        if index > 0 {
            keys(series, &["seriesName", "color", "values"], path)?;
        }
        let points = series["values"].as_array()
            .filter(|a| a.len() == labels.unwrap().len())
            .ok_or_else(|| fail(path, "chart series must match the categories"))?;
        for n in points {
            number(n, path, -1e12, 1e12)?;
        }
        if let Some(name) = series.get("seriesName") { string(name, path, 1000)?; }
        if series.get("color").is_some_and(|c| colors::ColorField::Foreground.parse(c).is_none()) {
            return Err(fail(path, "invalid chart color"));
        }
    }
    Ok(())
}

pub fn validate(value: &Value, context: &mut ValidationContext) -> Result<Value, WorkError> {
    validate_impl(value, context, false, false)
}
fn validate_impl(
    v: &Value,
    ctx: &mut ValidationContext,
    invalid_ids: bool,
    invalid_assets: bool,
) -> Result<Value, WorkError> {
    keys(v, &["page", "blocks", "provenance"], "data")?;
    let p = &v["page"];
    keys(
        p,
        &[
            "width",
            "height",
            "marginTop",
            "marginRight",
            "marginBottom",
            "marginLeft",
            "header",
            "footer",
            "pageNumbers",
            "language",
        ],
        "page",
    )?;
    for k in ["width", "height"] {
        number(&p[k], &format!("page.{k}"), 144.0, 2400.0)?;
    }
    for k in ["marginTop", "marginRight", "marginBottom", "marginLeft"] {
        number(&p[k], &format!("page.{k}"), 0.0, 600.0)?;
    }
    if p["marginLeft"].as_f64().unwrap() + p["marginRight"].as_f64().unwrap()
        > p["width"].as_f64().unwrap() - 72.0
        || p["marginTop"].as_f64().unwrap() + p["marginBottom"].as_f64().unwrap()
            > p["height"].as_f64().unwrap() - 72.0
    {
        return Err(fail(
            "page.margins",
            "must leave at least 72 points of content",
        ));
    }
    string(&p["header"], "page.header", 2000)?;
    string(&p["footer"], "page.footer", 2000)?;
    boolean(&p["pageNumbers"], "page.pageNumbers")?;
    if let Some(language) = p.get("language") {
        if !language.as_str().is_some_and(valid_language) {
            return Err(fail("page.language", "expected a supported language tag"));
        }
    }
    let blocks = v["blocks"]
        .as_array()
        .filter(|a| a.len() <= 5000)
        .ok_or_else(|| fail("blocks", "expected up to 5000 blocks"))?;
    let mut chars = 0;
    for (i, b) in blocks.iter().enumerate() {
        let path = format!("blocks.{i}");
        let kind = b["type"].as_str().unwrap_or("");
        let fields: &[&str] = match kind {
            "paragraph" => &["runs"],
            "heading" => &["runs", "level"],
            "list" => &["ordered", "items"],
            "table" => &["columns", "rows"],
            "image" => &["assetId", "width", "height", "alt"],
            "chart" => &["chart"],
            "pageBreak" => &[],
            _ => return Err(fail(&path, "unsupported block type")),
        };
        let mut allowed = vec!["id", "type", "source"];
        allowed.extend(fields);
        keys(b, &allowed, &path)?;
        unique(&b["id"], &format!("{path}.id"), ctx, invalid_ids)?;
        if let Some(s) = b.get("source") {
            let p = format!("{path}.source");
            keys(s, &["label", "url"], &p)?;
            string(&s["label"], &format!("{p}.label"), 1000)?;
            if let Some(url) = s.get("url") {
                string(url, &format!("{p}.url"), 2048)?;
                let url = url.as_str().unwrap().to_ascii_lowercase();
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err(fail(
                        &format!("{p}.url"),
                        "only HTTP source references are supported",
                    ));
                }
            }
        }
        if ["paragraph", "heading"].contains(&kind) {
            runs(&b["runs"], &format!("{path}.runs"))?;
        }
        if kind == "heading"
            && !b["level"]
                .as_f64()
                .is_some_and(|n| n.fract() == 0.0 && (1.0..=6.0).contains(&n))
        {
            return Err(fail(&format!("{path}.level"), "expected heading level 1–6"));
        }
        match kind {
            "list" => {
                boolean(&b["ordered"], &format!("{path}.ordered"))?;
                let items = b["items"]
                    .as_array()
                    .filter(|a| a.len() <= 2000)
                    .ok_or_else(|| fail(&path, "list too large"))?;
                for (j, item) in items.iter().enumerate() {
                    let p = format!("{path}.items.{j}");
                    keys(item, &["id", "runs"], &p)?;
                    unique(&item["id"], &format!("{p}.id"), ctx, invalid_ids)?;
                    runs(&item["runs"], &format!("{p}.runs"))?;
                }
            }
            "table" => {
                let columns = b["columns"].as_array();
                let rows = b["rows"].as_array();
                if !columns.is_some_and(|a| !a.is_empty() && a.len() <= 30)
                    || !rows.is_some_and(|a| a.len() <= 2000)
                {
                    return Err(fail(
                        &path,
                        "table must have 1–30 columns and at most 2000 rows",
                    ));
                }
                let columns = columns.unwrap();
                for (j, c) in columns.iter().enumerate() {
                    string(c, &format!("{path}.columns.{j}"), 10000)?;
                }
                for row in rows.unwrap() {
                    let row = row
                        .as_array()
                        .filter(|a| a.len() == columns.len())
                        .ok_or_else(|| fail(&path, "table row width must match columns"))?;
                    for c in row {
                        string(c, &path, 10000)?;
                    }
                }
            }
            "image" => {
                if invalid_assets {
                    return Err(WorkError::plain(
                        "TypeError",
                        "assetIds.has is not a function",
                    ));
                }
                if ctx
                    .asset_ids
                    .as_ref()
                    .is_some_and(|a| !b["assetId"].as_str().is_some_and(|id| a.contains(id)))
                {
                    return Err(fail(&path, "unknown image asset ID"));
                }
                id(&b["assetId"], &format!("{path}.assetId"))?;
                number(&b["width"], &format!("{path}.width"), 1.0, 2400.0)?;
                number(&b["height"], &format!("{path}.height"), 1.0, 2400.0)?;
                string(&b["alt"], &format!("{path}.alt"), 2000)?;
            }
            "chart" => {
                let c = &b["chart"];
                validate_chart(c, &path)?;
            }
            _ => {}
        }
        chars += js_json_utf16_len(b)?;
        if chars > 8 * 1024 * 1024 {
            return Err(fail("blocks", "document text size exceeds 8 MiB"));
        }
    }
    if let Some(p) = v.get("provenance") {
        keys(
            p,
            &["sourceItemId", "sourceRevision", "conversion", "losses"],
            "provenance",
        )?;
        id(&p["sourceItemId"], "provenance.sourceItemId")?;
        if !p["sourceRevision"]
            .as_f64()
            .is_some_and(|n| n.fract() == 0.0 && (0.0..=9007199254740991.0).contains(&n))
        {
            return Err(fail("provenance.sourceRevision", "invalid revision"));
        }
        string(&p["conversion"], "provenance.conversion", 200)?;
        let losses = p["losses"]
            .as_array()
            .filter(|a| a.len() <= 1000)
            .ok_or_else(|| fail("provenance.losses", "too many losses"))?;
        for l in losses {
            string(l, "provenance.losses", 2000)?;
        }
    }
    Ok(v.clone())
}
/// Property access preserves missing versus explicit null diagnostics.
pub(crate) fn property<'a>(
    v: Option<&'a Value>,
    key: &str,
) -> Result<Option<&'a Value>, WorkError> {
    match v {
        None | Some(Value::Null) => Err(WorkError::plain(
            "TypeError",
            format!(
                "Cannot read properties of {} (reading '{key}')",
                if v.is_none() { "undefined" } else { "null" }
            ),
        )),
        Some(v) => Ok(v.get(key)),
    }
}
fn apply(v: &Value, op: Option<&Value>) -> Result<Value, WorkError> {
    let mut data = validate(v, &mut ValidationContext::default())?;
    let typ = property(op, "type")?.and_then(Value::as_str).unwrap_or("");
    let op = op.unwrap();
    let items = data["blocks"].as_array_mut().unwrap();
    match typ {
        "replaceBlock" => {
            let at = items
                .iter()
                .position(|b| Some(&b["id"]) == op.get("blockId"))
                .ok_or_else(|| fail("operation", "block not found"))?;
            let replacement = op.get("block");
            if property(replacement, "id")? != op.get("blockId") {
                return Err(fail("operation", "replacement must retain block ID"));
            }
            items[at] = replacement.unwrap().clone();
        }
        "insertBlock" => {
            let at = if op.get("afterId").is_some_and(truthy) {
                items
                    .iter()
                    .position(|b| Some(&b["id"]) == op.get("afterId"))
                    .map(|n| n + 1)
                    .ok_or_else(|| fail("operation", "block not found"))?
            } else {
                items.len()
            };
            items.insert(at, op["block"].clone());
        }
        "deleteBlock" => {
            let at = items
                .iter()
                .position(|b| Some(&b["id"]) == op.get("blockId"))
                .ok_or_else(|| fail("operation", "block not found"))?;
            items.remove(at);
        }
        "setPage" => {
            if op["page"].as_str().is_some_and(|s| !s.is_empty()) {
                return Err(fail("page", "unknown field 0"));
            }
            let mut p = spread(&data["page"])?;
            p.extend(spread(&op["page"])?);
            data["page"] = Value::Object(p);
        }
        _ => return Err(fail("operation", "unsupported operation")),
    }
    validate(&data, &mut ValidationContext::default())
}
fn joined(values: &[Value], sep: &str) -> Result<String, WorkError> {
    values
        .iter()
        .map(|v| {
            if v.is_null() {
                Ok(String::new())
            } else {
                js_text(v)
            }
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|a| a.join(sep))
}
fn run_text(runs: Option<&Value>, expr: &str) -> Result<String, WorkError> {
    property(runs, "map")?;
    let values = runs
        .and_then(Value::as_array)
        .ok_or_else(|| WorkError::plain("TypeError", format!("{expr}.map is not a function")))?;
    let texts = values
        .iter()
        .map(|r| property(Some(r), "text").map(|v| v.cloned().unwrap_or(Value::Null)))
        .collect::<Result<Vec<_>, _>>()?;
    joined(&texts, "")
}
fn block_text(b: Option<&Value>) -> Result<Value, WorkError> {
    let r = property(b, "runs")?;
    if r.is_some_and(|v| !v.is_null()) {
        return run_text(r, "b.runs?").map(Value::String);
    }
    let b = b.unwrap();
    match b["type"].as_str().unwrap_or("") {
        "list" => {
            let raw = b.get("items");
            property(raw, "map")?;
            let items = raw
                .and_then(Value::as_array)
                .ok_or_else(|| WorkError::plain("TypeError", "b.items.map is not a function"))?;
            let text = items
                .iter()
                .map(|i| run_text(property(Some(i), "runs")?, "i.runs"))
                .collect::<Result<Vec<_>, _>>()?
                .join("\n");
            Ok(json!(text))
        }
        "table" => {
            let rows = match b.get("rows") {
                Some(Value::Array(a)) => a.clone(),
                Some(Value::String(s)) => s.chars().map(|c| json!(c.to_string())).collect(),
                _ => return Err(WorkError::plain("TypeError", "b.rows is not iterable")),
            };
            let mut text_rows = Vec::new();
            for raw in std::iter::once(b.get("columns")).chain(rows.iter().map(Some)) {
                property(raw, "join")?;
                let a = raw
                    .and_then(Value::as_array)
                    .ok_or_else(|| WorkError::plain("TypeError", "r.join is not a function"))?;
                text_rows.push(joined(a, "\t")?);
            }
            let text = text_rows.join("\n");
            Ok(json!(text))
        }
        "chart" => Ok(property(b.get("chart"), "title")?
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(json!("Chart"))),
        "image" => b.get("alt").cloned().ok_or_else(|| {
            WorkError::plain("UnsupportedWorkBoundary", "blockText returns undefined.")
        }),
        _ => Ok(json!("")),
    }
}
fn text_length(text: Option<&Value>) -> Result<Option<Value>, WorkError> {
    property(text, "length")?;
    Ok(match text.unwrap() {
        Value::String(s) => Some(json!(utf16_len(s))),
        Value::Array(a) => Some(json!(a.len())),
        v => v.get("length").cloned(),
    })
}
fn numeric(v: Option<&Value>) -> Result<f64, WorkError> {
    v.map(js_number).transpose().map(|v| v.unwrap_or(f64::NAN))
}
fn slice_runs(args: &[Value]) -> Result<Value, WorkError> {
    let raw = args.first();
    property(raw, "flatMap")?;
    let runs = raw
        .and_then(Value::as_array)
        .ok_or_else(|| WorkError::plain("TypeError", "runs.flatMap is not a function"))?;
    let mut offset = Some(json!(0));
    let mut result = vec![];
    let mut boundary = false;
    for r in runs {
        // Math.max and Math.min coerce arguments at each callback, in source order.
        let start = numeric(args.get(1))? - numeric(offset.as_ref())?;
        let from = if start.is_nan() {
            f64::NAN
        } else {
            start.max(0.0)
        };
        let text = property(Some(r), "text")?;
        let length = text_length(text)?;
        let end = numeric(args.get(2))? - numeric(offset.as_ref())?;
        let length_number = numeric(length.as_ref())?;
        let to = if length_number.is_nan() || end.is_nan() {
            f64::NAN
        } else {
            length_number.min(end)
        };
        offset = match (offset.as_ref(), length.as_ref()) {
            (Some(a), Some(b)) => {
                let v = super::scene::js_add(a, b)?;
                if v.is_null() {
                    None
                } else {
                    Some(v)
                }
            }
            _ => None,
        };
        if to > from {
            let sliced = match text.unwrap() {
                Value::String(s) => {
                    let u = s.encode_utf16().collect::<Vec<_>>();
                    let a = (from.trunc() as usize).min(u.len());
                    let z = (to.trunc() as usize).min(u.len());
                    match String::from_utf16(&u[a..z]) {
                        Ok(s) => json!(s),
                        Err(_) => {
                            boundary = true;
                            Value::Null
                        }
                    }
                }
                Value::Array(a) => json!(
                    &a[(from.trunc() as usize).min(a.len())..(to.trunc() as usize).min(a.len())]
                ),
                _ => {
                    return Err(WorkError::plain(
                        "TypeError",
                        "r.text.slice is not a function",
                    ))
                }
            };
            let mut out = spread(r)?;
            out.insert("text".into(), sliced);
            result.push(Value::Object(out));
        }
    }
    if boundary {
        return Err(WorkError::plain(
            "UnsupportedWorkBoundary",
            "sliceRuns output splits a UTF-16 surrogate pair.",
        ));
    }
    Ok(json!(result))
}
pub fn call(export: &str, args: &[Value], context: &mut WorkContext) -> Result<Value, WorkError> {
    match export {
        "renderRunsHtml"=>super::document_print::runs(args.first().ok_or_else(||WorkError::plain("TypeError","Cannot read properties of undefined (reading 'map')"))?).map(Value::String),
        "renderDocumentHtml"=>{
            let options=args.get(1);
            if options==Some(&Value::Null){return Err(WorkError::plain("TypeError","Cannot read properties of null (reading 'resolveAsset')"));}
            let title=options.and_then(|v|v.get("title")).map(super::scene::js_text).transpose()?.unwrap_or_else(||"Document".into());
            super::document_print::render(args.first().unwrap_or(&Value::Null),&title,|_|{
                if options.and_then(|v|v.get("resolveAsset")).is_some(){Err(WorkError::plain("TypeError","resolveAsset is not a function"))}else{Ok(None)}
            }).map(|p|Value::String(p.html))
        }
        "paginateDocument"=>pagination::paginate(args.first().unwrap_or(&Value::Null)),
        "DOCUMENT_PAGE_PRESETS" => Ok(presets()),
        "createDocumentData" => create(args.first(), context),
        "validateDocumentData" => {
            let raw = args.get(1);
            if raw.is_some_and(Value::is_null) {
                return Err(WorkError::plain("TypeError","Cannot destructure property 'assetIds' of '(intermediate value)(intermediate value)(intermediate value)' as it is null."));
            }
            validate_impl(
                args.first().unwrap_or(&Value::Null),
                &mut ValidationContext::default(),
                raw.and_then(|v| v.get("ids")).is_some_and(|v| !v.is_null()),
                raw.and_then(|v| v.get("assetIds")).is_some_and(truthy),
            )
        }
        "applyDocumentOperation" => apply(args.first().unwrap_or(&Value::Null), args.get(1)),
        "blockText" => block_text(args.first()),
        "sliceRuns" => slice_runs(args),
        _ => Err(WorkError::unsupported("work-document-blocks", export)),
    }
}

#[cfg(test)]
#[test]
fn strike_run_is_optional_boolean_and_does_not_change_plain_runs() {
    let plain = json!([{"text":"Plain"}]);
    let marked = json!([{"text":"Struck","strike":true},{"text":"Explicit off","strike":false}]);
    assert!(runs(&plain, "runs").is_ok());
    assert!(runs(&marked, "runs").is_ok());
    for invalid in [json!(null), json!("true"), json!(1), json!([])] {
        assert!(runs(&json!([{"text":"No","strike":invalid}]), "runs").is_err());
    }
    assert_eq!(plain, json!([{"text":"Plain"}]));
}

#[cfg(test)]
#[test]
fn run_colors_allow_literal_rgb_and_only_word_highlights() {
    assert!(runs(&json!([{"text":"ok","color":"#1122aa","highlight":"#FFFF00","shading":"#999999"}]), "runs").is_ok());
    for value in [json!("url(x)"),json!("#FFF"),json!("#+00234"),json!("red"),json!(null)] {
        assert!(runs(&json!([{"text":"bad","color":value}]), "runs").is_err());
    }
    assert!(runs(&json!([{"text":"bad","highlight":"#123456"}]), "runs").is_err());
}
