impl OrdinaryLocalSpaces {
    /// Copy one explicitly selected archive room into a fresh locally owned room.
    pub fn apply_content_archive(
        &mut self,
        review: super::content_import::SpacesArchiveReview,
        room_id: &str,
        display: &str,
        expected_serial: u64,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<Value, SpacesRequestError> {
        use SpacesRequestError::{Rejected, Stale, UnknownOutcome};
        if self.fenced { return Err(UnknownOutcome); }
        if self.pending_join.is_some() || self.guest_session.is_some()
            || self.guest_join_review.is_some() || self.guest_reconnect.is_some()
        { return Err(Rejected); }
        if !current() { return Err(Stale); }
        let content = review.content(deadline)?;
        let selected = content.rooms.iter().find(|room| room.room.id == room_id)
            .ok_or(Rejected)?;
        let params = json!({
            "operation":"create", "serial":expected_serial,
            "name":selected.room.name, "description":selected.room.description,
            "displayName":display,
        });
        let valid = || current() && review.content(deadline).is_ok();
        self.reviewed_people = None;
        self.work_transfer = Default::default();
        let result = self.create_space_with_content(&params, Some(selected), valid, deadline);
        if matches!(result, Err(UnknownOutcome)) {
            self.fenced = true;
            self.hub.take();
        }
        result
    }
}
