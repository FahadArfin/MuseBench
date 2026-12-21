use super::*;

const FILE_NAME: &str = "desktop-assist.json";

// Contention is a definite refusal before storage access. An unknown prior
// publication remains fenced by the boolean held under this guard.
fn policy_guard(lock: &std::sync::Mutex<bool>) -> Result<std::sync::MutexGuard<'_, bool>, AppearanceError> {
    lock.try_lock().map_err(|error| match error {
        std::sync::TryLockError::WouldBlock => AppearanceError::Conflict,
        std::sync::TryLockError::Poisoned(_) => AppearanceError::Unknown,
    })
}


/// A saved app can be displayed or revoked. It grants no access to the named path.
pub struct DesktopAssistApp {
    id: String,
    pub name: String,
    pub path: String,
}

pub struct SavedDesktopAssist {
    profile: Arc<OrdinaryProfile>,
    source: Option<(Identity, [u8; 32])>,
    pub enabled: bool,
    apps: Vec<DesktopAssistApp>,
}

fn read_policy(
    roots: &OrdinarySourceRoots,
) -> Result<(Option<(Identity, [u8; 32])>, Value), AppearanceError> {
    roots
        .revalidate()
        .map_err(|_| AppearanceError::Unavailable)?;
    let file = match open_fixed(&roots.handles.directories[0].file, FILE_NAME, false) {
        Ok(file) => file,
        Err(ProfileError::MissingEntry) => {
            return Ok((
                None,
                serde_json::json!({"version":1,"enabled":true,"apps":[]}),
            ));
        }
        Err(_) => return Err(AppearanceError::Unavailable),
    };
    let id = file_identity(&file).map_err(|_| AppearanceError::Unavailable)?;
    check_regular(&file, id).map_err(|_| AppearanceError::Unavailable)?;
    let bytes = read_file(&file)?;
    let value = parse(&bytes)?;
    if value["version"] != 1
        || value
            .get("apps")
            .is_some_and(|v| v.as_array().is_none_or(|a| a.len() > 200))
    {
        return Err(AppearanceError::Invalid);
    }
    roots
        .revalidate()
        .map_err(|_| AppearanceError::Unavailable)?;
    Ok((Some((id, Sha256::digest(&bytes).into())), value))
}

fn application(row: &Value) -> Option<DesktopAssistApp> {
    let id = row["id"].as_str()?;
    let path = row["path"].as_str()?;
    if id.len() != 64
        || !id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        || !Path::new(path).is_absolute()
    {
        return None;
    }
    let mut used = 0;
    let name: String = row["name"].as_str()?.chars().take_while(|c| {
        let next = used + c.len_utf16();
        if next > 200 { return false; }
        used = next;
        true
    }).map(|c| if c < ' ' || c == '\u{7f}' { ' ' } else { c }).collect();
    Some(DesktopAssistApp {
        id: id.into(),
        name,
        path: path.into(),
    })
}

impl SavedDesktopAssist {
    fn load(profile: Arc<OrdinaryProfile>) -> Result<Self, AppearanceError> {
        let roots = OrdinarySourceRoots::prepare(profile.clone())
            .map_err(|_| AppearanceError::Unavailable)?;
        let (source, value) = read_policy(&roots)?;
        let mut apps = Vec::<DesktopAssistApp>::new();
        if let Some(rows) = value["apps"].as_array() {
            // Electron's Map keeps the first position and the last value of a repeated identity.
            for entry in rows.iter().filter_map(application) {
                if let Some(existing) = apps.iter_mut().find(|a| a.id == entry.id) {
                    *existing = entry;
                } else {
                    apps.push(entry);
                }
            }
        }
        Ok(Self {
            source,
            apps,
            enabled: value["enabled"] != false,
            profile,
        })
    }

    pub fn read(profile: Arc<OrdinaryProfile>) -> Result<Self, AppearanceError> {
        let guard = policy_guard(&profile.desktop_policy_write)?;
        if *guard {
            return Err(AppearanceError::Unknown);
        }
        Self::load(profile.clone())
    }
    pub fn apps(&self) -> &[DesktopAssistApp] {
        &self.apps
    }

