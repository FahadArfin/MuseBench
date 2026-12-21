// Display-only names. Never open a path from a declaration or render a
// command, prompt, argument, or environment value as a capability label.
fn content_names<'a>(
    source: &str, kind: &str, entries: impl Iterator<Item = Option<&'a str>>,
) -> Vec<String> {
    let mut names = std::collections::BTreeSet::<&str>::new();
    let mut omitted = 0;
    for entry in entries {
        if let Some(name) = entry.filter(|name| safe_name(name)
            && (names.len() < 50 || names.contains(*name)))
        {
            names.insert(name);
        } else {
            omitted += 1;
        }
    }
    let mut lines = Vec::new();
    if !names.is_empty() {
        let names = names.into_iter().collect::<Vec<_>>().join(", ");
        lines.push(format!("{source} {kind} · {names}"));
    }
    if omitted != 0 { lines.push(format!("{source} {kind} omitted for privacy or display limits ({omitted})")); }
    lines
}

pub(super) fn declared_contents(groups: &Value, source: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for kind in ["skills", "commands", "agents"] {
        let Some(entries) = groups[kind].as_array() else { continue };
        lines.extend(content_names(source, kind, entries.iter().map(|entry| {
            entry.as_str().or_else(|| entry.get("id").or_else(|| entry.get("name"))?.as_str())
        })));
    }
    lines
}

pub(super) fn packaged_contents<'a>(files: impl Iterator<Item = &'a str> + Clone) -> Vec<String> {
    let mut lines = Vec::new();
    for (kind, prefix, suffix) in [
        ("skills", "skills/", "/SKILL.md"),
        ("commands", "commands/", ".md"),
        ("agents", "agents/", ".md"),
    ] {
        let names = files.clone().filter_map(|path| path.strip_prefix(prefix)?.strip_suffix(suffix));
        lines.extend(content_names("Possible", kind, names.map(Some)));
    }
    if !lines.is_empty() {
        lines.insert(0, "Bundled Markdown files alone do not confirm availability.".into());
    }
    lines
}

impl PluginInventory {
    // Run only during a background directory inspection. Read the fixed
    // native manifest through its existing lease, with the usual JSON limits.
    pub(super) fn index_contents(&self, until: Instant) {
        for (id, package) in &self.packages {
            if Instant::now() >= until { break; }
            package.contents.get_or_init(|| {
                let mut lines = Vec::new();
                if package.record["manifest_family"].is_null()
                    || matches!(package.record["manifest_family"].as_str(), Some("muse" | "native"))
                {
                    let path = ".muse-plugin/plugin.json";
                    if package.files.contains_key(path) {
                        match self.source_json(id, path) {
                            Ok(doc) if (doc.get("id").is_some() || doc.get("name").is_some())
                                && ["id", "name"].iter().all(|key|
                                    doc.get(*key).is_none_or(|v| v.as_str() == Some(id.as_str()))) =>
                                lines.extend(declared_contents(&doc["capabilities"], "Manifest")),
                            _ => lines.push("Manifest declarations could not be matched to this package.".into()),
                        }
                    }
                }
                lines.extend(packaged_contents(package.files.keys().map(String::as_str)));
                lines
            });
        }
    }
}
