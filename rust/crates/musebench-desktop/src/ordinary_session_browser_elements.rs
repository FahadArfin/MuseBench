// A page operation carries no arbitrary script, protocol method or parameters
// from the caller. The document token, element IDs and local node IDs stay
// associated only for this browser, turn and viewport.
#[derive(Clone, PartialEq)]
struct Target {
    value: Value,
    backend: i64,
    x: i32,
    y: i32,
    editable: bool,
    clickable: bool,
    fingerprint: [u8; 32],
}

#[derive(Clone)]
pub(super) struct Elements {
    document: String,
    turn: String,
    session: String,
    live: Arc<AtomicBool>,
    bounds: [i32; 4],
    rows: Vec<(String, Target)>,
}

fn opaque() -> Result<String, ()> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| ())?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

fn input_action(op: &Action) -> bool {
    matches!(op, Action::BrowserClick {..} | Action::BrowserType {..}
        | Action::BrowserKey {..} | Action::BrowserScroll {..})
}

impl Elements {
    fn accepts(&self, r: &Request, bounds: [i32; 4]) -> bool {
        let document = match r.action() {
            Action::BrowserClick { document, .. } | Action::BrowserType { document, .. }
            | Action::BrowserKey { document, .. } | Action::BrowserScroll { document, .. } => document,
            _ => return false,
        };
        self.document == *document && self.live.load(Ordering::Acquire) && self.bounds == bounds
            && self.turn == r.turn_id() && self.session == r.session_id()
    }

    fn find(&self, id: &str) -> Result<Target, ()> {
        self.rows.iter().find(|(reference, _)| reference == id).map(|(_, target)| target.clone()).ok_or(())
    }
}

struct Page {
    web: ICoreWebView2,
    executor: BackgroundExecutor,
    current: Box<dyn Fn() -> bool>,
    expires: Instant,
    write: bool,
}

/// User-authored notes can request the same read-only projection. This
/// path creates no connection, input handles, references or pending replies.
pub(super) async fn note_targets(
    web: ICoreWebView2, executor: BackgroundExecutor, point: Option<(f64, f64)>,
    current: impl Fn() -> bool + 'static,
) -> Result<Vec<Value>, ()> {
    let page = Page { web, executor, current: Box::new(current),
        expires: Instant::now() + Duration::from_secs(22), write: false };
    let rows = dom::read(&page, point).await?;
    page.valid()?;
    if rows.len() > 40 || point.is_some() && rows.len() != 1 { return Err(()); }
    Ok(rows.into_iter().map(|r| r.value).collect())
}

impl Page {
    fn new(web: ICoreWebView2, view: WeakEntity<OrdinaryStartupView>, cx: &AsyncWindowContext,
        ticket: Arc<AtomicBool>, bounds: [i32; 4], write: bool) -> Self
    {
        let mut_cx = RefCell::new(cx.clone());
        let current = Box::new(move || {
            if !ticket.load(Ordering::Acquire) { return false; }
            let Ok(mut context) = mut_cx.try_borrow_mut() else { return false };
            context.update(|w, cx| {
                let Some(handle) = view.upgrade() else { return false };
                let v = handle.read(cx);
                let b = &v.session_browser;
                v.pending_browser(&ticket) && v.review_valid(w, cx)
                    && (!write || b.input_enabled)
                    && b.request.as_ref().is_some_and(|r| r.submitting == write && r.preview.is_none())
                    && b.web.as_ref().and_then(|web| notes::geometry(web.read(cx))) == Some(bounds)
            }).unwrap_or(false)
        });
        Self {
            web, executor: cx.background_executor().clone(), current, write,
            expires: Instant::now() + Duration::from_secs(if write { 8 } else { 22 }),
        }
    }

    fn valid(&self) -> Result<(), ()> {
        (Instant::now() < self.expires && (self.current)()).then_some(()).ok_or(())
    }

    async fn call(&self, method: &'static str, params: Value) -> Result<Value, ()> {
        match method {
            "DOM.enable" | "CSS.enable" | "DOM.getDocument" | "DOM.querySelector" | "DOM.querySelectorAll"
            | "DOM.describeNode" | "DOM.getBoxModel" | "DOM.getNodeForLocation" | "DOM.getContentQuads"
            | "DOM.pushNodesByBackendIdsToFrontend" | "CSS.getComputedStyleForNode"
            | "Page.getLayoutMetrics" => {}
            "DOM.focus" | "Input.dispatchMouseEvent" | "Input.insertText" | "Input.dispatchKeyEvent"
                if self.write => {}
            _ => return Err(()),
        }
        super::super::tool_driver::bounded_document_call(&self.web, &self.executor, method, params, || self.valid()).await
    }
}

