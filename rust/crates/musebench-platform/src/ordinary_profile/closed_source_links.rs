// Resolve only names in the bounded set of already authenticated files.
// A module specifier is a lookup key, never a path passed to the OS.
use super::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_LINKS: usize = 16_384;
include!("closed_source_quick_info.rs");
type Names = BTreeMap<String, Binding>;
type Files = BTreeMap<String, Module>;

#[derive(Default)]
pub(super) struct Index {
    collect_bases: bool,
    files: Files,
    count: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Lookup { Links, Info, Implementations }

struct Module {
    bases: Vec<BaseClause>,
    source: Arc<Source>,
    text: String,
    declarations: BTreeMap<String, usize>,
    imports: Names,
    exports: Names,
    stars: BTreeSet<String>,
    // Do not count import/export syntax again as an ordinary use.
    specifiers: BTreeSet<usize>,
}

struct Binding {
    from: Option<String>,
    name: String,
    at: usize,
    // Only "export default local" has a synthetic public name where the
    // position in the original source spells the local identifier.
    local_spelling: bool,
}

#[derive(Clone, Copy)]
struct Token<'a> {
    word: &'a str,
    at: usize,
    depth: usize,
    ident: bool,
}

fn insert(names: &mut Names, key: Token<'_>, name: &str, from: Option<&str>) {
    if !key.ident || key.word.len() > 400 || name.len() > 400 { return; }
    let binding = Binding { name: name.to_owned(), from: from.map(str::to_owned), at: key.at,
        local_spelling: false };
    // Duplicate bindings are ambiguous, even if their spellings coincide.
    names.entry(key.word.to_owned()).and_modify(|b| b.name.clear()).or_insert(binding);
}

fn specifier(token: &str) -> Option<&str> {
    let quote = token.chars().next()?;
    if !matches!(quote, '\'' | '"') || token.len() > 512 { return None; }
    let path = token.strip_prefix(quote)?.strip_suffix(quote)?;
    if !(path.starts_with("./") || path.starts_with("../"))
        || path.contains(['\\', ':', '?', '#', '%']) || path.chars().any(char::is_control)
    { return None; }
    Some(path)
}

