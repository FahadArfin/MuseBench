//! This index is made from already sealed Sites responses. A UI action can
//! choose a numbered entry, never supply a new URL or filesystem path.
use super::*;

struct Page {
    path: String,
    url: String,
}

#[derive(Default)]
pub(super) struct SitePages {
    entries: Vec<Page>,
    observed: Option<u64>,
    current: Option<usize>,
}

impl SitePages {
    pub(super) fn new(spec: &PreviewSpec) -> Self {
        if !matches!(&spec.owner, PreviewOwner::Ordinary(_)) {
            return Self::default();
        }
        let Some(base) = origin(&spec.url) else {
            return Self::default();
        };
        Self::from_sealed(base, &spec.resources)
    }

    fn from_sealed(base: &str, resources: &BTreeMap<String, Resource>) -> Self {
        let mut entries = Vec::new();
        for (path, resource) in resources {
            if !path.rsplit_once('.').is_some_and(|(_, ext)| {
                ext.eq_ignore_ascii_case("htm") || ext.eq_ignore_ascii_case("html")
            }) || !resource.headers.lines().any(|line| {
                line.strip_prefix("content-type: ")
                    .and_then(|value| value.split(';').next())
                    .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/html"))
            }) {
                continue;
            }
            let encoded = path
                .split('/')
                .map(html::percent_name)
                .collect::<Vec<_>>()
                .join("/");
            let url = format!("{base}/{encoded}");
            if origin(&url) == Some(base)
                && preview_path(&url, base).as_deref() == Some(path.as_str())
            {
                entries.push(Page {
                    path: path.clone(),
                    url,
                });
            }
        }
        entries.sort_by(|a, b| {
            (a.path != "index.html")
                .cmp(&(b.path != "index.html"))
                .then_with(|| a.path.encode_utf16().cmp(b.path.encode_utf16()))
        });
        Self {
            entries,
            ..Default::default()
        }
    }

    fn resolve(&self, source: &str, base: &str) -> Option<usize> {
        let path = preview_path(source, base)?;
        let index = |path: &str| self.entries.iter().position(|page| page.path == path);
        if path.is_empty() {
            return index("index.html");
        }
        index(&path).or_else(|| index(&format!("{}/index.html", path.trim_end_matches('/'))))
    }
}

impl SitePreview {
    pub(crate) fn site_pages(&self) -> impl ExactSizeIterator<Item = &str> {
        self.site_pages
            .entries
            .iter()
            .map(|item| item.path.as_str())
    }

    pub(crate) fn selected_site_page(&self) -> Option<usize> {
        self.site_pages.current
    }

    pub(crate) fn refresh_site_page(&mut self) -> bool {
        if self.site_pages.entries.is_empty()
            || self.closing
            || !self.live.get()
            || !self.owner_live()
        {
            return false;
        }
        let (navigation, completed) = self.navigation.get();
        if !completed {
            self.site_pages.observed = None;
            return self.site_pages.current.take().is_some();
        }
        if self.site_pages.observed == Some(navigation) {
            return false;
        }
        let Some(controller) = self.controller.as_ref() else {
            return false;
        };
        let Some(base) = origin(&self.url) else {
            return false;
        };
        let mut source = PWSTR::null();
        let resolved = unsafe {
            if controller
                .CoreWebView2()
                .and_then(|web| web.Source(&mut source))
                .is_err()
            {
                return self.site_pages.current.take().is_some();
            }
            self.site_pages.resolve(&take_pwstr(source), base)
        };
        self.site_pages.observed = Some(navigation);
        let changed = self.site_pages.current != resolved;
        self.site_pages.current = resolved;
        changed
    }

    pub(crate) fn open_site_page(&self, index: usize) -> Result<(), ()> {
        let page = self.site_pages.entries.get(index).ok_or(())?;
        if !matches!(&self.spec.owner, PreviewOwner::Ordinary(_))
            || self.closing
            || self.failed
            || !self.live.get()
            || !self.owner_live()
            || origin(&self.url) != origin(&page.url)
        {
            return Err(());
        }
        self.spec.owner.revalidate().map_err(|_| ())?;
        let controller = self.controller.as_ref().ok_or(())?;
        unsafe {
            controller
                .CoreWebView2()
                .and_then(|web| web.Navigate(&HSTRING::from(&page.url)))
        }
        .map_err(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn only_html_responses_from_the_same_sealed_site_can_be_selected() {
        let base = format!(
            "musebench-site://{}.{}.preview",
            "a".repeat(36),
            "b".repeat(64)
        );
        let response = |mime: &str| Resource {
            bytes: Vec::new(),
            headers: format!("content-type: {mime}\r\ncache-control: no-store\r\n"),
        };
        let resources = BTreeMap::from([
            (
                "about/team page.HTM".into(),
                response("text/html; charset=utf-8"),
            ),
            ("index.html".into(), response("text/html")),
            ("blog/index.html".into(), response("text/html")),
            ("script.html".into(), response("text/javascript")),
            ("other.svg".into(), response("text/html")),
            ("../escape.html".into(), response("text/html")),
        ]);
        let pages = SitePages::from_sealed(&base, &resources);
        assert_eq!(pages.entries.len(), 3);
        assert_eq!(pages.resolve(&format!("{base}/"), &base), Some(0));
        assert_eq!(
            pages.resolve(&format!("{base}/about/team%20page.HTM#members"), &base),
            Some(1)
        );
        assert_eq!(
            pages.resolve(&format!("{base}/blog/?tag=recent"), &base),
            Some(2)
        );
        assert_eq!(pages.resolve(&format!("{base}/script.html"), &base), None);
        assert_eq!(
            pages.resolve(&format!("{base}.other/index.html"), &base),
            None
        );
    }
}
