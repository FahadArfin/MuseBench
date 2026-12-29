// Ordinary-profile fixed-slot owner for the same envelope used by Settings fixtures.
// It does not read Chromium storage or the installed application profile.
use super::*;
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fmt;

mod background_preference { include!("ordinary_background_preference.rs"); }
pub use background_preference::SavedBackgroundPreference;
mod muse_card { include!("ordinary_muse_card.rs"); }
pub use muse_card::SavedMuseCard;
mod desktop_assist {include!("ordinary_desktop_assist.rs");}
pub use desktop_assist::{DesktopAssistApp,SavedDesktopAssist};
mod saved_reply_feedback {include!("saved_reply_feedback.rs");}
pub use saved_reply_feedback::SavedReplyFeedback;
pub(super) mod task_root_pins { include!("saved_task_root_pins.rs"); }
const SLOT: &str = "settings-local-storage.json";
const KEY: &str = "musebench.preferences.v1";
const MAX_BYTES: usize = 256 * 1024;
include!("new_chat_defaults.rs");
mod preference_export { use super::*; include!("portable_preferences_export.rs"); }
pub(super) mod renderer_speech { include!("ordinary_renderer_speech.rs"); }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceError {
    Unavailable,
    Invalid,
    Conflict,
    Unknown,
}
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct VoiceCallPreferences {
    pub rain: bool,
    pub language: usize,
    pub duration: usize,
    pub idle: usize,
    pub output: String,
    pub headphones: bool,
    pub retain: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrdinaryAppearance {
    pub voice_call: VoiceCallPreferences,
    pub chat_defaults: NewChatDefaults,
    pub enter_to_send: bool,
    pub show_predictions: bool,
    pub muse_predictions: bool,
    pub auto_preview_files: bool,
    pub notify_completion: bool,
    pub notify_attention: bool,
    pub notification_sound: bool,
    pub notification_tone: String,
    pub notification_intensity: String,
    pub notification_volume: Option<u8>,
    pub notification_pcm: Arc<[u8]>,
    pub windows_dictation: bool,
    pub theme: String,
    pub text_size: String,
    pub font: String,
    pub reduced_motion: bool,
    pub sidebar_collapsed: bool,
    pub sidebar_groups: [u8; 3],
    pub wide_transcript: bool,
}
impl Default for OrdinaryAppearance {
    fn default() -> Self {
        Self {
            chat_defaults: NewChatDefaults::default(),
            enter_to_send: true,
            show_predictions: true,
            muse_predictions: false,
            auto_preview_files: true,
            notify_completion: false,
            notify_attention: false,
            notification_sound: false,
            notification_tone: "system".into(),
            notification_intensity: "medium".into(),
            notification_volume: None,
            notification_pcm: Arc::default(),
            windows_dictation: false,
            voice_call: Default::default(),
            theme: "dark".into(),
            text_size: "medium".into(),
            font: "system".into(),
            reduced_motion: false,
            sidebar_collapsed: false,
            sidebar_groups: [0,1,2],
            wide_transcript: false,
        }
    }
}
impl OrdinaryAppearance {
    fn valid(&self) -> bool {
        matches!(self.notification_tone.as_str(), "system" | "bell" | "ripple" | "pulse" | "custom")
            && (self.notification_tone != "custom" || !self.notification_pcm.is_empty())
            && self.notification_pcm.len() <= 144000 && self.notification_pcm.len() % 2 == 0
            && self.notification_volume.is_none_or(|v| v <= 100)
            && matches!(self.notification_intensity.as_str(), "soft" | "medium" | "strong")
            && self.chat_defaults.valid() && matches!(self.theme.as_str(), "dark" | "light" | "system")
            && matches!(self.text_size.as_str(), "small" | "medium" | "large")
            && matches!(self.font.as_str(), "system" | "mono")
    }
    pub fn alert_volume(&self) -> u8 {
        self.notification_volume.unwrap_or(match self.notification_intensity.as_str() {
            "soft" => 19, "strong" => 100, _ => 52,
        })
    }
    pub fn as_preferences(&self) -> Map<String, Value> {
        Map::from_iter([
            ("theme".into(), Value::String(self.theme.clone())),
            ("textSize".into(), Value::String(self.text_size.clone())),
            ("font".into(), Value::String(self.font.clone())),
            ("reducedMotion".into(), Value::Bool(self.reduced_motion)),
            ("sidebarCollapsed".into(), Value::Bool(self.sidebar_collapsed)),
            ("sidebarGroupOrder".into(), serde_json::json!(self.sidebar_groups)),
            ("transcriptWidth".into(), Value::String(if self.wide_transcript { "wide" } else { "narrow" }.into())),
        ])
    }
}
// Reject duplicate keys at every level so rewriting never silently discards
// an unrecognized coexisting setting. Unknown JSON fields remain intact.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("unambiguous JSON")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(Value::Bool(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(Value::Number(v.into())))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(Value::Number(v.into())))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Unique, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| Unique(Value::Number(n)))
                    .ok_or_else(|| E::custom("invalid number"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(Value::String(v.into())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Unique, E> {
                Ok(Unique(Value::String(v)))
            }
            fn visit_none<E: de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut out = Vec::new();
                while let Some(v) = a.next_element::<Unique>()? {
                    out.push(v.0);
                }
                Ok(Unique(Value::Array(out)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut out = Map::new();
                while let Some(k) = a.next_key::<String>()? {
                    if out.contains_key(&k) {
                        return Err(de::Error::custom("duplicate key"));
                    }
                    out.insert(k, a.next_value::<Unique>()?.0);
                }
                Ok(Unique(Value::Object(out)))
            }
        }
        d.deserialize_any(V)
    }
}
fn parse(bytes: &[u8]) -> Result<Value, AppearanceError> {
    let mut d = serde_json::Deserializer::from_slice(bytes);
    let value = Unique::deserialize(&mut d)
        .map_err(|_| AppearanceError::Invalid)?
        .0;
    d.end().map_err(|_| AppearanceError::Invalid)?;
    Ok(value)
}
fn parse_envelope(
    raw: Option<&[u8]>,
) -> Result<(Map<String, Value>, Map<String, Value>, OrdinaryAppearance), AppearanceError> {
    let outer = match raw {
        None => Map::new(),
        Some(bytes) if bytes.len() <= MAX_BYTES => parse(bytes)?
            .as_object()
            .cloned()
            .ok_or(AppearanceError::Invalid)?,
        _ => return Err(AppearanceError::Invalid),
    };
    let prefs = match outer.get(KEY) {
        None => Map::new(),
        Some(Value::String(s)) if s.len() <= 16384 => parse(s.as_bytes())?
            .as_object()
            .cloned()
            .ok_or(AppearanceError::Invalid)?,
        _ => return Err(AppearanceError::Invalid),
    };
    let mut value = OrdinaryAppearance::default();
    value.chat_defaults = NewChatDefaults::from_preferences(&prefs);
    // Earlier desktop versions used a different default and did not write the marker.
    value.enter_to_send = prefs.get("enterToSendVersion").and_then(Value::as_f64) != Some(1.0)
        || prefs.get("enterToSend").and_then(Value::as_bool).unwrap_or(true);
    value.auto_preview_files = prefs.get("autoPreviewFiles").and_then(Value::as_bool).unwrap_or(true);
    value.show_predictions = prefs.get("showPredictions").and_then(Value::as_bool).unwrap_or(true);
    value.muse_predictions = prefs.get("musePredictions").and_then(Value::as_bool).unwrap_or(false);
    // The original reader accepts explicit booleans and defaults each missing or malformed switch to off.
    value.notify_completion = prefs.get("notifyCompletion").and_then(Value::as_bool).unwrap_or(false);
    value.notify_attention = prefs.get("notifyAttention").and_then(Value::as_bool).unwrap_or(false);
    use base64::Engine as _;
    value.notification_volume = prefs.get("notificationVolume").and_then(Value::as_u64)
        .filter(|&v| v <= 100).map(|v| v as u8);
    // Store only normalized mono PCM in a separate local slot, outside portable preferences.
    if let Some(audio) = outer.get("musebench.alertPcm.v1").and_then(Value::as_str)
        .filter(|s|s.len()<=192000).and_then(|s|base64::engine::general_purpose::STANDARD.decode(s).ok())
        .filter(|pcm| !pcm.is_empty() && pcm.len()%2==0) {
        value.notification_pcm = audio.into();
    }
    if prefs.get("notificationTone").and_then(Value::as_str)==Some("custom") {
        value.notification_tone = if value.notification_pcm.is_empty() {"bell"} else {"custom"}.into();
        if value.notification_pcm.is_empty() { value.notification_volume = Some(0); }
    }
    if let Some(tone @ ("system" | "bell" | "ripple" | "pulse")) = prefs.get("notificationTone").and_then(Value::as_str) {
        value.notification_tone = tone.into();
    }
    if let Some(level @ ("soft" | "medium" | "strong")) = prefs.get("notificationIntensity").and_then(Value::as_str) {
        value.notification_intensity = level.into();
    }
    value.voice_call = prefs.get("voiceCall").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    value.windows_dictation = prefs.get("windowsDictation").and_then(Value::as_bool).unwrap_or(false);
    value.notification_sound = prefs.get("notificationSound").and_then(Value::as_bool).unwrap_or(false);
    if let Some(v) = prefs.get("theme") {
        value.theme = v.as_str().ok_or(AppearanceError::Invalid)?.into();
    }
    if let Some(v) = prefs.get("textSize") {
        value.text_size = v.as_str().ok_or(AppearanceError::Invalid)?.into();
    }
    if let Some(v) = prefs.get("font") {
        value.font = v.as_str().ok_or(AppearanceError::Invalid)?.into();
    }
    if let Some(v) = prefs.get("reducedMotion") {
        value.reduced_motion = v.as_bool().ok_or(AppearanceError::Invalid)?;
    }
    if let Some(order) = prefs.get("sidebarGroupOrder")
        .and_then(|v| serde_json::from_value::<[u8; 3]>(v.clone()).ok())
        .filter(|a| a.contains(&0) && a.contains(&1) && a.contains(&2))
    {
        value.sidebar_groups = order;
    }
    if let Some(v) = prefs.get("sidebarCollapsed") {
        value.sidebar_collapsed = v.as_bool().ok_or(AppearanceError::Invalid)?;
    }
    value.wide_transcript = prefs.get("transcriptWidth").and_then(Value::as_str) == Some("wide");
    if !value.valid() {
        return Err(AppearanceError::Invalid);
    }
    Ok((outer, prefs, value))
}
fn read_file(file: &File) -> Result<Vec<u8>, AppearanceError> {
    let size = file
        .metadata()
        .map_err(|_| AppearanceError::Unavailable)?
        .len();
    if size > MAX_BYTES as u64 {
        return Err(AppearanceError::Invalid);
    }
    let mut bytes = vec![0; size as usize];
    let mut pos = 0;
    while pos < bytes.len() {
        let n = file
            .seek_read(&mut bytes[pos..], pos as u64)
            .map_err(|_| AppearanceError::Unavailable)?;
        if n == 0 {
            return Err(AppearanceError::Unavailable);
        }
        pos += n;
    }
    if file
        .metadata()
        .map_err(|_| AppearanceError::Unavailable)?
        .len()
        != size
    {
        return Err(AppearanceError::Unavailable);
    }
    Ok(bytes)
}
pub(super) fn open_fixed(parent: &File, name: &str, create: bool) -> Result<File, ProfileError> {
    if name.is_empty() || matches!(name, "." | "..") || name.len() > 200 || name.contains(['\\', '/', ':', '\0']) {
        return Err(ProfileError::InvalidRequest);
    }
    let mut chars: Vec<u16> = name.encode_utf16().collect();
    let n = u16::try_from(chars.len() * 2).map_err(|_| ProfileError::InvalidRequest)?;
    let mut u = UnicodeString {
        length: n,
        maximum_length: n,
        buffer: chars.as_mut_ptr(),
    };
    let a = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &mut u,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security: std::ptr::null_mut(),
        qos: std::ptr::null_mut(),
    };
    let mut h = std::ptr::null_mut();
    let mut io = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    let access = if create {
        0x10000 | 1 | 2 | READ_ATTRIBUTES | SYNCHRONIZE
    } else {
        1 | READ_ATTRIBUTES | SYNCHRONIZE
    };
    // The synchronous call borrows the parent handle, name buffer, and
    // status block. All remain live on this thread until it returns.
    let status = unsafe {
        NtCreateFile(
            &mut h,
            access,
            &a,
            &mut io,
            std::ptr::null(),
            0x80,
            1,
            if create { FILE_CREATE } else { FILE_OPEN },
            SYNCHRONOUS_NONALERT | FILE_NON_DIRECTORY,
            std::ptr::null(),
            0,
        )
    };
    let f = if !h.is_null() && h as isize != -1 {
        Some(unsafe { File::from_raw_handle(h) })
    } else {
        None
    };
    if status != 0 || io.status_or_pointer as i32 != 0 {
        return Err(if matches!(status as u32, 0xc0000034 | 0xc000003a) {
            ProfileError::MissingEntry
        } else {
            ProfileError::CreationFailed
        });
    }
    if io.information != if create { 2 } else { 1 } {
        return Err(ProfileError::CreationFailed);
    }
    f.ok_or(ProfileError::CreationFailed)
}
#[repr(C)]
struct Rename {
    replace: u8,
    root: *mut c_void,
    name_bytes: u32,
    name: [u16; 64],
}
fn replace(file: &File) -> Result<(), AppearanceError> {
    replace_named(file, SLOT)
}
fn delete_unpublished(file:&File)->Result<(),AppearanceError> {
    mark_delete_on_close(file).map_err(|_|AppearanceError::Unavailable)
}
pub(super) fn replace_worktree_record(file:&File,uuid:&str)->Result<(),AppearanceError>{
    if uuid.len()!=36 || !uuid.bytes().enumerate().all(|(i,b)|if matches!(i,8|13|18|23){b==b'-'}else{b.is_ascii_digit()||(b'a'..=b'f').contains(&b)}){return Err(AppearanceError::Unknown);}
    replace_named(file,&format!("{uuid}.json"))
}
pub(super) fn replace_extension_reviews(file:&File)->Result<(),AppearanceError>{replace_named(file,"extension-reviews.json")}
pub(super) fn publish_extension_reviews(file:&File, replace:bool)->Result<(),AppearanceError>{rename_named(file,"extension-reviews.json",replace)}
pub(super) fn publish_mcp_settings(file: &File, replace: bool, backup: bool) -> Result<(), AppearanceError> {
    rename_named(file, if backup { "settings.json.musebench-backup" } else { "settings.json" }, replace)
}
pub(super) fn publish_hook_presets(file:&File, replace:bool)->Result<(),AppearanceError>{rename_named(file,"hook-presets.json",replace)}
pub(super) fn publish_skill_imports(file:&File, replace:bool)->Result<(),AppearanceError>{rename_named(file,"skill-imports.json",replace)}
pub(super) fn publish_code_billing(file:&File,replace:bool)->Result<(),AppearanceError>{rename_named(file,"code-billing.bin",replace)}
pub(super) fn publish_voice_budget(file:&File, replace:bool)->Result<(),AppearanceError>{rename_named(file,"voice-budget.json",replace)}
pub(super) fn publish_mobile_devices(file:&File, replace:bool)->Result<(),AppearanceError>{rename_named(file,"mobile-devices.bin",replace)}
pub(super) fn publish_local_profiles(file: &File, replace: bool) -> Result<(), AppearanceError> {
    rename_named(file, "native-personal-profiles.bin", replace)
}
pub(super) fn replace_project_actions(file: &File) -> Result<(), AppearanceError> { replace_named(file,"actions.json") }
pub(super) fn replace_pins(file: &File) -> Result<(), AppearanceError> {
    replace_named(file, "meta-chat-pins.json")
}
fn replace_named(file: &File, leaf: &str) -> Result<(), AppearanceError> {
    rename_named(file,leaf,true)
}
fn rename_leaf(leaf: &str) -> Result<Vec<u16>, AppearanceError> {
    if leaf.is_empty() || matches!(leaf, "." | "..") || leaf.contains(['\\', '/', ':', '\0']) {
        return Err(AppearanceError::Unavailable);
    }
    let name = leaf.encode_utf16().take(65).collect::<Vec<_>>();
    if name.len() > 64 {
        return Err(AppearanceError::Unavailable);
    }
    Ok(name)
}
fn rename_named(file: &File, leaf: &str, replace: bool) -> Result<(), AppearanceError> {
    let name = rename_leaf(leaf)?;
    let mut info = Rename {
        replace: u8::from(replace),
        root: std::ptr::null_mut(),
        name_bytes: (name.len() * 2) as u32,
        name: [0; 64],
    };
    info.name[..name.len()].copy_from_slice(&name);
    let mut io = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    // NtSetInformationFile consumes the borrowed handle and stack buffer
    // synchronously; neither is released until the call returns.
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut io,
            &info as *const _ as *const c_void,
            std::mem::size_of::<Rename>() as u32,
            10,
        )
    };
    if status != 0 || io.status_or_pointer as i32 != 0 {
        return Err(AppearanceError::Unknown);
    }
    Ok(())
}
fn hash(raw: &Option<Vec<u8>>) -> Option<[u8; 32]> {
    raw.as_ref().map(|v| Sha256::digest(v).into())
}
pub struct AppearanceRead {
    owner: [u8; 16],
    revision: u64,
    hash: Option<[u8; 32]>,
    appearance: OrdinaryAppearance,
}
impl AppearanceRead {
    pub fn appearance(&self) -> &OrdinaryAppearance {
        &self.appearance
    }
}
/// Review across idle native windows without holding the source worker's writer lease.
pub struct SavedAppearance {
    profile: Arc<OrdinaryProfile>,
    hash: Option<[u8;32]>,
    pub value: OrdinaryAppearance,
}
impl SavedAppearance {
    pub fn read(profile:Arc<OrdinaryProfile>)->Result<Self,AppearanceError>{
        let store=OrdinaryAppearanceStore::open(profile.clone())?;
        let read=store.read()?;
        Ok(Self{profile,hash:read.hash,value:read.appearance})
    }

