//! One fresh restricted session per initialized connection. The workspace is
//! supplied by the process owner after its directory and lease checks.
use crate::msp_handshake::{Error, SessionAccess};
use crate::msp_restore::RestoredSession;
use serde::Serialize;
use serde_json::Value;

/// Configuration for the packaged app's fixed, first-party public page reader.
/// The Windows process owner verifies and retains the executable before use.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSessionConfig<'a> {
    mcp_servers: AppServers<'a>,
}
#[derive(Serialize)]
struct AppServers<'a> {
    musebench_web: AppWebServer<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    musebench_browser: Option<AppWebServer<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    musebench_desktop: Option<AppWebServer<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    musebench_workspace: Option<AppWebServer<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    musebench_discovery: Option<AppWebServer<'a>>,
}
#[derive(Serialize)]
struct AppWebServer<'a> {
    command: &'a str,
    args: [&'static str; 1],
    env: std::collections::BTreeMap<&'static str, String>,
    transport: &'static str,
    framing: &'static str,
    mode: &'static str,
}
impl Drop for AppWebServer<'_> {
    fn drop(&mut self) {
        for (key, value) in &mut self.env {
            if key.ends_with("_TOKEN") {
                // Session tokens are fixed-length ASCII. Overwrite this
                // configuration copy in place before freeing its allocation.
                value.replace_range(.., "0000000000000000000000000000000000000000000");
                std::hint::black_box(value.as_bytes());
            }
        }
    }
}
impl<'a> AppSessionConfig<'a> {
    pub fn for_app(executable: &'a std::path::Path) -> Result<Self, Error> {
        let command=executable.to_str().ok_or(Error::Protocol)?;
        if !executable.is_absolute() || executable.file_name().and_then(|s|s.to_str()) != Some("MuseBenchPilot.exe")
            || command.encode_utf16().count()>8192 || command.chars().any(char::is_control) {
            return Err(Error::Protocol);
        }
        Ok(Self{mcp_servers:AppServers{musebench_browser:None,musebench_desktop:None,musebench_workspace:None,musebench_discovery:None,musebench_web:AppWebServer{command,
            args:["--native-public-web-stdio"], env:Default::default(), transport:"stdio",framing:"lineDelimitedJson",mode:"required"}}})
    }

