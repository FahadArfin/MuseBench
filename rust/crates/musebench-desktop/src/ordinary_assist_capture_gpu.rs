// Included by ordinary_assist_capture::native. Use a new device and frame
// pool for this request only. The sole capture item is the approved HWND.
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: constructed only after RoInitialize succeeded on this thread.
        unsafe { RoUninitialize() }
    }
}

// Owns the successful mapping until copying finishes, including during unwinding.
struct MappedTexture<'a> {
    context: &'a ID3D11DeviceContext,
    texture: &'a ID3D11Texture2D,
}
impl Drop for MappedTexture<'_> {
    fn drop(&mut self) {
        // SAFETY: constructed only after Map succeeds; texture and context outlive the guard.
        unsafe { self.context.Unmap(self.texture, 0) }
    }
}

struct Device {
    native: ID3D11Device,
    context: ID3D11DeviceContext,
    projected: IDirect3DDevice,
}

impl Device {
    fn create() -> Reply<Self> {
        let mut native = None;
        let mut context = None;
        // SAFETY: the output slots live across this call. The worker owns
        // all immediate-context operations. The capture pool is free-threaded.
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION,
                Some(&mut native), None, Some(&mut context),
            ).map_err(|_| UNSUPPORTED)?;
        }
        let native = native.ok_or(UNSUPPORTED)?;
        let context = context.ok_or(UNSUPPORTED)?;
        let dxgi: IDXGIDevice = native.cast().map_err(|_| UNSUPPORTED)?;
        // SAFETY: the interface was queried from our live device.
        let projected = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|object| object.cast::<IDirect3DDevice>()).map_err(|_| UNSUPPORTED)?;
        Ok(Self { native, context, projected })
    }

    fn copy_client(
        &self, job: &Job, geometry: &Geometry, frame: &Direct3D11CaptureFrame,
    ) -> Reply<Pixels> {
        if frame.ContentSize().map_err(|_| CHANGED)? != geometry.size() {
            return Err(CHANGED);
        }
        let surface = frame.Surface().map_err(|_| BLOCKED)?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(|_| BLOCKED)?;
        // SAFETY: this obtains the actual texture and its authoritative
        // description from the retained capture frame, on our own device.
        let source: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(|_| BLOCKED)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        let device = unsafe {
            source.GetDesc(&mut desc);
            source.GetDevice().map_err(|_| BLOCKED)?
        };
        if device != self.native || desc.Width != geometry.size().Width as u32
            || desc.Height != geometry.size().Height as u32
            || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || desc.MipLevels != 1 || desc.ArraySize != 1 || desc.SampleDesc.Count != 1
            || desc.SampleDesc.Quality != 0
            || desc.MiscFlags & (D3D11_RESOURCE_MISC_HW_PROTECTED.0
                | D3D11_RESOURCE_MISC_RESTRICTED_CONTENT.0) as u32 != 0
        {
            return Err(BLOCKED);
        }
        let client = geometry.client;
        let crop = D3D11_BOX {
            left: (client.left - geometry.frame.left) as u32,
            top: (client.top - geometry.frame.top) as u32,
            right: (client.right - geometry.frame.left) as u32,
            bottom: (client.bottom - geometry.frame.top) as u32,
            front: 0,
            back: 1,
        };
        if crop.left >= crop.right || crop.top >= crop.bottom
            || crop.right > desc.Width || crop.bottom > desc.Height
        {
            return Err(BLOCKED);
        }
        // Do not map the window texture. Only the verified client rectangle
        // is copied into a CPU-readable texture. It has no other subresources.
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: crop.right - crop.left,
            Height: crop.bottom - crop.top,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut staging = None;
        job.confirm()?;
        // SAFETY: both textures have identical formats and device, and the
        // source box has exactly the destination dimensions checked above.
        let staging = unsafe {
            self.native.CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .map_err(|_| UNSUPPORTED)?;
            let staging = staging.ok_or(UNSUPPORTED)?;
            self.context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &source, 0, Some(&crop));
            self.context.Flush();
            staging
        };
        let mut mapping = D3D11_MAPPED_SUBRESOURCE::default();
        loop {
            job.check()?;
            // SAFETY: mapping is live and initialized. A failed Map does not
            // transfer access or require Unmap.
            let result = unsafe {
                self.context.Map(
                    &staging, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapping),
                )
            };
            match result {
                Ok(()) => break,
                Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING =>
                    std::thread::sleep(Duration::from_millis(2)),
                Err(_) => return Err(BLOCKED),
            }
        }
        let mapped = MappedTexture { context: &self.context, texture: &staging };
        // SAFETY: the guard keeps the staging texture mapped throughout the copy.
        let result = unsafe { copy_rows(job, staging_desc.Width, staging_desc.Height, &mapping) };
        drop(mapped);
        unsafe { self.native.GetDeviceRemovedReason() }.map_err(|_| BLOCKED)?;
        result
    }
}

