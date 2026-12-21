//! Conservative, offline hints from the already sealed saved Sites bundle.
use super::Resource;
#[path="retained_project_css.rs"] mod css;
use html5ever::tokenizer::{BufferQueue, StartTag, EndTag, Token, TokenSink, TokenSinkResult, Tokenizer,
    states::{Rawtext, Rcdata, ScriptData}};
use std::{cell::RefCell, collections::BTreeMap};
const FILE_LIMIT: usize = 64 * 1024;
const TOTAL_LIMIT: usize = 512 * 1024;
const REF_LIMIT: usize = 2048;
const DETAIL_LIMIT: usize = 20;

#[derive(Default)]
pub(crate) struct Hints {
    pub checked: usize,
    pub checked_css: usize,
    pub skipped: usize,
    pub unresolved: usize,
    pub missing: usize,
    pub details: Vec<(String,String)>,
}
#[derive(Default)]
struct Scan { refs: Vec<(String,bool)>, skipped: usize, ambiguous: bool, template: usize }
#[derive(Default)]
struct Sink(RefCell<Scan>);
impl TokenSink for Sink {
    type Handle=();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut scan=self.0.borrow_mut();
        match token {
            Token::TagToken(tag) if tag.kind==StartTag => {
                let name: &str=&tag.name;
                if name=="template" {scan.template+=1;}
                if scan.template==0 {
                    if matches!(name,"base"|"noscript"|"plaintext") {scan.ambiguous=true;}
                    let attr=match name {"a"|"link"=>Some("href"),"img"|"script"=>Some("src"),_=>None};
                    if let Some(key)=attr {
                        if let Some(value)=tag.attrs.iter().find(|a|&*a.name.local==key).map(|a|a.value.to_string()) {
                            if scan.refs.len()<REF_LIMIT {scan.refs.push((value,key=="href"));} else {scan.ambiguous=true;}
                        }
                    }
                    if tag.attrs.iter().any(|a| matches!(&*a.name.local,"srcset"|"style")) {scan.skipped+=1;}
                }
                match name {
                    "script"=>return TokenSinkResult::RawData(ScriptData),
                    "style"|"xmp"|"iframe"|"noembed"|"noframes"=>return TokenSinkResult::RawData(Rawtext),
                    "title"|"textarea"=>return TokenSinkResult::RawData(Rcdata),
                    _=>(),
                }
            }
            Token::TagToken(tag) if tag.kind==EndTag && &*tag.name=="template"=>scan.template=scan.template.saturating_sub(1),
            Token::ParseError(_) | Token::NullCharacterToken=>scan.ambiguous=true,
            _=>(),
        }
        TokenSinkResult::Continue
    }
}
// Resolve against the saved document only, then use the same path admission
// as the preview resource handler. Encoded separators, encoded dot segments,
// schemes, root-relative URLs and traversal outside the bundle remain unknown.
fn resolve(from:&str, reference:&str)->Option<String> {
    if reference.len()>512 || reference.starts_with('/') {return None;}
    // An empty HTML href points to the current document. CSS url() with an
    // empty value is rejected by the CSS parser before reaching this helper.
    let raw=reference.split(['?', '#']).next()?;
    if raw.is_empty() {
        return super::preview_path(&format!("fixture:/{from}"),"fixture:");
    }
    let mut parts=from.split('/').collect::<Vec<_>>();parts.pop()?;
    let components=raw.split('/').collect::<Vec<_>>();
    for (i,part) in components.iter().copied().enumerate() {
        match part {
            "" if i>0 && i+1==components.len() => (),
            ""=>return None,
            "."=>(),
            ".."=>{parts.pop()?;},
            _=>parts.push(part),
        }
        if parts.len()>16 {return None;}
    }
    let directory=raw.ends_with('/') || matches!(components.last(),Some(&".")|Some(&".."));
    let mut path=parts.join("/");
    if directory && !path.is_empty() {path.push('/');}
    super::preview_path(&format!("fixture:/{path}"),"fixture:")
}
fn scan(text:&str)->Option<Scan> {
    let input=BufferQueue::default();input.push_back(text.into());
    let tokenizer=Tokenizer::new(Sink::default(),Default::default());
    let _=tokenizer.feed(&input);tokenizer.end();
    let scan=tokenizer.sink.0.into_inner();
    (!scan.ambiguous && scan.template==0 && input.is_empty()).then_some(scan)
}
pub(super) fn inspect(resources:&BTreeMap<String,Resource>)->Hints {
    let mut out=Hints::default();let mut used=0usize;
    for (path,resource) in resources {
        let extension=path.rsplit_once('.').map(|(_,ext)|ext.to_ascii_lowercase());
        let html=matches!(extension.as_deref(),Some("html"|"htm"));
        let stylesheet=extension.as_deref()==Some("css");
        if !html && !stylesheet {continue;}
        if resource.bytes.len()>FILE_LIMIT || used.saturating_add(resource.bytes.len())>TOTAL_LIMIT {out.skipped+=1;continue;}
        used+=resource.bytes.len();
        let Some(text)=std::str::from_utf8(&resource.bytes).ok() else {out.skipped+=1;continue;};
        let refs = if html {
            let Some(scan)=scan(text) else {out.skipped+=1;continue;};
            out.checked+=1;out.unresolved+=scan.skipped;scan.refs
        } else {
            // The existing conservative CSS parser declines ambiguous syntax,
            // escapes and unsupported URLs; never guess a partial result.
            let Ok(refs)=css::site_dependencies(text) else {out.skipped+=1;continue;};
            out.checked_css+=1;refs.into_iter().map(|value|(value,false)).collect()
        };
        // A nested index may also be served at its slashless directory URL.
        // Relative references then use a different browser base than the saved
        // filename. Do not claim either target is missing or present.
        let slashless_alias = html && path.strip_suffix("/index.html")
            .is_some_and(|alias| !alias.is_empty() && !resources.contains_key(alias));
        for (reference, is_href) in refs {
            // Empty image/script src has element-specific fetch behavior and
            // must not be treated as a successfully loaded self-reference.
            if reference.is_empty() && !is_href {out.unresolved+=1;continue;}
            if slashless_alias && !reference.starts_with(['?', '#']) {
                out.unresolved+=1;
                continue;
            }
            let Some(target)=resolve(path,&reference) else {out.unresolved+=1;continue;};
            // A trailing slash denotes a directory even if a same-named
            // regular resource exists; match the preview resolver's behavior.
            let file = if target.is_empty() { "index.html" } else { &target };
            let exact = resources.contains_key(file);
            let index = format!("{}{}index.html", file, if file.ends_with('/') { "" } else { "/" });
            if !exact && !resources.contains_key(&index) {
                out.missing+=1;
                if out.details.len()<DETAIL_LIMIT {out.details.push((path.clone(),target));}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn resolves_only_local_plain_paths() {
        assert_eq!(resolve("pages/about.html","../images/a.png").as_deref(),Some("images/a.png"));
        assert!(resolve("index.html","../../secret").is_none());
        for path in ["https://example.com/x", "//example.com/x", "/root", "a%2Fb", "%2e%2e/x", "a%5cb", "%00", "bad%"] {assert!(resolve("index.html",path).is_none());}
        assert_eq!(resolve("index.html","a%20b?x#y").as_deref(),Some("a b"));
        assert_eq!(resolve("index.html","Caf%c3%A9/").as_deref(),Some("Café/"));
        assert_eq!(resolve("pages/about.html","?query").as_deref(),Some("pages/about.html"));
        assert_eq!(resolve("pages/about.html","#part").as_deref(),Some("pages/about.html"));
        assert_eq!(resolve("pages/about.html","../").as_deref(),Some(""));
        assert!(scan("<base href='/elsewhere'><img src='a.png'>").is_none());
        let checked=scan("<img src='yes.png'><!-- <img src='hidden.png'> --><script>\"<img src=x>\"</script><template><img src='z'></template>").unwrap();
        assert_eq!(checked.refs,vec![("yes.png".into(),false)]);
    }
    #[::core::prelude::v1::test]
    fn css_static_references_are_bounded_and_relative_to_stylesheet() {
        let mut files=BTreeMap::new();
        files.insert("css/main.css".into(),Resource {bytes:b"/* url(fake.png) */ @import 'base.css'; a{background:url(../img/missing.png)}".to_vec(),headers:String::new()});
        files.insert("css/base.css".into(),Resource {bytes:Vec::new(),headers:String::new()});
        files.insert("css/unsupported.css".into(),Resource {bytes:b"a{background:url(https://example.com/a)}".to_vec(),headers:String::new()});
        let result=inspect(&files);
        assert_eq!(result.checked_css,2);
        assert_eq!(result.skipped,1);
        assert_eq!(result.missing,1);
        assert_eq!(result.details,vec![("css/main.css".into(),"img/missing.png".into())]);
    }
    #[::core::prelude::v1::test]
    fn css_encoded_imports_and_urls_use_stylesheet_base_without_guessing() {
        let mut files=BTreeMap::new();
        files.insert("css/main.css".into(),Resource {bytes:b"@import 'theme%20base.css?v=1'; a{background:url(../img/Caf%c3%A9.png#p)} b{background:url(../img/missing%20file.png?v=2)} c{background:url(%2Foutside.png)}".to_vec(),headers:String::new()});
        files.insert("css/theme base.css".into(),Resource {bytes:Vec::new(),headers:String::new()});
        files.insert("img/Café.png".into(),Resource {bytes:vec![1],headers:String::new()});
        files.insert("css/ambiguous.css".into(),Resource {bytes:b"a{background:image-set('x.png' 1x)}".to_vec(),headers:String::new()});
        let hints=inspect(&files);
        assert_eq!(hints.checked_css,2);
        assert_eq!(hints.skipped,1);
        assert_eq!(hints.unresolved,1);
        assert_eq!(hints.missing,1);
        assert_eq!(hints.details,vec![("css/main.css".into(),"img/missing file.png".into())]);
    }
    #[::core::prelude::v1::test]
    fn empty_html_reference_is_current_document_not_an_unknown_target() {
        let mut files=BTreeMap::new();
        files.insert("index.html".into(),Resource {bytes:b"<a href=''>Current</a><a href='#part'>Part</a>".to_vec(),headers:String::new()});
        let hints=inspect(&files);
        assert_eq!(hints.checked,1);
        assert_eq!(hints.unresolved,0);
        assert_eq!(hints.missing,0);
        assert_eq!(resolve("index.html", "").as_deref(),Some("index.html"));
        assert!(css::site_dependencies("a{background:url('')}").is_err());
    }
    #[::core::prelude::v1::test]
    fn empty_src_is_not_reported_as_a_successful_self_reference() {
        let mut files=BTreeMap::new();
        files.insert("index.html".into(),Resource {bytes:b"<a href=''>self</a><img src=''><script src=''></script>".to_vec(),headers:String::new()});
        let hints=inspect(&files);
        assert_eq!(hints.checked,1);
        assert_eq!(hints.unresolved,2);
        assert_eq!(hints.missing,0);
    }
    #[::core::prelude::v1::test]
    fn trailing_slash_does_not_match_a_regular_file() {
        let mut files=BTreeMap::new();
        files.insert("index.html".into(),Resource {bytes:b"<a href='image.png/'>x</a>".to_vec(),headers:String::new()});
        files.insert("image.png".into(),Resource {bytes:vec![1],headers:String::new()});
        let result=inspect(&files);
        assert_eq!(result.missing,1);
    }
    #[::core::prelude::v1::test]
    fn encoded_directory_and_query_references_use_the_sealed_inventory() {
        let mut files=BTreeMap::new();
        files.insert("index.html".into(),Resource {bytes:b"<a href='Caf%c3%A9/?x#y'>cafe</a><a href='?x'>self</a><a href='missing%20file.html#x'>missing</a><a href='%2Foutside'>unknown</a>".to_vec(),headers:String::new()});
        files.insert("Café/index.html".into(),Resource {bytes:Vec::new(),headers:String::new()});
        let result=inspect(&files);
        assert_eq!(result.missing,1);
        assert_eq!(result.unresolved,1);
        assert_eq!(result.details,vec![("index.html".into(),"missing file.html".into())]);
    }
    #[::core::prelude::v1::test]
    fn slashless_directory_alias_does_not_guess_relative_targets() {
        let mut files=BTreeMap::new();
        files.insert("about/index.html".into(),Resource {bytes:b"<img src='img.png'><a href='#part'>self</a>".to_vec(),headers:String::new()});
        files.insert("about/img.png".into(),Resource {bytes:vec![1],headers:String::new()});
        let result=inspect(&files);
        assert_eq!(result.missing,0);
        assert_eq!(result.unresolved,1);
        // A same-named file takes precedence at the slashless route, so the
        // nested index then has only its saved-path/directory base.
        files.insert("about".into(),Resource {bytes:vec![1],headers:String::new()});
        let result=inspect(&files);
        assert_eq!(result.unresolved,0);
    }
    #[::core::prelude::v1::test]
    fn inventory_reports_only_absent_local_targets_and_caps_details() {
        let mut files=BTreeMap::new();
        let body=format!("<a href='docs/'>ok</a>{}","<img src='missing.png'>".repeat(25));
        files.insert("index.html".into(),Resource {bytes:body.into_bytes(),headers:String::new()});
        files.insert("docs/index.html".into(),Resource {bytes:Vec::new(),headers:String::new()});
        let result=inspect(&files);
        assert_eq!(result.checked,2);
        assert_eq!(result.missing,25);
        assert_eq!(result.details.len(),20);
        assert!(result.details.iter().all(|(from,to)|from=="index.html" && to=="missing.png"));
    }
}