fn parse(tokens: &[Token<'_>], imports: &mut Names, exports: &mut Names,
    stars: &mut BTreeSet<String>, specifiers: &mut BTreeSet<usize>) {
    let import = tokens[0].word == "import";
    let mut i = 1;
    let word = |i: usize| tokens.get(i).map_or("", |t| t.word);
    if word(i) == "type" && (import || matches!(word(i + 1), "{" | "*")) { i += 1; }
    let mut default = None;
    if import && tokens.get(i).is_some_and(|t| t.ident) {
        default = Some(tokens[i]);
        i += 1;
        if word(i) == "," { i += 1; }
    }
    if word(i) == "*" {
        // An unknown target is deliberately retained as an empty key. It
        // cannot be followed, and may mask another wildcard's declaration.
        if word(i + 1) == "as" && word(i + 3) == "from" {
            let alias = tokens[i + 2];
            let path = Some(specifier(word(i + 4)).unwrap_or(""));
            specifiers.insert(alias.at);
            if let Some(local) = default {
                specifiers.insert(local.at);
                insert(imports, local, "default", path);
            }
            insert(if import { imports } else { exports }, alias, "*", path);
        } else if !import && word(i + 1) == "from" {
            stars.insert(specifier(word(i + 2)).unwrap_or("").to_owned());
        }
        return;
    }
    if !import && word(i) != "{" {
        let is_default = word(i) == "default";
        if is_default { i += 1; }
        while matches!(word(i), "declare" | "abstract" | "async") { i += 1; }
        if matches!(word(i), "const" | "let" | "var" | "function" | "class" |
            "interface" | "type" | "enum" | "namespace")
        {
            i += 1;
            if word(i) == "*" { i += 1; }
        } else if !is_default || !matches!(word(i + 1), "" | ";") {
            return;
        }
        if let Some(&name) = tokens.get(i).filter(|t| t.ident) {
            let key = if is_default { Token { word: "default", ..name } } else { name };
            insert(exports, key, name.word, None);
            if is_default {
                if let Some(binding) = exports.get_mut("default") { binding.local_spelling = true; }
            }
            specifiers.insert(name.at);
        }
        return;
    }
    let mut pairs = Vec::new();
    if word(i) == "{" {
        i += 1;
        while word(i) != "}" {
            if word(i) == "type" && tokens.get(i + 1).is_some_and(|t| t.ident && t.word != "as") {
                i += 1;
            }
            let Some(&original) = tokens.get(i).filter(|t| t.ident) else { return };
            i += 1;
            let alias = if word(i) == "as" {
                i += 1;
                let Some(&alias) = tokens.get(i).filter(|t| t.ident) else { return };
                i += 1;
                alias
            } else { original };
            pairs.push((original, alias));
            if word(i) == "," { i += 1; } else if word(i) != "}" { return; }
        }
        i += 1;
    }
    let path = if word(i) == "from" {
        Some(specifier(word(i + 1)).unwrap_or(""))
    } else if import { return; } else { None };
    if let Some(local) = default {
        specifiers.insert(local.at);
        insert(imports, local, "default", path);
    }
    for (original, alias) in pairs {
        specifiers.insert(original.at);
        specifiers.insert(alias.at);
        if import { insert(imports, alias, original.word, path); }
        else { insert(exports, alias, original.word, path); }
    }
}

// A top-level constant can retain a namespace or select named exports from
// an awaited module. Never evaluate a specifier or follow a computed path.
fn awaited_bindings<'a>(text: &str, tokens: &[Token<'a>]) -> Option<(&'a str, Vec<(Token<'a>, Token<'a>)>)> {
    if tokens.get(1)?.word != "{" && tokens.get(3)?.word != "await" { return None; }
    let mut bindings = Vec::new();
    let mut i = 1;
    let word = |at: usize| tokens.get(at).map(|t| t.word);
    if word(i) == Some("{") {
        i += 1;
        while word(i) != Some("}") {
            let public = *tokens.get(i).filter(|t| t.ident && t.depth == 1)?;
            i += 1;
            let local = if word(i) == Some(":") {
                i += 1;
                let alias = *tokens.get(i).filter(|t| t.ident && t.depth == 1)?;
                i += 1;
                alias
            } else {
                public
            };
            bindings.push((public, local));
            match word(i)? {
                "," => i += 1,
                "}" => break,
                _ => return None,
            }
        }
        i += 1;
    } else {
        let local = *tokens.get(i).filter(|t| t.ident && t.depth == 0)?;
        bindings.push((Token { word: "*", ..local }, local));
        i += 1;
    }
    if word(i)? != "=" || word(i + 1)? != "await" || word(i + 2)? != "import"
        || word(i + 3)? != "(" || word(i + 5)? != ")"
    { return None; }
    let path = specifier(word(i + 4)?)?;
    let end = tokens[i + 5].at + 1;
    // Require a complete initializer. In particular, a chained .then(),
    // fallback or type assertion may change the value of the binding.
    if let Some(next) = tokens.get(i + 6) {
        if next.word != ";" && next.word != ","
            && !(next.ident && !matches!(next.word, "as" | "satisfies" | "in" | "instanceof")
                && text.get(end..next.at)?.contains(['\n', '\r']))
        { return None; }
    } else if tokens.len() == 512 && !text.get(end..)?.trim().is_empty() {
        return None;
    }
    Some((path, bindings))
}