// SAFETY: mapping must be a successful active read mapping of the exact
// single-plane BGRA8 staging texture described by width and height.
unsafe fn copy_rows(
    job: &Job, width: u32, height: u32, mapping: &D3D11_MAPPED_SUBRESOURCE,
) -> Reply<Pixels> {
    let length = bounds(width as i32, height as i32)?;
    let row_bytes = width as usize * 4;
    let pitch = mapping.RowPitch as usize;
    if mapping.pData.is_null() || pitch < row_bytes
        || pitch.checked_mul(height as usize).is_none_or(|n| n > 80 * 1024 * 1024)
    {
        return Err(BLOCKED);
    }
    let mut bytes = Zeroizing::new(vec![0u8; length]);
    let mut first = None;
    let mut different = false;
    let mut visible = false;
    let mut opaque = 0usize;
    for (y, out) in bytes.chunks_exact_mut(row_bytes).enumerate() {
        job.check()?;
        // SAFETY: y < height, pitch covers row_bytes, and the mapped source
        // stays live until this function returns. Never copy row padding.
        let src = unsafe {
            std::slice::from_raw_parts(mapping.pData.cast::<u8>().add(y * pitch), row_bytes)
        };
        for (source, dest) in src.as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<4>().0) {
            let [b, g, r, a] = *source;
            // Rounded corners can contain transparent pixels. Their underlying
            // color must never become visible in the returned image.
            if a != 255 {
                continue;
            }
            opaque += 1;
            visible |= u16::from(r) + u16::from(g) + u16::from(b) > 12;
            let rgb = [r, g, b];
            different |= *first.get_or_insert(rgb) != rgb;
            *dest = [r, g, b, 255];
        }
    }
    if !visible || !different || opaque < (length / 4) * 99 / 100 {
        return Err(EMPTY);
    }
    Ok(Pixels { width, height, bytes })
}

fn single_window(session: &GraphicsCaptureSession) -> Reply<()> {
    // Older interfaces that cannot attest to single-window behavior are
    // deliberately unavailable. Keep the OS capture indicator enabled.
    if session.IncludeSecondaryWindows().map_err(|_| UNSUPPORTED)?
        || session.IsCursorCaptureEnabled().map_err(|_| UNSUPPORTED)?
        || !session.IsBorderRequired().map_err(|_| UNSUPPORTED)?
    {
        return Err(BLOCKED);
    }
    Ok(())
}

fn first_frame(
    job: &Job, geometry: &Geometry, item: &GraphicsCaptureItem,
    pool: &Direct3D11CaptureFramePool,
) -> Reply<Direct3D11CaptureFrame> {
    let (notify, frames) = mpsc::sync_channel(1);
    let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
        let _ = notify.try_send(());
        Ok(())
    });
    let token = pool.FrameArrived(&handler).map_err(|_| UNSUPPORTED)?;
    let session = match pool.CreateCaptureSession(item) {
        Ok(session) => session,
        Err(_) => {
            let _ = pool.RemoveFrameArrived(token);
            return Err(UNSUPPORTED);
        }
    };
    let result = (|| {
        session.SetIncludeSecondaryWindows(false).map_err(|_| UNSUPPORTED)?;
        session.SetIsCursorCaptureEnabled(false).map_err(|_| UNSUPPORTED)?;
        single_window(&session)?;
        geometry.verify(job)?;
        if item.Size().map_err(|_| CHANGED)? != geometry.size() {
            return Err(CHANGED);
        }
        job.confirm()?;
        session.StartCapture().map_err(|_| UNSUPPORTED)?;
        loop {
            job.check()?;
            match frames.recv_timeout(POLL) {
                Ok(()) => break,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(CHANGED),
            }
        }
        job.check()?;
        single_window(&session)?;
        pool.TryGetNextFrame().map_err(|_| UNSUPPORTED)
    })();
    // End the stream before mapping any data. There is no recording or
    // second frame, even while the CPU validates and converts the image.
    let closed = session.Close();
    let removed = pool.RemoveFrameArrived(token);
    if closed.is_err() || removed.is_err() {
        if let Ok(frame) = result {
            let _ = frame.Close();
        }
        return Err(BLOCKED);
    }
    result
}

