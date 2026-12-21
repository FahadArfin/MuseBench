impl OrdinaryLocalSpaces {
    fn create_space(
        &mut self,
        params: &Value,
        deadline: Instant,
    ) -> Result<Value, SpacesRequestError> {
        self.create_space_with_content(params, None, || true, deadline)
    }

    fn create_space_with_content(
        &mut self,
        params: &Value,
        imported: Option<&super::content_import::ArchiveRoom>,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<Value, SpacesRequestError> {
        use SpacesRequestError::{Rejected, Stale, UnknownOutcome};
        if !current() { return Err(Stale); }
        if !(exact(params, &["operation", "serial", "name", "displayName"])
            || exact(params, &["operation", "serial", "name", "description", "displayName"]))
            || Instant::now() >= deadline
        {
            return Err(Rejected);
        }
        let name = notes::text(&params["name"], 100, false).map_err(|_| Rejected)?;
        let display = notes::text(&params["displayName"], 100, false).map_err(|_| Rejected)?;
        let description = params.get("description")
            .map(|value| notes::text(value, 2000, true))
            .transpose().map_err(|_| Rejected)?.unwrap_or("");
        let (membership, review, serial) = match &self.library {
            SpacesLibrary::Reviewed(membership) => (membership.as_str(), None, 0),
            SpacesLibrary::Snapshot {
                digest,
                database,
                state,
            } => (
                digest.as_str(),
                Some((database.as_str(), state)),
                state["serial"].as_u64().ok_or(Rejected)?,
            ),
            SpacesLibrary::RefreshRequired => return Err(Stale),
            _ => return Err(Rejected),
        };
        if params["serial"] != serial || serial >= 9_007_199_254_740_991 {
            return Err(Rejected);
        }
        self.source.check().map_err(|_| Stale)?;
        if self.source.owner.is_none() {
            if membership != "missing" {
                return Err(Stale);
            }
            let owner =
                OrdinarySpacesOwner::open(self.source.roots.clone()).map_err(|_| Rejected)?;
            self.source.owner = Some(owner);
        }
        let owner = self.source.owner.as_mut().ok_or(Rejected)?;
        let (current_digest, catalog) = owner.cold_library().map_err(|_| Rejected)?.ok_or(Stale)?;
        let entries = catalog["spaces"].as_array().filter(|rows| rows.len() < 100).ok_or(Stale)?;
        if current_digest != membership || !current() { return Err(Stale); }
        if imported.is_some() {
            match review {
                None if entries.is_empty() => (),
                Some((_, state)) if state["snapshot"]["self"]["role"] == "owner"
                    && !state["snapshot"]["space"]["id"].is_null() => (),
                _ => return Err(Rejected),
            }
        }
        let previous_port = owner.configured_port().map_err(|_| Rejected)?;
        if previous_port.is_none() && membership != "missing" {
            // A guest-only profile may create its first hub. Never replace a
            // lost owned address or adopt an unrelated existing database.
            if entries.iter().any(|row| row["guest"] != true)
                || !matches!(open_relative(&owner.hub.file, "spaces.sqlite", false, true),
                    Err(ProfileError::MissingEntry)) {
                return Err(Stale);
            }
        }
        let mut fresh = None;
        let port = if let Some(hub) = &self.hub {
            if previous_port != Some(hub.port()) {
                return Err(Stale);
            }
            hub.port()
        } else {
            let hub =
                listener::LocalHub::start(self.source.roots.clone(), previous_port.unwrap_or(0))
                    .map_err(|_| Rejected)?;
            let port = hub.port();
            owner.publish_port(port, deadline).map_err(|e| match e {
                SpacesPublicationError::Rejected => Rejected,
                SpacesPublicationError::Unknown => UnknownOutcome,
            })?;
            fresh = Some(hub);
            port
        };
        match owner.create_local(
            membership,
            review,
            name,
            description,
            display,
            port,
            serial + 1,
            deadline,
            imported,
            current,
            #[cfg(test)]
            self.leave_create_pending,
        ) {
            Ok(SwitchedSpace {
                membership,
                database,
                state,
            }) => {
                if fresh.is_some() {
                    self.hub = fresh;
                }
                self.library = SpacesLibrary::Snapshot {
                    digest: membership,
                    database,
                    state: state.clone(),
                };
                Ok(state)
            }
            Err(SpacesPublicationError::Rejected) => {
                self.library = SpacesLibrary::RefreshRequired;
                Err(Stale)
            }
            Err(SpacesPublicationError::Unknown) => {
                owner.fence_unknown();
                Err(UnknownOutcome)
            }
        }
    }
}
