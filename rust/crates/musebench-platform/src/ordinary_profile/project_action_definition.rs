use super::{Result, Unsupported};
use serde::{
    de::{self, MapAccess, Visitor},
    ser::SerializeMap,
    Deserialize, Deserializer, Serialize, Serializer,
};
use std::fmt;

#[derive(Debug, Clone, Default)]
pub struct ProjectActionCommands(Vec<(String, String)>);
impl ProjectActionCommands {
    pub fn get(&self, platform: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == platform)
            .map(|(_, v)| v.as_str())
    }
    pub fn set(&mut self, platform: &str, command: String) -> Result<()> {
        if !matches!(platform, "win32" | "darwin" | "linux") {
            return Err(Unsupported);
        }
        if trim_js(&command).is_empty() {
            self.0.retain(|(k, _)| k != platform);
        } else if let Some((_, v)) = self.0.iter_mut().find(|(k, _)| k == platform) {
            *v = command;
        } else {
            self.0.push((platform.into(), command));
        }
        Ok(())
    }
}
impl Serialize for ProjectActionCommands {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (name, command) in &self.0 {
            map.serialize_entry(name, command)?;
        }
        map.end()
    }
}
impl<'de> Deserialize<'de> for ProjectActionCommands {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Commands;
        impl<'de> Visitor<'de> for Commands {
            type Value = ProjectActionCommands;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("commands for Windows, macOS or Linux")
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut out = ProjectActionCommands::default();
                while let Some((name, command)) = map.next_entry::<String, String>()? {
                    if !matches!(name.as_str(), "win32" | "darwin" | "linux") {
                        return Err(de::Error::custom("unknown platform"));
                    }
                    if let Some((_, current)) = out.0.iter_mut().find(|(k, _)| *k == name) {
                        *current = command;
                    } else {
                        out.0.push((name, command));
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_map(Commands)
    }
}
fn trim_js(value: &str) -> &str {
    value.trim_matches(|c: char| {
        matches!(
            c,
            '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
                ..='\u{200a}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202f}'
                    | '\u{205f}'
                    | '\u{3000}'
                    | '\u{feff}'
        )
    })
}
fn default_timeout() -> u32 {
    120
}
fn timeout<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<u32, D::Error> {
    let v = Option::<f64>::deserialize(d)?.unwrap_or(120.);
    if v.fract() != 0. || !(1.0..=600.0).contains(&v) {
        return Err(de::Error::custom("invalid time limit"));
    }
    Ok(v as u32)
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectActionInput {
    pub id: String,
    pub name: String,
    pub cwd: String,
    pub commands: ProjectActionCommands,
    #[serde(default = "default_timeout", deserialize_with = "timeout")]
    pub timeout_seconds: u32,
}
impl ProjectActionInput {
    pub(super) fn normalize(&mut self) -> Result<()> {
        let id = self.id.as_bytes();
        if id.is_empty()
            || id.len() > 80
            || !id[0].is_ascii_alphanumeric()
            || !id
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Unsupported);
        }
        let ctl = |c: char| c.is_ascii_control();
        if self.name.encode_utf16().count() > 80
            || self.name.chars().any(ctl)
            || trim_js(&self.name).is_empty()
        {
            return Err(Unsupported);
        }
        self.name = trim_js(&self.name).to_owned();
        self.cwd = self.cwd.replace('\\', "/");
        if self.cwd.is_empty()
            || self.cwd.encode_utf16().count() > 1000
            || self.cwd != "."
                && (self
                    .cwd
                    .split('/')
                    .any(|p| p.is_empty() || p == "." || p == "..")
                    || self.cwd.chars().any(|c| ctl(c) || c == ':'))
        {
            return Err(Unsupported);
        }
        if self.commands.0.is_empty()
            || self.commands.0.iter().any(|(_, cmd)| {
                cmd.encode_utf16().count() > 4000 || cmd.contains('\0') || trim_js(cmd).is_empty()
            })
            || !(1..=600).contains(&self.timeout_seconds)
        {
            return Err(Unsupported);
        }
        Ok(())
    }
}
