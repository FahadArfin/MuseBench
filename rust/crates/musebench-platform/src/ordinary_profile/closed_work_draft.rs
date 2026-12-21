use super::*;
use musebench_core::work::{json::js_stringify, legacy_artifact::Artifact};
use serde_json::{json, Value};

pub(super) enum Draft<'a> {
    Blank(BlankKind),
    Transferred {
        project: &'a super::super::project_package::rebase::Project,
        current: &'a dyn Fn() -> bool,
    },
    Business {
        entry: &'a musebench_core::work::business::Entry,
        artifact: Option<&'a Artifact>,
        options: &'a crate::ordinary_profile::NewChatDefaults,
        deadline: Instant,
    },
    Copy {
        team: &'a str,
        artifact: &'a Artifact,
        deadline: Instant,
    },
}
pub(super) enum Contents {
    Document { snapshot: Vec<u8>, pointer: Vec<u8> },
    Artifact(Vec<u8>),
    Request,
    Versions(super::super::project_package::install::Journal),
}
pub(super) struct Prepared {
    pub package: Vec<u8>,
    pub manifest: Vec<u8>,
    pub digest: String,
    pub contents: Contents,
}
const COPY_BRIEF: &str = "Revise this private copy of the shared artifact. Publishing back to its space is a separate action.";
impl Draft<'_> {
    pub fn timely(&self) -> bool {
        match self {
            Self::Copy { deadline, .. } | Self::Business { deadline, .. } => {
                Instant::now() < *deadline
            }
            Self::Transferred { current, .. } => current(),
            Self::Blank(_) => true,
        }
    }
    pub fn build(
        &self,
        previous: &[u8],
        title: &str,
        owners: &controller::Owners,
    ) -> Option<Prepared> {
        let id = owners.item;
        match self {
            Self::Transferred { project, .. } => {
                let v = project.prepare(previous, owners).ok()?;
                Some(Prepared {
                    package: v.package,
                    digest: v.digest,
                    manifest: v.manifest,
                    contents: Contents::Versions(v.journal),
                })
            }
            Self::Blank(kind) => {
                let ids = vec![random_uuid().ok()?, random_uuid().ok()?];
                let d = blank(
                    previous,
                    *kind,
                    title,
                    id,
                    ids,
                    owners.project,
                    owners.task,
                    owners.at,
                )?;
                Some(Prepared {
                    package: d.package,
                    manifest: d.manifest,
                    digest: d.digest,
                    contents: Contents::Document {
                        snapshot: d.snapshot,
                        pointer: d.pointer,
                    },
                })
            }
            Self::Business {
                entry, artifact, ..
            } => self.legacy(
                previous,
                title,
                owners,
                &entry.team,
                &entry.kind,
                *artifact,
                entry.sample,
            ),
            Self::Copy { team, artifact, .. } => self.legacy(
                previous,
                title,
                owners,
                team,
                artifact.kind(),
                Some(artifact),
                false,
            ),
        }
    }
    fn legacy(
        &self,
        previous: &[u8],
        title: &str,
        owners: &controller::Owners,
        team: &str,
        kind: &str,
        artifact: Option<&Artifact>,
        demo: bool,
    ) -> Option<Prepared> {
        let id = owners.item;
        if !matches!(
            team,
            "finance" | "operations" | "marketing" | "sales" | "analytics" | "engineering"
        ) || title.is_empty()
        {
            return None;
        }
        let catalog = saved_library::manifest(previous)?;
        if catalog.items.len() >= 1000 || catalog.items.iter().any(|r| r.id == id) {
            return None;
        }
        let mut manifest: Value = serde_json::from_slice(previous).ok()?;
        let stamp = owners.at;
        manifest["items"].as_array_mut()?.push(json!({
                    "item":{"id":id,"title":title,"team":team,"kind":kind,"projectId":owners.project,"taskId":owners.task,
                        "createdAt":stamp,"updatedAt":stamp,"sources":[],"demo":demo},
                    "prompts":{},"artifactUpdatedAt":artifact.map(|_|stamp)
                }));
        manifest["activeId"] = id.into();
        let encoded = js_stringify(&manifest).ok()?.into_bytes();
        if encoded.len() > 8 * 1024 * 1024
            || serde_json::from_slice::<Value>(&encoded).ok()? != manifest
        {
            return None;
        }
        let package = js_stringify(
            &json!({"name":format!("musebench-work-{id}"),"private":true,"scripts":{}}),
        )
        .ok()?
        .into_bytes();
        let (contents, digest) = match artifact {
            Some(a) => {
                let bytes = js_stringify(a.value()).ok()?.into_bytes();
                let digest = Sha256::digest(&bytes);
                (Contents::Artifact(bytes), digest)
            }
            None => (Contents::Request, Sha256::digest(&encoded)),
        };
        Some(Prepared {
            digest: format!("{digest:x}"),
            package,
            manifest: encoded,
            contents,
        })
    }
    pub fn insert(
        &self,
        db: &Connection,
        owners: &controller::Owners,
        package: &[u8],
        root: &str,
    ) -> Result<()> {
        match self {
            Self::Blank(_) | Self::Transferred { .. } => {
                controller::insert(db, owners, package, root)
            }
            Self::Business { entry, options, .. } => controller::insert_with_options(
                db,
                owners,
                package,
                root,
                &entry.brief,
                json!({"reasoning":options.reasoning,"approval":options.approval}),
            ),
            Self::Copy { .. } => {
                controller::insert_with_brief(db, owners, package, root, COPY_BRIEF)
            }
        }
    }
}
