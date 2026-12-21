#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacesHosting {
    NoOwnedSpaces,
    Listening(u16),
    AddressInUse(u16),
    Unavailable,
}

impl OrdinaryLocalSpaces {
    pub fn sharing_port(&self) -> Option<u16> {
        self.hub.as_ref().map(listener::LocalHub::port)
    }

    /// Rebind an existing owned hub without selecting a Space, opening a guest
    /// connection, changing the saved port, or publishing any credentials.
    pub fn restore_local_sharing(&mut self, deadline: Instant) -> SpacesHosting {
        if let Some(port) = self.sharing_port() {
            return SpacesHosting::Listening(port);
        }
        if self.fenced || Instant::now() >= deadline || self.source.check().is_err() {
            return SpacesHosting::Unavailable;
        }
        let Some(owner) = &self.source.owner else {
            return SpacesHosting::NoOwnedSpaces;
        };
        let restored = owner.with_connections(|_, plain| {
            let invalid = ProfileError::IdentityChanged;
            let local = library::owned_memberships(plain).ok_or(invalid)?;
            if local.is_empty() {
                return Ok(None);
            }
            let port = owner.configured_port()?.ok_or(invalid)?;
            let origin = format!("http://127.0.0.1:{port}");
            let _config = owner.pin_hub_config(&origin)?.ok_or(invalid)?;
            let authorized = owner.with_hub_database(deadline, |db| {
                let mut query = db.prepare(
                    "SELECT EXISTS(SELECT 1 FROM members m JOIN spaces s ON s.id=m.space_id
                     WHERE m.space_id=?1 AND m.token_hash=?2 AND m.role='owner' AND m.revoked_at IS NULL)"
                ).map_err(|_| invalid)?;
                for member in local.iter().filter(|row| row.origin == origin) {
                    if Instant::now() >= deadline { return Err(invalid); }
                    let matched: bool = query.query_row(
                        rusqlite::params![member.space, member.token_hash.as_str()], |row| row.get(0)
                    ).map_err(|_| invalid)?;
                    if matched { return Ok(true); }
                }
                Ok(false)
            })?;
            if !authorized || Instant::now() >= deadline { return Err(invalid); }
            match listener::LocalHub::start(self.source.roots.clone(), port) {
                Ok(hub) => Ok(Some((SpacesHosting::Listening(port), Some(hub)))),
                Err(ProfileError::Collision) => Ok(Some((SpacesHosting::AddressInUse(port), None))),
                Err(error) => Err(error),
            }
        });
        match restored {
            Ok(Some((status, hub))) => { self.hub = hub; status }
            Ok(None) => SpacesHosting::NoOwnedSpaces,
            Err(_) => SpacesHosting::Unavailable,
        }
    }
}
