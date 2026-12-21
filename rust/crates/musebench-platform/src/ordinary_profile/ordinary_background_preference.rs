use super::*;

const BACKGROUND_FILE: &str = "background-engine.json";
static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A review of the original Electron background setting, tied to the retained ordinary profile.
pub struct SavedBackgroundPreference {
    profile: Arc<OrdinaryProfile>,
    observed: Option<Vec<u8>>,
    pub enabled: bool,
}

fn read_setting(roots: &OrdinarySourceRoots) -> Result<Option<Vec<u8>>, AppearanceError> {
    roots
        .revalidate()
        .map_err(|_| AppearanceError::Unavailable)?;
    let file = match open_fixed(&roots.handles.directories[0].file, BACKGROUND_FILE, false) {
        Err(ProfileError::MissingEntry) => return Ok(None),
        result => result.map_err(|_| AppearanceError::Unavailable)?,
    };
    check_regular(
        &file,
        file_identity(&file).map_err(|_| AppearanceError::Unavailable)?,
    )
    .map_err(|_| AppearanceError::Unavailable)?;
    if file
        .metadata()
        .map_err(|_| AppearanceError::Unavailable)?
        .len()
        > 2048
    {
        return Err(AppearanceError::Invalid);
    }
    let bytes = read_file(&file)?;
    roots
        .revalidate()
        .map_err(|_| AppearanceError::Unavailable)?;
    Ok(Some(bytes))
}
impl SavedBackgroundPreference {
    pub fn read(profile: Arc<OrdinaryProfile>) -> Result<Self, AppearanceError> {
        let roots = OrdinarySourceRoots::prepare(profile.clone())
            .map_err(|_| AppearanceError::Unavailable)?;
        let observed = read_setting(&roots)?;
        let enabled = match &observed {
            None => false,
            Some(bytes) => {
                let value = parse(bytes)?;
                if value["version"] != 1
                    || !value["enabled"].is_boolean()
                    || value.as_object().is_none_or(|o| o.len() != 2)
                {
                    return Err(AppearanceError::Invalid);
                }
                value["enabled"] == true
            }
        };
        Ok(Self {
            profile,
            observed,
            enabled,
        })
    }
    pub fn save(&self, enabled: bool) -> Result<Self, AppearanceError> {
        let _guard = WRITER.lock().map_err(|_| AppearanceError::Unavailable)?;
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())
            .map_err(|_| AppearanceError::Unavailable)?;
        if read_setting(&roots)? != self.observed {
            return Err(AppearanceError::Conflict);
        }
        if enabled == self.enabled {
            return Self::read(self.profile.clone());
        }
        let data = if enabled {
            br#"{"version":1,"enabled":true}"#.as_slice()
        } else {
            br#"{"version":1,"enabled":false}"#.as_slice()
        };
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| AppearanceError::Unavailable)?;
        let name = format!(".background-engine-{}.tmp", hex(&nonce));
        let mut temp = open_fixed(&roots.handles.directories[0].file, &name, true)
            .map_err(|_| AppearanceError::Unavailable)?;
        let stage = (|| {
            check_regular(
                &temp,
                file_identity(&temp).map_err(|_| AppearanceError::Unavailable)?,
            )
            .map_err(|_| AppearanceError::Unavailable)?;
            temp.write_all(data)
                .and_then(|_| temp.sync_all())
                .map_err(|_| AppearanceError::Unavailable)?;
            if read_setting(&roots)? != self.observed {
                return Err(AppearanceError::Conflict);
            }
            Ok(())
        })();
        if let Err(e) = stage {
            // Pre-publication cleanup is best effort. Preserve the original
            // failure; a leftover private temporary sibling is recoverable.
            let _ = mark_delete_on_close(&temp);
            return Err(e);
        }
        // Once replacement has been attempted its outcome may be unknown. The
        // handle could now refer to the published destination, so never mark it
        // for deletion on a rename error. A leftover sibling is safer than
        // deleting the user's setting if publication actually took effect.
        replace_named(&temp, BACKGROUND_FILE)?;
        drop(temp);
        let next = Self::read(self.profile.clone()).map_err(|_| AppearanceError::Unknown)?;
        if next.observed.as_deref() != Some(data) {
            return Err(AppearanceError::Unknown);
        }
        Ok(next)
    }
}
