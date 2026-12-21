//! Fixed, reviewed Muse skill operations. Do not use a shell or accept an
//! executable, path or command line from a skill's content.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Operation<'a> {
    Validate(&'a Path),
    Install(&'a Path),
    Activation { id: &'a str, scope: &'a str, activation: &'a str, workspace: Option<&'a Path> },
}

fn path_arg(path: &Path) -> Result<&str, ProcessError> {
    let raw = path.to_str().ok_or(ProcessError::Rejected)?;
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    if !path.is_absolute() || raw.as_bytes().get(1..3) != Some(b":\\")
        || raw.encode_utf16().count() > 8192 || raw.chars().any(|c| c == '"' || c.is_control())
    {
        return Err(ProcessError::Rejected);
    }
    Ok(raw)
}

impl Operation<'_> {
    pub(super) fn arguments(self) -> Result<String, ProcessError> {
        let mut args = String::from("skills");
        match self {
            Self::Validate(path) | Self::Install(path) => {
                let install = matches!(self, Self::Install(_));
                args.push_str(if install { " install" } else { " validate" });
                restricted_turn::push_arg(&mut args, path_arg(path)?);
                if install { args.push_str(" --scope user"); }
                args.push_str(" --json");
            }
            Self::Activation { id, scope, activation, workspace } => {
                if !matches!(scope, "user" | "built-in" | "plugin")
                    || id.len() > 200 || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                    || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b"_:./-".contains(&b))
                    || id.split([':', '/']).any(|s| s.is_empty() || s == ".." || s == ".")
                { return Err(ProcessError::Rejected); }
                args.push_str(match activation {
                    "on" => " enable",
                    "off" => " disable",
                    "user-only" => " user-only",
                    _ => return Err(ProcessError::Rejected),
                });
                restricted_turn::push_arg(&mut args, id);
                args.push_str(" --scope ");
                args.push_str(scope);
                args.push_str(" --json");
                if let Some(path) = workspace {
                    args.push_str(" --workspace");
                    restricted_turn::push_arg(&mut args, path_arg(path)?);
                }
            }
        }
        Ok(args)
    }
}

pub(crate) fn apply(
    executable: &VerifiedMuseExecutable, selection: &str, profile: &CliEnvironment,
    op: Operation<'_>, deadline: Instant, active: impl Fn() -> bool,
) -> Result<(), ProcessError> {
    if !cfg!(feature = "standalone-image") || Instant::now() >= deadline
        || deadline.saturating_duration_since(Instant::now()) > Duration::from_secs(60)
    { return Err(ProcessError::Rejected); }
    let app = executable.checked_application_path(selection).map_err(|_| ProcessError::Rejected)?;
    let current = || active() && executable.is_current_for(selection);
    let version = collect_version(executable.held_image(), app, profile, deadline, current)?;
    if !musebench_core::runtime_state::matches_muse_version_for(
        std::str::from_utf8(&version).map_err(|_| ProcessError::Rejected)?,
        executable.cli_version(),
    ) || !current() { return Err(ProcessError::Rejected); }
    let (_, output) = run_probe(executable.held_image(), app, profile, profile.home(), deadline,
        current, Probe::SkillChange(op), |_| Ok(()))?;
    let response: serde_json::Value = serde_json::from_slice(&output).map_err(|_| ProcessError::Rejected)?;
    if !current() || !response.is_object() || response["ok"] == false
        || response["success"] == false || response["valid"] == false || !response["error"].is_null()
    {
        return Err(ProcessError::Rejected);
    }
    Ok(())
}
