//! Explicit ordinary-mode intent only. Parsing never owns/opens a profile,
//! verifies inherited authority, resolves a package, or permits execution.
use std::path::{Path, PathBuf};

/// Requested vocabulary, not evidence of a verified runtime/profile owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeOwnerScope {
    DisposableFixture,
    OrdinaryCodeCliOwned,
}
/// One future worker identity; callers cannot supply a script or module path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixedOrdinaryWorker {
    CodeExecCliOwnedV1,
}
impl FixedOrdinaryWorker {
    pub fn relative_path(self) -> &'static str {
        "src/compat/native-ordinary-code-worker.mjs"
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntentError;
impl std::fmt::Display for IntentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ordinary launch intent rejected")
    }
}
impl std::error::Error for IntentError {}

/// Borrowed syntax claim, never an authenticated generation/capability lease.
/// Capability data is not retained or exposed by the returned intent.
pub struct UnverifiedOwnerClaim<'a> {
    pub generation: Option<&'a str>,
    pub capability: Option<&'a str>,
}
/// Lexical selection only. This proves no novelty, lock, canonical identity,
/// installed/fixture isolation or reparse safety; a later OS owner must do so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryProfileMode { New, Existing }
pub struct NewOrdinaryProfileRequest {
    path: PathBuf,
    mode: OrdinaryProfileMode,
}
impl NewOrdinaryProfileRequest {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn mode(&self) -> OrdinaryProfileMode { self.mode }
    pub(crate) fn explicit_existing(path: &Path) -> Result<Self, IntentError> {
        let value = path.to_str().ok_or(IntentError)?;
        validate_new_path_intent(value)?;
        Ok(Self { path: PathBuf::from(value), mode: OrdinaryProfileMode::Existing })
    }
}
pub struct OrdinaryLaunchIntent {
    profile: NewOrdinaryProfileRequest,
    generation: String,
}
impl std::fmt::Debug for OrdinaryLaunchIntent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OrdinaryLaunchIntent(unverified)")
    }
}
impl OrdinaryLaunchIntent {
    /// Standalone closed parser, intentionally not wired into the pilot entry.
    /// There is no environment lookup, default directory or executable argv.
    pub fn parse(args: &[String], owner: UnverifiedOwnerClaim<'_>) -> Result<Self, IntentError> {
        if args.len() != 3 {
            return Err(IntentError);
        }
        let mut selected = false;
        let mut data = None;
        let mut mode = None;
        let mut index = 0;
        while index < args.len() {
            match args[index].as_str() {
                "--ordinary-code" if !selected => {
                    selected = true;
                    index += 1;
                }
                flag @ ("--new-native-data-dir" | "--existing-native-data-dir") if data.is_none() => {
                    let value = args.get(index + 1).ok_or(IntentError)?;
                    data = Some(value.as_str());
                    mode = Some(if flag == "--new-native-data-dir" { OrdinaryProfileMode::New } else { OrdinaryProfileMode::Existing });
                    index += 2;
                }
                _ => return Err(IntentError),
            }
        }
        if !selected {
            return Err(IntentError);
        }
        let generation = owner.generation.ok_or(IntentError)?;
        if generation.is_empty()
            || generation.len() > 128
            || !generation
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(IntentError);
        }
        let capability = owner.capability.ok_or(IntentError)?;
        if capability.len() != 64
            || !capability
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        {
            return Err(IntentError);
        }
        let value = data.ok_or(IntentError)?;
        validate_new_path_intent(value)?;
        Ok(Self {
            profile: NewOrdinaryProfileRequest {
                path: PathBuf::from(value),
                mode: mode.ok_or(IntentError)?,
            },
            generation: generation.into(),
        })
    }
    pub fn scope(&self) -> RuntimeOwnerScope {
        RuntimeOwnerScope::OrdinaryCodeCliOwned
    }
    pub fn worker(&self) -> FixedOrdinaryWorker {
        FixedOrdinaryWorker::CodeExecCliOwnedV1
    }
    pub fn profile_request(&self) -> &NewOrdinaryProfileRequest {
        &self.profile
    }
    pub fn owner_generation(&self) -> &str {
        &self.generation
    }
}

fn validate_new_path_intent(value: &str) -> Result<(), IntentError> {
    // Windows syntax checked without consulting the filesystem or environment,
    // including when these pure types/tests are compiled on another platform.
    let bytes = value.as_bytes();
    if bytes.len() < 4
        || bytes.len() > 4 * 32760
        || value.encode_utf16().count() > 32760
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || bytes[2] != b'\\'
    {
        return Err(IntentError);
    }
    for component in value[3..].split('\\') {
        if component.is_empty()
            || matches!(component, "." | "..")
            || component.ends_with('.')
            || component.ends_with(' ')
            || component.chars().any(|c| {
                c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '|' | '?' | '*')
            })
            || reserved_dos_component(component)
        {
            return Err(IntentError);
        }
    }
    Ok(())
}

fn reserved_dos_component(component: &str) -> bool {
    // Win32 reserves these names in every directory, including with extensions.
    // The documented port digits include ISO-8859-1 superscripts 1, 2 and 3.
    let stem = component.split('.').next().unwrap_or_default();
    [
        "CON",
        "PRN",
        "AUX",
        "NUL",
        "COM1",
        "COM2",
        "COM3",
        "COM4",
        "COM5",
        "COM6",
        "COM7",
        "COM8",
        "COM9",
        "COM\u{00b9}",
        "COM\u{00b2}",
        "COM\u{00b3}",
        "LPT1",
        "LPT2",
        "LPT3",
        "LPT4",
        "LPT5",
        "LPT6",
        "LPT7",
        "LPT8",
        "LPT9",
        "LPT\u{00b9}",
        "LPT\u{00b2}",
        "LPT\u{00b3}",
    ]
    .iter()
    .any(|reserved| stem.eq_ignore_ascii_case(reserved))
}

#[cfg(test)]
#[path = "ordinary_admission_tests.rs"]
mod tests;
