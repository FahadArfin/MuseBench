use super::*;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const DATABASE: &str = "musebench.sqlite";
const DEFAULT_WORKFLOWS: &str = include_str!("controller_default_workflows.json");

pub(super) fn default_workflows() -> Result<Value, ProfileError> {
    serde_json::from_str(DEFAULT_WORKFLOWS).map_err(|_| ProfileError::CreationFailed)
}

/// Only called on an empty, private staging database. SQLite creates its
/// sequence table and implicit indexes itself.
pub(super) fn create_schema(db: &Connection) -> rusqlite::Result<()> {
    let definitions = crate::storage::SUPPORTED_DDL;
    for tables in [true, false] {
        for &definition in definitions {
            if definition.starts_with("CREATE TABLE sqlite_sequence(")
                || definition.starts_with("CREATE TABLE ") != tables
            {
                continue;
            }
            db.execute_batch(definition)?;
        }
    }
    Ok(())
}

fn ensure_absent(parent: &File, name: &str) -> Result<(), ProfileError> {
    match open_relative(parent, name, false, true) {
        Err(ProfileError::MissingEntry) => Ok(()),
        Ok(_) => Err(ProfileError::Collision),
        Err(error) => Err(error),
    }
}

fn no_sidecars(parent: &File, name: &str) -> Result<(), ProfileError> {
    for suffix in ["-wal", "-shm", "-journal"] {
        ensure_absent(parent, &format!("{name}{suffix}"))?;
    }
    Ok(())
}

fn file_hash(file: &File) -> Result<[u8; 32], ProfileError> {
    let size = file
        .metadata()
        .map_err(|_| ProfileError::IdentityChanged)?
        .len();
    if !(4096..=16 * 1024 * 1024).contains(&size) {
        return Err(ProfileError::CreationFailed);
    }
    let mut hash = Sha256::new();
    let mut offset = 0;
    let mut buffer = [0; 16 * 1024];
    while offset < size {
        let limit = (size - offset).min(buffer.len() as u64) as usize;
        let count = file
            .seek_read(&mut buffer[..limit], offset)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if count == 0 {
            return Err(ProfileError::IdentityChanged);
        }
        hash.update(&buffer[..count]);
        offset += count as u64;
    }
    Ok(hash.finalize().into())
}

/// Atomically publish a checked staging handle as a new, internally named sibling.
pub(super) fn rename_new(file: &File, leaf: &str) -> Result<(), ProfileError> {
    if leaf.is_empty()
        || leaf.len() > 96
        || !leaf.as_bytes()[0].is_ascii_alphanumeric()
        || leaf.ends_with('.')
        || !leaf
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(ProfileError::InvalidRequest);
    }
    rename_leaf(file, None, leaf)
}

/// Publish a staged entry into a held directory without replacing anything.
/// Only the final component is accepted. Existing controller-record callers
/// also apply their narrower generated-name policy above.
pub(super) fn rename_leaf(file: &File, parent: Option<&File>, leaf: &str) -> Result<(), ProfileError> {
    if leaf.is_empty() || leaf.encode_utf16().count() > 255
        || leaf.contains(['\\', '/', ':', '\0']) || matches!(leaf, "." | "..")
    {
        return Err(ProfileError::InvalidRequest);
    }
    #[repr(C)]
    struct FileRename {
        replace: u8,
        root: *mut c_void,
        bytes: u32,
        name: [u16; 255],
    }
    let mut info = FileRename {
        replace: 0,
        root: parent.map_or(std::ptr::null_mut(), |dir| dir.as_raw_handle()),
        bytes: 0,
        name: [0; 255],
    };
    for (dest, unit) in info.name.iter_mut().zip(leaf.encode_utf16()) {
        *dest = unit;
        info.bytes += 2;
    }
    let mut io = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    // SAFETY: file and optional target directory stay open throughout the
    // synchronous call. The length is in bytes within the fixed UTF-16 buffer.
    // A null root resolves the leaf in the source handle's directory.
    // FileRenameInformation without replace enforces create-new atomically.
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut io,
            &info as *const _ as *const c_void,
            std::mem::size_of::<FileRename>() as u32,
            10,
        )
    };
    if status != 0 || io.status_or_pointer as i32 != 0 {
        return Err(ProfileError::CreationFailed);
    }
    Ok(())
}

