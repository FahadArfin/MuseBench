use super::*;
use musebench_platform::{
    process::{ExecReadiness, ProcessError},
    windows_services::VerifiedMuseExecutable,
};
use std::{collections::BTreeMap, sync::Arc};

pub(super) enum Authority<'a> {
    Standard,
    Catalog(&'a VerifiedMuseExecutable),
    Connect(Arc<VerifiedMuseExecutable>),
    Disconnect,
    Composer(&'a std::sync::atomic::AtomicBool, ComposerTurn),
    QueuedPlan(&'a std::sync::atomic::AtomicBool,&'a super::exec_plan::ReviewedQueuePlan),
}

pub(super) struct Connect {
    pub image: Arc<VerifiedMuseExecutable>,
    pub params: OrdinaryCodeRuntimeConnectParams,
}

impl OrdinaryCodeActor {
    pub(crate) fn connect_selected_exec(
        &self,
        image: Arc<VerifiedMuseExecutable>,
        owner: Target,
        selection: String,
    ) -> Result<OrdinaryTicket, HostError> {
        if owner.task_id.is_none() || !image.is_current_for(&selection) {
            return Err(HostError::Stale);
        }
        let value = Connect {
            image,
            params: OrdinaryCodeRuntimeConnectParams {
                target: OrdinaryCodeRuntimeConnectParamsTarget {
                    project_id: owner.project_id,
                    task_id: owner.task_id,
                },
                expected: OrdinaryCodeRuntimeConnectParamsExpected { selection },
                binary_capability: None,
                transport: OrdinaryCodeRuntimeConnectParamsTransport::V0,
                full_access: false,
                workspace_tools: Some(false),
            },
        };
        let (reply, ticket) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::ExecConnect(value, reply))
            .map_err(|_| HostError::Rejected)?;
        Ok(OrdinaryTicket(ticket))
    }

    pub(crate) fn disconnect_selected_exec(
        &self,
        owner: Target,
        selection: String,
    ) -> Result<OrdinaryTicket, HostError> {
        if owner.task_id.is_none() {
            return Err(HostError::Stale);
        }
        let params = OrdinaryCodeRuntimeDisconnectParams {
            target: OrdinaryCodeRuntimeDisconnectParamsTarget {
                project_id: owner.project_id,
                task_id: owner.task_id,
            },
            expected: OrdinaryCodeRuntimeDisconnectParamsExpected { selection },
        };
        let (reply, ticket) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::ExecDisconnect(params, reply))
            .map_err(|_| HostError::Rejected)?;
        Ok(OrdinaryTicket(ticket))
    }
}

impl Authority<'_> {
    pub(super) fn wrapper(
        &self,
        method: OrdinaryCodeMethod,
    ) -> Result<Option<&'static str>, HostError> {
        use OrdinaryCodeMethod::{CodeRuntimeConnect, CodeRuntimeDisconnect, CodeRuntimeModels};
        match (self, method) {
            (Self::Catalog(_), CodeRuntimeModels) => Ok(Some("ordinary-model-catalog")),
            (Self::QueuedPlan(_,_),OrdinaryCodeMethod::CodeQueueSend)=>Ok(Some("ordinary-exec-queued-plan")),
            (Self::Composer(_, ComposerTurn::Plan), OrdinaryCodeMethod::CodeMessageSend) => Ok(Some("ordinary-exec-plan")),
            (Self::Composer(_, ComposerTurn::ChatNoShell), OrdinaryCodeMethod::CodeMessageSend) => Ok(Some("ordinary-exec-chat")),
            (Self::Connect(_), CodeRuntimeConnect) => Ok(Some("ordinary-exec-connect")),
            (Self::Disconnect, CodeRuntimeDisconnect) => Ok(Some("ordinary-exec-disconnect")),
            (Self::Standard, CodeRuntimeConnect | CodeRuntimeDisconnect | CodeRuntimeModels) => {
                Err(HostError::Rejected)
            }
            (Self::Standard, _) => Ok(None),
            _ => Err(HostError::Rejected),
        }
    }
}

