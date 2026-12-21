//! Plans the minimal original Sites task workspace and its exact baseline
//! source object. The retained native destination's migration transaction
//! owns all directory creation, file publication and identity-checked rollback.
use super::{MigrationOutputFile, Result, StorageError, digest, relative};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

const MANAGED: &str = "sites";
const SOURCE_OBJECTS: &str = "sites/generation/controller/source-objects";
const MAX_PACKAGE_BYTES: usize = 4096;

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            }
        })
}

pub(super) fn workspace_relative(site_id: &str) -> Result<String> {
    if !uuid(site_id) {
        return Err(StorageError("CORRUPT"));
    }
    Ok(format!("{MANAGED}/site-{site_id}"))
}

/// The destination spelling is used as metadata for the detached controller.
/// It must match the original Sites generator's managed project association.
pub(super) fn workspace_root(projects_path: &Path, site_id: &str) -> Result<String> {
    workspace_relative(site_id)?;
    Ok(format!(
        r"{}\site-{site_id}",
        workspace_parent(projects_path)?
    ))
}

pub(super) fn workspace_parent(projects_path: &Path) -> Result<String> {
    let path = projects_path
        .to_str()
        .ok_or(StorageError("PATH_UNSAFE"))?;
    let normalized = path.replace('/', "\\");
    // The retained Windows fixture may supply canonical verbatim DOS paths.
    // Strip only the DOS prefix; the drive/path rules below still reject UNC
    // and volume/device aliases.
    let normalized = normalized.strip_prefix(r"\\?\").unwrap_or(&normalized);
    let bytes = normalized.as_bytes();
    if bytes.len() <= 3
        || bytes.len() > 32760
        || !bytes[0].is_ascii_alphabetic()
        || &bytes[1..3] != b":\\"
        || normalized.chars().any(char::is_control)
        || normalized[3..].split('\\').any(|part| {
            part.is_empty()
                || matches!(part, "." | "..")
                || part.ends_with(['.', ' '])
                || part.chars().any(|character| ":<>|\"*?".contains(character))
        })
    {
        return Err(StorageError("PATH_UNSAFE"));
    }
    Ok(format!(r"{normalized}\{MANAGED}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackageStub {
    name: String,
    private: bool,
    scripts: BTreeMap<String, serde_json::Value>,
}

/// The package is the reviewed original baseline source object. Preserve the
/// exact bytes, including any JSON formatting, because baseline hashes bind
/// the original content. Public source files come exclusively from a site's
/// validated draft bundle when the next generation request is admitted.
pub(super) fn workspace_files(
    site_id: &str,
    package_hash: &str,
    package_bytes: &[u8],
) -> Result<Vec<MigrationOutputFile>> {
    let workspace = workspace_relative(site_id)?;
    if package_bytes.is_empty()
        || package_bytes.len() > MAX_PACKAGE_BYTES
        || package_bytes.contains(&0)
        || package_hash.len() != 64
        || !package_hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || digest(package_bytes) != package_hash
    {
        return Err(StorageError("CORRUPT"));
    }
    let package: PackageStub =
        serde_json::from_slice(package_bytes).map_err(|_| StorageError("CORRUPT"))?;
    if package.name != format!("musebench-site-{site_id}")
        || !package.private
        || !package.scripts.is_empty()
    {
        return Err(StorageError("UNSUPPORTED"));
    }
    let destination = format!("{workspace}/package.json");
    let object = format!("{SOURCE_OBJECTS}/{package_hash}");
    if !relative(&destination) || !relative(&object) {
        return Err(StorageError("PATH_UNSAFE"));
    }
    Ok(vec![
        MigrationOutputFile {
            root: "projects",
            destination,
            bytes: package_bytes.to_vec(),
            sha256: package_hash.to_owned(),
        },
        MigrationOutputFile {
            root: "data",
            destination: object,
            bytes: package_bytes.to_vec(),
            sha256: package_hash.to_owned(),
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

    #[test]
    fn sites_migration_workspace_preserves_baseline_bytes() {
        let package = format!(
            r#"{{
  "name":"musebench-site-{SITE}","private":true,"scripts":{{}}
}}"#
        );
        let hash = digest(package.as_bytes());
        let outputs = workspace_files(SITE, &hash, package.as_bytes()).unwrap();
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].root, "projects");
        assert_eq!(
            outputs[0].destination,
            format!("sites/site-{SITE}/package.json")
        );
        assert_eq!(outputs[1].root, "data");
        assert_eq!(outputs[1].destination, format!("{SOURCE_OBJECTS}/{hash}"));
        assert!(
            outputs
                .iter()
                .all(|output| output.bytes == package.as_bytes() && output.sha256 == hash)
        );
        assert_eq!(
            workspace_root(Path::new("C:/fixture/profile/projects"), SITE).unwrap(),
            format!(r"C:\fixture\profile\projects\sites\site-{SITE}")
        );
        assert_eq!(
            workspace_root(Path::new(r"\\?\C:\fixture\profile\Projects"), SITE).unwrap(),
            format!(r"C:\fixture\profile\Projects\sites\site-{SITE}")
        );
        assert!(workspace_files(SITE, &"0".repeat(64), package.as_bytes()).is_err());
        assert!(workspace_relative("../other").is_err());
        let executable = format!(
            r#"{{"name":"musebench-site-{SITE}","private":true,"scripts":{{"start":"bad"}}}}"#
        );
        assert!(
            workspace_files(SITE, &digest(executable.as_bytes()), executable.as_bytes()).is_err()
        );
    }
}
