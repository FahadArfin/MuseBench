//! Bounded WebView2 PDF stream primitive for the opt-in Work helper.
//!
//! The caller owns a fully loaded isolated view with navigation and resources
//! denied; this primitive neither creates that boundary nor publishes output.
use std::{cell::RefCell, rc::Rc};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, PrintToPdfStreamCompletedHandler};
use windows::{
    core::{Interface, HSTRING},
    Win32::System::Com::IStream,
};

const MAX_PDF_BYTES: usize = 64 * 1024 * 1024;
const CHUNK: usize = 64 * 1024;

pub(crate) type PdfResult = Rc<RefCell<Option<Result<Vec<u8>, &'static str>>>>;

fn read_pdf(stream: &IStream) -> Result<Vec<u8>, &'static str> {
    let mut output = Vec::new();
    let mut buffer = [0u8; CHUNK];
    loop {
        let mut read = 0u32;
        unsafe { stream.Read(buffer.as_mut_ptr().cast(), CHUNK as u32, Some(&mut read)) }
            .ok()
            .map_err(|_| "WebView2 PDF stream read failed")?;
        let count = read as usize;
        if count > CHUNK
            || output
                .len()
                .checked_add(count)
                .is_none_or(|n| n > MAX_PDF_BYTES)
        {
            return Err("WebView2 PDF exceeds output limit");
        }
        output.extend_from_slice(&buffer[..count]);
        if count == 0 {
            break;
        }
    }
    if !output.starts_with(b"%PDF-") {
        return Err("WebView2 returned an invalid PDF");
    }
    Ok(output)
}

/// Must run on the view's COM/UI thread and be called only once per job.
/// The caller retains the isolated controller and pumps its owning thread
/// until completion or deadline, then closes the controller. The callback
/// owns an Rc to the result and the returned IStream while reading it. A late
/// callback cannot publish a file, and COM retains its callback reference
/// after successful admission. The settings reference lives through the
/// admission call; WebView2 owns any asynchronous use after that call.
/// Width/height are points from the validated saved Work document. Completion
/// is asynchronous; a dropped or pending result is not a confirmed export.
#[allow(dead_code)]
pub(crate) fn print_loaded_restricted_view(
    environment: &ICoreWebView2Environment,
    view: &ICoreWebView2,
    width_points: f64,
    height_points: f64,
    page_ranges: &str,
) -> Result<PdfResult, &'static str> {
    if !width_points.is_finite()
        || !height_points.is_finite()
        || !(72.0..=1440.0).contains(&width_points)
        || !(72.0..=1440.0).contains(&height_points)
    {
        return Err("PDF page geometry outside bounds");
    }
    let environment = environment
        .cast::<ICoreWebView2Environment6>()
        .map_err(|_| "WebView2 print settings unavailable")?;
    let view = view
        .cast::<ICoreWebView2_16>()
        .map_err(|_| "WebView2 PDF streaming unavailable")?;
    let output: PdfResult = Rc::new(RefCell::new(None));
    let completed = output.clone();
    unsafe {
        let settings = environment
            .CreatePrintSettings()
            .map_err(|_| "WebView2 print settings failed")?;
        settings
            .SetOrientation(if width_points > height_points {
                COREWEBVIEW2_PRINT_ORIENTATION_LANDSCAPE
            } else {
                COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT
            })
            .map_err(|_| "WebView2 orientation rejected")?;
        settings
            .SetPageWidth(width_points.min(height_points) / 72.0)
            .map_err(|_| "WebView2 page width rejected")?;
        settings
            .SetPageHeight(width_points.max(height_points) / 72.0)
            .map_err(|_| "WebView2 page height rejected")?;
        settings
            .SetScaleFactor(1.0)
            .map_err(|_| "WebView2 scale rejected")?;
        settings
            .SetMarginTop(0.0)
            .and_then(|_| settings.SetMarginBottom(0.0))
            .and_then(|_| settings.SetMarginLeft(0.0))
            .and_then(|_| settings.SetMarginRight(0.0))
            .map_err(|_| "WebView2 margins rejected")?;
        settings
            .SetShouldPrintBackgrounds(true)
            .map_err(|_| "WebView2 background setting rejected")?;
        settings
            .SetShouldPrintHeaderAndFooter(false)
            .map_err(|_| "WebView2 header setting rejected")?;
        if !page_ranges.is_empty() {
            settings
                .cast::<ICoreWebView2PrintSettings2>()
                .map_err(|_| "WebView2 PDF page ranges unavailable")?
                .SetPageRanges(&HSTRING::from(page_ranges))
                .map_err(|_| "WebView2 PDF page ranges rejected")?;
        }
        view.PrintToPdfStream(
            &settings,
            &PrintToPdfStreamCompletedHandler::create(Box::new(move |status, stream| {
                let result = status
                    .map_err(|_| "WebView2 PDF print failed")
                    .and_then(|_| stream.ok_or("WebView2 PDF stream missing"))
                    .and_then(|stream| read_pdf(&stream));
                *completed.borrow_mut() = Some(result);
                Ok(())
            })),
        )
        .map_err(|_| "WebView2 PDF print admission failed")?;
    }
    Ok(output)
}