    /// The session owner creates this listener. Neither the executable nor the
    /// host, path, arguments or transport can be supplied by the requesting tool.
    fn tool(&self, port: u16, token: &str, flag: &'static str, endpoint: &'static str,
        bearer: &'static str) -> Result<AppWebServer<'a>, Error> {
        if port == 0
            || token.len() != 43
            || !token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || !b"AEIMQUYcgkosw048".contains(&token.as_bytes()[42])
        {
            return Err(Error::Protocol);
        }
        let address = format!("http://127.0.0.1:{port}/call");
        if [self.mcp_servers.musebench_browser.as_ref(), self.mcp_servers.musebench_desktop.as_ref(),
            self.mcp_servers.musebench_workspace.as_ref(), self.mcp_servers.musebench_discovery.as_ref()]
            .into_iter().flatten().any(|server| server.env.values().any(|v| v == &address || v == token))
        {
            return Err(Error::Protocol);
        }
        Ok(AppWebServer {
            command: self.mcp_servers.musebench_web.command,
            args: [flag],
            env: std::collections::BTreeMap::from([(endpoint, address), (bearer, token.to_owned())]),
            transport: "stdio",
            framing: "lineDelimitedJson",
            mode: "required",
        })
    }
    pub fn with_chat_images(mut self, port: u16, token: &str) -> Result<Self, Error> {
        if self.mcp_servers.musebench_browser.is_some() { return Err(Error::Protocol); }
        self.mcp_servers.musebench_browser = Some(self.tool(port, token, "--native-chat-images-stdio",
            "MUSEBENCH_BROWSER_ENDPOINT", "MUSEBENCH_BROWSER_TOKEN")?);
        Ok(self)
    }
    pub fn with_workspace(mut self, port: u16, token: &str, toolset: crate::workspace_mcp::Toolset) -> Result<Self, Error> {
        if self.mcp_servers.musebench_workspace.is_some() { return Err(Error::Protocol); }
        let mut helper = self.tool(port, token, "--native-workspace-stdio",
            "MUSEBENCH_WORKSPACE_ENDPOINT", "MUSEBENCH_WORKSPACE_TOKEN")?;
        helper.env.insert("MUSEBENCH_WORKSPACE_TOOLSET", toolset.name().to_owned());
        self.mcp_servers.musebench_workspace = Some(helper);
        Ok(self)
    }

    pub fn with_discovery(mut self, port:u16, token:&str) -> Result<Self,Error>{
        if self.mcp_servers.musebench_discovery.is_some(){return Err(Error::Protocol);}
        self.mcp_servers.musebench_discovery=Some(self.tool(port,token,"--native-discovery-stdio",
            "MUSEBENCH_DISCOVERY_ENDPOINT","MUSEBENCH_DISCOVERY_TOKEN")?);
        Ok(self)
    }

    pub fn with_desktop_read(mut self, port: u16, token: &str) -> Result<Self, Error> {
        if self.mcp_servers.musebench_desktop.is_some() { return Err(Error::Protocol); }
        self.mcp_servers.musebench_desktop = Some(self.tool(port, token, "--native-desktop-read-stdio",
            "MUSEBENCH_DESKTOP_ENDPOINT", "MUSEBENCH_DESKTOP_TOKEN")?);
        Ok(self)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartParams<'a> {
    pub workspace_root: &'a str,
    pub permission_profile: &'static str,
    pub approval_mode: &'static str,
    pub command_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<AppSessionConfig<'a>>,
}

pub(crate) struct Opening {
    workspace: String,
    command: String,
    pub(crate) session_id: Option<String>,
    resume: Option<String>,
    route: Option<(String, String, Option<String>)>,
    // A revision to the new session while opening cannot be silently discarded.
    // Other clients on the same host can produce independent session events.
    changed: Vec<Option<String>>,
    notices: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct OpenedSession {
    pub session_id: String,
    pub view_cursor: String,
    pub restored: Option<RestoredSession>,
}

fn identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}

pub fn valid_command_id(command: &str) -> bool {
    let bytes = command.as_bytes();
    bytes.len() == 36
        && bytes[14] == b'7'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b' | b'A' | b'B')
        && bytes.iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

impl Opening {
    pub(crate) fn new(workspace: &str, command: &str) -> Result<Self, Error> {
        if !std::path::Path::new(workspace).is_absolute()
            || workspace.len() > 32768
            || workspace.chars().any(char::is_control)
            || !valid_command_id(command)
        {
            return Err(Error::Protocol);
        }
        Ok(Self {
            workspace: workspace.into(),
            command: command.into(),
            session_id: None,
            resume: None,
            route: None,
            changed: Vec::new(),
            notices: 0,
        })
    }
    pub(crate) fn restore(workspace: &str, command: &str, session: &str) -> Result<Self, Error> {
        if !identifier(session) || session.encode_utf16().count() > 200 {
            return Err(Error::Protocol);
        }
        let mut value = Self::new(workspace, command)?;
        value.resume = Some(session.into());
        Ok(value)
    }

    pub(crate) fn notice(&mut self, method: &str, params: &Value) -> Result<(), Error> {
        self.notices += 1;
        if self.notices > 128 {
            return Err(Error::Capacity);
        }
        match method {
            // The matching command acknowledgement independently identifies the session.
            "session/started" | "session/listChanged" => return Ok(()),
            "session/approvalModeChanged" | "session/permissionProfileChanged"
                if params["commandId"] == self.command =>
            {
                return Ok(())
            }
            _ => (),
        }
        let affected = params.get("sessionId").and_then(Value::as_str);
        if affected.is_some_and(|s| !identifier(s)) {
            return Err(Error::Protocol);
        }
        self.changed.push(affected.map(str::to_owned));
        Ok(())
    }

    pub(crate) fn acknowledge(&mut self, result: &Value) -> Result<OpenedSession, Error> {
        let session = &result["session"];
        let id = session["sessionId"]
            .as_str()
            .filter(|id| identifier(id))
            .ok_or(Error::Protocol)?;
        let cursor = result["viewCursor"]
            .as_str()
            .filter(|s| s.len() <= 32768)
            .ok_or(Error::Protocol)?;
        if result
            .get("commandId")
            .is_some_and(|echo| echo != &self.command)
            || session["workspaceRoot"] != self.workspace
            || self.session_id.is_some()
        {
            return Err(Error::Protocol);
        }
        let restored = if let Some(expected) = &self.resume {
            let model = session["modelId"]
                .as_str()
                .filter(|s| identifier(s))
                .ok_or(Error::Protocol)?;
            if expected != id || session["providerId"] != "meta" {
                return Err(Error::Protocol);
            }
            let history = RestoredSession::read(result, cursor)?;
            self.route = Some((
                model.into(),
                session["status"].as_str().ok_or(Error::Protocol)?.into(),
                history.active_turn.clone(),
            ));
            Some(history)
        } else {
            if session["status"] != "idle" {
                return Err(Error::Protocol);
            }
            None
        };
        self.session_id = Some(id.into());
        Ok(OpenedSession {
            session_id: id.into(),
            view_cursor: cursor.into(),
            restored,
        })
    }

    /// This turn came from the verified parent's actual resume reply and still
    /// requires an independent original task receipt before starting work.
    pub(crate) fn restored_active_turn(&self)->Option<&str>{
        let (_,status,turn)=self.route.as_ref()?;
        if self.resume.is_none() || status!="running" || !self.undisturbed(){return None;}
        turn.as_deref()
    }
    pub(crate) fn identity(&self) -> Result<(&str, &str), Error> {
        Ok((
            self.session_id.as_deref().ok_or(Error::State)?,
            &self.workspace,
        ))
    }

    pub(crate) fn verify(&self, value: &Value) -> Result<SessionAccess, Error> {
        let (id, workspace) = self.identity()?;
        let mut access = SessionAccess::read(value, id, workspace)?;
        let session = &value["session"];
        if let Some((model, status, active)) = &self.route {
            if session["providerId"] != "meta" || session["modelId"] != *model {
                return Err(Error::Protocol);
            }
            access.matches_restricted_policy &= session["status"] == *status
                && session
                    .get("activeTurnId")
                    .is_some_and(|actual| match active {
                        Some(id) => actual == id,
                        None => actual.is_null(),
                    });
        } else {
            access.matches_restricted_policy &= session["status"] == "idle";
        }
        Ok(access)
    }
    /// The owner calls this only after the verified session has consumed its
    /// complete bounded batch. A change to this parent is never discarded.
    pub(crate) fn finish_undisturbed_batch(&mut self) -> Result<(),Error> {
        if !self.undisturbed() {return Err(Error::State);}
        self.changed.clear();
        self.notices = 0;
        Ok(())
    }

    pub(crate) fn undisturbed(&self) -> bool {
        self.session_id.as_deref().is_some_and(|id| {
            !self
                .changed
                .iter()
                .any(|other| other.as_deref().is_none_or(|s| s == id))
        })
    }
}
