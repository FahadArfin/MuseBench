use super::*;
use musebench_core::work::document_preview::{DocumentPage, from_snapshot};
use sha2::{Digest, Sha256};
use std::io::Read;

impl OrdinarySourceRoots {
    pub(crate) fn saved_document_page(
        &self,
        id: &str,
        revision: u64,
        hash: &str,
        size: u64,
        text_page: usize,
        paragraph_page: usize,
    ) -> Result<Option<DocumentPage>, ProfileError> {
        self.with_saved_document_snapshot(id,revision,hash,size,|b|from_snapshot(b,id,revision,text_page,paragraph_page))
    }
    pub(super) fn with_saved_document_snapshot<R>(&self,id:&str,revision:u64,hash:&str,size:u64,
        project:impl FnOnce(&[u8])->Option<R>)->Result<Option<R>,ProfileError>{
        if !musebench_core::protocol::valid_identifier(id)
            || revision > 9_007_199_254_740_991
            || hash.len() != 64
            || !hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !(1..=16 * 1024 * 1024).contains(&size)
        {
            return Err(ProfileError::InvalidRequest);
        }
        self.revalidate()?;
        let key = format!("{:x}", Sha256::digest(id.as_bytes()));
        let path = format!("work/documents/{key}/snapshots/r{revision}-{hash}.json");
        let (parent, held, leaf) = self.migration_parent(MigrationRoot::Data, &path, false)?;
        let mut file = nt_open_shared(Some(&parent), &leaf, false, true, Some(1))?;
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        if file
            .metadata()
            .map_err(|_| ProfileError::IdentityChanged)?
            .len()
            != size
        {
            return Err(ProfileError::IdentityChanged);
        }
        let mut bytes = vec![0; size as usize];
        file.read_exact(&mut bytes)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if format!("{:x}", Sha256::digest(&bytes)) != hash {
            return Err(ProfileError::IdentityChanged);
        }
        // Some valid older JS snapshots contain UTF-16 strings that JSON in
        // Rust cannot represent. Only verified bytes may reach that source reader.
        let projection = project(&bytes);
        check_regular(&file, identity)?;
        for dir in &held {
            dir.revalidate()?;
        }
        self.revalidate()?;
        Ok(projection)
    }
}
