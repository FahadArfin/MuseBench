impl OrdinaryLocalSpaces {
    fn share(&mut self, p: &Value, deadline: Instant) -> Result<Value, SpacesRequestError> {
        self.share_with_work(p, None, deadline)
    }
    fn share_with_work(
        &mut self,
        p: &Value,
        reviewed_work: Option<&Value>,
        deadline: Instant,
    ) -> Result<Value, SpacesRequestError> {
        use SpacesRequestError::{Rejected, Stale, UnknownOutcome};
        let SpacesLibrary::Snapshot {
            digest,
            database,
            state,
        } = &self.library
        else {
            return Err(Stale);
        };
        let op = p["operation"].as_str().ok_or(Rejected)?;
        let serial = state["serial"]
            .as_u64()
            .filter(|v| *v < 9_007_199_254_740_991)
            .ok_or(Rejected)?;
        if p["serial"] != serial
            || state["conflict"] == true
            || state["snapshot"]["self"]["role"] != "owner"
        {
            return Err(Rejected);
        }
        let people = self.reviewed_people.as_ref();
        let has = |field: &str, target: &Value| {
            people
                .and_then(|v| v[field].as_array())
                .is_some_and(|rows| rows.iter().any(|r| r["id"] == *target))
        };
        let (wire, mutating) = match op {
            "reviewPeople" if exact(p, &["operation", "serial"]) => (None, false),
            "compareRevision"
                if exact(p, &["operation", "serial", "pageId", "expectedRevision", "revision"])
                    && p["pageId"].is_string()
                    && p["pageId"] == state["page"]["id"]
                    && p["expectedRevision"] == state["page"]["revision"]
                    && p["revision"].as_u64().zip(p["expectedRevision"].as_u64())
                        .is_some_and(|(r, head)| r > 0 && r < head)
                    && state["history"].as_array().is_some_and(|rows|
                        rows.iter().any(|row| row["revision"] == p["revision"])) => (None, false),
            "invite"
                if exact(p, &["operation", "serial", "role"])
                    && people.is_some()
                    && matches!(p["role"].as_str(), Some("editor" | "commenter" | "viewer")) =>
            {
                (Some(json!({"op":"invite","role":p["role"]})), true)
            }
            "removeMember"
                if exact(p, &["operation", "serial", "memberId"])
                    && has("members", &p["memberId"])
                    && p["memberId"] != state["snapshot"]["self"]["id"] =>
            {
                (
                    Some(json!({"op":"removeMember","memberId":p["memberId"]})),
                    true,
                )
            }
            "revokeInvite"
                if exact(p, &["operation", "serial", "inviteId"])
                    && people
                        .and_then(|v| v["invites"].as_array())
                        .is_some_and(|rows| {
                            rows.iter().any(|r| {
                                r["id"] == p["inviteId"]
                                    && r["used"] == false
                                    && r["revoked"] == false
                            })
                        }) =>
            {
                (
                    Some(json!({"op":"revokeInvite","inviteId":p["inviteId"]})),
                    true,
                )
            }
            "readArtifact"
                if exact(p, &["operation", "serial", "pageId", "expectedRevision"])
                    && state["snapshot"]["pages"].as_array().is_some_and(|a| {
                        a.iter().any(|r| {
                            r["id"] == p["pageId"]
                                && r["type"] == "artifact"
                                && r["revision"] == p["expectedRevision"]
                        })
                    }) =>
            {
                (Some(json!({"op":"page","pageId":p["pageId"]})), false)
            }
            "publishWork"
                if exact(
                    p,
                    &[
                        "operation",
                        "serial",
                        "workId",
                        "pageId",
                        "expectedRevision",
                    ],
                ) =>
            {
                let artifact = reviewed_work.ok_or(Rejected)?;
                let mut request = json!({"op":"savePage","title":artifact["title"],"type":"artifact","artifact":artifact});
                if !p["pageId"].is_null() {
                    if !state["snapshot"]["pages"].as_array().is_some_and(|pages| {
                        pages.iter().any(|r| {
                            r["id"] == p["pageId"] && r["revision"] == p["expectedRevision"]
                        })
                    }) {
                        return Err(Stale);
                    }
                    request["pageId"] = p["pageId"].clone();
                    request["expectedRevision"] = p["expectedRevision"].clone();
                } else if !p["expectedRevision"].is_null() {
                    return Err(Rejected);
                }
                (Some(request), true)
            }
            _ => return Err(Rejected),
        };
        self.source.check().map_err(|_| Stale)?;
        let owner = self.source.owner.as_ref().ok_or(Stale)?;
        let port = owner.configured_port().map_err(|_| Stale)?.ok_or(Stale)?;
        if matches!(op, "reviewPeople" | "publishWork") && self.hub.is_none() {
            self.hub = Some(
                listener::LocalHub::start(self.source.roots.clone(), port).map_err(|_| Rejected)?,
            );
        }
        if mutating && self.hub.as_ref().is_none_or(|hub| hub.port() != port) {
            return Err(Stale);
        }
        let page = state["page"]["id"].as_str();
        let offset = state["discussion"]["offset"].as_u64()
            .and_then(|offset| usize::try_from(offset).ok()).ok_or(Stale)?;
        let select_page = matches!(op, "readArtifact" | "publishWork");
        let next_offset = if select_page && p["pageId"].as_str() != page { 0 } else { offset };
        let mut commit_attempted = false;
        let reply=owner.with_connections(|membership,plain|{
            let bad=ProfileError::IdentityChanged;
            if digest!=membership{return Err(bad);}
            let (base,Some(auth))=library::project_membership(plain,true).ok_or(bad)? else{return Err(bad)};
            let _config=owner.pin_hub_config(&auth.origin)?.ok_or(bad)?;
            owner.checked_database(false,deadline,|db,file|{
                let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|_|bad)?;
                match open_relative(&owner.hub.file,"spaces.sqlite-wal",false,true){
                    Ok(wal)=>{check_regular(&wal,file_identity(&wal)?)?;if wal.metadata().map_err(|_|bad)?.len()>32{return Err(bad);}},
                    Err(ProfileError::MissingEntry)=>(),Err(e)=>return Err(e)
                }
                if snapshot::database_digest(file,file.metadata().map_err(|_|bad)?.len(),deadline)?.as_deref()!=Some(database)
                    || snapshot::project_view(&tx,base.clone(),&auth,page,offset,serial).as_ref()!=Some(state){return Err(bad);}
                let at:String=tx.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')",[],|r|r.get(0)).map_err(|_|bad)?;
                let members=||{
                    let raw=listener::local_member_action(&tx,&json!({"op":"read"}),&auth,&at)?;
                    Ok::<_,ProfileError>(json!({"members":raw["members"],"invites":raw["invites"]}))
                };
                if mutating&&op!="publishWork"&&Some(&members()?)!=people{return Err(bad);}
                let mut artifact=Value::Null;
                let mut source=Value::Null;
                let mut invitation=Value::Null;
                if let Some(request)=&wire{
                    let raw=listener::local_member_action(&tx,request,&auth,&at)?;
                    match op{
                        "readArtifact"=>{
                            if raw["page"]["id"]!=p["pageId"]||raw["page"]["revision"]!=p["expectedRevision"]||raw["page"]["type"]!="artifact"{return Err(bad);}
                            artifact=listener::validated_artifact(&raw["page"]["artifact"])?;
                            source=json!({"id":p["pageId"],"revision":p["expectedRevision"]});
                        }
                        "publishWork"=>{
                            let id=raw["pageId"].as_str().filter(|s|library::uuid(s)).ok_or(bad)?;
                            let new=p["pageId"].is_null();
                            if !new&&p["pageId"]!=id || new&&state["snapshot"]["pages"].as_array().is_none_or(|rows|rows.iter().any(|r|r["id"]==id)){return Err(bad);}
                            let revision=p["expectedRevision"].as_u64().unwrap_or(0).checked_add(1).ok_or(bad)?;
                            let raw=listener::local_member_action(&tx,&json!({"op":"page","pageId":id}),&auth,&at)?;
                            artifact=guest_projection::artifact(&raw,id,revision).ok_or(bad)?;
                            if Some(&artifact)!=reviewed_work{return Err(bad);}
                            source=json!({"id":id,"revision":revision});
                        }
                        "invite"=>{
                            let secret=raw["secret"].as_str().ok_or(bad)?;
                            let mut link=url::Url::parse("musebench-space://join").map_err(|_|bad)?;
                            link.query_pairs_mut().append_pair("server",&auth.origin).append_pair("space",&auth.space);
                            link.set_fragment(Some(secret));invitation=Value::String(link.into());
                        }
                        _=>(),
                    }
                }
                let people=if select_page || op=="compareRevision" {Value::Null}else{members()?};
                let next_page=if select_page {Some(source["id"].as_str().ok_or(bad)?)} else {page};
                let view=snapshot::project_view(&tx,base,&auth,next_page,next_offset,serial+1).ok_or(bad)?;
                let mut reply=json!({"view":view,"people":people,"invitation":invitation,"artifact":artifact,"source":source});
                if op=="compareRevision" {
                    let prior = notes::revision_content(&tx, state, p["revision"].as_u64().ok_or(bad)?, false)?;
                    let current = notes::revision_content(&tx, state, p["expectedRevision"].as_u64().ok_or(bad)?, true)?;
                    reply["comparison"]=json!({"prior":prior,"current":current});
                }
                if Instant::now()>=deadline||serde_json::to_vec(&reply).map_err(|_|bad)?.len()>2*1024*1024{return Err(bad);}
                owner.revalidate()?;
                commit_attempted=mutating;
                tx.commit().map_err(|_|bad)?;
                Ok(Some(reply))
            })
        }).map_err(|err|if commit_attempted{UnknownOutcome}else if err==ProfileError::InvalidRequest{Rejected}else{Stale})?.ok_or(Stale)?;
        let after = if commit_attempted {
            UnknownOutcome
        } else {
            Stale
        };
        let next_page = if select_page {
            Some(reply["source"]["id"].as_str().ok_or(if commit_attempted { UnknownOutcome } else { Stale })?)
        } else { page };
        let Some((next, view)) = owner
            .cold_view(digest, next_page, next_offset, serial + 1, deadline)
            .map_err(|_| {
                if commit_attempted {
                    UnknownOutcome
                } else {
                    Stale
                }
            })?
        else {
            return Err(after);
        };
        if reply["view"] != view {
            return Err(after);
        }
        self.reviewed_people = reply["people"].is_object().then(|| reply["people"].clone());
        self.library = SpacesLibrary::Snapshot {
            digest: digest.clone(),
            database: next,
            state: view,
        };
        Ok(reply)
    }
}
