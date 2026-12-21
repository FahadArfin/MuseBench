//! Rasterize the selected immutable PDF in memory using the Windows PDF reader.
use super::Deadline;
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Graphics::Imaging::BitmapEncoder,
    Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

type Result<T> = std::result::Result<T, &'static str>;
const PDF_ERROR: &str = "Windows could not read this PDF. It may be damaged or password protected.";
const PAGE_ERROR: &str = "Windows could not render this PDF page.";
// RoInitialize and RoUninitialize must run on the same thread.
struct Apartment(std::marker::PhantomData<std::rc::Rc<()>>);
impl Apartment {
    fn enter() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| PAGE_ERROR)?;
        Ok(Self(std::marker::PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

// The WinRT operation classes expose the same IAsyncInfo contract with different result types.
macro_rules! complete {
    ($operation:expr, $budget:expr, $error:expr) => {{
        let op = $operation.map_err(|_| $error)?;
        // AsyncStatus::Started is 0. Cancel releases a slow operation after close or timeout.
        while op.Status().map_err(|_| $error)?.0 == 0 {
            if let Err(err) = $budget.check() {
                let _ = op.Cancel();
                return Err(err);
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        op.GetResults().map_err(|_| $error)?
    }};
}

pub(super) struct Pdf {
    pub count: usize,
    pub source: std::sync::Arc<[u8]>,
}
impl Pdf {
    pub fn open(bytes: std::sync::Arc<[u8]>, budget: &Deadline) -> Result<Self> {
        if !bytes[..bytes.len().min(1024)]
            .windows(5)
            .any(|b| b == b"%PDF-")
        {
            return Err(PDF_ERROR);
        }
        let _apartment = Apartment::enter()?;
        let (_input, doc) = Self::load(&bytes, budget)?;
        let count = doc.PageCount().map_err(|_| PDF_ERROR)? as usize;
        if !(1..=1000).contains(&count) {
            return Err("This PDF exceeds the supported page count.");
        }
        Ok(Self {
            source: bytes,
            count,
        })
    }

    // The caller keeps its apartment alive until both returned objects have
    // been released. No WinRT object is retained in the movable snapshot.
    fn load(bytes: &[u8], budget: &Deadline) -> Result<(InMemoryRandomAccessStream, PdfDocument)> {
        let input = InMemoryRandomAccessStream::new().map_err(|_| PDF_ERROR)?;
        let stream = input.GetOutputStreamAt(0).map_err(|_| PDF_ERROR)?;
        let writer = DataWriter::CreateDataWriter(&stream).map_err(|_| PDF_ERROR)?;
        for chunk in bytes.chunks(1024 * 1024) {
            budget.check()?;
            writer.WriteBytes(chunk).map_err(|_| PDF_ERROR)?;
            if complete!(writer.StoreAsync(), budget, PDF_ERROR) as usize != chunk.len() {
                return Err(PDF_ERROR);
            }
        }
        writer.DetachStream().map_err(|_| PDF_ERROR)?;
        input.Seek(0).map_err(|_| PDF_ERROR)?;
        let doc = complete!(PdfDocument::LoadFromStreamAsync(&input), budget, PDF_ERROR);
        Ok((input, doc))
    }

    pub fn render(
        &self,
        page: usize,
        percent: u32,
        budget: &Deadline,
    ) -> Result<(image::RgbaImage, f32, f32)> {
        if page >= self.count {
            return Err(PAGE_ERROR);
        }
        let _apartment = Apartment::enter()?;
        budget.check()?;
        let (_input, doc) = Self::load(&self.source, budget)?;
        let page = doc.GetPage(page as u32).map_err(|_| PAGE_ERROR)?;
        let size = page.Size().map_err(|_| PAGE_ERROR)?;
        if !size.Width.is_finite()
            || !size.Height.is_finite()
            || !(1.0..=50000.0).contains(&size.Width)
            || !(1.0..=50000.0).contains(&size.Height)
        {
            return Err("This PDF page has unsupported dimensions.");
        }
        let factor = (percent as f32 / 100.).min(2400. / size.Width.max(size.Height));
        let width = (size.Width * factor).round().max(1.) as u32;
        let height = (size.Height * factor).round().max(1.) as u32;
        let dest = InMemoryRandomAccessStream::new().map_err(|_| PAGE_ERROR)?;
        let options = PdfPageRenderOptions::new().map_err(|_| PAGE_ERROR)?;
        options.SetDestinationWidth(width).map_err(|_| PAGE_ERROR)?;
        options
            .SetDestinationHeight(height)
            .map_err(|_| PAGE_ERROR)?;
        options
            .SetBitmapEncoderId(BitmapEncoder::PngEncoderId().map_err(|_| PAGE_ERROR)?)
            .map_err(|_| PAGE_ERROR)?;
        complete!(
            page.RenderWithOptionsToStreamAsync(&dest, &options),
            budget,
            PAGE_ERROR
        );
        page.Close().map_err(|_| PAGE_ERROR)?;
        let len = dest.Size().map_err(|_| PAGE_ERROR)?;
        if !(1..=28 * 1024 * 1024).contains(&len) {
            return Err(PAGE_ERROR);
        }
        let stream = dest.GetInputStreamAt(0).map_err(|_| PAGE_ERROR)?;
        let reader = DataReader::CreateDataReader(&stream).map_err(|_| PAGE_ERROR)?;
        if complete!(reader.LoadAsync(len as u32), budget, PAGE_ERROR) as u64 != len {
            return Err(PAGE_ERROR);
        }
        let mut png = vec![0; len as usize];
        reader.ReadBytes(&mut png).map_err(|_| PAGE_ERROR)?;
        let source =
            image::ImageReader::with_format(std::io::Cursor::new(&png), image::ImageFormat::Png);
        if source.into_dimensions().ok() != Some((width, height)) {
            return Err(PAGE_ERROR);
        }
        let pixels = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .map_err(|_| PAGE_ERROR)?
            .into_rgba8();
        Ok((pixels, width as f32, height as f32))
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn pdf_snapshot_is_thread_safe_without_winrt_handles() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Pdf>();
    }
}
