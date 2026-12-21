//! Index authored Markdown headings and resolve images only from the verified document directory.
use super::*;
use gpui_kit::base::text::markdown_ast::Node;
use musebench_platform::ordinary_profile::{OrdinaryProfile, OrdinaryProjectDocuments};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use url::Url;

#[derive(Default)]
pub(super) struct Gallery {
    pictures: BTreeMap<String, Arc<pictures::Picture>>,
    references: BTreeMap<String, String>,
    pub(super) headings: Vec<Heading>,
    pub(super) more_headings: bool,
}

pub(super) struct Heading {
    pub(super) line: usize,
    pub(super) label: String,
}

fn heading_label(node: &Node) -> String {
    // Read visible inline text only. In particular, URLs, titles and raw HTML
    // from authored links are never interpreted as navigation destinations.
    let mut nodes = vec![node];
    let mut label = String::new();
    let mut remaining = 72;
    while let Some(part) = nodes.pop() {
        let text = match part {
            Node::Text(t) => t.value.as_str(),
            Node::InlineCode(t) => t.value.as_str(),
            Node::Image(t) => t.alt.as_str(),
            Node::ImageReference(t) => t.alt.as_str(),
            Node::Break(_) => " ",
            _ => {
                if let Some(children) = part.children() { nodes.extend(children.iter().rev()); }
                continue;
            }
        };
        for c in text.chars() {
            if remaining == 0 {
                label.push('…');
                return label;
            }
            if c.is_control() || c.is_whitespace()
                || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
            {
                if label.is_empty() || label.ends_with(' ') { continue; }
                label.push(' ');
            } else {
                label.push(c);
            }
            remaining -= 1;
        }
    }
    if label.is_empty() { "Untitled heading".to_owned() } else { label }
}
impl Gallery {
    pub(super) fn picture(&self, node: &Node) -> Option<&Arc<pictures::Picture>> {
        match node {
            Node::Image(image) => self.pictures.get(&image.url),
            Node::ImageReference(image) => self
                .references
                .get(&image.identifier)
                .and_then(|url| self.pictures.get(url)),
            _ => None,
        }
    }
    fn scan(&mut self, text: &str, budget: &Deadline) -> Result<Vec<String>, &'static str> {
        let tree = markdown::to_mdast(text, &markdown::ParseOptions::gfm())
            .map_err(|_| "Could not index Markdown headings and images.")?;
        let mut nodes = vec![&tree];
        let mut destinations = Vec::new();
        let mut used = BTreeSet::new();
        while let Some(node) = nodes.pop() {
            budget.check()?;
            match node {
                Node::Heading(v) => {
                    if self.headings.len() >= 512 {
                        self.more_headings = true;
                    } else if let Some(position) = v.position.as_ref() {
                        self.headings.push(Heading {
                            line: position.start.line,
                            label: format!("H{} · {}", v.depth, heading_label(node)),
                        });
                    }
                }
                Node::Definition(v) if self.references.len() < 4096 => {
                    self.references
                        .entry(v.identifier.clone())
                        .or_insert_with(|| v.url.clone());
                }
                Node::Image(v)
                    if destinations.len() < 200 && used.insert((false, v.url.as_str())) =>
                {
                    destinations.push((false, v.url.as_str()))
                }
                Node::ImageReference(v)
                    if destinations.len() < 200 && used.insert((true, v.identifier.as_str())) =>
                {
                    destinations.push((true, v.identifier.as_str()))
                }
                _ => {}
            }
            if let Some(children) = node.children() {
                nodes.extend(children.iter().rev());
            }
        }
        Ok(destinations
            .into_iter()
            .filter_map(|(reference, v)| {
                if reference {
                    self.references.get(v).cloned()
                } else {
                    Some(v.to_owned())
                }
            })
            .collect())
    }
}
fn resource_path(url: &str) -> Option<String> {
    // A never-navigated base reproduces URL relative-path normalization. The
    // live authority is the retained parent directory, independently rechecked for each read.
    const BASE: &str = "musebench-files://document/relative/";
    if url.is_empty()
        || url.len() > 4096
        || url.starts_with(['/', '\\', '#', '?'])
        || Url::parse(url).is_ok()
    {
        return None;
    }
    let parsed = Url::parse(BASE).ok()?.join(url).ok()?;
    let path =
        crate::retained_site_preview::preview_path(parsed.as_str(), BASE.trim_end_matches('/'))?;
    if parsed.query().is_some_and(|q|!q.is_empty()) || !musebench_platform::services::html_resource_mime(&path).is_some_and(|mime|mime.starts_with("image/")) {
        return None;
    }
    Some(path)
}
pub(super) type Owner = Arc<Mutex<OrdinaryProjectDocuments>>;

 // This runs on the preview worker. Do not let contention outlive its
 // cancellation token or deadline while waiting for another owner operation.
 fn lock_before_deadline<'a, T>(owner: &'a Mutex<T>, budget: &Deadline)
     -> Result<std::sync::MutexGuard<'a, T>, &'static str>
 {
     loop {
         budget.check()?;
         match owner.try_lock() {
             Ok(guard) => { budget.check()?; return Ok(guard); }
             Err(std::sync::TryLockError::Poisoned(_)) => return Err(project::STALE),
             Err(std::sync::TryLockError::WouldBlock) => {
                 std::thread::sleep(std::time::Duration::from_millis(5)
                     .min(budget.until.saturating_duration_since(Instant::now())));
             }
         }
     }
 }