fn target<'a>(files: &'a Files, base: &str, path: &str) -> Option<&'a Module> {
    if !(path.starts_with("./") || path.starts_with("../")) { return None; }
    let mut parts = base.split('/').collect::<Vec<_>>();
    parts.pop()?;
    for part in path.split('/') {
        match part {
            "." => {}
            ".." => { parts.pop()?; }
            "" => return None,
            _ => parts.push(part),
        }
    }
    let key = parts.join("/");
    if let Some(m) = files.get(&key) { return Some(m); }
    let (stem, extensions): (&str, &[&str]) = match key.rsplit_once('.') {
        Some((s, "js" | "jsx")) => (s, &["ts", "tsx"]),
        Some((s, "mjs")) => (s, &["mts"]),
        Some((s, "cjs")) => (s, &["cts"]),
        _ => (key.as_str(), &["js","jsx","ts","tsx","mjs","cjs","mts","cts"]),
    };
    let mut found = None;
    for suffix in ["", "/index"] {
        for ext in extensions {
            if let Some(candidate) = files.get(&format!("{stem}{suffix}.{ext}")) {
                if found.is_some() { return None; }
                found = Some(candidate);
            }
        }
        if stem != key { break; }
    }
    found
}

include!("closed_source_resolver.rs");
include!("closed_source_heritage.rs");

impl Index {
    pub(super) fn new(lookup: Lookup) -> Self {
        Self { collect_bases: lookup == Lookup::Implementations, ..Self::default() }
    }

