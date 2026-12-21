//! Reviewed v2 page settings. The existing setPage operation owns validation
//! of the complete document, including all blocks and pagination after reflow.
use super::blocks;
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub width: f64,
    pub height: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
    pub header: String,
    pub footer: String,
    pub numbers: bool,
    pub language: Option<String>,
}

pub fn paper_size(name: &str) -> Option<[f64; 2]> {
    let presets = blocks::presets();
    let paper = presets.get(name)?;
    Some([paper["width"].as_f64()?, paper["height"].as_f64()?])
}

impl Settings {
    pub(super) fn read(value: &Value) -> Option<Self> {
        let page = Self {
            width: value["width"].as_f64()?,
            height: value["height"].as_f64()?,
            top: value["marginTop"].as_f64()?,
            right: value["marginRight"].as_f64()?,
            bottom: value["marginBottom"].as_f64()?,
            left: value["marginLeft"].as_f64()?,
            header: value["header"].as_str()?.to_owned(),
            footer: value["footer"].as_str()?.to_owned(),
            numbers: value["pageNumbers"].as_bool()?,
            language: value.get("language").and_then(Value::as_str).map(str::to_owned),
        };
        if value.get("language").is_some() && page.language.is_none() { return None; }
        page.validate().ok()?;
        Some(page)
    }

    pub fn content_size(&self) -> [f64; 2] {
        [self.width - self.left - self.right, self.height - self.top - self.bottom]
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if ![self.width, self.height].into_iter().all(|v| (144.0..=2400.0).contains(&v)) {
            return Err("Use a page width and height between 144 and 2,400 points.");
        }
        if ![self.top, self.right, self.bottom, self.left].into_iter()
            .all(|v| (0.0..=600.0).contains(&v))
        {
            return Err("Each margin must be between 0 and 600 points.");
        }
        if self.left + self.right > self.width - 72.0 {
            return Err("Reduce the left or right margin to leave at least 72 points of width.");
        }
        if self.top + self.bottom > self.height - 72.0 {
            return Err("Reduce the top or bottom margin to leave at least 72 points of height.");
        }
        if self.header.encode_utf16().count() > 2000 {
            return Err("Shorten the header to 2,000 characters or fewer.");
        }
        if self.footer.encode_utf16().count() > 2000 {
            return Err("Shorten the footer to 2,000 characters or fewer.");
        }
        if self.language.as_deref().is_some_and(|tag| !blocks::valid_language(tag)) {
            return Err("Enter a language tag such as en, en-US, or zh-Hans.");
        }
        Ok(())
    }

    pub fn edit(&self, after: Settings) -> Result<Edit, &'static str> {
        after.validate()?;
        if self == &after {
            return Err("Page settings are unchanged.");
        }
        Ok(Edit { before: self.clone(), after })
    }
}

#[derive(Clone, Debug)]
pub struct Edit {
    before: Settings,
    after: Settings,
}

impl Edit {
    pub(super) fn matches(&self, reviewed: &Settings) -> bool {
        &self.before == reviewed && &self.after != reviewed && self.after.validate().is_ok()
    }

    pub(super) fn operation(&self, page: &Value) -> Option<Value> {
        if !self.matches(&Settings::read(page)?) {
            return None;
        }
        // Keep the original JSON representation of unchanged numbers and strings.
        let mut patch = serde_json::Map::new();
        for (key, before, after) in [
            ("width", self.before.width, self.after.width),
            ("height", self.before.height, self.after.height),
            ("marginTop", self.before.top, self.after.top),
            ("marginRight", self.before.right, self.after.right),
            ("marginBottom", self.before.bottom, self.after.bottom),
            ("marginLeft", self.before.left, self.after.left),
        ] {
            if before != after {
                patch.insert(key.to_owned(), after.into());
            }
        }
        if self.before.header != self.after.header {
            patch.insert("header".into(), self.after.header.clone().into());
        }
        if self.before.footer != self.after.footer {
            patch.insert("footer".into(), self.after.footer.clone().into());
        }
        if self.before.numbers != self.after.numbers {
            patch.insert("pageNumbers".into(), self.after.numbers.into());
        }
        if self.before.language != self.after.language {
            patch.insert("language".into(), self.after.language.as_deref().unwrap_or("und").into());
        }
        Some(json!({"type": "setPage", "page": patch}))
    }
}

#[cfg(test)]
#[test]
fn document_language_page_edit_preserves_other_settings() {
    let page = json!({"width":500,"height":700,"marginTop":50,"marginBottom":50,
        "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false});
    let before = Settings::read(&page).unwrap();
    let mut after = before.clone();
    after.language = Some("zh-Hans".into());
    let operation = before.edit(after.clone()).unwrap().operation(&page).unwrap();
    assert_eq!(operation, json!({"type":"setPage","page":{"language":"zh-Hans"}}));
    let mut saved = page.clone();
    saved["language"] = "zh-Hans".into();
    assert_eq!(Settings::read(&saved), Some(after.clone()));
    after.language = None;
    assert_eq!(Settings::read(&saved).unwrap().edit(after).unwrap().operation(&saved).unwrap(),
        json!({"type":"setPage","page":{"language":"und"}}));
    let mut invalid = before.clone();
    invalid.language = Some("en--US".into());
    assert!(before.edit(invalid).is_err());
}