    /// An already-reviewed policy must remain unchanged for the duration of
    /// one operation. A saved app entry alone never authorizes a native read.
    pub fn permits_review(&self) -> bool {
        self.enabled && Self::read(self.profile.clone())
            .is_ok_and(|now| now.enabled && now.source == self.source)
    }

    pub fn revoke(self, index: usize) -> Result<Self, AppearanceError> {
        let id = self
            .apps
            .get(index)
            .ok_or(AppearanceError::Conflict)?
            .id
            .clone();
        self.update(Some(id), None)
    }
    pub fn disable(self) -> Result<Self, AppearanceError> {
        self.update(None, Some(false))
    }

    pub fn enable_review(self) -> Result<Self, AppearanceError> {
        if !cfg!(feature = "standalone-image") || self.enabled || !self.apps.is_empty() {
            return Err(AppearanceError::Conflict);
        }
        self.update(None, Some(true))
    }

    fn update(self, revoked: Option<String>, enabled: Option<bool>) -> Result<Self, AppearanceError> {
        let mut unknown = policy_guard(&self.profile.desktop_policy_write)?;
        if *unknown {
            return Err(AppearanceError::Unknown);
        }
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())
            .map_err(|_| AppearanceError::Unavailable)?;
        let (observed, mut value) = read_policy(&roots)?;
        if observed != self.source {
            return Err(AppearanceError::Conflict);
        }
        if let Some(id) = revoked {
            let rows = value
                .get_mut("apps")
                .and_then(Value::as_array_mut)
                .ok_or(AppearanceError::Conflict)?;
            let original = rows.len();
            rows.retain(|row| !application(row).is_some_and(|app| app.id == id));
            if rows.len() == original {
                return Err(AppearanceError::Conflict);
            }
        } else if let Some(enabled) = enabled {
            value["enabled"] = Value::Bool(enabled);
        }
        let mut bytes = serde_json::to_vec(&value).map_err(|_| AppearanceError::Invalid)?;
        bytes.push(b'\n');
        if bytes.len() > MAX_BYTES {
            return Err(AppearanceError::Invalid);
        }
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| AppearanceError::Unavailable)?;
        let mut temp = open_fixed(
            &roots.handles.directories[0].file,
            &format!(".desktop-assist-{}.tmp", hex(&nonce)),
            true,
        )
        .map_err(|_| AppearanceError::Unavailable)?;
        let id = file_identity(&temp).map_err(|_| AppearanceError::Unavailable)?;
        let stage = (|| {
            check_regular(&temp, id).map_err(|_| AppearanceError::Unavailable)?;
            temp.write_all(&bytes)
                .and_then(|_| temp.sync_all())
                .map_err(|_| AppearanceError::Unavailable)?;
            if read_policy(&roots)?.0 != self.source {
                return Err(AppearanceError::Conflict);
            }
            Ok(())
        })();
        if let Err(error) = stage {
            let _ = mark_delete_on_close(&temp);
            return Err(error);
        }
        *unknown = true;
        // A previously missing file must still be missing at publication. Once rename
        // starts, retain any ambiguous result for the next explicit workspace reopen.
        rename_named(&temp, FILE_NAME, self.source.is_some())
            .map_err(|_| AppearanceError::Unknown)?;
        drop(temp);
        let next = Self::load(self.profile.clone()).map_err(|_| AppearanceError::Unknown)?;
        if next.source != Some((id, Sha256::digest(&bytes).into())) {
            return Err(AppearanceError::Unknown);
        }
        *unknown = false;
        Ok(next)
    }
}

#[cfg(test)]
#[test]
fn desktop_policy_contention_refuses_without_waiting_or_changing_fence() {
    let lock = std::sync::Mutex::new(false);
    let held = policy_guard(&lock).unwrap();
    assert!(matches!(policy_guard(&lock), Err(AppearanceError::Conflict)));
    drop(held);
    *policy_guard(&lock).unwrap() = true;
    assert!(*policy_guard(&lock).unwrap());
}
