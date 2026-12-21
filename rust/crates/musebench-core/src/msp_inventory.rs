use crate::msp_handshake::Error;
use serde::Serialize;
use serde_json::Value;

/// The original session inventory displays a maximum of 200 redacted rows.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Inventory {
    pub servers: Vec<Server>,
    pub omitted: usize,
}
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Server {
    pub name: String,
    pub source: &'static str,
    pub transport: &'static str,
    pub oauth: &'static str,
}
impl Inventory {
    pub(crate) fn read(result: &Value) -> Result<Self, Error> {
        let entries = result["servers"].as_array().ok_or(Error::Protocol)?;
        fn label(value: &Value, allowed: &[&'static str]) -> Result<&'static str, Error> {
            let s = value.as_str().ok_or(Error::Protocol)?;
            Ok(allowed
                .iter()
                .copied()
                .find(|v| *v == s)
                .unwrap_or("unknown"))
        }
        let mut servers = Vec::with_capacity(entries.len().min(200));
        for item in entries.iter().take(200) {
            let name = item["name"].as_str().ok_or(Error::Protocol)?;
            let white = |c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}';
            if name.trim_matches(white).is_empty() || name.encode_utf16().count() > 200 {
                return Err(Error::Protocol);
            }
            servers.push(Server {
                name: name
                    .chars()
                    .map(|c| {
                        if c <= '\u{1f}' || c == '\u{7f}' {
                            ' '
                        } else {
                            c
                        }
                    })
                    .collect(),
                source: label(&item["source"], &["settings", "plugin", "session"])?,
                transport: label(&item["transport"], &["stdio", "streamableHttp"])?,
                oauth: label(&item["oauth"], &["loggedIn", "loggedOut", "notSupported"])?,
            });
        }
        Ok(Self {
            omitted: entries.len() - servers.len(),
            servers,
        })
    }
}