// Keep the print data stream inside the disposable, script-disabled view.
// Only fixed print and stream operations are admitted. No script evaluation.
pub(crate) fn tagged_print(
    view: &ICoreWebView2, width: f64, height: f64, ranges: &str,
    deadline: std::time::Instant,
) -> Result<Option<Vec<u8>>, String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::{Value, json};
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    if !(72.0..=1440.0).contains(&width) || !(72.0..=1440.0).contains(&height) {
        return Err("PDF page geometry outside bounds".into());
    }
    let call = |method: &'static str, params: Value| -> Result<Option<Value>, String> {
        if std::time::Instant::now() >= deadline { return Err("PDF print deadline".into()); }
        let answer = Rc::new(RefCell::new(None));
        let done = answer.clone();
        unsafe {
            view.CallDevToolsProtocolMethod(
                &HSTRING::from(method), &HSTRING::from(params.to_string()),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, data| {
                    *done.borrow_mut() = Some(status.is_ok().then_some(data));
                    Ok(())
                })),
            ).map_err(|_| "WebView2 print protocol unavailable")?;
        }
        let Some(raw) = crate::work_pdf_render::wait_until(deadline, || answer.borrow_mut().take())?
            else { return Ok(None) };
        if raw.len() > 2 * 1024 * 1024 { return Err("PDF protocol reply too large".into()); }
        serde_json::from_str(&raw).map(Some).map_err(|_| "Invalid PDF print response".into())
    };
    let Some(result) = call("Page.printToPDF", json!({
        "printBackground":true, "displayHeaderFooter":false, "generateTaggedPDF":true,
        "paperWidth":width/72.0, "paperHeight":height/72.0, "preferCSSPageSize":true,
        "marginTop":0,"marginRight":0,"marginBottom":0,"marginLeft":0,
        "scale":1,"pageRanges":ranges,"transferMode":"ReturnAsStream"
    }))? else { return Ok(None) };
    let handle = result["stream"].as_str().filter(|s| !s.is_empty() && s.len()<=128)
        .ok_or("WebView2 did not supply a PDF stream")?;
    let mut bytes = Vec::new();
    let read = (|| -> Result<(), String> {
        loop {
            let chunk = call("IO.read",json!({"handle":handle,"size":524288}))?
                .ok_or("WebView2 PDF stream interrupted")?;
            let data = chunk["data"].as_str().ok_or("Invalid PDF chunk")?;
            if !data.is_empty() {
                if chunk["base64Encoded"] != true {return Err("Expected encoded PDF data".into());}
                // Reject an oversized encoded chunk before allocating its
                // decoded buffer. IO.read was requested with a 512 KiB cap.
                if data.len() > 524288usize.div_ceil(3) * 4 {
                    return Err("WebView2 PDF chunk exceeds output limit".into());
                }
                let decoded = STANDARD.decode(data).map_err(|_| "Invalid PDF stream encoding")?;
                if decoded.len()>524288 || decoded.len()>MAX_PDF_BYTES - bytes.len() {
                    return Err("WebView2 PDF exceeds output limit".into());
                }
                bytes.extend_from_slice(&decoded);
            }
            if chunk["eof"] == true {break;}
            if data.is_empty() {return Err("Empty PDF stream response".into());}
        }
        Ok(())
    })();
    // The caller closes the disposable view on exit. If the deadline has
    // elapsed, that view owns cleanup of the remaining protocol stream.
    let _ = call("IO.close",json!({"handle":handle}));
    read?;
    if !bytes.starts_with(b"%PDF-") {return Err("WebView2 returned an invalid PDF".into());}
    Ok(Some(bytes))
}
