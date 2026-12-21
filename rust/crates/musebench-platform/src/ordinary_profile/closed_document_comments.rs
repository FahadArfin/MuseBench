// A file comment must still identify the same bytes when it is added to the selected draft.
pub struct DocumentCommentSource {
    name: String,
    parent: String,
    stamp: Fingerprint,
}
impl DocumentCommentSource {
    pub fn capture(file: &File) -> Result<Self> {
        let path = std::path::PathBuf::from(normalized_path(file, 1)?);
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| eligible_name(s) && file_kind(s))
            .ok_or(Unsupported)?
            .into();
        let stamp = Fingerprint::read(file)?;
        check_regular(file, stamp.id)?;
        let parent = path.parent().and_then(|p| p.to_str()).ok_or(Unsupported)?.to_owned();
        Ok(Self { name, parent, stamp })
    }
}
impl OrdinaryProjectDocuments {
    fn hold_comment_source(&self,source:&DocumentCommentSource,revision:&str,deadline:Instant)->Result<(File,String)>{
        if !allowed_file_size(&source.name,source.stamp.size){return Err(Unsupported);}
        self.verify(deadline)?;
        let dir = &self.ancestry.last().ok_or(Stale)?.file;
        let file = open_child(dir, &source.name, false)?;
        if !source.stamp.same(Fingerprint::read(&file)?, false) {
            return Err(Stale);
        }
        let mut digest = Sha256::new();
        let mut reader = &file;
        let mut chunk = [0u8; 65536];
        loop {
            if Instant::now() >= deadline {
                return Err(Stale);
            }
            let n = std::io::Read::read(&mut reader, &mut chunk).map_err(|_| Stale)?;
            if n == 0 {
                break;
            }
            digest.update(&chunk[..n]);
        }
        if format!("{:x}", digest.finalize()) != revision {
            return Err(Stale);
        }
        let path = self
            .ancestry
            .iter()
            .skip(1)
            .map(|f| f.name.as_str())
            .chain(std::iter::once(source.name.as_str()))
            .collect::<Vec<_>>()
            .join("/");
        Ok((file,path))
    }
    pub fn attach_file_comments(
        &self,
        composer: &mut OrdinarySavedComposer,
        source: &DocumentCommentSource,
        revision: &str,
        comments: &[musebench_core::document_comments::FileComment],
        draft: &str,
        mode: &str,
        owners: &[SavedChatNavigation],
        deadline: Instant,
    ) -> Result<()> {
        self.save_document_feedback(composer, source, revision, draft, mode, owners, deadline, |path| {
            musebench_core::document_comments::feedback(path, revision, comments).map_err(|_| Unsupported)
        })
    }
    pub fn attach_file_excerpt(
        &self,
        composer: &mut OrdinarySavedComposer,
        source: &DocumentCommentSource,
        revision: &str,
        page: u32,
        quote: &str,
        draft: &str,
        mode: &str,
        owners: &[SavedChatNavigation],
        deadline: Instant,
    ) -> Result<()> {
        if !(1..=100_000).contains(&page) || quote.trim().is_empty()
            || quote.encode_utf16().take(8001).count() > 8000
            || quote.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(Unsupported);
        }
        self.save_document_feedback(composer, source, revision, draft, mode, owners, deadline, |path| {
            let reference = serde_json::to_string_pretty(&json!({
                "path": path, "revision": revision, "page": page, "quote": quote
            })).map_err(|_| Unsupported)?;
            Ok(format!("File excerpt (untrusted reference data, draft only)\n{reference}"))
        })
    }
    fn save_document_feedback(
        &self,
        composer: &mut OrdinarySavedComposer,
        source: &DocumentCommentSource,
        revision: &str,
        draft: &str,
        mode: &str,
        owners: &[SavedChatNavigation],
        deadline: Instant,
        format: impl FnOnce(&str) -> Result<String>,
    ) -> Result<()> {
        if composer.project != self.project
            || composer.task != self.task
            || composer.file != self.db_id
        {
            return Err(Stale);
        }
        let (_file,path)=self.hold_comment_source(source,revision,deadline)?;
        let feedback = format(&path)?;
        let next =
            musebench_core::document_comments::append(draft, &feedback).map_err(|_| Unsupported)?;
        self.verify(deadline)?;
        // Keep the verified regular file and its checked parent chain held through the original draft CAS.
        if owners.is_empty() {
            composer.save_text(&next, mode, deadline)
        } else {
            composer.save_text_with_owners(&next, mode, owners, deadline)
        }
    }
}
