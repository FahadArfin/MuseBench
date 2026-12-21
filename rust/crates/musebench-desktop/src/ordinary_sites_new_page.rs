//! Build a new, editable page from plain text. Only the verified folder depth
//! affects links. The file name itself never becomes markup or a URL.
use super::{sites_bundle, LocalSitesActor};

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

impl LocalSitesActor {
    pub(crate) fn page_source(
        path: &str,
        title: &str,
        text: &str,
        has_styles: bool,
    ) -> Option<String> {
        if !sites_bundle::editable_path(path)
            || path.eq_ignore_ascii_case("index.html")
            || !path.rsplit_once('.').is_some_and(|(_, ext)| {
                ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")
            })
            || title.trim().is_empty()
            || title.encode_utf16().count() > 120
            || title.chars().any(char::is_control)
            || text.encode_utf16().count() > 1000
            || text
                .chars()
                .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
        {
            return None;
        }
        let home = "../".repeat(path.matches('/').count());
        let title = escape(title.trim());
        let intro = if text.trim().is_empty() {
            String::new()
        } else {
            format!("\n    <p class=\"description\">{}</p>", escape(text.trim()))
        };
        let stylesheet = if has_styles {
            format!("\n  <link rel=\"stylesheet\" href=\"{home}styles.css\">")
        } else {
            String::new()
        };
        Some(format!(
            r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{title}</title>
  <style>
    :root {{ font-family: system-ui, sans-serif; color: #18372e; background: #f3f1e8 }}
    body {{ margin: 0; overflow-wrap: anywhere }}
    header, main {{ max-width: 64rem; margin: auto; padding: clamp(1.25rem, 5vw, 4rem) }}
    header {{ border-bottom: 1px solid #18372e22 }}
    a {{ color: inherit; text-underline-offset: .25em }}
    h1 {{ font-size: clamp(2rem, 7vw, 5rem); line-height: 1.05; letter-spacing: -.04em }}
    .description {{ max-width: 60ch; line-height: 1.65; font-size: 1.15rem; white-space: pre-line }}
  </style>{stylesheet}
</head>
<body>
  <header><a href="{home}index.html">← Home</a></header>
  <main>
    <h1>{title}</h1>{intro}
  </main>
</body>
</html>
"#
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_text_is_escaped_and_links_follow_depth() {
        let markup = LocalSitesActor::page_source(
            "people/team/index.html",
            "R&D <Team>",
            "One\n</p><script>x</script>",
            true,
        )
        .unwrap();
        assert!(markup.contains("<h1>R&amp;D &lt;Team&gt;</h1>"));
        assert!(markup.contains("One\n&lt;/p&gt;"));
        assert!(!markup.contains("<script>"));
        assert!(markup.contains("href=\"../../styles.css\""));
        assert!(markup.contains("href=\"../../index.html\""));
        let simple = LocalSitesActor::page_source("hello.htm", "Hello", "", false).unwrap();
        assert!(simple.contains("href=\"index.html\""));
        assert!(!simple.contains("<link"));
        assert!(!simple.contains("<p "));
    }

    #[test]
    fn page_creation_stays_inside_the_checked_site_bundle() {
        for path in [
            "index.html",
            "INDEX.HTML",
            "../about.html",
            "/news.htm",
            "style.css",
            "main.js",
            "private/file.html",
        ] {
            assert!(
                LocalSitesActor::page_source(path, "News", "", true).is_none(),
                "{path}"
            );
        }
        assert!(LocalSitesActor::page_source("news.html", " ", "", false).is_none());
        assert!(
            LocalSitesActor::page_source("news.html", "News", &"🙂".repeat(501), false).is_none()
        );
        let page = LocalSitesActor::page_source("news.html", "News", "Today", false).unwrap();
        let mut files = vec![
            ("index.html".into(), b"Original".to_vec()),
            ("news.html".into(), page.as_bytes().to_vec()),
        ];
        let (_, reopened, _) =
            super::super::sites_edit::source_bundle(files.clone(), "news.html").unwrap();
        assert_eq!(reopened, page);
        files.push(("NEWS.html".into(), b"Do not overwrite".to_vec()));
        assert!(super::super::sites_edit::source_bundle(files, "news.html").is_none());
    }
}
