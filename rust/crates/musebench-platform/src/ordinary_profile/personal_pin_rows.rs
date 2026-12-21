use serde_bytes::ByteBuf;
use serde_json::value::{to_raw_value, RawValue};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
type Raw = Box<RawValue>;
type Fields = BTreeMap<String, Raw>;

// Unlike the interactive reader, migration must reject duplicate keys and
// data that the reader would silently discard or normalize.
struct UniqueFields(Fields);
impl<'de> serde::Deserialize<'de> for UniqueFields {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueFields;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("an object with unique keys") }
            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut fields = BTreeMap::new();
                while let Some((key, value)) = map.next_entry::<String, Raw>()? {
                    if fields.insert(key, value).is_some() {
                        return Err(serde::de::Error::custom("duplicate key"));
                    }
                }
                Ok(UniqueFields(fields))
            }
        }
        d.deserialize_map(Visitor)
    }
}

pub(crate) fn validate_portable_pins(bytes: &[u8]) -> Option<(usize, usize)> {
    if bytes.len() > MAX_BYTES { return None; }
    let UniqueFields(root) = serde_json::from_slice(bytes).ok()?;
    if root.len() != 2 || root.get("version")?.get() != "1" { return None; }
    let UniqueFields(accounts) = serde_json::from_str(root.get("accounts")?.get()).ok()?;
    if accounts.len() > 100 { return None; }
    let mut count = 0usize;
    for (owner, raw) in &accounts {
        if !account(owner) { return None; }
        let rows: Vec<Raw> = serde_json::from_str(raw.get()).ok()?;
        if rows.len() > 100 { return None; }
        let mut ids = std::collections::HashSet::new();
        for raw in &rows {
            let UniqueFields(fields) = serde_json::from_str(raw.get()).ok()?;
            if fields.len() != 3 || !fields.contains_key("title") || !fields.contains_key("label") || !fields.contains_key("path") { return None; }
            let row = Row::parse(owner, raw).ok()??;
            if js_units(fields.get("title")).ok()? != row.title || js_units(fields.get("label")).ok()? != row.label || !ids.insert(row.id) { return None; }
            count = count.checked_add(1)?;
        }
    }
    Some((accounts.len(), count))
}

