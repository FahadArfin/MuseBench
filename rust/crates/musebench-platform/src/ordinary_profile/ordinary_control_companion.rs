// Read-only companion authority. It pins the existing profile without taking
// the desktop owner's exclusive lease, and never creates or repairs files.
pub struct OrdinaryControlCompanion {
    chain: HeldPath,
    protected: ProtectedBases,
    marker: File,
    marker_id: Identity,
    marker_bytes: Vec<u8>,
    roots: File,
    roots_id: Identity,
    roots_bytes: Vec<u8>,
    source: DirectoryLease,
}
pub struct OrdinaryControlTarget {
    port: u16,
    pid: u32,
    token: Zeroizing<String>,
}
impl OrdinaryControlTarget {
    pub fn port(&self) -> u16 {
        self.port
    }
    pub fn pid(&self) -> u32 {
        self.pid
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn same_connection(&self, other: &Self) -> bool {
        self.port == other.port
            && self.pid == other.pid
            && self
                .token
                .as_bytes()
                .iter()
                .zip(other.token.as_bytes())
                .fold(0u8, |n, (a, b)| n | (a ^ b))
                == 0
    }
    pub fn peer(&self) -> Result<companion_peer::OrdinaryControlPeer, ProfileError> {
        companion_peer::OrdinaryControlPeer::review(self.port, self.pid)
    }
}
#[path = "ordinary_control_companion_peer.rs"]
mod companion_peer;
pub use companion_peer::OrdinaryControlPeer;
impl std::fmt::Debug for OrdinaryControlTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OrdinaryControlTarget(redacted)")
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CompanionDescriptor {
    version: u8,
    port: u16,
    pid: u32,
    token: String,
}
// The descriptor may grow after metadata was sampled. Never read more than
// one byte beyond the limit, and reject any change from the sampled length.
fn bounded_descriptor_read(reader: &mut impl Read, len: u64) -> Result<Zeroizing<Vec<u8>>, ProfileError> {
    if len == 0 || len > 4096 {
        return Err(ProfileError::IdentityChanged);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(len as usize));
    reader.take(4097).read_to_end(&mut bytes).map_err(|_| ProfileError::IdentityChanged)?;
    if bytes.len() as u64 != len {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(bytes)
}

#[cfg(test)]
#[test]
fn companion_descriptor_rejects_growth_and_truncation() {
    let mut exact = std::io::Cursor::new(vec![1u8; 4096]);
    assert_eq!(bounded_descriptor_read(&mut exact, 4096).unwrap().len(), 4096);
    let mut grown = std::io::Cursor::new(vec![1u8; 8192]);
    assert!(bounded_descriptor_read(&mut grown, 4096).is_err());
    assert_eq!(grown.position(), 4097);
    let mut short = std::io::Cursor::new(vec![1u8; 3]);
    assert!(bounded_descriptor_read(&mut short, 4).is_err());
    assert!(bounded_descriptor_read(&mut short, 0).is_err());
    assert!(bounded_descriptor_read(&mut short, 4097).is_err());
}
impl OrdinaryControlCompanion {
    pub fn open(path: &std::path::Path) -> Result<Self, ProfileError> {
        validated_parts(path)?;
        let chain = pin_existing(path)?;
        let protected = ProtectedBases::fixed()?;
        protected.revalidate()?;
        chain.revalidate()?;
        if chain
            .directories
            .iter()
            .any(|p| protected.rejects(p.facts.identity))
        {
            return Err(ProfileError::ProtectedProfile);
        }
        reject_fixture_ancestors(&chain)?;
        let parent = chain.last();
        let marker = open_relative(&parent.file, MARKER, false, true)?;
        let marker_id = file_identity(&marker)?;
        check_regular(&marker, marker_id)?;
        let marker_bytes = bounded_bytes(&marker)?;
        let value: ProfileMarker =
            serde_json::from_slice(&marker_bytes).map_err(|_| ProfileError::IdentityChanged)?;
        if value.schema_version != 1
            || value.purpose != "MuseBench native ordinary profile"
            || value.scope != "ordinary-code-cli-owned"
            || value.profile_id.len() != 32
            || !value
                .profile_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !value.directory_identity.matches(parent.facts.identity)
        {
            return Err(ProfileError::IdentityChanged);
        }
        let roots = open_relative(&parent.file, ROOTS, false, true)?;
        let roots_id = file_identity(&roots)?;
        check_regular(&roots, roots_id)?;
        let roots_bytes = bounded_bytes(&roots)?;
        let record: RootsRecord =
            serde_json::from_slice(&roots_bytes).map_err(|_| ProfileError::IdentityChanged)?;
        if record.schema_version != 1
            || record.purpose != "MuseBench native ordinary source roots"
            || !record.profile.matches(parent.facts.identity)
            || record.roots.len() != SOURCE_ROOT_NAMES.len()
            || record.roots[0].name != "source-data"
        {
            return Err(ProfileError::IdentityChanged);
        }
        let source =
            DirectoryLease::from_file(open_relative(&parent.file, "source-data", false, false)?)?;
        check_parent(&parent.facts, &source.facts)?;
        if protected.rejects(source.facts.identity)
            || !record.roots[0].identity.matches(source.facts.identity)
        {
            return Err(ProfileError::IdentityChanged);
        }
        let result = Self {
            chain,
            protected,
            marker,
            marker_id,
            marker_bytes,
            roots,
            roots_id,
            roots_bytes,
            source,
        };
        result.revalidate()?;
        Ok(result)
    }
    fn revalidate(&self) -> Result<(), ProfileError> {
        self.protected.revalidate()?;
        self.chain.revalidate()?;
        self.source.revalidate()?;
        let parent = self.chain.last();
        check_parent(&parent.facts, &self.source.facts)?;
        let marker = open_relative(&parent.file, MARKER, false, true)?;
        let roots = open_relative(&parent.file, ROOTS, false, true)?;
        for f in [&self.marker, &marker] {
            check_regular(f, self.marker_id)?;
            if bounded_bytes(f)? != self.marker_bytes {
                return Err(ProfileError::IdentityChanged);
            }
        }
        for f in [&self.roots, &roots] {
            check_regular(f, self.roots_id)?;
            if bounded_bytes(f)? != self.roots_bytes {
                return Err(ProfileError::IdentityChanged);
            }
        }
        Ok(())
    }
    pub fn read_target(&self) -> Result<OrdinaryControlTarget, ProfileError> {
        self.revalidate()?;
        let acl = PrivateAcl::current()?;
        let directory = DirectoryLease::from_file(open_relative_private(
            &self.source.file,
            "native-control",
            false,
            false,
            std::ptr::null_mut(),
        )?)?;
        check_parent(&self.source.facts, &directory.facts)?;
        acl.check(&directory.file)?;
        let mut file = open_relative_private(
            &directory.file,
            "connection.json",
            false,
            true,
            std::ptr::null_mut(),
        )?;
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        acl.check(&file)?;
        let len = file
            .metadata()
            .map_err(|_| ProfileError::IdentityChanged)?
            .len();
        let bytes = bounded_descriptor_read(&mut file, len)?;

        let value: CompanionDescriptor =
            serde_json::from_slice(&bytes).map_err(|_| ProfileError::IdentityChanged)?;
        let token = Zeroizing::new(value.token);
        if value.version != 1
            || value.port == 0
            || value.pid == 0
            || token.len() != 64
            || !token
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err(ProfileError::IdentityChanged);
        }
        self.revalidate()?;
        directory.revalidate()?;
        acl.check(&directory.file)?;
        acl.check(&file)?;
        Ok(OrdinaryControlTarget {
            port: value.port,
            pid: value.pid,
            token,
        })
    }
}