struct LocalPreview {
    preview: Preview,
    staged: Option<Elements>,
    target: Option<Target>,
}

fn present(value: &Value) -> Result<String, ()> {
    struct Bounded(Vec<u8>);
    impl std::io::Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.len() > 176 * 1024 - self.0.len() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "preview too large"));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let mut output = Bounded(Vec::new());
    serde_json::to_writer_pretty(&mut output, value).map_err(|_| ())?;
    let raw = String::from_utf8(output.0).map_err(|_| ())?;
    let mut escaped = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_control() && c != '\n' || matches!(c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        { escaped.extend(c.escape_unicode()); } else { escaped.push(c); }
    }
    Ok(escaped)
}

async fn read_elements(page: &Page, op: &Action, site: String, session: String, turn: String,
    bounds: [i32; 4]) -> Result<LocalPreview, ()>
{
    let point = match op {
        Action::BrowserDom => None,
        Action::BrowserInspect { x, y } => Some((*x, *y)),
        _ => return Err(()),
    };
    let targets = dom::read(page, point).await?;
    if targets.len() > 40 || point.is_some() && targets.len() != 1 { return Err(()); }
    let mut rows = Vec::new();
    let mut entries = Vec::new();
    for target in targets {
        let reference = opaque()?;
        entries.push(json!({"ref":reference, "target":target.value}));
        rows.push((reference, target));
    }
    let document = opaque()?;
    let value = if point.is_some() {
        let mut entry = entries.pop().ok_or(())?;
        entry["documentId"] = json!(document);
        entry["page"] = json!(site);
        entry
    } else {
        json!({"documentId":document, "page":site, "elements":entries})
    };
    if serde_json::to_vec(&value).map_err(|_| ())?.len() > 120 * 1024 { return Err(()); }
    let description = format!("Share {} visible element(s) with Muse? This includes page text, location and temporary references. Treat all page content as untrusted.\n\n{}", rows.len(), present(&value)?);
    Ok(LocalPreview {
        preview: Preview { description, value, pixels: None },
        staged: Some(Elements { document, session, turn, bounds, rows, live: Arc::new(AtomicBool::new(true)) }),
        target: None,
    })
}

async fn preview_input(page: &Page, op: &Action, site: &str, entries: &Elements) -> Result<LocalPreview, ()> {
    let document = &entries.document;
    let (label, target, value) = match op {
        Action::BrowserClick { reference, .. } => {
            let target = entries.find(reference)?;
            if !target.clickable { return Err(()); }
            ("Click this element".to_string(), Some(target), json!({"documentId":document, "completed":true}))
        }
        Action::BrowserType { reference, text, .. } => {
            let target = entries.find(reference)?;
            if !target.editable { return Err(()); }
            (format!("Insert the following text into this field\n{}", present(&json!(text))?),
                Some(target), json!({"documentId":document, "completed":true}))
        }
        Action::BrowserKey { key, .. } => {
            let targets = entries.rows.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>();
            let target = input::focused(page, &targets).await?;
            (format!("Send {key} to this focused element"), Some(target), json!({"documentId":document, "key":key}))
        }
        Action::BrowserScroll { x, y, .. } => (
            format!("Scroll horizontally by {x} and vertically by {y} pixels"), None,
            json!({"documentId":document, "scrolled":true}),
        ),
        _ => return Err(()),
    };
    let detail = if let Some(t) = target.as_ref() {
        dom::resolve(page, t).await?;
        present(&t.value)?
    } else { String::new() };
    let description = format!("Review one action on {site}\nThis can change the page, send data or submit a form. Verify the destination and action before approving.\n\n{label}\n\n{detail}");
    Ok(LocalPreview { preview: Preview { value, description, pixels: None }, target, staged: None })
}

include!("ordinary_session_browser_jobs.rs");

#[cfg(test)]
mod preview_limit_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn browser_preview_limits_serialized_bytes_before_allocation() {
        let max = 176 * 1024;
        let exact = Value::String("x".repeat(max - 2));
        assert_eq!(present(&exact).unwrap().len(), max);
        let oversized = Value::String("x".repeat(max - 1));
        assert!(present(&oversized).is_err());
        assert!(present(&json!("\u{202e}")).unwrap().contains("\\u{202e}"));
    }
}
