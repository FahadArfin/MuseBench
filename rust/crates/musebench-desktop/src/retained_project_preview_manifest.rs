//! Inventory authored project resources. The WebView receives only the bytes
//! from this inventory. Authorizing a script never grants a folder or a bridge.
use super::{css, modules};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use html5ever::tokenizer::{
    BufferQueue, EndTag, StartTag, Tag, Token, TokenSink, TokenSinkResult, Tokenizer,
    states::{Rawtext, Rcdata, ScriptData},
};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::BTreeMap};

pub(super) const UNSUPPORTED: &str = "Use local HTML, CSS, images, fonts and JavaScript. Remote resources, dynamic imports, inline event handlers and embedded pages are unavailable.";
pub(super) type Manifest = BTreeMap<String, &'static str>;
#[derive(Default)]
pub(super) struct Plan {
    pub entries: Manifest,
    pub hashes: Vec<String>,
    pub script_count: usize,
}

#[derive(Clone, Copy)]
pub(super) enum Source {
    Script,
    Stylesheet,
    CssAsset,
    Image,
}

// Each URL must stay below the selected HTML document's folder. Resolution is
// lexical, and the opened file is independently checked against the snapshot.
fn resolve(base: &str, reference: &str) -> Option<String> {
    if reference.is_empty()
        || reference.len() > 1000
        || reference.trim() != reference
        || reference.contains(['?', '#', '%', '\\', ':'])
        || reference.chars().any(char::is_control)
        || reference.ends_with('/')
        || matches!(reference.rsplit('/').next(), Some("." | ".."))
    {
        return None;
    }
    let mut parts: Vec<_> = base.split('/').collect();
    parts.pop();
    for component in reference.split('/') {
        match component {
            "." => (),
            ".." => {
                parts.pop()?;
            }
            n if n.is_empty() || n.starts_with('.') || n.ends_with(['.', ' ']) => return None,
            n => parts.push(n),
        }
        if parts.len() > 32 {
            return None;
        }
    }
    let path = parts.join("/");
    (path.len() <= 1000 && !path.is_empty()).then_some(path)
}

impl Plan {
    pub(super) fn add(&mut self, base: &str, reference: &str, kind: Source) -> Option<String> {
        let path = resolve(base, reference)?;
        let mime = musebench_platform::services::html_resource_mime(&path)?;
        let valid = match kind {
            Source::Script => mime == "text/javascript",
            Source::Stylesheet => mime == "text/css",
            Source::CssAsset => mime == "text/css" || mime.starts_with("font/") || raster(mime),
            Source::Image => raster(mime),
        };
        if !valid {
            return None;
        }
        self.entries.insert(path.clone(), mime);
        (self.entries.len() <= 96).then_some(path)
    }
    pub(super) fn extend(&mut self, base: &str, text: &str, source: Source) -> Option<Vec<String>> {
        let names = match source {
            Source::Script => modules::imports(text).ok()?,
            Source::CssAsset => css::dependencies(text).ok()?,
            _ => return None,
        };
        names.iter().map(|s| self.add(base, s, source)).collect()
    }
}
fn raster(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/avif"
    )
}

#[derive(Default)]
struct Inventory {
    plan: Plan,
    inline_style: Option<String>,
    script: Option<(bool, String)>,
    unsupported: bool,
}
impl Inventory {
    fn check_tag(&mut self, tag: &Tag) -> Option<()> {
        let kind: &str = &tag.name;
        if matches!(
            kind,
            "base"
                | "noscript"
                | "iframe"
                | "frame"
                | "frameset"
                | "object"
                | "embed"
                | "applet"
                | "audio"
                | "video"
                | "source"
                | "picture"
                | "track"
                | "svg"
                | "math"
                | "form"
                | "portal"
                | "fencedframe"
                | "template"
                | "xmp"
                | "plaintext"
                | "noembed"
                | "noframes"
        ) {
            return None;
        }
        let mut reference = None;
        let mut stylesheet = false;
        for attr in &tag.attrs {
            let key: &str = &attr.name.local;
            let value: &str = &attr.value;
            if key.starts_with("on") || key.contains(':') {
                return None;
            }
            match (kind, key) {
                ("link", "rel") => stylesheet = value.eq_ignore_ascii_case("stylesheet"),
                ("link", "href") | ("img", "src") | ("script", "src") => reference = Some(value),
                ("script", "type")
                    if !matches!(
                        value.trim().to_ascii_lowercase().as_str(),
                        "" | "module" | "text/javascript" | "application/javascript"
                    ) =>
                {
                    return None;
                }
                ("script", "nomodule" | "nonce" | "charset" | "language") => return None,
                ("a", "href")
                    if !value.contains([':', '\\'])
                        && !value.trim().starts_with("//")
                        && !value.chars().any(char::is_control) => {}
                (
                    _,
                    "href" | "src" | "srcset" | "imagesrcset" | "srcdoc" | "ping" | "poster"
                    | "action" | "formaction" | "background" | "manifest" | "http-equiv"
                    | "attributionsrc" | "lowsrc" | "dynsrc" | "integrity" | "download",
                ) => return None,
                (_, "style") => {
                    self.plan.extend("", value, Source::CssAsset)?;
                }
                ("meta", "charset") if !value.eq_ignore_ascii_case("utf-8") => return None,
                ("input", "type")
                    if !matches!(
                        value.to_ascii_lowercase().as_str(),
                        "radio"
                            | "checkbox"
                            | "button"
                            | "range"
                            | "number"
                            | "text"
                            | "search"
                            | "color"
                            | "date"
                    ) =>
                {
                    return None;
                }
                _ => {}
            }
        }
        match kind {
            "script" => {
                self.plan.script_count += 1;
                if self.plan.script_count > 96 || self.script.is_some() {
                    return None;
                }
                if let Some(href) = reference {
                    self.plan.add("", href, Source::Script)?;
                }
                self.script = Some((reference.is_some(), String::new()));
            }
            "img" => {
                self.plan.add("", reference?, Source::Image)?;
            }
            "link" if stylesheet => {
                self.plan.add("", reference?, Source::Stylesheet)?;
            }
            "link" => return None,
            _ => {}
        }
        Some(())
    }