    pub fn save(&self,next:&OrdinaryAppearance)->Result<Self,AppearanceError>{
        let mut store=OrdinaryAppearanceStore::open(self.profile.clone())?;
        let read=store.read()?;
        if read.hash!=self.hash || read.appearance!=self.value{return Err(AppearanceError::Conflict)}
        let saved=store.commit(&read,next)?;
        Ok(Self{profile:self.profile.clone(),hash:saved.hash,value:saved.appearance})
    }
}
pub(crate) struct OrdinaryAppearanceStore {
    roots: Option<OrdinarySourceRoots>,
    owner: [u8; 16],
    revision: u64,
    unknown: bool,
    evidence: Option<File>,
}
impl OrdinaryAppearanceStore {
    pub(crate) fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, AppearanceError> {
        {
            let mut held = profile
                .appearance_in_use
                .lock()
                .map_err(|_| AppearanceError::Unavailable)?;
            if *held {
                return Err(AppearanceError::Unavailable);
            }
            *held = true;
        }
        let roots = match OrdinarySourceRoots::prepare(profile.clone()) {
            Ok(v) => v,
            Err(_) => {
                if let Ok(mut v) = profile.appearance_in_use.lock() {
                    *v = false;
                }
                return Err(AppearanceError::Unavailable);
            }
        };
        let mut owner = [0; 16];
        if getrandom::fill(&mut owner).is_err() {
            if let Ok(mut v) = profile.appearance_in_use.lock() {
                *v = false;
            }
            return Err(AppearanceError::Unavailable);
        }
        Ok(Self {
            roots: Some(roots),
            owner,
            revision: 0,
            unknown: false,
            evidence: None,
        })
    }
    fn load_envelope(&self) -> Result<Option<Vec<u8>>, AppearanceError> {
        if self.unknown {
            return Err(AppearanceError::Unknown);
        }
        let roots = self.roots.as_ref().ok_or(AppearanceError::Unavailable)?;
        roots
            .revalidate()
            .map_err(|_| AppearanceError::Unavailable)?;
        let file = match open_fixed(&roots.handles.directories[0].file, SLOT, false) {
            Ok(v) => v,
            Err(ProfileError::MissingEntry) => return Ok(None),
            Err(_) => return Err(AppearanceError::Unavailable),
        };
        let id = file_identity(&file).map_err(|_| AppearanceError::Unavailable)?;
        check_regular(&file, id).map_err(|_| AppearanceError::Unavailable)?;
        let bytes = read_file(&file)?;
        parse(&bytes)?.as_object().ok_or(AppearanceError::Invalid)?;
        roots
            .revalidate()
            .map_err(|_| AppearanceError::Unavailable)?;
        Ok(Some(bytes))
    }
    pub(crate) fn read(&self) -> Result<AppearanceRead, AppearanceError> {
        let raw = self.load_envelope()?;
        let (_, _, appearance) = parse_envelope(raw.as_deref())?;
        Ok(AppearanceRead {
            owner: self.owner,
            revision: self.revision,
            hash: hash(&raw),
            appearance,
        })
    }
    pub(crate) fn commit(
        &mut self,
        read: &AppearanceRead,
        next: &OrdinaryAppearance,
    ) -> Result<AppearanceRead, AppearanceError> {
        if self.unknown {
            return Err(AppearanceError::Unknown);
        }
        if read.owner != self.owner || read.revision != self.revision || !next.valid() {
            return Err(AppearanceError::Conflict);
        }
        let raw = self.load_envelope()?;
        if hash(&raw) != read.hash {
            return Err(AppearanceError::Conflict);
        }
        let (mut outer, mut prefs, current) = parse_envelope(raw.as_deref())?;
        if current != read.appearance {
            return Err(AppearanceError::Conflict);
        }
        if current.chat_defaults.reasoning != next.chat_defaults.reasoning {
            prefs.insert("defaultReasoning".into(), Value::String(next.chat_defaults.reasoning.clone()));
        }
        if current.chat_defaults.approval != next.chat_defaults.approval {
            prefs.insert("defaultApproval".into(), Value::String(next.chat_defaults.approval.clone()));
        }
        if current.enter_to_send != next.enter_to_send {
            prefs.insert("enterToSend".into(), Value::Bool(next.enter_to_send));
            prefs.insert("enterToSendVersion".into(), Value::from(1));
        }
        if current.show_predictions != next.show_predictions {
            prefs.insert("showPredictions".into(), Value::Bool(next.show_predictions));
        }
        if current.muse_predictions != next.muse_predictions {
            prefs.insert("musePredictions".into(), Value::Bool(next.muse_predictions));
        }
        for (key, before, after) in [
            ("autoPreviewFiles", current.auto_preview_files, next.auto_preview_files),
            ("notifyCompletion", current.notify_completion, next.notify_completion),
            ("notifyAttention", current.notify_attention, next.notify_attention),
            ("notificationSound", current.notification_sound, next.notification_sound),
            ("windowsDictation", current.windows_dictation, next.windows_dictation),
        ] {
            if before != after { prefs.insert(key.into(), Value::Bool(after)); }
        }
        for (key, before, after) in [
            ("notificationTone", &current.notification_tone, &next.notification_tone),
            ("notificationIntensity", &current.notification_intensity, &next.notification_intensity),
        ] {
            if before != after { prefs.insert(key.into(), Value::String(after.clone())); }
        }
        if current.voice_call != next.voice_call {
            prefs.insert("voiceCall".into(), serde_json::json!(next.voice_call));
        }
        if current.notification_pcm != next.notification_pcm {
            use base64::Engine as _;
            if next.notification_pcm.is_empty() {
                outer.remove("musebench.alertPcm.v1");
            } else {
                outer.insert("musebench.alertPcm.v1".into(), Value::String(
                    base64::engine::general_purpose::STANDARD.encode(&next.notification_pcm)));
            }
        }
        if current.notification_volume != next.notification_volume {
            if let Some(volume) = next.notification_volume {
                prefs.insert("notificationVolume".into(), Value::from(volume));
            } else {
                prefs.remove("notificationVolume");
            }
        }
        for (k, v) in next.as_preferences() {
            if k != "transcriptWidth" || current.wide_transcript != next.wide_transcript {
                prefs.insert(k, v);
            }
        }
        let inner = serde_json::to_string(&prefs).map_err(|_| AppearanceError::Invalid)?;
        if inner.len() > 16384 {
            return Err(AppearanceError::Invalid);
        }
        outer.insert(KEY.into(), Value::String(inner));
        let bytes = serde_json::to_vec(&outer).map_err(|_| AppearanceError::Invalid)?;
        self.publish_envelope(read.hash,&bytes)?;
        self.read().map_err(|_| {
            self.unknown = true;
            AppearanceError::Unknown
        })
    }
    fn publish_envelope(&mut self,expected:Option<[u8;32]>,bytes:&[u8])->Result<(),AppearanceError>{
        if self.unknown{return Err(AppearanceError::Unknown);}
        if bytes.len() > MAX_BYTES {
            return Err(AppearanceError::Invalid);
        }
        let roots = self.roots.as_ref().ok_or(AppearanceError::Unavailable)?;
        roots
            .revalidate()
            .map_err(|_| AppearanceError::Unavailable)?;
        let parent = &roots.handles.directories[0].file;
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| AppearanceError::Unavailable)?;
        let name = format!(".settings-local-storage-{}.tmp", hex(&nonce));
        let mut temp = open_fixed(parent, &name, true).map_err(|_| AppearanceError::Unavailable)?;
        let id = match file_identity(&temp) {
            Ok(id) => id,
            Err(_) => { self.discard_unpublished(temp); return Err(AppearanceError::Unavailable); }
        };
        if check_regular(&temp,id).is_err() {
            self.discard_unpublished(temp);
            return Err(AppearanceError::Unavailable);
        }
        if temp
            .write_all(&bytes)
            .and_then(|_| temp.sync_all())
            .is_err()
        {
            self.discard_unpublished(temp);
            return Err(AppearanceError::Unavailable);
        }
        let current=match self.load_envelope() {
            Ok(current)=>current,
            Err(error)=>{self.discard_unpublished(temp);return Err(error);}
        };
        if hash(&current) != expected {
            self.discard_unpublished(temp);
            return Err(AppearanceError::Conflict);
        }
        if roots.revalidate().is_err() {
            self.evidence = Some(temp);
            self.unknown = true;
            return Err(AppearanceError::Unknown);
        }
        if replace(&temp).is_err() {
            self.evidence = Some(temp);
            self.unknown = true;
            return Err(AppearanceError::Unknown);
        }
        drop(temp);
        let verified = (|| {
            let file = open_fixed(parent, SLOT, false).map_err(|_| AppearanceError::Unknown)?;
            check_regular(&file, id).map_err(|_| AppearanceError::Unknown)?;
            if read_file(&file)? != bytes {
                return Err(AppearanceError::Unknown);
            }
            roots.revalidate().map_err(|_| AppearanceError::Unknown)?;
            Ok(file)
        })();
        let file = match verified {
            Ok(v) => v,
            Err(_) => {
                self.unknown = true;
                return Err(AppearanceError::Unknown);
            }
        };
        self.revision = match self.revision.checked_add(1) {
            Some(v) => v,
            None => {
                self.unknown = true;
                self.evidence = Some(file);
                return Err(AppearanceError::Unknown);
            }
        };
        drop(file);
        Ok(())
    }
    // The handle is the fresh exclusive temp, and rename has not been tried.
    // If disposition fails, retain the original handle as evidence; never
    // unlink a pathname that could now identify a different file.
    fn discard_unpublished(&mut self,file:File) {
        if delete_unpublished(&file).is_err() {self.evidence=Some(file);}
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn appearance_unpublished_cleanup_preserves_existing_slot() {
    use std::{fs, os::windows::fs::OpenOptionsExt, path::PathBuf};
    let source=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/ordinary_profile.rs").canonicalize().unwrap();
    let checkout=source.ancestors().find(|p|p.join("rust/Cargo.toml").is_file() && p.join("package.json").is_file() && p.join(".git").exists()).unwrap();
    let artifacts=checkout.join("artifacts/p3-ordinary-profile-tests");
    fs::create_dir_all(&artifacts).unwrap();
    let artifacts=artifacts.canonicalize().unwrap();assert!(artifacts.starts_with(checkout));
    let mut nonce=[0u8;16];getrandom::fill(&mut nonce).unwrap();
    let directory=artifacts.join(format!("appearance-cleanup-{}",hex(&nonce)));
    fs::create_dir(&directory).unwrap();
    let parent=fs::OpenOptions::new().read(true).custom_flags(0x02000000).open(&directory).unwrap();
    let slot=directory.join(SLOT);fs::write(&slot,b"original").unwrap();
    for suffix in ["short","complete"] {
        let name=format!(".settings-local-storage-{suffix}.tmp");
        let mut temp=open_fixed(&parent,&name,true).unwrap();
        temp.write_all(suffix.as_bytes()).unwrap();temp.sync_all().unwrap();
        delete_unpublished(&temp).unwrap();drop(temp);
        assert!(!directory.join(name).exists());assert_eq!(fs::read(&slot).unwrap(),b"original");
    }
    drop(parent);fs::remove_file(slot).unwrap();fs::remove_dir(directory).unwrap();
}
impl Drop for OrdinaryAppearanceStore {
    fn drop(&mut self) {
        if self.unknown {
            if let Some(roots) = self.roots.take() {
                std::mem::forget(roots);
            }
            if let Some(file) = self.evidence.take() {
                std::mem::forget(file);
            }
            return;
        }
        if let Some(roots) = self.roots.as_ref() {
            if let Ok(mut flag) = roots.profile.appearance_in_use.lock() {
                *flag = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_appearance_rejects_ambiguous_and_invalid_preferences() {
        assert!(parse_envelope(Some(
            br#"{"musebench.preferences.v1":"{\"theme\":\"dark\",\"theme\":\"light\"}"}"#
        ))
        .is_err());
        assert!(parse_envelope(Some(
            br#"{"musebench.preferences.v1":"{\"theme\":\"invalid\"}"}"#
        ))
        .is_err());
        assert!(parse_envelope(Some(br#"{"other":{"dup":1,"dup":2}}"#)).is_err());
        assert!(parse_envelope(Some(br#"{"musebench.preferences.v1":"{\"sidebarCollapsed\":\"yes\"}"}"#)).is_err());
    }
    #[test]
    fn ordinary_sidebar_preference_uses_original_key_and_default() {
        let (_, _, empty) = parse_envelope(None).unwrap();
        assert_eq!(empty.sidebar_groups,[0,1,2]);
        let (_,_,sorted)=parse_envelope(Some(br#"{"musebench.preferences.v1":"{\"sidebarGroupOrder\":[2,0,1]}"}"#)).unwrap();
        assert_eq!(sorted.sidebar_groups,[2,0,1]);
        assert_eq!(sorted.as_preferences()["sidebarGroupOrder"],serde_json::json!([2,0,1]));
        let (_,_,invalid)=parse_envelope(Some(br#"{"musebench.preferences.v1":"{\"sidebarGroupOrder\":[2,2,1]}"}"#)).unwrap();
        assert_eq!(invalid.sidebar_groups,[0,1,2]);
        assert!(!empty.sidebar_collapsed);
        assert!(!empty.wide_transcript);
        let (_, prefs, stored) = parse_envelope(Some(br#"{"musebench.preferences.v1":"{\"sidebarCollapsed\":true,\"transcriptWidth\":\"wide\",\"future\":42}"}"#)).unwrap();
        assert!(stored.sidebar_collapsed);
        assert_eq!(stored.as_preferences()["transcriptWidth"], "wide");
        assert_eq!(stored.as_preferences()["sidebarCollapsed"], true);
        assert_eq!(prefs["future"], 42);
    }
}

mod sites_setup {use super::*;include!("ordinary_sites_launch_setup.rs");}
pub use sites_setup::{SavedSiteSetup,SiteLaunchPreferences};
pub(crate) use sites_setup::portable_site_launch_settings;

#[cfg(test)]
mod rename_leaf_tests {
    use super::*;

    #[test]
    fn rename_leaf_rejects_invalid_and_oversized_names() {
        for name in ["", ".", "..", "a/b", "a:b", "a\0b"] {
            assert!(rename_leaf(name).is_err());
        }
        assert!(rename_leaf(&"x".repeat(64)).is_ok());
        assert!(rename_leaf(&"x".repeat(65)).is_err());
        assert!(rename_leaf(&"\u{1f600}".repeat(33)).is_err());
    }
}
