use zeroize::Zeroizing;

// Keep the exact source bytes, including CRLFs. The CLI still validates the
// held package separately. No field can select a source or destination.
fn imported_name(text: &str) -> Result<String> {
    if text.encode_utf16().take(30_001).count() > 30_000
        || text.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n')
            || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}'))
        || text.replace("\r\n", "\n").contains('\r')
    {
        return Err(Unsupported);
    }
    let mut lines = text.lines();
    if lines.next() != Some("---") { return Err(Unsupported); }
    let mut name = None;
    let mut description = None;
    for _ in 0..2 {
        let (key, value) = lines.next().and_then(|line| line.split_once(": ")).ok_or(Unsupported)?;
        match key {
            "name" if name.is_none() => name = Some(value.trim_matches(' ')),
            "description" if description.is_none() => description = Some(value.trim()),
            _ => return Err(Unsupported),
        }
    }
    let name = name.ok_or(Unsupported)?;
    let description = description.ok_or(Unsupported)?;
    if name.len() > 64 || !PluginInventory::skill_component(name)
        || !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        || !name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        || description.is_empty() || description.starts_with(['!', '&', '*', '[', '{', '|', '>', '#'])
        || description.encode_utf16().count() > 1024
        || lines.next() != Some("---") || !lines.any(|line| !line.trim().is_empty())
    {
        return Err(Unsupported);
    }
    Ok(name.to_owned())
}

struct SelectedSkill {
    source: HeldPath,
    files: Vec<(String, u64)>,
    previews: BTreeMap<usize, Zeroizing<String>>,
    verify_tree: Box<dyn Fn(Instant) -> bool + Send + Sync>,
}

fn skill_member_allowed(relative: &str) -> bool {
    relative.len() <= 1024 && !relative.split('/').any(|part| part.starts_with('.'))
        && !relative.chars().any(|c| c.is_control() || matches!(c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}'))
}

// Cache whole, plain UTF-8 files only. A partial script could obscure later
// commands. The manifest still lists every file, even without a text preview.
const PREVIEW_BYTES: usize = 16 * 1024;
const PREVIEW_TOTAL: usize = 1024 * 1024;

fn preview_text(bytes: &[u8]) -> Option<Zeroizing<String>> {
    if bytes.len() > PREVIEW_BYTES || bytes.iter().filter(|&&b| b == b'\n').take(513).count() > 512 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if text.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n')) {
        return None;
    }
    // Withhold common credential material from the preview. The viewer is
    // private and opt-in even when none of these markers are present.
    let lower = Zeroizing::new(text.to_ascii_lowercase());
    if ["-----begin ", "github_pat_", "ghp_", "xoxb-", "xoxp-", "bearer ", "sk-proj-",
        "api_key", "api-key", "apikey", "access_token", "private_key", "password", "client_secret"]
        .iter().any(|marker| lower.contains(*marker))
    {
        return None;
    }
    Some(Zeroizing::new(text.to_owned()))
}

impl PreparedSkill {
    /// Identify the user's selection without exposing the private parent path.
    pub fn selected_folder_name(&self) -> Option<&str> {
        let SkillLease::Selected(_) = &self.lease else { return None };
        self.folder.file_name()?.to_str()
    }

    /// Only a manifest index is accepted. No file IO happens during rendering.
    pub fn support_text(&self, index: usize) -> Option<&str> {
        let SkillLease::Selected(held) = &self.lease else { return None };
        Some(held.previews.get(&index)?.as_str())
    }
}

impl SelectedSkill {
    fn verify(&self, path: &std::path::Path, expires: Instant) -> Result<()> {
        self.source.revalidate()?;
        let until = expires.min(Instant::now() + Duration::from_secs(3));
        if normalized_path(&self.source.last().file, 0)?.strip_prefix(r"\\?\") != path.to_str()
            || !(self.verify_tree)(until)
        {
            return Err(Stale);
        }
        self.source.revalidate()?;
        Ok(())
    }
}

fn read_selected_skill(
    owner: &SavedCustomize, path: PathBuf, until: Instant,
) -> Result<(String, String, Origin)> {
    // Reject device, reparse, offline and recall-on-open/access attributes.
    const UNAVAILABLE: u32 = 0x0044_1440;
    if !cfg!(feature = "standalone-image") || Instant::now() >= until { return Err(Stale); }
    let (drive, parts) = validated_parts(&path).map_err(|_| Unsupported)?;
    let control = Control::default();
    let mut source = root_lease(&drive, &control)?;
    let profile = &owner.roots.profile.chain;
    for part in parts {
        if Instant::now() >= until { return Err(Stale); }
        if !PluginInventory::skill_component(&part)
            || matches!(part.to_ascii_lowercase().as_str(), ".codex" | ".claude" | ".muse")
        {
            return Err(Unsupported);
        }
        source.descend(&part, &control)?;
        let dir = source.last();
        if dir.facts.identity == profile.last().facts.identity
            || dir.facts.guid_path.rsplit('\\').next() != Some(part.as_str())
            || file_information(&dir.file)?[0] & UNAVAILABLE != 0
        {
            return Err(Unsupported);
        }
    }
    source.revalidate()?;
    let dir = source.last();
    if profile.directories.iter().any(|p| p.facts.identity == dir.facts.identity)
        || normalized_path(&dir.file, 0)?.strip_prefix(r"\\?\") != path.to_str()
    {
        return Err(Unsupported);
    }
    // Require SKILL.md before scanning unrelated files in a mistaken selection.
    let main = nt_open_shared(Some(&dir.file), DOCUMENT, false, true, Some(1))?;
    let identity = file_identity(&main)?;
    check_regular(&main, identity)?;
    if file_information(&main)?[0] & (UNAVAILABLE | 0x02 | 0x04) != 0 { return Err(Unsupported); }
    let bytes = bounded_bytes(&main, 30_000 * 3)?;
    let text = String::from_utf8(bytes).map_err(|_| Unsupported)?;
    let name = imported_name(&text)?;
    let mut files = Vec::new();
    let mut previews = BTreeMap::new();
    let mut remaining = PREVIEW_TOTAL;
    let mut matched = false;
    let (digest, current) = PluginInventory::inspect_skill_tree(
        &dir.file, until, skill_member_allowed, &mut |relative, file, expected| {
            let size = file.metadata().map_err(|_| Stale)?.len();
            if relative == DOCUMENT {
                check_regular(file, identity)?;
                if <[u8; 32]>::from(Sha256::digest(text.as_bytes())) != expected {
                    return Err(Stale);
                }
                matched = true;
            } else if size <= PREVIEW_BYTES.min(remaining) as u64 {
                let bytes = Zeroizing::new(bounded_bytes(file, size as usize)?);
                if <[u8; 32]>::from(Sha256::digest(bytes.as_slice())) != expected {
                    return Err(Stale);
                }
                if let Some(preview) = preview_text(&bytes) {
                    remaining -= bytes.len();
                    previews.insert(files.len(), preview);
                }
            }
            files.push((relative, size));
            Ok(())
        },
    )?;
    if !matched { return Err(Unsupported); }
    let held = SelectedSkill { source, files, previews, verify_tree: Box::new(current) };
    held.verify(&path, until)?;
    owner.roots.revalidate()?;
    if Instant::now() >= until { return Err(Stale); }
    Ok((name, text, Origin::Selected { held, path, digest }))
}