pub(super) fn prepare(
    doc: &Snapshot,
    profile: Arc<OrdinaryProfile>,
    selected: Option<(String, String)>,
    folder: Option<Owner>,
    budget: &Deadline,
) -> Result<(), &'static str> {
    let Content::Text(text) = &doc.content else {
        return Ok(());
    };
    let Some(held) = text.held.as_ref() else {
        return Ok(());
    };
    if text.images.get().is_some() {
        return Ok(());
    }
    let mut assets = Gallery::default();
    let urls = assets.scan(&text.source, budget)?;
    // A heading-only document never acquires folder access. Filter external
    // and unrecognized image references before requesting an owner, too.
    if !urls.iter().any(|url| resource_path(url).is_some()) {
        budget.check()?;
        let _ = text.images.set(Arc::new(assets));
        return Ok(());
    }
    let owner = match (folder, selected) {
        (Some(owner), _) => Some(owner),
        (None, Some((project, task))) => OrdinaryProjectDocuments::for_chosen_markdown(
            profile,
            &project,
            &task,
            held,
            budget.until,
        )
        .ok()
        .map(|owner| Arc::new(Mutex::new(owner))),
        _ => None,
    };
    if let Some(owner) = owner {
        let owner = lock_before_deadline(&owner, budget)?;
        owner
            .verify_markdown_file(held, &doc.name, budget.until)
            .map_err(|_| project::STALE)?;
        let mut bytes_left = 64 * 1024 * 1024_usize;
        let mut pixels_left = 24 * 1024 * 1024_u64;
        let mut unique = BTreeMap::<String, Arc<pictures::Picture>>::new();
        for url in urls {
            budget.check()?;
            let Some(path) = resource_path(&url) else {
                continue;
            };
            if let Some(picture) = unique.get(&path) {
                assets.pictures.insert(url, picture.clone());
                continue;
            }
            if pixels_left == 0 || bytes_left == 0 {
                break;
            }
            let Ok(bytes) = owner.markdown_image(held, &doc.name, &path, budget.until) else {
                continue;
            };
            if bytes.len() > bytes_left {
                continue;
            }
            bytes_left -= bytes.len();
            let Some((_, ext)) = path.rsplit_once('.') else {
                continue;
            };
            let Ok(picture) = pictures::Picture::open_limited(
                &bytes,
                &ext.to_ascii_lowercase(),
                budget,
                pixels_left,
            ) else {
                continue;
            };
            pixels_left -= picture.decoded_pixels();
            let picture = Arc::new(picture);
            unique.insert(path, picture.clone());
            assets.pictures.insert(url, picture);
        }
        owner
            .verify_markdown_file(held, &doc.name, budget.until)
            .map_err(|_| project::STALE)?;
    }
    budget.check()?;
    let _ = text.images.set(Arc::new(assets));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn owner_lock_observes_closed_preview() {
        let owner = Mutex::new(());
        let _held = owner.lock().unwrap();
        let live = Arc::new(AtomicBool::new(false));
        let deadline = Deadline::new(live);
        assert_eq!(lock_before_deadline(&owner, &deadline).err(), Some("Preview closed."));
    }

    #[::core::prelude::v1::test]
    fn resolves_gfm_images_and_limits_normalized_paths_to_the_document() {
        let mut gallery = Gallery::default();
        let deadline = Deadline::new(Arc::new(AtomicBool::new(true)));
        let source = "![direct](plot.png) ![ref][CHART]\n\n[Chart]: imgs/chart%20one.svg\n\n![ignored](https://example.invalid/x.png)\n\n    ![code](fake.png)\n";
        assert_eq!(
            gallery.scan(source, &deadline).unwrap(),
            [
                "plot.png",
                "imgs/chart%20one.svg",
                "https://example.invalid/x.png"
            ]
        );
        assert_eq!(
            resource_path("./imgs/chart%20one.svg#id").as_deref(),
            Some("imgs/chart one.svg")
        );
        for invalid in [
            "../plot.png",
            "%2e%2e/plot.png",
            "/plot.png",
            "//host/image.png",
            "https://example.invalid/x.png",
            "data:image/png,unused",
            "a%2fb.png",
            "chart.png?version=1",
            "secret.json",
            "a%5cb.png",
        ] {
            assert!(resource_path(invalid).is_none(), "{invalid}");
        }
    }
}
