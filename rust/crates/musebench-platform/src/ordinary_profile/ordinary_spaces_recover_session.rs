// Once recovery may have installed a join, a failed refresh cannot establish
// whether the operation took effect. Preserve that distinction for the caller.
fn join_refresh_error(error: SpacesRequestError, publication_possible: bool) -> SpacesRequestError {
    if publication_possible { SpacesRequestError::UnknownOutcome } else { error }
}

fn recovery_review_error(error: ProfileError) -> SpacesRequestError {
    match error {
        ProfileError::IdentityChanged | ProfileError::MissingEntry | ProfileError::MappingChanged =>
            SpacesRequestError::Stale,
        _ => SpacesRequestError::Rejected,
    }
}

impl OrdinaryLocalSpaces {
    fn request_join_recovery(
        &mut self,
        params: &Value,
        deadline: Instant,
    ) -> Result<Value, SpacesRequestError> {
        use SpacesRequestError::{Rejected, Stale, UnknownOutcome};
        if Instant::now() >= deadline {
            return Err(Rejected);
        }
        let op = params["operation"].as_str().ok_or(Rejected)?;
        let mut publication_possible = false;
        if op == "list" && exact(params, &["operation"]) {
            self.recovery_review = None;
            let owner = self.source.owner.as_mut().ok_or(Stale)?;
            self.pending_join = match owner.pending_join(deadline) {
                Ok(pending) => pending,
                Err(_) => {
                    self.fenced = true;
                    self.hub.take();
                    return Err(UnknownOutcome);
                }
            };
            publication_possible = true;
        } else {
            let receipt = params["receiptId"]
                .as_str()
                .filter(|v| library::uuid(v))
                .ok_or(Rejected)?;
            if self
                .pending_join
                .as_ref()
                .is_none_or(|p| p["receiptId"] != receipt)
            {
                return Err(Stale);
            }
            let owner = self.source.owner.as_mut().ok_or(Stale)?;
            match op {
                "reviewJoinRecovery" if exact(params, &["operation", "receiptId"]) => {
                    let (review, info) =
                        owner.review_join_recovery(receipt).map_err(recovery_review_error)?;
                    self.recovery_review = Some(review);
                    self.pending_join = Some(info);
                }
                "resolveJoinRecovery" if exact(params, &["operation", "receiptId", "reviewId"]) => {
                    let review = self
                        .recovery_review
                        .take()
                        .filter(|r| r.id == params["reviewId"])
                        .ok_or(Stale)?;
                    self.pending_join =
                        owner
                            .resolve_join(review, receipt, deadline)
                            .map_err(|e| match e {
                                SpacesPublicationError::Rejected => Rejected,
                                SpacesPublicationError::Unknown => {
                                    self.fenced = true;
                                    self.hub.take();
                                    UnknownOutcome
                                }
                            })?;
                    publication_possible = true;
                }
                "forgetJoinRecovery" if exact(params, &["operation", "receiptId", "phase"]) => {
                    let phase = params["phase"].as_str().ok_or(Rejected)?;
                    if self.pending_join.as_ref().is_none_or(|p| p["phase"] != phase) {
                        return Err(Stale);
                    }
                    if owner.dismiss_join(receipt, phase).is_err() {
                        // Journal deletion can have happened before its readback fails.
                        self.fenced = true;
                        self.hub.take();
                        return Err(UnknownOutcome);
                    }
                    self.recovery_review = None;
                    self.pending_join = None;
                    publication_possible = true;
                }
                _ => return Err(Rejected),
            }
        }
        self.library = SpacesLibrary::Cold;
        let mut view = match self.request_space(&json!({"operation":"list"}), deadline) {
            Ok(view) => view,
            Err(error) => {
                if publication_possible {
                    self.fenced = true;
                    self.hub.take();
                }
                return Err(join_refresh_error(error, publication_possible));
            }
        };
        if let Some(info) = &self.pending_join {
            view["pendingJoin"] = info.clone();
        }
        Ok(view)
    }
}

#[cfg(test)]
#[test]
fn recovery_refresh_failure_preserves_publication_uncertainty() {
    assert!(matches!(join_refresh_error(SpacesRequestError::Stale, true), SpacesRequestError::UnknownOutcome));
    assert!(matches!(join_refresh_error(SpacesRequestError::Stale, false), SpacesRequestError::Stale));
}


#[cfg(test)]
#[test]
fn recovery_review_distinguishes_changed_identity_from_rejection() {
    assert!(matches!(recovery_review_error(ProfileError::IdentityChanged), SpacesRequestError::Stale));
    assert!(matches!(recovery_review_error(ProfileError::MissingEntry), SpacesRequestError::Stale));
    assert!(matches!(recovery_review_error(ProfileError::CreationFailed), SpacesRequestError::Rejected));
}