    pub(super) fn add(&mut self, source: Arc<Source>, text: &str, deadline: Instant) -> bool {
        let mut tokens: Vec<Token<'_>> = Vec::new();
        let mut declarations = BTreeMap::new();
        let ok = identifiers::walk(text, None, deadline, &mut |a,b,depth,decl| {
            if depth > 1 { return true; }
            let word = &text[a..b];
            // Imported bindings are handled by the explicit relative-import
            // table. A package import or an arrow parameter is not a root.
            if depth == 0 && decl == Some(true) && word.len() <= 400
                && tokens.last().is_some_and(|t| matches!(t.word, "const" | "let" | "var"
                    | "using" | "function" | "class" | "interface" | "type" | "enum"
                    | "namespace" | "module" | "*" | ","))
                && !tokens.len().checked_sub(2).and_then(|i| tokens.get(i))
                    .is_some_and(|t| t.word == "import")
            {
                declarations.entry(word.to_owned()).or_insert(a);
            }
            tokens.push(Token { word, at: a, depth, ident: decl.is_some() });
            tokens.len() <= 50_000
        });
        if !ok { return false; }
        let mut imports = Names::new();
        let mut exports = Names::new();
        let mut stars = BTreeSet::new();
        let mut specifiers = BTreeSet::new();
        let mut bases = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            if i % 256 == 0 && Instant::now() >= deadline { return false; }
            if self.collect_bases && t.depth == 0 && matches!(t.word, "class" | "interface") && tokens.get(i + 1)
                .is_some_and(|name| declarations.get(name.word) == Some(&name.at))
            {
                if let Some(clauses) = base_clauses(&tokens[i..tokens.len().min(i + 512)]) {
                    bases.extend(clauses);
                    if self.count + bases.len() > MAX_LINKS { return false; }
                }
            }
            if t.depth == 0 && t.word == "const" && (i == 0 || tokens[i - 1].word != ".") {
                if let Some((path, bindings)) = awaited_bindings(text, &tokens[i..tokens.len().min(i + 512)]) {
                    for (public, local) in bindings {
                        if declarations.get(local.word) == Some(&local.at) {
                            declarations.remove(local.word);
                        }
                        specifiers.insert(public.at);
                        specifiers.insert(local.at);
                        insert(&mut imports, local, public.word, Some(path));
                        if i > 0 && tokens[i - 1].word == "export" && public.word != "*" {
                            insert(&mut exports, local, local.word, None);
                        }
                    }
                }
            }
            if t.depth == 0 && matches!(t.word, "import" | "export")
                && (i == 0 || tokens[i - 1].word != ".")
            {
                parse(&tokens[i..tokens.len().min(i + 512)], &mut imports, &mut exports,
                    &mut stars, &mut specifiers);
            }
        }
        self.count += imports.len() + exports.len() + declarations.len() + stars.len() + bases.len();
        if self.count > MAX_LINKS { return false; }
        self.files.insert(source.path.clone(), Module {
            source, text: text.to_owned(), bases, declarations, imports, exports, stars, specifiers,
        });
        true
    }

    pub(super) fn finish(&self, origin: &str, hash: &str, query: &str, page: &mut ProjectSourcePage,
        cancel: &AtomicBool, deadline: Instant, lookup: Lookup) -> Result<()>
    {
        let Some(file) = self.files.get(origin) else {
            page.link_note = Some("The selected file was outside the scanned source set");
            return Ok(());
        };
        if file.source.hash != hash { return Err(Unsupported); }
        let mut resolver = Resolver::new(&self.files, cancel, deadline);
        let resolution = resolver.origin(file, query);
        if resolver.stopped() { page.truncated = true; return Ok(()); }
        let (root, symbol) = match resolution {
            Resolution::Found(_, "*") => {
                page.link_note = Some("Select a namespace member such as Tools.format");
                return Ok(());
            }
            Resolution::Found(root, symbol) => (root, symbol),
            Resolution::Conflict => {
                page.link_note = Some("Multiple declarations provide this name. Select a more specific import");
                return Ok(());
            }
            Resolution::Unverified => {
                page.link_note = Some("The import chain could not be verified in the scanned files");
                return Ok(());
            }
            Resolution::NoneFound => return Ok(()),
        };
        let Some(&at) = root.declarations.get(symbol) else { return Ok(()) };
        if lookup == Lookup::Info {
            if page.truncated {
                page.link_note = Some("The scan was incomplete. A unique declaration could not be verified");
                return Ok(());
            }
            match declaration_info(&root.text, at, symbol, cancel, deadline) {
                Ok(info) => {
                    push(page, root, at, symbol, "Declaration");
                    if page.hits.len() == 1 {
                        page.initializer_shape = syntax::initializer_shape(
                            &root.source.path, &root.text, at, symbol, cancel, deadline,
                        );
                        page.quick_info = Some(info);
                    }
                }
                Err(reason) => page.link_note = Some(reason),
            }
            return Ok(());
        }
        if lookup == Lookup::Implementations {
            for (module, name) in resolver.indirect_classes(root, symbol) {
                if page.hits.len() == MAX_RESULTS { page.truncated = true; return Ok(()); }
                if let Some(&offset) = module.declarations.get(name) {
                    push(page, module, offset, name, "Possible indirect implementation");
                }
            }
        } else {
            push(page, root, at, symbol, "Declaration");
        }
        let mut uses = Vec::new();
        for module in self.files.values() {
            if cancel.load(MemoryOrder::Acquire) { return Err(Stale); }
            if resolver.stopped() { page.truncated = true; break; }
            let mut names = BTreeSet::new();
            let mut namespaces = BTreeMap::new();
            if std::ptr::eq(module, root) { names.insert(symbol); }
            for (alias, binding) in &module.imports {
                if resolver.stopped() { page.truncated = true; break; }
                let answer = resolver.find(module, alias, false);
                if let Resolution::Found(namespace, "*") = answer {
                    namespaces.insert(alias.as_str(), namespace);
                } else if answer.matches(root, symbol) {
                    if page.hits.len() == MAX_RESULTS { page.truncated = true; break; }
                    if lookup != Lookup::Implementations { push(page, module, binding.at, alias, "Import"); }
                    names.insert(alias.as_str());
                }
            }
            for (alias, binding) in &module.exports {
                if lookup == Lookup::Implementations { break; }
                if resolver.stopped() { page.truncated = true; break; }
                if binding.from.is_none() && (module.declarations.get(&binding.name) == Some(&binding.at)
                    || module.imports.get(&binding.name).is_some_and(|import| import.at == binding.at)) {
                    continue;
                }
                if resolver.find(module, alias, true).matches(root, symbol) {
                    if page.hits.len() == MAX_RESULTS { page.truncated = true; break; }
                    let role = if binding.from.is_some() || module.imports.contains_key(&binding.name) {
                        "Re-export"
                    } else { "Export" };
                    let spelling = if binding.local_spelling { binding.name.as_str() } else { alias.as_str() };
                    push(page, module, binding.at, spelling, role);
                }
            }
            if (names.is_empty() && namespaces.is_empty()) || uses.len() == MAX_RESULTS { continue; }
            let mut receiver: Option<(&Module, usize, usize)> = None;
            let complete = identifiers::walk(&module.text, None, deadline, &mut |a,b,_,decl| {
                if decl.is_none() { return true; }
                let word = &module.text[a..b];
                let before = module.text[..a].trim_end();
                let member = before.ends_with('.') && !before.ends_with("...");
                let previous = receiver.take();
                if module.specifiers.contains(&a) || (std::ptr::eq(module, root) && a == at) {
                    return true;
                }
                if member {
                    // Match NS.x and NS?.x. A property called x on any
                    // unrelated object is not a use of a named import x.
                    let Some((namespace, start, end)) = previous else { return true };
                    if !matches!(module.text[end..a].trim(), "." | "?.") { return true; }
                    if !resolver.find(namespace, word, true).matches(root, symbol) {
                        return !resolver.stopped();
                    }
                    // Keep a plain NS.name selectable for another linked
                    // lookup. Optional chains or wrapped lines reveal name.
                    let begin = if end + 1 == a { start } else { a };
                    uses.push((module, begin, &module.text[begin..b], "Possible namespace reference"));
                } else {
                    receiver = namespaces.get(word).map(|m| (*m, a, b));
                    if !names.contains(word) { return true; }
                    uses.push((module, a, word, "Possible reference"));
                }
                uses.len() < MAX_RESULTS && !cancel.load(MemoryOrder::Acquire)
            });
            if !complete { page.truncated = true; }
        }
        for (module, a, word, role) in uses {
            if page.hits.len() == MAX_RESULTS || Instant::now() >= deadline { page.truncated = true; break; }
            push(page, module, a, word, role);
        }
        if resolver.stopped() { page.truncated = true; }
        Ok(())
    }
}

