// Offline starter pages mirror src/sites/files.mjs. The parity check compares all
// three complete serialized bundles against the original starterSite writer.
pub(super) const CSS: &str = r##":root{font-family:system-ui,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;color:#18372e;background:#f3f1e8;font-synthesis:none}*{box-sizing:border-box}body{margin:0}a{color:inherit}header,main,footer{max-width:1160px;margin:auto;padding:32px}header{display:flex;align-items:center;justify-content:space-between;gap:24px;border-bottom:1px solid #18372e22}header span,.eyebrow,article>span{font-size:11px;letter-spacing:.14em;font-weight:650}.brand{text-decoration:none;font-weight:750}.hero{padding:100px 0 90px;max-width:820px}h1{font-size:clamp(48px,8vw,94px);line-height:1.04;letter-spacing:-.065em;margin:22px 0;overflow-wrap:anywhere}.description{font-size:20px;line-height:1.7;max-width:620px;color:#50685e}.button{display:inline-flex;gap:40px;margin-top:24px;padding:15px 22px;border-radius:40px;background:#18372e;color:#fff;text-decoration:none}.grid{display:grid;grid-template-columns:1fr 1fr;gap:24px}article{padding:36px;background:#e5e6da;border-radius:16px}article h2{font-size:28px;letter-spacing:-.04em}article p{line-height:1.65;color:#50685e}footer{font-size:13px;color:#50685e;padding-top:64px;padding-bottom:40px}@media(max-width:600px){header,main,footer{padding-left:24px;padding-right:24px}header>span{display:none}.hero{padding:70px 0}.grid{grid-template-columns:1fr}article{padding:26px}}"##;
const PORTFOLIO_EXTRA: &str = r##"<section class="grid" id="work"><article><span>01 / SELECTED WORK</span><h2>Make something memorable.</h2><p>Introduce a project and the thinking behind it.</p></article><article><span>02 / ABOUT</span><h2>A little about me.</h2><p>Tell visitors what you care about and what comes next.</p></article></section>"##;
const LANDING_EXTRA: &str = r##"<section class="grid" id="more"><article><span>THOUGHTFULLY MADE</span><h2>A clear idea.</h2><p>Start with what matters. Make it simple to understand.</p></article><article><span>READY TO EXPLORE</span><h2>Room to grow.</h2><p>Make this space your own with Muse.</p></article></section>"##;
pub(super) fn html(template: &str, title: &str, description: &str) -> Option<String> {
    let (eyebrow, link, extra) = match template {
        "blank" => ("SOMETHING GOOD STARTS HERE", "", ""),
        "landing" => (
            "SOMETHING GOOD STARTS HERE",
            r##"<a class="button" href="#more">Explore <span aria-hidden="true">↗</span></a>"##,
            LANDING_EXTRA,
        ),
        "portfolio" => (
            "A COLLECTION OF IDEAS",
            r##"<a class="button" href="#work">Explore <span aria-hidden="true">↗</span></a>"##,
            PORTFOLIO_EXTRA,
        ),
        _ => return None,
    };
    let escape = |raw: &str| raw
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;");
    let title = escape(title);
    // The original starter uses the first 1,000 UTF-16 units for the page,
    // while retaining up to 2,000 in the library.
    let description = escape(&String::from_utf16_lossy(
        &description.encode_utf16().take(1000).collect::<Vec<_>>(),
    ));
    Some(format!(
        r##"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title}</title><meta name="description" content="{description}"><link rel="stylesheet" href="styles.css"></head><body><header><a class="brand" href="#">{title}</a><span>MADE WITH MUSEBENCH</span></header><main><section class="hero"><p class="eyebrow">{eyebrow}</p><h1>{title}</h1><p class="description">{description}</p>{link}</section>{extra}</main><footer>Your next chapter starts here.</footer></body></html>"##
    ))
}
