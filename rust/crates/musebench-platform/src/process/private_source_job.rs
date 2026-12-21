//! Only these sealed package entries may share the existing owned Job launcher.
use super::*;
use crate::artifact::ValidatedOrdinaryCodeInputs;
use std::os::windows::process::CommandExt;
pub(super) enum FixedSourceEntry {
    OrdinaryCode,
    WorkRehome,
}
pub(super) fn checked_helper_path(path: &Path) -> Result<String, ProcessError> {
    path.to_str().ok_or(ProcessError::Rejected)?;
    let alias = normal_path(path);
    if !Path::new(&alias).is_absolute()
        || fs::canonicalize(&alias).map_err(|_| ProcessError::Rejected)?
            != fs::canonicalize(path).map_err(|_| ProcessError::Rejected)?
    {
        return Err(ProcessError::Rejected);
    }
    Ok(alias)
}
pub(super) fn fixed_source_command(
    package: &ValidatedOrdinaryCodeInputs,
    entry: FixedSourceEntry,
) -> Result<(Command, String), ProcessError> {
    let relative = match entry {
        FixedSourceEntry::OrdinaryCode => {
            crate::ordinary_admission::FixedOrdinaryWorker::CodeExecCliOwnedV1.relative_path()
        }
        FixedSourceEntry::WorkRehome => {
            if !package.has_work_rehome_inputs() {
                return Err(ProcessError::Rejected);
            }
            "src/compat/native-work-rehome-worker.mjs"
        }
    };
    let dir = package.directory();
    let helper = dir.join("native/bin/MuseBenchJob.exe");
    let node = dir.join("runtime/node.exe");
    let worker = dir.join(relative);
    for path in [&helper, &node, &worker, dir] {
        checked_path(path)?;
    }
    let helper = checked_helper_path(&helper)?;
    let node = checked_helper_path(&node)?;
    let worker = checked_helper_path(&worker)?;
    let cwd = checked_helper_path(dir)?;
    let mut command = Command::new(&helper);
    command
        .args(["--duplex", "--root-handle-v1", "--run"])
        .arg(node)
        .arg(&cwd)
        .arg("--")
        .arg(worker)
        .current_dir(cwd)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x08000000);
    for key in [
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "PATH",
        "PATHEXT",
        "COMSPEC",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    Ok((command, helper))
}
