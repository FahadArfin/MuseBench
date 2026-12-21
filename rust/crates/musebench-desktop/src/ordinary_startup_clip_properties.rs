use musebench_core::work::creative_edit::controls::timeline::{Clip, inspector::Setting};
#[derive(Clone, Copy)]
pub(super) enum Property {
    X,
    Y,
    FadeIn,
    FadeOut,
    Amount,
    Attack,
    Release,
    CropLeft,
    CropTop,
    CropRight,
    CropBottom,
}
impl Property {
    pub(super) const ALL: [Self; 11] = [
        Self::X,
        Self::Y,
        Self::FadeIn,
        Self::FadeOut,
        Self::Amount,
        Self::Attack,
        Self::Release,
        Self::CropLeft,
        Self::CropTop,
        Self::CropRight,
        Self::CropBottom,
    ];
    pub(super) fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::CropLeft => ("Crop left (%)", "Set crop left"),
            Self::CropTop => ("Crop top (%)", "Set crop top"),
            Self::CropRight => ("Crop right (%)", "Set crop right"),
            Self::CropBottom => ("Crop bottom (%)", "Set crop bottom"),
            Self::X => ("Position X", "Set position X"),
            Self::Y => ("Position Y", "Set position Y"),
            Self::FadeIn => ("Audio fade in (seconds)", "Set audio fade in"),
            Self::FadeOut => ("Audio fade out (seconds)", "Set audio fade out"),
            Self::Amount => ("Ducked gain (%)", "Set ducked gain"),
            Self::Attack => ("Duck attack (seconds)", "Set duck attack"),
            Self::Release => ("Duck release (seconds)", "Set duck release"),
        }
    }
    pub(super) fn value(self, c: &Clip, tb: f64) -> f64 {
        match self {
            Self::CropLeft => c.crop[0] * 100.,
            Self::CropTop => c.crop[1] * 100.,
            Self::CropRight => c.crop[2] * 100.,
            Self::CropBottom => c.crop[3] * 100.,
            Self::X => c.x,
            Self::Y => c.y,
            Self::FadeIn => f64::from(c.fade_in) / tb,
            Self::FadeOut => f64::from(c.fade_out) / tb,
            Self::Amount => c.duck.as_ref().map_or(0., |d| d.amount * 100.),
            Self::Attack => c.duck.as_ref().map_or(0., |d| f64::from(d.attack) / tb),
            Self::Release => c.duck.as_ref().map_or(0., |d| f64::from(d.release) / tb),
        }
    }
    pub(super) fn setting(self, n: f64, tb: u64, clip: &Clip) -> Result<Setting, &'static str> {
        let ticks = || {
            let value = (n * tb as f64).round();
            if n >= 0. && (0.0..=f64::from(i32::MAX)).contains(&value) {
                Ok(value as u32)
            } else {
                Err("Choose a nonnegative duration within the timeline limit")
            }
        };
        Ok(match self {
            Self::CropLeft | Self::CropTop | Self::CropRight | Self::CropBottom => {
                let mut edges = clip.crop;
                let edge = match self {
                    Self::CropLeft => 0,
                    Self::CropTop => 1,
                    Self::CropRight => 2,
                    _ => 3,
                };
                edges[edge] = n / 100.;
                Setting::Crop(edges)
            }
            Self::X => Setting::X(n),
            Self::Y => Setting::Y(n),
            Self::FadeIn => Setting::FadeIn(ticks()?),
            Self::FadeOut => Setting::FadeOut(ticks()?),
            _ => {
                let mut d = clip.duck.clone().ok_or("Choose a track to duck under")?;
                match self {
                    Self::Amount => d.amount = n / 100.,
                    Self::Attack => d.attack = ticks()?,
                    Self::Release => d.release = ticks()?,
                    _ => unreachable!(),
                }
                Setting::Duck(Some(d))
            }
        })
    }
}