fn push(page: &mut ProjectSourcePage, module: &Module, at: usize, name: &str, role: &'static str) {
    if module.text.get(at..at + name.len()) != Some(name) { return; }
    let before = &module.text[..at];
    let line = before.bytes().filter(|&c| c == b'\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    let column = before[start..].encode_utf16().count() + 1;
    let length = name.encode_utf16().count();
    let row = module.text[start..].split('\n').next().unwrap_or_default().trim_end_matches('\r');
    page.hits.push(ProjectSourceHit {
        path: module.source.path.clone(), hash: module.source.hash.clone(),
        line, column, length, preview: excerpt(row, at - start, at - start + name.len()),
        definition: role == "Declaration", linked: Some((role, name.to_owned())),
        source: module.source.clone(), position: (line, column, length),
    });
}

#[cfg(test)]
#[test]
fn follows_awaited_relative_bindings_only_for_direct_initializers() {
    fn names(text: &str) -> Vec<(String, String)> {
        let mut tokens = Vec::new();
        let until = Instant::now() + std::time::Duration::from_secs(2);
        assert!(identifiers::walk(text, None, until, &mut |a,b,depth,decl| {
            tokens.push(Token { word: &text[a..b], at: a, depth, ident: decl.is_some() });
            true
        }));
        awaited_bindings(text, &tokens).map_or_else(Vec::new, |(_, bindings)| {
            bindings.into_iter().map(|(public, local)| (public.word.to_owned(), local.word.to_owned())).collect()
        })
    }
    assert_eq!(names("const Tools = await import('./view');"), [("*".into(), "Tools".into())]);
    assert_eq!(names("const {draw: render, color,} = await import('../view')\nexport {render}"),
        [("draw".into(), "render".into()), ("color".into(), "color".into())]);
    for text in [
        "const fs = await import('fs')",
        "const a = await import(path)",
        "const a = import('./view')",
        "const a = await import('./view').then(f)",
        "const a = await import('./view')\n  .then(f)",
        "const {draw = fallback} = await import('./view')",
        "const {draw, ...rest} = await import('./view')",
    ] {
        assert!(names(text).is_empty(), "{text}");
    }
}
