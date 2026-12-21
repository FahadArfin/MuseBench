use super::*;

/// One compositor for the saved frame preview and the normal Windows video writer.
pub(super) struct Frames {
    pub(super) proxy: Option<std::sync::Weak<super::playback::Proxy>>,
    pub(super) movies: super::super::footage::movies::Movies,
    #[cfg(test)] opens:u64,
    footage: BTreeMap<usize, super::super::footage::Footage>,
    cache: BTreeMap<usize, Layer>,
    text: super::super::text::Overlays,
}
fn retained_pixels(
    plan: &Plan, images: &BTreeMap<String, RgbaImage>, cache: &BTreeMap<usize, Layer>,
    footage: &BTreeMap<usize, super::super::footage::Footage>,
    text: &super::super::text::Overlays,
) -> Result<u64, String> {
    let mut used = reserve_pixels(0, pixel_bytes(plan.width, plan.height, 4))?;
    used = reserve_pixels(used, text.pixel_bytes())?;
    for image in images.values() {
        used = reserve_pixels(used, image.as_raw().len() as u64)?;
    }
    for layer in cache.values() {
        used = reserve_pixels(used, layer.pixels.as_raw().len() as u64)?;
    }
    for reader in footage.values() {
        // Current, lookahead and incoming decoded RGBA pictures can coexist.
        used = reserve_pixels(used, (reader.source_pixels() as u64).saturating_mul(12))?;
        used = reserve_pixels(used, reader.encoded_bytes() as u64)?;
    }
    Ok(used)
}
impl Frames {
    pub(super) fn new(plan: &Plan) -> Result<Self, String> {
        Ok(Self {
            proxy: None,
            movies: Default::default(),
            #[cfg(test)] opens:0,
            footage: BTreeMap::new(),
            cache: BTreeMap::new(),
            text: super::super::text::Overlays::for_plan(plan)?,
        })
    }
    #[cfg(test)] pub(super) fn decoder_opens(&self)->u64{self.opens}
    pub(super) fn render(
        &mut self,
        saved: &Saved,
        plan: &Plan,
        images: &BTreeMap<String, RgbaImage>,
        tick: f64,
        end: Instant,
        current: &impl Fn() -> bool,
    ) -> Result<RgbaImage, String> {
        if !current() || Instant::now() >= end {
            return Err("Video frame expired".into());
        }
        let Self {
            proxy,
            movies,
            footage,
            cache,
            text,
            #[cfg(test)] opens,
        } = self;
        cache.retain(|&i, _| {
            let c = plan.clips[i];
            tick < c["start"].as_f64().unwrap_or_default()
                + c["duration"].as_f64().unwrap_or_default()
        });
        footage.retain(|&i, _| {
            let c = plan.clips[i];
            tick < c["start"].as_f64().unwrap_or_default()
                + c["duration"].as_f64().unwrap_or_default()
        });
        retained_pixels(plan, images, cache, footage, text)?;
        let mut raster = RgbaImage::from_pixel(plan.width, plan.height, Rgba([0, 0, 0, 255]));
        let mut budget: usize = cache.values().map(|c| c.pixels.as_raw().len()).sum();
        let mut source_pixels: usize = footage.values().map(|f| f.source_pixels()).sum();
        let mut encoded_bytes:usize=footage.values().map(|f|f.encoded_bytes()).sum();
        for (i, clip) in plan.clips.iter().enumerate() {
            if !current() || Instant::now() >= end { return Err("Video frame expired".into()); }
            let offset = clip_number(&clip["start"])?;
            if tick < offset || tick >= offset + clip_number(&clip["duration"])? {
                continue;
            }
            if clip["kind"] == "audio" {
                continue;
            }
            let transition = &clip["transition"];
            let alpha = if transition["type"] == "crossfade"
                && clip_number(&transition["duration"])? > 0.
            {
                ((tick - offset) / clip_number(&transition["duration"])?).clamp(0., 1.)
            } else {
                1.
            };
            if clip["kind"] == "text" {
                text.title(i, &mut raster, alpha);
                continue;
            }
            let moving = clip["kind"] == "video";
            let proxy_frame = if moving {
                proxy.as_ref().and_then(std::sync::Weak::upgrade)
                    .and_then(|cached| cached.frame_for_movies(saved, movies, clip, tick))
            } else { None };
            let fresh;
            let layer = if let Some(pixels) = proxy_frame {
                let occupied = reserve_pixels(
                    retained_pixels(plan, images, cache, footage, text)?,
                    pixels.as_raw().len() as u64,
                )?;
                fresh = Layer::prepare(plan, clip, &pixels, occupied, current)?;
                &fresh
            } else if moving {
                if !footage.contains_key(&i) {
                    let id = clip["assetId"].as_str().ok_or("Missing movie ID")?;
                    let original = movies.get(id);
                    let a = original.map(|movie| &movie.header)
                        .or_else(|| saved.assets.get(id)).ok_or("Missing reviewed movie")?;
                    encoded_bytes = encoded_bytes.checked_add(a.bytes.len())
                        .filter(|n| *n <= 64 * 1024 * 1024)
                        .ok_or("Simultaneous video readers exceed the source budget")?;
                    let active = || current() && Instant::now() < end;
                    let reader = if let Some(movie) = original {
                        super::super::footage::Footage::open_file(movie, &active)?
                    } else {
                        super::super::footage::Footage::open_managed(&a.bytes, &a.media_type, &active)?
                    };
                    #[cfg(test)] { *opens+=1; }
                    source_pixels += reader.source_pixels();
                    if source_pixels > 32_000_000 {
                        return Err(
                            "Simultaneous source movies exceed the native frame budget".into()
                        );
                    }
                    footage.insert(i, reader);
                }
                let source = (clip_number(&clip["sourceIn"])?
                    + (tick - offset) * clip_number(&clip["speed"])?)
                    / plan.timebase as f64;
                let occupied = retained_pixels(plan, images, cache, footage, text)?;
                let pixels = footage.get_mut(&i).unwrap().at(source, end, current)?;
                fresh = Layer::prepare(plan, clip, pixels, occupied, current)?;
                &fresh
            } else {
                if !cache.contains_key(&i) {
                    let mut occupied = retained_pixels(plan, images, cache, footage, text)?;
                    if clip["kind"] == "placeholder" {
                        occupied = reserve_pixels(occupied, pixel_bytes(plan.width, plan.height, 4))?;
                    }
                    let card;
                    let source = if clip["kind"] == "placeholder" {
                        card = text.storyboard_card(i, plan);
                        &card
                    } else {
                        images
                            .get(clip["assetId"].as_str().ok_or("Missing still-image ID")?)
                            .ok_or("Missing reviewed image")?
                    };
                    let layer = Layer::prepare(plan, clip, source, occupied, current)?;
                    budget = budget
                        .checked_add(layer.pixels.as_raw().len())
                        .filter(|&n| n <= 256 * 1024 * 1024)
                        .ok_or("Visible video layers exceed the memory budget")?;
                    cache.insert(i, layer);
                }
                &cache[&i]
            };
            layer.draw(&mut raster, alpha, current)?;
        }
        text.captions(tick, &mut raster);
        Ok(raster)
    }
}
pub(in super::super) fn preview(
    saved: &Saved,
    tick: u64,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Vec<u8>, String> {
    preview_with_proxy(saved, tick, current, None)
}

pub(super) fn preview_with_proxy(
    saved: &Saved, tick: u64,
    current: &(impl Fn() -> bool + Sync),
    proxy: Option<std::sync::Weak<super::playback::Proxy>>,
) -> Result<Vec<u8>, String> {
    preview_movies(saved, &Default::default(), tick, current, proxy)
}
pub(super) fn preview_movies(
    saved: &Saved, files: &super::super::footage::movies::Files, tick: u64,
    current: &(impl Fn() -> bool + Sync),
    proxy: Option<std::sync::Weak<super::playback::Proxy>>,
) -> Result<Vec<u8>, String> {
    if !current() { return Err("Video frame expired".into()); }
    let plan = Plan::single_frame(&saved.document, tick)?;
    if !plan.asset_ids.iter().all(|id| saved.assets.contains_key(*id) || files.contains_key(*id)) {
        return Err("Missing reviewed visual source".into());
    }
    let proxy = proxy.filter(|weak| weak.upgrade().is_some_and(|p| p.matches_saved(saved)));
    if let Some(png) = proxy.as_ref().and_then(std::sync::Weak::upgrade)
        .and_then(|p| p.composed(tick))
    {
        if !current() { return Err("Video frame expired".into()); }
        return Ok(png);
    }
    let end = Instant::now() + Duration::from_secs(45);
    let images = decoded_images(saved, &plan, &|| current() && Instant::now() < end)?;
    std::thread::scope(|scope| {
        scope
            .spawn(move || {
                let _apartment = super::super::h264::Mta::open()?;
                let mut paint = Frames::new(&plan)?;
                paint.movies = super::super::footage::movies::capture(
                    saved, files, &|| current() && Instant::now() < end,
                )?;
                paint.proxy = proxy;
                let frame = paint.render(saved, &plan, &images, tick as f64, end, current)?;
                super::playback::preview_png(&frame, end, current)
            })
            .join()
            .map_err(|_| "Windows video preview ended early".to_string())?
    })
}
