fn window_png(mut pixels: image::RgbaImage) -> Read<(String, Arc<RenderImage>)> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use image::ImageEncoder as _;
    let (width, height) = pixels.dimensions();
    if width == 0 || height == 0 || width.max(height) > 16384
        || u64::from(width) * u64::from(height) > 16_777_216 { return Err(LIMIT); }
    // No concealed RGB under a transparent pixel. The preview and encoded
    // screenshot use the same opaque pixel buffer, cropped by the HWND owner.
    for p in pixels.pixels_mut() {
        if p[3] != 255 { *p = image::Rgba([255; 4]); }
    }
    let mut data = Vec::new();
    image::codecs::png::PngEncoder::new(&mut data).write_image(
        pixels.as_raw(), width, height, image::ExtendedColorType::Rgba8,
    ).map_err(|_| "The window image could not be encoded for sharing.")?;
    if data.len() > 9 * 1024 * 1024 - 128 { return Err(LIMIT); }
    let source = format!("data:image/png;base64,{}", STANDARD.encode(data));
    for p in pixels.pixels_mut() { p.0.swap(0,2); }
    Ok((source, Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))))
}

fn prepare(
    profile: Arc<OrdinaryProfile>, request: &Request, mut directory: Directory,
    current: &dyn Fn() -> bool, registered_apps: bool,
) -> Read<Prepared> {
    if !current() { return Err(STOPPED); }
    let policy = SavedDesktopAssist::read(profile).map_err(|_| STOPPED)?;
    if !policy.enabled || !current() { return Err(STOPPED); }
    let mut labels = Vec::new();
    let mut image = None;
    let mut payload = None;
    if !matches!(request.action(), Action::Apps) && !directory.usable(request.turn_id()) {
        return Err(EXPIRED);
    }
    if !needs_observation(request.action()) {
        directory.observation = None;
    }
    let mut value = match request.action() {
        Action::Apps => {
            let apps = catalog::apps(current, registered_apps)?;
            if !current() || apps.len() > 200 { return Err(STOPPED); }
            labels.push(format!("{} eligible apps · names, identifiers and launch availability", apps.len()));
            let mut rows = Vec::with_capacity(apps.len());
            for app in &apps {
                let launchable = registered_apps && app.launchable();
                let label = if launchable { " · launch can be requested" } else { "" };
                labels.push(format!("{} · {}{label}", visible(&app.name), app.id));
                rows.push(json!({"id":app.id,"name":app.name,"allowed":false,"launchable":launchable}));
            }
            directory = Directory {apps, turn:request.turn_id().into(), ..Default::default()};
            json!({"apps":rows})
        }
        Action::Launch {app} => {
            let target = directory.app(app)?;
            if !registered_apps || !current() || !target.launchable() || !target.current() { return Err(EXPIRED); }
            labels.push(directory.description(request)?);
            labels.push("Starting the program does not grant access to its windows or approve any further action.".into());
            Value::Null
        }
        Action::Windows(id) => {
            let app = directory.app(id)?.clone();
            let windows = catalog::windows(&app, current)?;
            if !current() || windows.len() > 40 { return Err(STOPPED); }
            labels.push(format!("{} windows · titles, positions, sizes and identifiers", windows.len()));
            let mut rows = Vec::new();
            directory.windows.clear();
            for w in windows {
                let key = random_id()?;
                labels.push(format!("{} · {} × {} at {}, {}", visible(&w.title), w.width, w.height, w.x, w.y));
                rows.push(json!({"id":key,"appId":id,"title":w.title,
                    "bounds":{"x":w.x,"y":w.y,"width":w.width,"height":w.height}}));
                directory.windows.push(WindowRef {id:key, app:app.clone(), target:w});
            }
            json!({"windows":rows})
        }
        Action::Inspect(id) => {
            let window = &directory.window(id)?.target;
            if !current() || !window.current_if(current) { return Err(EXPIRED); }
            let inspect::Inspection {mut elements, buttons} = inspect::inspect(window, current)?;
            if !current() || !window.current_if(current) || elements.len() > 160 { return Err(EXPIRED); }
            labels.push(format!("{} visible controls in {} · names, roles, states, bounds and references",
                elements.len(), visible(&window.title)));
            for item in &mut elements {
                let target = buttons.iter().find(|b| item["ref"].as_str() == Some(b.reference.as_str()));
                let enabled = target.is_some_and(|b| b.invocable);
                item["invocable"] = Value::Bool(enabled);
                item["editable"] = Value::Bool(target.is_some_and(|b| b.editable));
                item["keyTarget"] = Value::Bool(target.is_some_and(|b| b.key_target));
                let label = item["name"].as_str().ok_or(EXPIRED)?;
                let role = item["role"].as_str().ok_or(EXPIRED)?;
                labels.push(format!("{} · {} · {} · {}", item["ref"].as_str().ok_or(EXPIRED)?, visible(role), visible(label),
                    if item["protected"] == true { "protected" }
                    else if item["editable"] == true { "editable field" }
                    else if enabled { "button request available" }
                    else if item["keyTarget"] == true { "key request available when focused" }
                    else if item["enabled"] == true { "enabled" } else { "disabled" }));
            }
            let observation = random_id()?;
            let value = json!({"windowId":id,"observationId":observation,"title":window.title,"elements":elements});
            directory.observation = Some(Observation { id:observation, window:id.clone(),
                buttons, frame:None, expires:Instant::now()+Duration::from_secs(30) });
            value
        }
        Action::Focus {window:id, ..} | Action::Invoke {window:id, ..}
        | Action::Type {window:id, ..} | Action::Key {window:id, ..}
        | Action::Point {window:id, ..} | Action::Drag {window:id, ..} | Action::Scroll {window:id, ..} => {
            labels.push(directory.description(request)?);
            let window = directory.window(id)?;
            if !window.target.current_if(current) || !window.app.current() { return Err(EXPIRED); }
            labels.push(format!("{} × {} at {}, {}", window.target.width, window.target.height,
                window.target.x, window.target.y));
            if matches!(request.action(), Action::Focus { .. }) {
                labels.push("This switches to a running app. No new process will be launched.".into());
                json!({"windowId":id, "focused":true})
            } else {
                match request.action() {
                    Action::Type {text, ..} => {
                        labels.push("The full replacement text is shown below, including spaces between the quotation marks.".into());
                        labels.push(format!("“{}”", visible(text)));
                    }
                    Action::Point {observation,..} | Action::Drag {observation,..} | Action::Scroll {observation,..} => {
                        let frame = directory.frame(id, observation)?;
                        let pixels = frame.verify(&window.target, current)?;
                        image = Some(frame.marked(pixels, request.action())?);
                        labels.push(if matches!(request.action(), Action::Drag {..}) {
                            "Drag from the red circle to the blue circle."
                        } else { "The red circle marks the target." }.into());
                        labels.push("MuseBench will check this window image again after switching focus. A change cancels the input.".into());
                    }
                    _ => {}
                }
                labels.push("Check the result in the app before requesting another action.".into());
                json!({"windowId":id, "completed":true})
            }
        }
        Action::Capture(id) => {
            let window = directory.window(id)?;
            if !current() || !window.target.current_if(current) { return Err(EXPIRED); }
            let pixels = capture::capture(&window.target, current)?;
            if !current() || !window.target.current_if(current) { return Err(EXPIRED); }
            let (width, height) = pixels.dimensions();
            let proof = FrameProof::capture(&pixels);
            let observation = random_id()?;
            let expires = Instant::now() + Duration::from_secs(30);
            let (url, preview) = window_png(pixels)?;
            labels.push(format!("{} · {width} × {height} PNG · window content only", visible(&window.app.name)));
            image = Some(preview);
            payload = Some(url);
            let value = json!({"windowId":id,"observationId":observation,"app":window.app.name,"width":width,"height":height});
            directory.observation = Some(Observation { id:observation, window:id.clone(), buttons:Vec::new(), frame:proof, expires });
            value
        }
        Action::Status | Action::Release => return Err(STOPPED),
    };
    if serde_json::to_vec(&value).map_err(|_| LIMIT)?.len() > 127 * 1024 { return Err(LIMIT); }
    if let Some(data) = payload { value["imageDataUrl"] = Value::String(data); }
    if !current() || !policy.permits_review() { return Err(STOPPED); }
    directory.expires = Some(Instant::now() + HOLD);
    Ok(Prepared { value, image, labels, directory, policy })
}

impl Prepared {
    fn valid_for(&self, request: &Request, live: &AtomicBool) -> bool {
        let active = || live.load(Ordering::Acquire) && request.current() && self.directory.usable(request.turn_id());
        if !active() || !self.policy.permits_review() { return false; }
        let unchanged = match request.action() {
            Action::Launch {app} =>
                self.directory.app(app).is_ok_and(|a| a.launchable() && a.current()),
            Action::Focus {window:id, ..} | Action::Invoke {window:id, ..}
            | Action::Type {window:id, ..} | Action::Key {window:id, ..}
            | Action::Point {window:id, ..} | Action::Drag {window:id, ..} | Action::Scroll {window:id, ..} =>
                self.directory.description(request).is_ok()
                && self.directory.window(id).is_ok_and(|w| w.app.current() && w.target.current_if(&active)),
            Action::Inspect(id) | Action::Capture(id) =>
                self.directory.window(id).is_ok_and(|w| w.target.current_if(&active)),
            Action::Windows(_) =>
                self.directory.windows.iter().all(|w| active() && w.target.current_if(&active)),
            Action::Apps => self.directory.apps.iter().all(|app| active() && app.current()),
            _ => false,
        };
        unchanged && active()
    }
}
