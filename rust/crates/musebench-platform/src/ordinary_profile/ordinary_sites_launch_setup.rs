pub use crate::storage::sites_launch_settings::SiteLaunchPreferences;
use crate::storage::sites_launch_settings as portable;
fn site_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
impl SiteLaunchPreferences {
    fn normalized(&self) -> Result<Self, AppearanceError> {
        if !matches!(self.audience.as_str(), "private" | "public" | "unlisted") {
            return Err(AppearanceError::Invalid);
        }
        let domain = self
            .domain
            .trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}')
            .to_lowercase();
        if !domain.is_empty()
            && (domain.len() > 253
                || !domain.contains('.')
                || !domain.split('.').all(|s| {
                    (1..=63).contains(&s.len())
                        && s.as_bytes()[0].is_ascii_alphanumeric()
                        && s.as_bytes()[s.len() - 1].is_ascii_alphanumeric()
                        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
        {
            return Err(AppearanceError::Invalid);
        }
        Ok(Self {
            audience: self.audience.clone(),
            domain,
            discoverable: self.audience == "public" && self.discoverable,
            version_id: if site_id(&self.version_id) {
                self.version_id.clone()
            } else {
                String::new()
            },
        })
    }
    fn stored(raw: &str) -> Result<Self, AppearanceError> {
        if raw.encode_utf16().count() > 4096 {
            return Err(AppearanceError::Invalid);
        }
        let o: Value = serde_json::from_str(raw).map_err(|_| AppearanceError::Invalid)?;
        Self {
            audience: o["audience"]
                .as_str()
                .ok_or(AppearanceError::Invalid)?
                .into(),
            domain: o["domain"].as_str().unwrap_or("").into(),
            discoverable: o["discoverable"] == true,
            version_id: o["versionId"].as_str().unwrap_or("").into(),
        }
        .normalized()
    }
}
fn imported_settings(owner: &OrdinaryAppearanceStore) -> Result<(Option<[u8; 32]>, std::collections::BTreeMap<String, SiteLaunchPreferences>), AppearanceError> {
    let roots = owner.roots.as_ref().ok_or(AppearanceError::Unavailable)?;
    roots.revalidate().map_err(|_| AppearanceError::Unavailable)?;
    let dir = match open_render_directory(&roots.handles.directories[0].file, "sites", false) {
        Ok(file) => DirectoryLease::from_file(file).map_err(|_| AppearanceError::Unavailable)?,
        Err(ProfileError::MissingEntry) => return Ok((None, Default::default())),
        Err(_) => return Err(AppearanceError::Unavailable),
    };
    check_parent(&roots.handles.directories[0].facts, &dir.facts).map_err(|_| AppearanceError::Unavailable)?;
    let file = match open_fixed(&dir.file, "launch-settings.json", false) {
        Ok(file) => file,
        Err(ProfileError::MissingEntry) => return Ok((None, Default::default())),
        Err(_) => return Err(AppearanceError::Unavailable),
    };
    let id = file_identity(&file).map_err(|_| AppearanceError::Unavailable)?;
    check_regular(&file, id).map_err(|_| AppearanceError::Unavailable)?;
    let bytes = read_file(&file)?;
    check_regular(&file, id).map_err(|_| AppearanceError::Unavailable)?;
    dir.revalidate().map_err(|_| AppearanceError::Unavailable)?;
    roots.revalidate().map_err(|_| AppearanceError::Unavailable)?;
    let settings = portable::decode(&bytes).map_err(|_| AppearanceError::Invalid)?;
    Ok((Some(Sha256::digest(&bytes).into()), settings))
}

fn inherited_for_site(owner: &OrdinaryAppearanceStore, id: &str, mut settings: SiteLaunchPreferences) -> Result<SiteLaunchPreferences, AppearanceError> {
    use std::io::Read;
    let roots = owner.roots.as_ref().ok_or(AppearanceError::Unavailable)?;
    roots.revalidate().map_err(|_| AppearanceError::Unavailable)?;
    let dir = DirectoryLease::from_file(open_render_directory(&roots.handles.directories[0].file, "sites", false)
        .map_err(|_| AppearanceError::Unavailable)?).map_err(|_| AppearanceError::Unavailable)?;
    check_parent(&roots.handles.directories[0].facts, &dir.facts).map_err(|_| AppearanceError::Unavailable)?;
    let file = open_fixed(&dir.file, "library.json", false).map_err(|_| AppearanceError::Unavailable)?;
    let identity = file_identity(&file).map_err(|_| AppearanceError::Unavailable)?;
    check_regular(&file, identity).map_err(|_| AppearanceError::Unavailable)?;
    let mut bytes = Vec::new();
    (&file).take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes).map_err(|_| AppearanceError::Unavailable)?;
    if bytes.len() > 4 * 1024 * 1024 { return Err(AppearanceError::Invalid); }
    check_regular(&file, identity).map_err(|_| AppearanceError::Unavailable)?;
    dir.revalidate().map_err(|_| AppearanceError::Unavailable)?;
    roots.revalidate().map_err(|_| AppearanceError::Unavailable)?;
    let library: Value = serde_json::from_slice(&bytes).map_err(|_| AppearanceError::Invalid)?;
    let sites = portable::versions(&library).map_err(|_| AppearanceError::Invalid)?;
    let versions = sites.get(id).ok_or(AppearanceError::Invalid)?;
    if !settings.version_id.is_empty() && !versions.contains(&settings.version_id) {
        settings.version_id.clear();
    }
    Ok(settings)
}
pub(crate) fn portable_site_launch_settings(profile: Arc<OrdinaryProfile>, library: &Value) -> Result<Option<Vec<u8>>, AppearanceError> {
    let owner = OrdinaryAppearanceStore::open(profile)?;
    let raw = owner.load_envelope()?;
    let envelope = match raw.as_ref() {
        Some(raw) => parse(raw)?,
        None => Value::Object(Map::new()),
    };
    let (_, mut inherited) = imported_settings(&owner)?;
    let sites = portable::versions(library).map_err(|_| AppearanceError::Invalid)?;
    let mut records = std::collections::BTreeMap::new();
    for (id, versions) in sites {
        let key = format!("musebench.sites.setup.v1:{id}");
        let candidate = match envelope.get(&key) {
            None => inherited.remove(&id),
            Some(Value::Null) => None,
            Some(Value::String(s)) if s.is_empty() => None,
            Some(Value::String(s)) => Some(SiteLaunchPreferences::stored(s)?),
            _ => return Err(AppearanceError::Invalid),
        };
        if let Some(mut p) = candidate {
            if !versions.contains(&p.version_id) {
                p.version_id.clear();
            }
            records.insert(id, p);
        }
    }
    portable::encode(records).map_err(|_| AppearanceError::Invalid)
}
pub struct SavedSiteSetup {
    profile: Arc<OrdinaryProfile>,
    key: String,
    hash: Option<[u8; 32]>,
    inherited_hash: Option<Option<[u8; 32]>>,
    pub value: SiteLaunchPreferences,
    pub warning: bool,
}
impl SavedSiteSetup {
    pub fn read(profile: Arc<OrdinaryProfile>, id: &str) -> Result<Self, AppearanceError> {
        if !site_id(id) {
            return Err(AppearanceError::Invalid);
        }
        let owner = OrdinaryAppearanceStore::open(profile.clone())?;
        let raw = owner.load_envelope()?;
        let key = format!("musebench.sites.setup.v1:{id}");
        let outer = match &raw {
            Some(raw) => parse(raw)?,
            None => Value::Object(Map::new()),
        };
        let mut inherited_hash = None;
        let candidate = match outer.get(&key) {
            None => imported_settings(&owner).and_then(|(digest, mut records)| {
                inherited_hash = Some(digest);
                match records.remove(id) {
                    Some(settings) => inherited_for_site(&owner, id, settings),
                    None => Ok(SiteLaunchPreferences::default()),
                }
            }),
            Some(Value::Null) => Ok(SiteLaunchPreferences::default()),
            Some(Value::String(s)) if s.is_empty() => Ok(SiteLaunchPreferences::default()),
            Some(Value::String(s)) => SiteLaunchPreferences::stored(s),
            _ => Err(AppearanceError::Invalid),
        };
        let warning = candidate.is_err();
        Ok(Self {
            profile,
            key,
            hash: hash(&raw),
            inherited_hash,
            value: candidate.unwrap_or_default(),
            warning,
        })
    }
    pub fn save(&self, next: &SiteLaunchPreferences) -> Result<Self, AppearanceError> {
        let normalized = next.normalized()?;
        let mut store = OrdinaryAppearanceStore::open(self.profile.clone())?;
        let raw = store.load_envelope()?;
        if hash(&raw) != self.hash || self.inherited_hash.is_some_and(|expected| imported_settings(&store).map(|(actual, _)| actual).ok() != Some(expected)) {
            return Err(AppearanceError::Conflict);
        }
        let mut outer = match raw.as_ref() {
            Some(bytes) => parse(bytes)?
                .as_object()
                .cloned()
                .ok_or(AppearanceError::Invalid)?,
            None => Map::new(),
        };
        let inner = serde_json::to_string(&normalized).map_err(|_| AppearanceError::Invalid)?;
        outer.insert(self.key.clone(), Value::String(inner));
        let bytes = serde_json::to_vec(&outer).map_err(|_| AppearanceError::Invalid)?;
        store.publish_envelope(self.hash, &bytes)?;
        Ok(Self {
            profile: self.profile.clone(),
            key: self.key.clone(),
            hash: Some(Sha256::digest(&bytes).into()),
            inherited_hash: None,
            value: normalized,
            warning: false,
        })
    }
}