#[cfg(test)]
mod portable_pin_tests {
    use super::validate_portable_pins;
    #[test]
    fn unpin_preserves_unavailable_and_unrecognized_records() {
        let owner = format!("meta:{}", "a".repeat(64));
        let input = format!(r#"{{"version":1,"accounts":{{"{owner}":[{{"title":"Remove","label":"Remove","path":"/c/remove"}},{{"title":"Offline","label":"Offline","path":"/c/offline","future":{{"value":1}}}},{{"futureOnly":true}}]}}}}"#);
        let data = super::PinFile::parse(input.as_bytes()).unwrap();
        let row = data.rows(&owner).unwrap().into_iter().find(|r| r.path.as_deref() == Some("/c/remove")).unwrap();
        let result = data.update(&owner, row, false).unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&result).unwrap();
        let rows = parsed["accounts"][&owner].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["path"], "/c/offline");
        assert_eq!(rows[0]["future"]["value"], 1);
        assert_eq!(rows[1]["futureOnly"], true);
    }
    #[test]
    fn validates_canonical_rows_and_preserves_surrogates() {
        let owner = format!("meta:{}", "a".repeat(64));
        let row = r#"{"title":"test\ud800","label":"label","path":"/c/abc"}"#;
        let data = format!(r#"{{"version":1,"accounts":{{"{owner}":[{row}]}}}}"#);
        assert_eq!(validate_portable_pins(data.as_bytes()), Some((1, 1)));
        let duplicate = format!(r#"{{"version":1,"accounts":{{"{owner}":[{row},{row}]}}}}"#);
        assert_eq!(validate_portable_pins(duplicate.as_bytes()), None);
        let unknown = data.replace("\"label\":", "\"secret\":1,\"label\":");
        assert_eq!(validate_portable_pins(unknown.as_bytes()), None);
        let repeated = data.replace("\"version\":1", "\"version\":1,\"version\":1");
        assert_eq!(validate_portable_pins(repeated.as_bytes()), None);
        let bad_path = data.replace("/c/abc", "/c/abc\\n");
        assert_eq!(validate_portable_pins(bad_path.as_bytes()), None);
        let scalar = data.replace("\"label\":\"label\"", "\"label\":42");
        assert_eq!(validate_portable_pins(scalar.as_bytes()), None);
        let duplicate_account = format!(r#"{{"version":1,"accounts":{{"{owner}":[],"{owner}":[]}}}}"#);
        assert_eq!(validate_portable_pins(duplicate_account.as_bytes()), None);
        let duplicate_field = data.replace("\"path\":", "\"path\":null,\"path\":");
        assert_eq!(validate_portable_pins(duplicate_field.as_bytes()), None);
        assert_eq!(validate_portable_pins(br#"{"version":1,"accounts":{}}"#), Some((0, 0)));
    }
}
fn invalid<T>(_: T) -> ProfileError {
    ProfileError::InvalidRequest
}

// The Electron store applies JS string operations to UTF-16. Node's UTF-8
// hashing and GPUI display replace an isolated surrogate; the stored JSON
// retains the original code unit. This can happen at a normal JS slice limit.
fn js_units(field: Option<&Raw>) -> Result<Vec<u16>, ProfileError> {
    let Some(raw) = field.filter(|r| r.get().starts_with('"')) else {
        return Ok(Vec::new());
    };
    let data: ByteBuf = serde_json::from_str(raw.get()).map_err(invalid)?;
    let mut bytes = data.as_slice();
    let mut units = Vec::new();
    while !bytes.is_empty() {
        match std::str::from_utf8(bytes) {
            Ok(good) => {
                units.extend(good.encode_utf16());
                break;
            }
            Err(e) => {
                let (prefix, tail) = bytes.split_at(e.valid_up_to());
                units.extend(std::str::from_utf8(prefix).map_err(invalid)?.encode_utf16());
                let [0xed, b @ 0xa0..=0xbf, c @ 0x80..=0xbf, rest @ ..] = tail else {
                    return Err(ProfileError::InvalidRequest);
                };
                units.push(0xd000 | ((u16::from(*b) & 63) << 6) | (u16::from(*c) & 63));
                bytes = rest;
            }
        }
    }
    Ok(units)
}
fn clean(units: Vec<u16>, max: usize) -> Vec<u16> {
    let mut output = Vec::new();
    let mut space = false;
    for u in units {
        if matches!(u,0..=0x20|0x7f|0xa0|0x1680|0x2000..=0x200a|0x2028|0x2029|0x202f|0x205f|0x3000|0xfeff)
        {
            space = !output.is_empty();
            continue;
        }
        if space {
            output.push(32);
            space = false;
        }
        output.push(u);
        if output.len() >= max {
            break;
        }
    }
    output.truncate(max);
    output
}
fn quoted(units: &[u16]) -> Result<Raw, ProfileError> {
    if let Ok(s) = String::from_utf16(units) {
        return to_raw_value(&s).map_err(invalid);
    }
    let mut json = String::from("\"");
    let mut text = String::new();
    fn flush(json: &mut String, text: &mut String) -> Result<(), ProfileError> {
        let encoded = serde_json::to_string(text).map_err(invalid)?;
        json.push_str(&encoded[1..encoded.len() - 1]);
        text.clear();
        Ok(())
    }
    for ch in char::decode_utf16(units.iter().copied()) {
        match ch {
            Ok(ch) => text.push(ch),
            Err(e) => {
                flush(&mut json, &mut text)?;
                write!(json, "\\u{:04x}", e.unpaired_surrogate()).map_err(invalid)?;
            }
        }
    }
    flush(&mut json, &mut text)?;
    json.push('"');
    RawValue::from_string(json).map_err(invalid)
}

struct Row {
    id: String,
    title: Vec<u16>,
    label: Vec<u16>,
    path: Option<String>,
    pinned: bool,
}
fn selected_row(value: &Value) -> Result<Raw, ProfileError> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Selected {
        title_utf16: Vec<u16>,
        label_utf16: Vec<u16>,
        path: Option<String>,
    }
    let raw: Selected = serde_json::from_value(value.clone()).map_err(invalid)?;
    if raw.title_utf16.len() > 240 || raw.label_utf16.len() > 600 {
        return Err(ProfileError::InvalidRequest);
    }
    to_raw_value(&BTreeMap::from([
        ("title", quoted(&raw.title_utf16)?),
        ("label", quoted(&raw.label_utf16)?),
        ("path", to_raw_value(&raw.path).map_err(invalid)?),
    ]))
    .map_err(invalid)
}
impl Row {
    fn parse(owner: &str, raw: &RawValue) -> Result<Option<Self>, ProfileError> {
        if !raw.get().starts_with('{') {
            return Ok(None);
        }
        let fields: BTreeMap<ByteBuf, Raw> = serde_json::from_str(raw.get()).map_err(invalid)?;
        let get = |name: &str| fields.get(&ByteBuf::from(name.as_bytes()));
        let title = clean(js_units(get("title"))?, 240);
        let label = clean(js_units(get("label"))?, 600);
        if title.is_empty() || label.is_empty() {
            return Ok(None);
        }
        let path = match get("path") {
            None => None,
            Some(v) if v.get() == "null" => None,
            Some(v) => {
                let Ok(p) = serde_json::from_str::<String>(v.get()) else {
                    return Ok(None);
                };
                let parts: Vec<_> = p.split('/').collect();
                if !matches!(parts.as_slice(),["","conversation"|"prompt"|"c",id] if !id.is_empty() && id.len()<=200 && id.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-'))
                {
                    return Ok(None);
                }
                Some(p)
            }
        };
        let mut h = Sha256::new();
        h.update(owner);
        h.update([0]);
        h.update(
            path.clone()
                .unwrap_or_else(|| String::from_utf16_lossy(&title)),
        );
        Ok(Some(Self {
            id: hex(&h.finalize()[..12]),
            title,
            label,
            path,
            pinned: get("pinned").is_some_and(|v| v.get() == "true"),
        }))
    }
    fn view(&self) -> Value {
        json!({"id":self.id,"title":String::from_utf16_lossy(&self.title),"label":String::from_utf16_lossy(&self.label),"path":self.path,"pinned":self.pinned})
    }
    fn disk(&self) -> Result<Raw, ProfileError> {
        let fields = BTreeMap::from([
            ("title", quoted(&self.title)?),
            ("label", quoted(&self.label)?),
            ("path", to_raw_value(&self.path).map_err(invalid)?),
        ]);
        to_raw_value(&fields).map_err(invalid)
    }
}

struct PinFile {
    fields: Fields,
    accounts: BTreeMap<String, Vec<Raw>>,
}
impl PinFile {
    fn parse(bytes: &[u8]) -> Result<Self, ProfileError> {
        let mut fields: Fields = serde_json::from_slice(bytes).map_err(invalid)?;
        let version = fields
            .get("version")
            .and_then(|v| serde_json::from_str::<f64>(v.get()).ok());
        let raw = fields
            .remove("accounts")
            .ok_or(ProfileError::InvalidRequest)?;
        let accounts: BTreeMap<String, Vec<Raw>> =
            serde_json::from_str(raw.get()).map_err(invalid)?;
        if version != Some(1.0)
            || accounts.len() > 100
            || accounts.iter().any(|(o, r)| !account(o) || r.len() > 100)
        {
            return Err(ProfileError::InvalidRequest);
        }
        Ok(Self { fields, accounts })
    }
    fn rows(&self, owner: &str) -> Result<Vec<Row>, ProfileError> {
        let mut groups = Vec::<Vec<Row>>::new();
        let mut indexes = HashMap::new();
        for raw in self.accounts.get(owner).into_iter().flatten() {
            if let Some(row) = Row::parse(owner, raw)? {
                let i = *indexes.entry(row.id.clone()).or_insert_with(|| {
                    groups.push(Vec::new());
                    groups.len() - 1
                });
                groups[i].push(row);
            }
        }
        Ok(groups
            .into_iter()
            .filter_map(|mut g| {
                let last = g.pop()?;
                if g.is_empty() {
                    return Some(last);
                }
                if last.path.is_none() || g.iter().any(|r| r.path != last.path) {
                    return None;
                }
                Some(Row {
                    pinned: last.pinned || g.iter().any(|r| r.pinned),
                    ..last
                })
            })
            .collect())
    }
    fn update(mut self, owner: &str, row: Row, pinned: bool) -> Result<Vec<u8>, ProfileError> {
        // Preserve unrelated records verbatim, including entries the current
        // reader cannot display. A local unpin must not erase other saved pins.
        let mut retained = Vec::new();
        for raw in self.accounts.remove(owner).unwrap_or_default() {
            if Row::parse(owner, &raw)?.is_some_and(|existing| existing.id == row.id) {
                continue;
            }
            retained.push(raw);
        }
        if pinned {
            retained.push(row.disk()?);
        }
        if retained.len() > 100 {
            return Err(ProfileError::InvalidRequest);
        }
        self.accounts.insert(owner.into(), retained);
        if self.accounts.len() > 100 {
            return Err(ProfileError::InvalidRequest);
        }
        self.fields.insert(
            "accounts".into(),
            to_raw_value(&self.accounts).map_err(invalid)?,
        );
        serde_json::to_vec(&self.fields).map_err(invalid)
    }
}
