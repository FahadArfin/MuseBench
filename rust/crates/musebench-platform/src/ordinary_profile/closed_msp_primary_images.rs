impl OrdinaryMspSession {
    pub fn attach_primary_image(
        &mut self,
        peer: &InteractiveMspSession,
        review: &PrimaryDraftReview,
        file: File,
        name: &str,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<PrimaryDraftReview> {
        if !current() {
            return Err(Stale);
        }
        let selected = self.review_primary_draft(peer, deadline)?;
        if !self.matches_primary(review) || selected.raw != review.raw || selected.value != review.value {
            return Err(Stale);
        }
        let blob = navigation::SelectedImageBlob::open(file, name)?;
        let mut next = review.value.clone();
        blob.append(&mut next)?;
        self.replace_primary_media(peer, review, next, Some(blob), current, deadline)
    }
    pub fn remove_primary_image(
        &mut self,
        peer: &InteractiveMspSession,
        review: &PrimaryDraftReview,
        index: usize,
        id: &str,
        deadline: Instant,
    ) -> Result<PrimaryDraftReview> {
        let mut next = review.value.clone();
        let rows = next["images"].as_array_mut().ok_or(Stale)?;
        if rows.get(index).is_none_or(|i| i["id"] != id) {
            return Err(Stale);
        }
        rows.remove(index);
        self.replace_primary_media(peer, review, next, None, || true, deadline)
    }
    pub fn remove_primary_annotation(
        &mut self,
        peer: &InteractiveMspSession,
        review: &PrimaryDraftReview,
        index: usize,
        id: &str,
        deadline: Instant,
    ) -> Result<PrimaryDraftReview> {
        let mut next = review.value.clone();
        let rows = next["annotations"].as_array_mut().ok_or(Stale)?;
        if rows.get(index).is_none_or(|i| i["id"] != id) {
            return Err(Stale);
        }
        rows.remove(index);
        self.replace_primary_media(peer, review, next, None, || true, deadline)
    }
    fn replace_primary_media(
        &mut self,
        peer: &InteractiveMspSession,
        review: &PrimaryDraftReview,
        mut next: Value,
        blob: Option<navigation::SelectedImageBlob>,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<PrimaryDraftReview> {
        self.selected_primary(peer, deadline)?;
        if !self.matches_primary(review) || !current() {
            return Err(Stale);
        }
        navigation::check_fork_media(&next)?;
        let roots = self.source.roots.clone();
        let mut created = false;
        let mut published = None;
        let mut held = None;
        let result=self.source.edit_with_app(deadline,|db,_,app|{
            if !current()||app["activeProject"]["id"]!=review.project||app["task"]["id"]!=review.task{return Err(Stale);}
            let (raw,value)=saved_draft(db,app,&review.project,&review.task)?;
            if raw!=review.raw||value!=review.value{return Err(Stale);}
            if let Some(blob)=&blob{
                let (new,file)=blob.publish(&roots,&review.project)?;
                created=new;
                published=Some(file);
            }
            held=Some(navigation::hold_media_for_chat(&roots,&review.project,&next)?);
            next["updatedAt"]=json!(now(db)?);
            let bytes=next.to_string();
            if bytes.len()>1_048_576{return Err(Unsupported);}
            if !current() || Instant::now()>=deadline {return Err(Stale);}
            let key=format!("{}:{}",review.project,review.task);
            db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?1,?2) ON CONFLICT(draft_key) DO UPDATE SET json=excluded.json",params![key,bytes])?;
            if app["drafts"].is_null(){app["drafts"]=json!({});}
            app["drafts"].as_object_mut().ok_or(Unsupported)?.insert(key,next.clone());
            Ok(())
        },|_|if current(){Ok(())}else{Err(Stale)});
        drop(held);
        drop(published);
        match result {
            Ok(()) => {
                if blob.is_none() && next["images"] != review.value["images"] {
                    self.source
                        .read_owned(deadline, |db| {
                            navigation::release_removed_images(
                                db,
                                &roots,
                                &review.project,
                                &review.value,
                                &next,
                            )
                        })
                        .map_err(|_| Unknown)?;
                }
                self.review_primary_draft(peer, deadline)
                    .map_err(|_| Unknown)
            }
            Err(Unknown) => Err(Unknown),
            Err(cause) => {
                if created {
                    if let Some(blob) = &blob {
                        self.source
                            .read_owned(deadline, |db| {
                                blob.discard_unreferenced(db, &roots, &review.project)
                            })
                            .map_err(|_| Unknown)?;
                    }
                }
                Err(cause)
            }
        }
    }
}
