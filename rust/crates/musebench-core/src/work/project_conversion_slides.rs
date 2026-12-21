use super::*;
fn block_text(v: &Value) -> Result<String> {
    let mut ctx = WorkContext {
        now: String::new(),
        ids: vec![],
        next_id: 0,
    };
    super::super::blocks::call("blockText", std::slice::from_ref(v), &mut ctx)
        .ok()
        .and_then(|s| s.as_str().map(str::to_owned))
        .ok_or("Invalid original document text")
}
// Do not split a UTF-16 surrogate pair between editable slide text nodes.
fn text_chunk_end(raw: &[u16], at: usize) -> usize {
    let mut end = (at + 900).min(raw.len());
    if end < raw.len() && (0xD800..=0xDBFF).contains(&raw[end - 1])
        && (0xDC00..=0xDFFF).contains(&raw[end]) {
        end -= 1;
    }
    end
}

struct Deck<'a, 'b> {
    builder: &'a mut Build<'b>,
    slides: Vec<Value>,
    active: Option<usize>,
    used: BTreeSet<usize>,
    y: f64,
}
impl Deck<'_, '_> {
    fn start(&mut self, title: &str) -> Result<()> {
        let name = if title.is_empty() {
            format!("Slide {}", self.slides.len() + 1)
        } else {
            cut(title, 240)?
        };
        self.active = Some(self.slides.len());
        self.slides.push(json!({"id":self.builder.id()?,"name":name,"background":"#FFFFFF","notes":"","nodes":[]}));
        Ok(())
    }
    fn node(&mut self, kind: &str, fields: Value, height: f64) -> Result<()> {
        if self.y + height > 510.
            && self.active.is_some_and(|i| {
                self.slides[i]["nodes"]
                    .as_array()
                    .is_some_and(|n| !n.is_empty())
            })
        {
            self.start("Continued")?;
            self.y = 45.;
        }
        if self.active.is_none() {
            self.start(string(self.builder.source, "title")?)?;
            self.y = 110.;
        }
        let idx = self.active.ok_or("Missing conversion slide")?;
        let mut v = json!({"id":self.builder.id()?,"type":kind,"x":56,"y":self.y,"width":848,"height":height,"rotation":0,"opacity":1,"locked":false,"hidden":false});
        v.as_object_mut().unwrap().extend(
            fields
                .as_object()
                .ok_or("Invalid converted object")?
                .clone(),
        );
        self.slides[idx]["nodes"]
            .as_array_mut()
            .ok_or("Missing slide objects")?
            .push(v);
        self.used.insert(idx);
        self.y += height + 18.;
        Ok(())
    }
    fn block(&mut self, b: &Value) -> Result<()> {
        self.used.clear();
        let source = b
            .get("source")
            .map(|s| {
                let mut text = string(s, "label")?.to_owned();
                if let Some(url) = s["url"].as_str().filter(|v| !v.is_empty()) {
                    text.push_str(" — ");
                    text.push_str(url);
                }
                Ok::<String,&'static str>(text)
            })
            .transpose()?;
        if let Some(s) = &source {
            self.builder.attributions.push(s.to_owned());
        }
        match string(b, "type")? {
            "pageBreak" => {
                self.active = None;
                return Ok(());
            }
            "heading" => {
                let title = block_text(b)?;
                self.start(&title)?;
                self.y = 48.;
                self.node("text",json!({"text":title,"style":{"fontFamily":"Arial","fontSize":if b["level"].as_u64().is_some_and(|v|v<=2){36}else{28},"color":"#172033"}}),65.)?;
            }
            "paragraph" | "list" => {
                let raw = block_text(b)?.encode_utf16().collect::<Vec<_>>();
                let mut at = 0;
                loop {
                    let end = text_chunk_end(&raw, at);
                    let text = String::from_utf16(&raw[at..end])
                        .map_err(|_| "A source text split divides a Unicode character")?;
                    let height = ((end - at).div_ceil(65) as f64 * 30.).clamp(50., 340.);
                    self.node("text",json!({"text":text,"style":{"fontFamily":"Arial","fontSize":22,"color":"#172033"}}),height)?;
                    if end == raw.len() {
                        break;
                    }
                    at = end;
                }
            }
            "table" => {
                let rows = b["rows"].as_array().ok_or("Missing table rows")?;
                let chunks = rows.len().div_ceil(9).max(1);
                for n in 0..chunks {
                    let from = n * 9;
                    let to = (from + 9).min(rows.len());
                    self.node(
                        "table",
                        json!({"table":{"columns":b["columns"],"rows":rows[from..to]}}),
                        (((to - from + 1) * 30).min(340)) as f64,
                    )?;
                }
                if chunks > 1 {
                    self.builder.loss(
                        "A long table was split into independent editable tables across slides.",
                    );
                }
            }
            "chart" => self.node("chart", json!({"chart":b["chart"]}), 260.)?,
            "image" => {
                if let Some(asset) = self.builder.media(string(b, "assetId")?)? {
                    let width = b["width"].as_f64().ok_or("Invalid image width")?;
                    let height = b["height"].as_f64().ok_or("Invalid image height")?;
                    let scale = (848. / width).min(340. / height).min(1.);
                    self.node(
                        "image",
                        json!({"assetId":asset,"width":width*scale,"height":height*scale}),
                        height * scale,
                    )?;
                }
            }
            _ => {}
        }
        if let Some(attribution) = source {
            if self.active.is_none() {
                self.start(string(self.builder.source, "title")?)?;
            }
            for &i in &self.used {
                let previous = string(&self.slides[i], "notes")?;
                let separator = if previous.is_empty() { "" } else { "\n" };
                self.slides[i]["notes"] =
                    format!("{previous}{separator}Source: {attribution}").into();
            }
        }
        Ok(())
    }
}
pub(super) fn build(b: &mut Build, blocks: &[&Value]) -> Result<Value> {
    let mut deck = Deck {
        builder: b,
        slides: Vec::new(),
        active: None,
        used: BTreeSet::new(),
        y: 110.,
    };
    for block in blocks {
        deck.block(block)?;
    }
    if deck.slides.is_empty() {
        deck.start(string(deck.builder.source, "title")?)?;
    }
    let mut d = json!({"width":960,"height":540,"slides":deck.slides});
    if deck.builder.opt.classic {
        d["theme"] = json!({"name":"Classic","fontFamily":"Arial","accent":"#5168E8","background":"#FFFFFF","color":"#172033"});
    }
    deck.builder.loss("Document page layout, headers, footers, inline marks and source text formatting are normalized to presentation styles.");
    Ok(d)
}

#[cfg(test)]
mod chunk_tests {
    use super::text_chunk_end;
    #[test]
    fn text_chunk_preserves_surrogate_pair_at_boundary() {
        let text = format!("{}😀tail", "a".repeat(899));
        let raw: Vec<u16> = text.encode_utf16().collect();
        let end = text_chunk_end(&raw, 0);
        assert_eq!(end, 899);
        let mut joined = String::from_utf16(&raw[..end]).unwrap();
        joined.push_str(&String::from_utf16(&raw[end..]).unwrap());
        assert_eq!(joined, text);
    }
}