// Runs on the capture thread before the WinRT objects and apartment drop.
// Explicit completion reports cleanup errors. Unwinding still attempts both.
struct CaptureCleanup<F: FnOnce() -> Reply<()>>(Option<F>);
impl<F: FnOnce() -> Reply<()>> CaptureCleanup<F> {
    fn finish(mut self) -> Reply<()> {
        self.0.take().ok_or(BLOCKED)?()
    }
}
impl<F: FnOnce() -> Reply<()>> Drop for CaptureCleanup<F> {
    fn drop(&mut self) {
        if let Some(cleanup) = self.0.take() { let _ = cleanup(); }
    }
}

fn capture_one(job: &Job) -> Reply<Pixels> {
    job.check()?;
    // SAFETY: this is a fresh, dedicated thread. Its DPI context dies with
    // the thread. All WinRT references drop before the apartment guard.
    unsafe {
        if SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).0.is_null() {
            return Err(UNSUPPORTED);
        }
        RoInitialize(RO_INIT_MULTITHREADED).map_err(|_| UNSUPPORTED)?;
    }
    let _apartment = Apartment;
    if !GraphicsCaptureSession::IsSupported().map_err(|_| UNSUPPORTED)? {
        return Err(UNSUPPORTED);
    }
    let geometry = Geometry::measure(job)?;
    let device = Device::create()?;
    let factory = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(|_| UNSUPPORTED)?;
    geometry.verify(job)?;
    job.confirm()?;
    // SAFETY: the catalog has just revalidated the originally selected HWND.
    // No monitor, display DC, desktop bitmap, or other source is accepted.
    let item: GraphicsCaptureItem = unsafe { factory.CreateForWindow(job.hwnd()) }
        .map_err(|_| UNSUPPORTED)?;
    if item.Size().map_err(|_| CHANGED)? != geometry.size() {
        return Err(BLOCKED);
    }
    let cancelled = job.cancelled.clone();
    let handler = TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
        cancelled.store(true, Ordering::Release);
        Ok(())
    });
    let closed = item.Closed(&handler).map_err(|_| BLOCKED)?;
    let pool = match Direct3D11CaptureFramePool::CreateFreeThreaded(
        &device.projected, DirectXPixelFormat::B8G8R8A8UIntNormalized, 1, geometry.size(),
    ) {
        Ok(pool) => pool,
        Err(_) => {
            item.RemoveClosed(closed).map_err(|_| CHANGED)?;
            return Err(UNSUPPORTED);
        }
    };
    let cleanup = CaptureCleanup(Some(|| {
        let pool_closed = pool.Close();
        let handler_removed = item.RemoveClosed(closed);
        pool_closed.map_err(|_| BLOCKED)?;
        handler_removed.map_err(|_| CHANGED)
    }));
    let result = (|| {
        let frame = first_frame(job, &geometry, &item, &pool)?;
        let pixels = geometry.verify(job).and_then(|()| device.copy_client(job, &geometry, &frame));
        frame.Close().map_err(|_| BLOCKED)?;
        pixels
    })();
    // Attempt both cleanup operations even if the first one fails.
    cleanup.finish()?;
    let pixels = result?;
    if item.Size().map_err(|_| CHANGED)? != geometry.size() {
        return Err(CHANGED);
    }
    geometry.verify(job)?;
    Ok(pixels)
}
