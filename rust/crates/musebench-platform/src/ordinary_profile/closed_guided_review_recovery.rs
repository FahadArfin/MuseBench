// User-confirmed private guided-review notes. They are historical text only.
// Never interpret a recovered path as an instruction or a filesystem target.
mod guide_recovery {
    use super::*;
    use super::super::super::super::dictation_recovery_store::{DictationRecoveryStore, RecoveryError};
    use crate::protection::{ProtectedBytes, SecretProtector, SecretPurpose};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use zeroize::Zeroizing;

    const DOMAIN: &[u8] = b"MuseBench/GuidedReview/v1\0";
    const MAX_TEXT: usize = 128 * 1024;
    const MAX_SEALED: usize = 262_144;
    const MAX_NOTES: usize = 128;

    fn error(error: RecoveryError) -> ColdComposerError {
        match error {
            RecoveryError::Conflict => Stale,
            RecoveryError::Unknown => Unknown,
            _ => Unsupported,
        }
    }

    fn owner_tag(project: &str, task: &str) -> Result<[u8;32]> {
        if !musebench_core::protocol::valid_identifier(project)
            || !musebench_core::protocol::valid_identifier(task) { return Err(Unsupported); }
        let encoded = serde_json::to_vec(&(project,task)).map_err(|_| Unsupported)?;
        Ok(Sha256::digest(encoded).into())
    }

    fn owner_prefix(roots: &OrdinarySourceRoots, tag: &[u8;32]) -> Result<Vec<u8>> {
        roots.revalidate().map_err(|_| Stale)?;
        let identity = roots.handles.directories[0].facts.identity;
        let mut prefix = DOMAIN.to_vec();
        prefix.extend_from_slice(&identity.volume.to_le_bytes());
        prefix.extend_from_slice(&identity.file.to_le_bytes());
        prefix.extend_from_slice(tag);
        Ok(prefix)
    }

    fn seal(roots: &OrdinarySourceRoots, tag: &[u8;32], text: &str) -> Result<String> {
        if text.is_empty() || text.len() > MAX_TEXT { return Err(Unsupported); }
        let mut contents = Zeroizing::new(owner_prefix(roots,tag)?);
        contents.extend_from_slice(text.as_bytes());
        let protected = SecretProtector::windows().protect(SecretPurpose::LocalProfile,&contents)
            .map_err(|_| Unsupported)?;
        let sealed = STANDARD.encode(protected.envelope());
        if sealed.len() > MAX_SEALED { return Err(Unsupported); }
        Ok(sealed)
    }

    fn open(roots: &OrdinarySourceRoots, tag: &[u8;32], sealed: &str) -> Result<(String,String)> {
        if sealed.is_empty() || sealed.len() > MAX_SEALED { return Err(Unsupported); }
        let envelope = STANDARD.decode(sealed).map_err(|_| Unsupported)?;
        let secret = SecretProtector::windows().unprotect(SecretPurpose::LocalProfile,&ProtectedBytes::from_envelope(envelope))
            .map_err(|_| Unsupported)?;
        let prefix = owner_prefix(roots,tag)?;
        let text = secret.expose().strip_prefix(prefix.as_slice()).filter(|v| !v.is_empty() && v.len() <= MAX_TEXT)
            .ok_or(Unsupported)?;
        let text = std::str::from_utf8(text).map_err(|_| Unsupported)?.to_owned();
        Ok((format!("{:x}",Sha256::digest(sealed.as_bytes())),text))
    }

    fn verify_owner(roots: &OrdinarySourceRoots, project: &str, task: &str, deadline: Instant) -> Result<()> {
        if Instant::now() >= deadline { return Err(Stale); }
        no_pending_session_open(roots)?;
        read_closed_db(roots,deadline,|db|refresh_target(db,project,Some(task)).map(|_| ()))?;
        roots.revalidate().map_err(|_| Stale)
    }

    impl SavedRefreshResult {
        /// Explicit read of one protected historical note copy for an existing chat.
        pub fn review_guided_notes(profile: Arc<OrdinaryProfile>, project: &str, task: &str, deadline: Instant)
            -> Result<Option<(String,String)>>
        {
            let tag = owner_tag(project,task)?;
            let roots = OrdinarySourceRoots::prepare(profile.clone())?;
            verify_owner(&roots,project,task,deadline)?;
            let store = DictationRecoveryStore::open(profile).map_err(error)?;
            let observed = store.read_guided_notes(&tag).map_err(error)?;
            let report = observed.text().map(|text|open(&roots,&tag,text)).transpose()?;
            verify_owner(&roots,project,task,deadline)?;
            if !store.matches_read(&observed).map_err(error)? { return Err(Stale); }
            Ok(report)
        }