type Chat = (String, String);
pub(super) struct Connection {
    id: String,
    root: String,
    cli_version: &'static str,
    grant: ExecReadiness,
    last_plan: Option<super::exec_plan::Proof>,
}
#[derive(Default)]
pub(super) struct Sessions(BTreeMap<Chat, Connection>);

pub(super) enum Transition {
    Open(Chat, Connection),
    Closed(Chat),
    Plan(super::exec_plan::Proof),
}

impl Sessions {
    pub(super) fn plan_owner(&self,worker:&OrdinaryWorker,project:&str,task:&str,root:&str,session:&str)
        -> Result<Option<musebench_platform::process::RestrictedTurnOwner>,HostError> {
        let Some(c)=self.0.get(&(project.to_owned(),task.to_owned())) else{return Ok(None)};
        if c.root!=root || c.id!=session || c.last_plan.as_ref().is_some_and(|p| matches!(p.status.as_str(),"uncertain"|"blocked")) {return Ok(None)}
        match worker.prepare_restricted_turn(&c.grant) {
            Ok(owner)=>Ok(Some(owner)),
            Err(ProcessError::CleanupUnknown|ProcessError::Disconnected)=>Err(HostError::UnknownOutcome),
            Err(_)=>Ok(None),
        }
    }

    pub(super) fn check_status(
        &self,
        worker: &OrdinaryWorker,
        request: &OrdinaryCodeRequest,
        response: &mut OrdinaryCodeResponse,
    ) -> Result<(), HostError> {
        let OrdinaryCodeOperation::CodeTaskRead(input) = &request.operation else {
            return Ok(());
        };
        if !matches!(input.section, OrdinaryCodeTaskReadParamsSection::V1) {
            return Ok(());
        }
        let Some(OrdinaryCodeResult::CodeTaskRead(OrdinaryCodeData::Inline(page))) =
            &mut response.result
        else {
            return Ok(());
        };
        for item in &mut page.items {
            let OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Runtime(status)) = item else {
                continue;
            };
            if status.permission_verified != Some(true) {
                if status.live_verified { return Err(HostError::UnknownOutcome); }
                continue;
            }
            let task = input
                .target
                .task_id
                .as_ref()
                .ok_or(HostError::UnknownOutcome)?;
            let conn = self
                .0
                .get(&(input.target.project_id.clone(), task.clone()))
                .ok_or(HostError::UnknownOutcome)?;
            let state_matches = if let Some(plan) = &conn.last_plan {
                status.status.as_deref()==Some(plan.status.as_str()) && status.native_session_id==plan.native_session &&
                status.run_id==plan.run && status.input_accepted==Some(plan.accepted) &&
                status.live_verified==(plan.status=="completed") && status.effective_shell_enabled==Some(false)
            } else {
                status.status.as_deref()==Some("idle") && !status.live_verified
                    && status.effective_shell_enabled==Some(conn.grant.shell_enabled())
            };
            if !state_matches || status.session_id.as_ref() != Some(&conn.id)
                || status.full_access != Some(false)
                || status.effective_full_access != Some(false)
                || status.host_version.as_deref() != Some(conn.cli_version)
                || status.cleanup.as_deref() != Some("confirmed")
                || status.shell_enabled != Some(conn.grant.shell_enabled())
            {
                return Err(HostError::UnknownOutcome);
            }
            if !worker.check_exec_readiness(&conn.grant) {
                status.permission_verified = Some(false);
                status.live_verified = false;
                status.effective_shell_enabled = None;
                status.status = Some("blocked".into());
                status.reason=Some(OrdinaryCodeData::Inline("The selected CLI or project configuration changed. Disconnect this chat and verify it again.".into()));
            }
        }
        Ok(())
    }

    pub(super) fn catalog_owner(&self, worker: &OrdinaryWorker, scope: &Value) -> bool {
        let (Some(project), Some(task), Some(root)) = (
            scope["projectId"].as_str(),
            scope["taskId"].as_str(),
            scope["root"].as_str(),
        ) else {
            return false;
        };
        match (
            self.0.get(&(project.into(), task.into())),
            scope.get("sessionId"),
        ) {
            (None, None) => true,
            (Some(conn), Some(id)) => {
                id.as_str() == Some(&conn.id)
                    && conn.root == root
                    && worker.check_exec_readiness(&conn.grant)
            }
            _ => false,
        }
    }

    pub(super) fn commit(
        &mut self,
        worker: &OrdinaryWorker,
        transition: Option<Transition>,
        response: &OrdinaryCodeResponse,
    ) -> Result<(), HostError> {
        let Some(change) = transition else {
            return Ok(());
        };
        let applied = response
            .result
            .as_ref()
            .and_then(|r| r.mutation_identity())
            .is_some_and(|r| matches!(r.outcome, OrdinaryCodeOutcome::Applied));
        match change {
            Transition::Open(chat, connection) if applied => {
                if !worker.check_exec_readiness(&connection.grant) || self.0.contains_key(&chat) {
                    return Err(HostError::UnknownOutcome);
                }
                self.0.insert(chat, connection);
            }
            Transition::Plan(plan) => {
                if applied && !plan.binds(response) {return Err(HostError::UnknownOutcome)}
                let conn=self.0.get_mut(&plan.owner).ok_or(HostError::UnknownOutcome)?;
                conn.last_plan=Some(plan);
            }
            Transition::Closed(_) if !applied => return Err(HostError::UnknownOutcome),
            _ => (),
        }
        Ok(())
    }
}

