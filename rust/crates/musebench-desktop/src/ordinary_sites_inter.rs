//! The font files and their original notice travel together in a single draft edit.
use super::{HostError, LocalSitesActor};

impl LocalSitesActor {
    pub(crate) const INTER_PATH: &'static str = "fonts/inter/inter.css";

    pub(crate) fn inter_css() -> &'static str {
        r#"/* Inter Latin. Keep LICENSE.txt with the two font files.
   Example: body { font-family: 'Inter', sans-serif; } */
@font-face {
  font-family: 'Inter';
  font-style: normal;
  font-weight: 100 900;
  font-display: swap;
  src: url('./inter-latin-wght-normal.woff2') format('woff2');
}
@font-face {
  font-family: 'Inter';
  font-style: italic;
  font-weight: 100 900;
  font-display: swap;
  src: url('./inter-latin-wght-italic.woff2') format('woff2');
}
"#
    }
}

fn conflicts(path: &str) -> bool {
    let mut segments = path.split('/');
    let Some(root) = segments.next() else {
        return false;
    };
    root.eq_ignore_ascii_case("fonts")
        && segments
            .next()
            .is_none_or(|folder| folder.eq_ignore_ascii_case("inter"))
}

pub(super) fn append(files: &mut Vec<(String, Vec<u8>)>) -> Result<(), HostError> {
    // Reserve the entire directory. Never merge a different font package
    // or its license with files already present in the author's draft.
    if files.iter().any(|(path, _)| conflicts(path)) {
        return Err(HostError::Conflict);
    }
    let additions: [(&str, &[u8]); 4] = [
        (
            LocalSitesActor::INTER_PATH,
            LocalSitesActor::inter_css().as_bytes(),
        ),
        (
            "fonts/inter/inter-latin-wght-normal.woff2",
            include_bytes!("work_artboard_fonts/inter-latin-wght-normal.woff2"),
        ),
        (
            "fonts/inter/inter-latin-wght-italic.woff2",
            include_bytes!("work_artboard_fonts/inter-latin-wght-italic.woff2"),
        ),
        (
            "fonts/inter/LICENSE.txt",
            include_bytes!("work_artboard_fonts/LICENSE"),
        ),
    ];
    files.extend(additions.map(|(name, bytes)| (name.to_owned(), bytes.to_vec())));
    Ok(())
}

#[test]
fn inter_directory_is_reserved_by_segment() {
    for path in ["FONTS", "Fonts/INTER", "fonts/Inter/other.txt"] {
        assert!(conflicts(path));
    }
    for path in [
        "font/inter",
        "fonts/interstate/test.css",
        "fonts/other.woff2",
    ] {
        assert!(!conflicts(path));
    }
}