    fn end_script(&mut self) -> Option<()> {
        let (external, body) = self.script.take()?;
        if external {
            return body.trim().is_empty().then_some(());
        }
        self.plan.extend("", &body, Source::Script)?;
        // Hash parser-normalized inline source instead of enabling all inline
        // execution. No eval or event attributes are included in the policy.
        self.plan.hashes.push(format!(
            "'sha256-{}'",
            STANDARD.encode(Sha256::digest(body.as_bytes()))
        ));
        Some(())
    }
}

#[derive(Default)]
struct Sink(RefCell<Inventory>);
impl TokenSink for Sink {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut inv = self.0.borrow_mut();
        match token {
            Token::TagToken(tag) if tag.kind == StartTag => {
                if !inv.unsupported && inv.check_tag(&tag).is_none() {
                    inv.unsupported = true;
                }
                match &*tag.name {
                    "style" => {
                        inv.inline_style = Some(String::new());
                        return TokenSinkResult::RawData(Rawtext);
                    }
                    "script" => return TokenSinkResult::RawData(ScriptData),
                    "title" | "textarea" => return TokenSinkResult::RawData(Rcdata),
                    _ => {}
                }
            }
            Token::TagToken(tag) if tag.kind == EndTag && &*tag.name == "style" => {
                if inv
                    .inline_style
                    .take()
                    .and_then(|s| inv.plan.extend("", &s, Source::CssAsset))
                    .is_none()
                {
                    inv.unsupported = true;
                }
            }
            Token::TagToken(tag) if tag.kind == EndTag && &*tag.name == "script" => {
                if inv.end_script().is_none() {
                    inv.unsupported = true;
                }
            }
            Token::CharacterTokens(chars) => {
                if let Some(style) = &mut inv.inline_style {
                    style.push_str(&chars);
                }
                if let Some((_, body)) = &mut inv.script {
                    body.push_str(&chars);
                }
            }
            Token::ParseError(_) | Token::NullCharacterToken => inv.unsupported = true,
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

pub(super) fn inspect(html: &str) -> Result<Plan, &'static str> {
    let input = BufferQueue::default();
    input.push_back(html.into());
    let tokenizer = Tokenizer::new(Sink::default(), Default::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let inv = tokenizer.sink.0.into_inner();
    if inv.unsupported || inv.inline_style.is_some() || inv.script.is_some() || !input.is_empty() {
        return Err(UNSUPPORTED);
    }
    Ok(inv.plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn inventories_supported_resources_and_rejects_incomplete_pages() {
        let files = inspect(r#"<link rel="stylesheet" href="./site.css"><img src="images/cover.jpg"><style>p{color:red}</style>"#).unwrap().entries;
        assert_eq!(files.get("site.css"), Some(&"text/css"));
        assert_eq!(files.get("images/cover.jpg"), Some(&"image/jpeg"));
        for markup in [
            "<img src='&#47;&#47;remote.invalid/x.png'>",
            "<script src='https://outside.invalid/x.js'></script>",
            "<meta http-equiv=refresh content='1'>",
            "<img src='../x.jpg'>",
            "<style>body{background:url(../../../icon.png)}</style>",
            "<div onclick='run()'>",
            "<link rel=prefetch href='/'>",
            "<img src='x.png' srcset='y.png 2x'>",
            "<style>@import '//outside.invalid/site.css'</style>",
            "<img src='vector.svg'>",
        ] {
            assert!(inspect(markup).is_err(), "{markup}");
        }
    }
    #[::core::prelude::v1::test]
    fn script_and_css_closure_is_explicit_and_cannot_escape_the_html_folder() {
        let mut plan = inspect(r#"<script src="js/page.js" type="module"></script><script>const n=42</script><style>.card{background:url('art/box.png')}</style>"#).unwrap();
        assert_eq!((plan.script_count, plan.hashes.len()), (2, 1));
        assert_eq!(plan.entries["js/page.js"], "text/javascript");
        assert_eq!(plan.entries["art/box.png"], "image/png");
        plan.extend(
            "js/page.js",
            "import { n } from '../shared.mjs'",
            Source::Script,
        )
        .unwrap();
        assert_eq!(plan.entries["shared.mjs"], "text/javascript");
        assert!(
            plan.extend("js/page.js", "import '../../outside.js'", Source::Script)
                .is_none()
        );
        assert!(inspect("<script src='img.png'></script>").is_err());
        assert!(inspect("<script src='x.js'>more()</script>").is_err());
        assert!(inspect("<script>unfinished").is_err());
        assert!(inspect("<script>import('https://invalid/')</script>").is_err());
        assert!(inspect("<link rel='stylesheet' href='../../styles.css'>").is_err());
    }
    #[::core::prelude::v1::test]
    fn both_verified_tea_views_require_their_original_stylesheet() {
        use musebench_platform::ordinary_profile::OrdinarySavedNavigation;
        for enabled in [false, true] {
            let rendered = OrdinarySavedNavigation::tutorial_index(enabled);
            assert_eq!(
                inspect(&rendered).unwrap().entries,
                Manifest::from([("style.css".into(), "text/css")])
            );
        }
        assert!(
            css::dependencies(OrdinarySavedNavigation::tutorial_stylesheet())
                .unwrap()
                .is_empty()
        );
    }
}