pub(super) fn bound(response: &OrdinaryCodeResponse, transition: Option<&Transition>) -> bool {
    match (transition, response.result.as_ref()) {
        (
            Some(Transition::Open(chat, conn)),
            Some(OrdinaryCodeResult::CodeRuntimeConnect(receipt)),
        ) => {
            matches!(&receipt.value, Some(OrdinaryCodeData::Inline(v)) if v.task_id.as_ref()==Some(&chat.1) && v.session_id==conn.id && v.transport=="exec" && !v.full_access)
        }
        (
            Some(Transition::Closed(chat)),
            Some(OrdinaryCodeResult::CodeRuntimeDisconnect(receipt)),
        ) => {
            matches!(&receipt.value, Some(OrdinaryCodeData::Inline(v)) if v.task_id.as_ref()==Some(&chat.1) && v.disconnected && v.cleanup=="confirmed")
        }
        _ => false,
    }
}

pub(super) fn session_id(value: &Value) -> Option<&str> {
    let id = value.as_str()?;
    let b = id.as_bytes();
    (b.len() == 36
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
        && b.iter().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        }))
    .then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_transition_requires_native_ownership_and_the_same_chat_on_release() {
        assert!(
            Authority::Standard
                .wrapper(OrdinaryCodeMethod::CodeRuntimeConnect)
                .is_err()
        );
        assert!(
            Authority::Disconnect
                .wrapper(OrdinaryCodeMethod::CodeRuntimeModels)
                .is_err()
        );
        assert!(session_id(&json!("fc74ee52-1237-40b6-9982-56d5834ac35c")).is_some());
        assert!(session_id(&json!("other")).is_none());
        let close = Transition::Closed(("p".into(), "t".into()));
        let mut frame = json!({"protocol":2,"kind":"response","generation":"g","requestId":"r","method":"code.runtime.disconnect",
            "result":{"operationId":"r","method":"code.runtime.disconnect","outcome":"applied","target":{"projectId":"p","taskId":"t"},
            "stateRevision":"2","value":{"taskId":"t","disconnected":true,"cleanup":"confirmed"}}});
        let response = OrdinaryCodeResponse::from_value(frame.clone()).unwrap();
        assert!(bound(&response, Some(&close)));
        assert!(!bound(&response, None));
        frame["result"]["value"]["taskId"] = json!("another");
        assert!(!bound(
            &OrdinaryCodeResponse::from_value(frame).unwrap(),
            Some(&close)
        ));
    }
}