        /// The saved copy contains the current verified notes only. A replacement
        /// requires the digest from a prior explicit read of the protected copy.
        pub fn save_guided_notes(&self, notes: &[(usize,String)], expected: Option<&str>, deadline: Instant)
            -> Result<String>
        {
            let task = self.task.as_deref().ok_or(Unsupported)?;
            let tag = owner_tag(&self.project,task)?;
            if notes.is_empty() || notes.len() > MAX_NOTES { return Err(Unsupported); }
            let mut text = Zeroizing::new(format!("Private local guided review · historical copy\nProject: {:?}\nConversation: {:?}\nRevision: {:?}\n", self.project,task,self.revision));
            let mut seen = std::collections::BTreeSet::new();
            for (i,note) in notes {
                if !seen.insert(*i) || note.trim().is_empty() || note.chars().count() > 500
                    || note.chars().any(char::is_control) { return Err(Unsupported); }
                let row = self.changes.get(*i).ok_or(Stale)?;
                let (directory,baseline,before,after) = self.review_note_identity(*i).ok_or(Stale)?;
                text.push_str(&format!("\nFile: {:?}\nStatus: {:?}\nDirectory identity: {:?}\nBaseline: {:?}\nBefore SHA-256: {:?}\nAfter SHA-256: {:?}\nComment:\n{}\n",row.path,row.status,directory,baseline,before,after,note));
                if text.len() > MAX_TEXT { return Err(Unsupported); }
            }
            let mut store = DictationRecoveryStore::open(self.roots.profile.clone()).map_err(error)?;
            let observed = store.read_guided_notes(&tag).map_err(error)?;
            let prior = observed.text().map(|value|open(&self.roots,&tag,value)).transpose()?;
            if prior.as_ref().map(|(digest,_)|digest.as_str()) != expected { return Err(Stale); }
            let sealed = seal(&self.roots,&tag,&text)?;
            // Verify every note from the same bounded checkout observation and
            // exact saved database revision. No note-supplied path is opened.
            self.with_comparison_sources(None,deadline,|baseline,current| {
                for (i,_) in notes {
                    let row = self.changes.get(*i).ok_or(Stale)?;
                    if baseline.get(row.path.as_str()).and_then(|value|value["hash"].as_str()) != row.before_hash.as_deref()
                        || current.get(row.path.as_str()).and_then(|value|value["hash"].as_str()) != row.after_hash.as_deref() {
                        return Err(Stale);
                    }
                }
                Ok(())
            })?;
            let (file,stamp,epoch,root) = read_closed_db(&self.roots,deadline,|db| {
                let target = refresh_target(db,&self.project,Some(task))?;
                let app = json_value(&target.app)?;
                let saved = &app["task"];
                if saved["revision"] != self.revision
                    || saved["baselineRevision"].as_str() != self.review_baseline.as_deref() {
                    return Err(Stale);
                }
                for (i,_) in notes {
                    let row = self.changes.get(*i).ok_or(Stale)?;
                    let actual = saved["changes"].get(*i).ok_or(Stale)?;
                    if actual["path"] != row.path || actual["status"] != row.status
                        || actual["revision"] != self.revision
                        || actual["beforeHash"].as_str() != row.before_hash.as_deref()
                        || actual["afterHash"].as_str() != row.after_hash.as_deref() { return Err(Stale); }
                }
                Ok(target.project["root"].as_str().ok_or(Stale)?.to_owned())
            })?;
            let workspace = self.roots.hold_project_workspace(&root)?;
            let directory = source::held_checkout_root(&self.roots,&workspace)?;
            let identity = file_identity(&directory)?;
            if self.review_directory != Some((identity.volume,identity.file)) { return Err(Stale); }
            if file != self.file || stamp != self.stamp || epoch != self.epoch || Instant::now() >= deadline {
                return Err(Stale);
            }
            store.commit_target(&observed,Some(&sealed)).map_err(error)?;
            let readback = store.read_guided_notes(&tag).map_err(|_| Unknown)?;
            if readback.text() != Some(sealed.as_str()) { return Err(Unknown); }
            Ok(format!("{:x}",Sha256::digest(sealed.as_bytes())))
        }

        /// Delete only the exact protected copy explicitly reviewed by the user.
        pub fn clear_guided_notes(profile: Arc<OrdinaryProfile>, project: &str, task: &str, expected: &str,
            deadline: Instant) -> Result<()>
        {
            let tag = owner_tag(project,task)?;
            let roots = OrdinarySourceRoots::prepare(profile.clone())?;
            verify_owner(&roots,project,task,deadline)?;
            let mut store = DictationRecoveryStore::open(profile).map_err(error)?;
            let observed = store.read_guided_notes(&tag).map_err(error)?;
            let (digest,_) = open(&roots,&tag,observed.text().ok_or(Stale)?)?;
            if digest != expected { return Err(Stale); }
            verify_owner(&roots,project,task,deadline)?;
            store.commit_target(&observed,None).map_err(error)?;
            if store.read_guided_notes(&tag).map_err(|_| Unknown)?.text().is_some() { return Err(Unknown); }
            Ok(())
        }
    }
}