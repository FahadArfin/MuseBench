//! Edit the actual saved project and track, independently of the export preset.
use super::*;
use musebench_core::work::creative_edit::controls::timeline::Track;

pub(super) struct Fields {
    open: bool,
    name: Entity<InputState>,
    project: [Entity<InputState>; 5],
    owner: Option<(String, String)>,
    original: Option<[u64; 5]>,
}

impl Fields {
    pub(super) fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        Self {
            open: false,
            name: cx.new(|cx| InputState::new(w, cx)
                .validate(|s, _| s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control))),
            project: std::array::from_fn(|_| cx.new(|cx| InputState::new(w, cx)
                .validate(|s, _| s.len() <= 7 && s.bytes().all(|b| b.is_ascii_digit())))),
            owner: None,
            original: None,
        }
    }
    pub(super) fn sync(
        &mut self, timeline: &Timeline, tb: u64, selected: Option<&Track>,
        w: &mut Window, cx: &mut Context<OrdinaryStartupView>,
    ) {
        let values = [
            u64::from(timeline.size.0), u64::from(timeline.size.1),
            u64::from(timeline.frame_rate.0), u64::from(timeline.frame_rate.1), tb,
        ];
        if self.original != Some(values) {
            for (field, n) in self.project.iter().zip(values) {
                field.update(cx, |i, cx| i.set_value(n.to_string(), w, cx));
            }
            self.original = Some(values);
        }
        if let Some(t) = selected {
            if self.owner.as_ref().is_none_or(|(id, name)| id != &t.id || name != &t.name) {
                self.name.update(cx, |i, cx| i.set_value(t.name.clone(), w, cx));
                self.owner = Some((t.id.clone(), t.name.clone()));
            }
        } else {
            self.owner = None;
        }
    }
    pub(super) fn rename(&self, t: &Track, w: &mut Window, cx: &mut Context<OrdinaryStartupView>)
        -> Result<Change, &'static str>
    {
        if self.owner.as_ref().is_none_or(|(id, name)| id != &t.id || name != &t.name) {
            return Err("Select the track again before renaming it");
        }
        if self.name.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) {
            return Err("Finish entering the track name first");
        }
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() || name == t.name { return Err("Enter a new track name"); }
        Ok(Change::Track { id: t.id.clone(), setting: TrackSetting::Name(name) })
    }
    pub(super) fn project(&self, t: &Timeline, tb: u64, w: &mut Window, cx: &mut Context<OrdinaryStartupView>)
        -> Result<Change, &'static str>
    {
        let mut values = [0_u32; 5];
        for (field, value) in self.project.iter().zip(&mut values) {
            if field.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) {
                return Err("Finish entering the project dimensions and frame rate first");
            }
            *value = field.read(cx).value().parse().map_err(|_| "Fill in each setting with a whole number")?;
        }
        let [width, height, numerator, denominator, timebase] = values;
        if !(16..=8192).contains(&width) || !(16..=8192).contains(&height) {
            return Err("Choose a width and height between 16 and 8,192 pixels");
        }
        if t.end > 0 && u64::from(timebase) != tb {
            return Err("Set the timebase before adding clips or captions");
        }
        if timebase == 0 || timebase > 1_000_000 {
            return Err("Use 1 to 1,000,000 ticks per second");
        }
        let change = Change::Project { width, height, numerator, denominator, timebase };
        if !change.permitted(t, tb) {
            return Err(if (width, height) == t.size && (numerator, denominator) == t.frame_rate
                && u64::from(timebase) == tb { "These project settings are already saved" }
                else { "Choose 1 to 120 frames per second within the project timebase" });
        }
        Ok(change)
    }
    pub(super) fn controls(&self, t: &Timeline, tb: u64, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let (n, d) = t.frame_rate;
        let mut panel = div().flex().flex_col().gap_2()
            .child(format!("{} × {} · {:.3} fps · {tb} ticks/s", t.size.0, t.size.1, n as f64 / d as f64))
            .child(Button::new("work.timeline.project.settings")
                .label(if self.open { "Close project settings" } else { "Video project settings" })
                .on_activate(busy, cx.listener(|v, _, _, cx| {
                    if let Some(form) = active(v) {
                        form.settings.open = !form.settings.open;
                        if !form.settings.open {
                            form.settings.original = None;
                            form.settings.owner = None;
                        }
                        cx.notify();
                    }
                })));
        if !self.open { return panel; }
        if self.owner.is_some() {
            panel = panel.child("Selected track name")
                .child(Input::new(&self.name).aria_label("Selected track name").disabled(busy))
                .child(button("Rename selected track", Command::RenameTrack, busy, cx));
        }
        let mut formats = div().flex().flex_wrap().gap_2();
        for (label, offset, pair) in [
            ("Landscape 1080p", 0, [1920,1080]), ("Portrait 1080p", 0, [1080,1920]),
            ("Square 1080", 0, [1080,1080]), ("Landscape 4K", 0, [3840,2160]),
            ("23.976 fps", 2, [24000,1001]), ("24 fps project", 2, [24,1]),
            ("25 fps project", 2, [25,1]), ("29.97 fps", 2, [30000,1001]),
            ("30 fps project", 2, [30,1]), ("50 fps project", 2, [50,1]),
            ("59.94 fps", 2, [60000,1001]), ("60 fps project", 2, [60,1]),
        ] {
            formats = formats.child(Button::new(SharedString::from(format!("work.timeline.preset.{label}")))
                .label(label).on_activate(busy, cx.listener(move |v, _, w, cx| {
                    if let Some(form) = active(v) {
                        for (input, value) in form.settings.project[offset..].iter().zip(pair) {
                            input.update(cx, |i, cx| i.set_value(value.to_string(), w, cx));
                        }
                        cx.notify();
                    }
                })));
        }
        panel = panel.child("Choose a frame size and rate or enter your own values.").child(formats);
        for (i, label) in ["Width in pixels", "Height in pixels", "Frame rate numerator",
            "Frame rate denominator", "Timeline ticks per second"].into_iter().enumerate() {
            panel = panel.child(label).child(Input::new(&self.project[i])
                .aria_label(label).disabled(busy || (i == 4 && t.end > 0)));
        }
        if t.end > 0 { panel = panel.child("The timeline timebase is fixed while it contains clips or captions."); }
        panel.child(button("Save video project settings", Command::Project, busy, cx))
    }
}