impl Lane {
    pub(super) fn finish_exec_read(
        &mut self,
        request: &OrdinaryCodeRequest,
        authority: Authority<'_>,
        raw: Value,
        deadline: Instant,
    ) -> Result<(Value, Option<Transition>), HostError> {
        if raw["kind"] == "response" {
            return Ok((raw, None));
        }
        let (kind, project, task, selection) = match &request.operation {
            OrdinaryCodeOperation::CodeRuntimeConnect(p)
                if !p.full_access
                    && p.workspace_tools != Some(true)
                    && p.binary_capability.is_none() =>
            {
                (
                    "ordinary-exec-connect",
                    &p.target.project_id,
                    &p.target.task_id,
                    &p.expected.selection,
                )
            }
            OrdinaryCodeOperation::CodeRuntimeDisconnect(p) => (
                "ordinary-exec-disconnect",
                &p.target.project_id,
                &p.target.task_id,
                &p.expected.selection,
            ),
            _ => return Err(HostError::UnknownOutcome),
        };
        let scope = &raw["params"];
        let (Some(task), Some(root), Some(session)) = (
            task.as_ref(),
            scope["root"].as_str(),
            session_id(&scope["sessionId"]),
        ) else {
            return Err(HostError::UnknownOutcome);
        };
        if raw["protocol"] != 1
            || raw["kind"] != format!("{kind}-read")
            || raw["generation"] != self.generation
            || raw["requestId"] != request.request_id
            || raw.as_object().is_none_or(|o| o.len() != 5)
            || scope.as_object().is_none_or(|o| o.len() != 5)
            || scope["projectId"].as_str() != Some(project)
            || scope["taskId"].as_str() != Some(task)
            || scope["selection"].as_str() != Some(selection)
        {
            return Err(HostError::UnknownOutcome);
        }
        let chat = (project.clone(), task.clone());
        let mut transition = None;
        let mut result = json!("stale");
        match authority {
            Authority::Connect(image)
                if self.exec_sessions.0.len() < 32
                    && !self.exec_sessions.0.contains_key(&chat)
                    && !self.exec_sessions.0.values().any(|conn| conn.id == session) =>
            {
                let cli_version = image.cli_version();
                match self
                    .worker
                    .verify_exec_readiness(image, selection, root, deadline)
                {
                    Ok(grant) => {
                        result = scope.clone();
                        for (key, value) in [
                            ("hostVersion", json!(cli_version)),
                            ("shellEnabled", json!(grant.shell_enabled())),
                            (
                                "sandboxReadiness",
                                json!({"backend":"windows_elevated","status":"ready","runner_trusted":"true",
                                "runner_version_matches":"true","sandbox_users_ready":"true","capabilities_ready":"true",
                                "restricted_network_required":"true","wfp_ready":"true"}),
                            ),
                            ("configurationVerified", json!(true)),
                            ("managedConfigurationAbsent", json!(true)),
                            ("formatVerified", json!(true)),
                            ("cleanup", json!("confirmed")),
                        ] {
                            result[key] = value;
                        }
                        transition = Some(Transition::Open(
                            chat,
                            Connection {
                                id: session.into(),
                                root: root.into(),
                                cli_version,
                                grant,
                                last_plan: None,
                            },
                        ));
                    }
                    Err(ProcessError::CleanupUnknown | ProcessError::Disconnected) => {
                        return Err(HostError::UnknownOutcome);
                    }
                    Err(_) => (),
                }
            }
            Authority::Disconnect
                if self
                    .exec_sessions
                    .0
                    .get(&chat)
                    .is_some_and(|c| c.id == session && c.root == root) =>
            {
                // All readiness jobs have already exited. Release exactly this chat's
                // retained authority even if the workspace configuration has changed.
                self.exec_sessions.0.remove(&chat);
                result = scope.clone();
                result["cleanup"] = json!("confirmed");
                transition = Some(Transition::Closed(chat));
            }
            Authority::Connect(_) | Authority::Disconnect => (),
            _ => return Err(HostError::UnknownOutcome),
        }
        let bytes = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":format!("{kind}-result"),"generation":self.generation,"requestId":request.request_id,"result":result}),
        )?);
        self.worker
            .write_frame(&bytes, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        Ok((self.receive(deadline)?, transition))
    }
}