pub(super) fn publish_new_database(
    parent: &File,
    fill: impl FnOnce(&mut Connection) -> Result<(), ProfileError>,
) -> Result<(), ProfileError> {
    ensure_absent(parent, DATABASE)?;
    no_sidecars(parent, DATABASE)?;
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| ProfileError::EntropyUnavailable)?;
    let name = format!(".musebench-init-{}.sqlite", hex(&nonce));
    let stage = nt_open_shared(Some(parent), &name, true, true, Some(3))?;
    let identity = file_identity(&stage)?;
    check_regular(&stage, identity)?;
    let populated = (|| {
        no_sidecars(parent, &name)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut db = Connection::open_with_flags(normalized_path(&stage, 0)?, flags)
            .map_err(|_| ProfileError::CreationFailed)?;
        db.execute_batch("PRAGMA secure_delete=ON; PRAGMA journal_mode=MEMORY;")
            .map_err(|_| ProfileError::CreationFailed)?;
        fill(&mut db)?;
        let mode: String = db
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
            .map_err(|_| ProfileError::CreationFailed)?;
        let integrity: String = db
            .query_row("PRAGMA quick_check", [], |row| row.get(0))
            .map_err(|_| ProfileError::CreationFailed)?;
        if mode != "wal" || integrity != "ok" {
            return Err(ProfileError::CreationFailed);
        }
        db.close().map_err(|_| ProfileError::CreationFailed)?;
        no_sidecars(parent, &name)?;
        stage.sync_all().map_err(|_| ProfileError::CreationFailed)?;
        file_hash(&stage)
    })();
    drop(stage);
    let sealed = open_relative_for_delete(parent, &name, true)?;
    check_regular(&sealed, identity)?;
    let hash = match populated {
        Ok(hash) => hash,
        Err(error) => {
            mark_delete_on_close(&sealed)?;
            return Err(error);
        }
    };
    if file_hash(&sealed)? != hash {
        return Err(ProfileError::IdentityChanged);
    }
    no_sidecars(parent, DATABASE)?;
    if let Err(error) = rename_new(&sealed, DATABASE) {
        // Only the never-published stage may be retired on a rename failure.
        if same_path(
            &normalized_path(&sealed, 0)?,
            &format!("{}\\{}", normalized_path(parent, 0)?, name),
        ) {
            mark_delete_on_close(&sealed)?;
        }
        return Err(error);
    }
    drop(sealed);
    let final_file = nt_open_shared(Some(parent), DATABASE, false, true, Some(1))?;
    check_regular(&final_file, identity)?;
    if file_hash(&final_file)? != hash {
        return Err(ProfileError::IdentityChanged);
    }
    no_sidecars(parent, DATABASE)
}

impl OrdinarySourceRoots {
    pub(crate) fn initialize_new_controller(&self) -> Result<(), ProfileError> {
        if !self.profile.created_here {
            return Err(ProfileError::InvalidRequest);
        }
        self.publish_empty_controller()
    }

    pub(crate) fn publish_empty_controller(&self) -> Result<(), ProfileError> {
        self.revalidate()?;
        let (_, project_root) = self.work_rehome_paths()?;
        let app = json!({"projects":[],"activeProject":null,"task":null,"checkpoints":[],
            "preview":{"status":"stopped","url":null,"log":"","script":null},
            "runtime":{"status":"unavailable","reason":"No Muse process is connected for this chat.","transport":"exec",
                "permissionVerified":false,"liveVerified":false,"cleanup":"confirmed","messages":[],"durableSessions":true,
                "interactiveAvailable":false,"modelsSupported":false,"workspaceTools":false,"publicWebEnabled":false},
            "busy":false,"error":null,"projectCreationRoot":project_root,"workflows":default_workflows()?,
            "drafts":{},"memories":"","tasks":[]});
        publish_new_database(&self.handles.directories[0].file, |db| {
            // Only this disposable, unpublished empty controller is written.
            // Coalesce SQLite's intermediate flushes into publish_new_database's
            // mandatory sync_all after close and before sealed readback/rename.
            // This setting is connection-local and never applied on reopen.
            db.execute_batch("PRAGMA synchronous=OFF;").map_err(|_| ProfileError::CreationFailed)?;
            let tx = db.transaction().map_err(|_| ProfileError::CreationFailed)?;
            create_schema(&tx).map_err(|_| ProfileError::CreationFailed)?;
            tx.execute("INSERT INTO app(id,json) VALUES(1,?1)", [app.to_string()])
                .map_err(|_| ProfileError::CreationFailed)?;
            tx.commit().map_err(|_| ProfileError::CreationFailed)
        })?;
        self.revalidate()
    }
}
