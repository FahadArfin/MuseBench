//! Closed contract2 data parser. This module grants no execution or source authority.
use serde::{
    de::{MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt;
const CONTRACT: &str = "continuation-measurement-v3-contract-2";
const DEFINITION_SHA: &str = "8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e";
const POLICY_SHA: &str = "f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3";
const RECIPE_SHA: &str = "59bf35ab0974e1fdeba37670c11813a95b918eac303c303dcf736509f0d57abc";
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeasurementError(pub &'static str);
impl fmt::Display for MeasurementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for MeasurementError {}
type Result<T> = std::result::Result<T, MeasurementError>;
fn need(ok: bool, why: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(MeasurementError(why))
    }
}
pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(crate) fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(crate) fn valid_text(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}
fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}
/// Constructed by the root-owned caller, never deserialized as wire authority.
/// plan_sha256 binds the exact canonical UTF8 plan bytes retained by that caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedMeasurementBinding {
    pub session_id: String,
    pub target: String,
    pub source_sha256: String,
    pub artifact_sha256: String,
    pub corpus_sha256: String,
    pub preparation_sha256: String,
    pub plan_sha256: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MeasurementOwner {
    Code,
    WorkLibrary,
    Finance,
    Editor,
    Personal,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeasurementOperation {
    CodeSelect(u8),
    CodeHistoryPrepend(u8),
    CodeDraft(String),
    CodeSave,
    LibraryQuery(String),
    LibraryScroll(u16),
    LibrarySelectOnly(u16),
    FinanceQuery(String),
    FinanceScroll(u16),
    FinanceBudget(i64),
    FinanceSummary,
    EditorOpen,
    EditorTitle(String),
    EditorUndo,
    EditorRedo,
    EditorSave,
    PersonalChat,
    PersonalType(String),
    PersonalCollections,
    PersonalMeta,
    PersonalChatReturn,
}
impl MeasurementOperation {
    pub fn owner(&self) -> MeasurementOwner {
        use MeasurementOperation::*;
        match self {
            CodeSelect(_) | CodeHistoryPrepend(_) | CodeDraft(_) | CodeSave => {
                MeasurementOwner::Code
            }
            LibraryQuery(_) | LibraryScroll(_) | LibrarySelectOnly(_) => {
                MeasurementOwner::WorkLibrary
            }
            FinanceQuery(_) | FinanceScroll(_) | FinanceBudget(_) | FinanceSummary => {
                MeasurementOwner::Finance
            }
            EditorOpen | EditorTitle(_) | EditorUndo | EditorRedo | EditorSave => {
                MeasurementOwner::Editor
            }
            _ => MeasurementOwner::Personal,
        }
    }
    pub fn input_text(&self) -> Option<&str> {
        use MeasurementOperation::*;
        match self {
            CodeDraft(s) | LibraryQuery(s) | FinanceQuery(s) | EditorTitle(s) | PersonalType(s) => {
                Some(s)
            }
            _ => None,
        }
    }
    pub(crate) fn source_mutation(&self) -> bool {
        matches!(
            self,
            Self::CodeDraft(_)
                | Self::CodeSave
                | Self::FinanceBudget(_)
                | Self::EditorTitle(_)
                | Self::EditorUndo
                | Self::EditorRedo
                | Self::EditorSave
        )
    }
    fn wire(&self) -> (&'static str, Option<Value>) {
        use MeasurementOperation::*;
        match self {
            CodeSelect(n) => ("code-select", Some(json!(n))),
            CodeHistoryPrepend(n) => ("code-history-prepend", Some(json!(n))),
            CodeDraft(s) => ("code-draft", Some(json!(s))),
            CodeSave => ("code-save", None),
            LibraryQuery(s) => ("library-query", Some(json!(s))),
            LibraryScroll(n) => ("library-scroll", Some(json!(n))),
            LibrarySelectOnly(n) => ("library-select-only", Some(json!(n))),
            FinanceQuery(s) => ("finance-query", Some(json!(s))),
            FinanceScroll(n) => ("finance-scroll", Some(json!(n))),
            FinanceBudget(n) => ("finance-budget", Some(json!(n))),
            FinanceSummary => ("finance-summary", None),
            EditorOpen => ("editor-open", None),
            EditorTitle(s) => ("editor-title", Some(json!(s))),
            EditorUndo => ("editor-undo", None),
            EditorRedo => ("editor-redo", None),
            EditorSave => ("editor-save", None),
            PersonalChat => ("personal-chat", None),
            PersonalType(s) => ("personal-type", Some(json!(s))),
            PersonalCollections => ("personal-collections", None),
            PersonalMeta => ("personal-meta", None),
            PersonalChatReturn => ("personal-chat-return", None),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeasurementAction {
    pub index: u16,
    pub id: String,
    pub cycle: u8,
    pub at_ms: u64,
    pub deadline_ms: u64,
    pub operation: MeasurementOperation,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhaseSource {
    GuardedCode { source_duration_ms: u64 },
    PreparedLocal,
}
#[derive(Clone, Debug)]
pub struct ValidatedMeasurementPlan {
    actions: Vec<MeasurementAction>,
    duration_ms: u64,
    event_budget: usize,
    bucket_count: usize,
    phase_source: PhaseSource,
    profile_id: String,
    pub(crate) binding: TrustedMeasurementBinding,
}
impl ValidatedMeasurementPlan {
    pub fn actions(&self) -> &[MeasurementAction] {
        &self.actions
    }
    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }
    pub fn event_budget(&self) -> usize {
        self.event_budget
    }
    pub fn bucket_count(&self) -> usize {
        self.bucket_count
    }
    pub fn phase_source(&self) -> PhaseSource {
        self.phase_source.clone()
    }
    pub fn profile_id(&self) -> &str {
        &self.profile_id
    }
    pub(crate) fn preparation_sha256(&self) -> &str { &self.binding.preparation_sha256 }
    pub fn plan_sha256(&self) -> &str {
        &self.binding.plan_sha256
    }
    pub(crate) fn activity_owner(&self, bucket: usize) -> MeasurementOwner {
        match self.profile_id.as_str() {
            "work-finance-active120" => {
                if bucket.is_multiple_of(2) {
                    MeasurementOwner::WorkLibrary
                } else {
                    MeasurementOwner::Finance
                }
            }
            "mixed-edit-personal120" => {
                if bucket.is_multiple_of(2) {
                    MeasurementOwner::Editor
                } else {
                    MeasurementOwner::Personal
                }
            }
            _ => MeasurementOwner::Code,
        }
    }
    pub fn parse(bytes: &[u8], binding: &TrustedMeasurementBinding) -> Result<Self> {
        need(bytes.len() <= 16384, "measurement plan byte bound")?;
        need(
            uuid(&binding.session_id)
                && binding.target == "native"
                && [
                    &binding.source_sha256,
                    &binding.artifact_sha256,
                    &binding.corpus_sha256,
                    &binding.preparation_sha256,
                    &binding.plan_sha256,
                ]
                .iter()
                .all(|s| valid_hash(s)),
            "trusted native measurement binding",
        )?;
        need(
            digest(bytes) == binding.plan_sha256,
            "trusted exact plan digest",
        )?;
        let Unique(v) = serde_json::from_slice::<Unique>(bytes)
            .map_err(|_| MeasurementError("measurement plan JSON/duplicate/integer grammar"))?;
        need(depth(&v, 0) <= 24, "measurement plan nesting bound")?;
        let selection = &v["selection"];
        let seed = selection["seed"]
            .as_i64()
            .ok_or(MeasurementError("fixed selection seed"))?;
        need(
            (-9007199254740991..=9007199254740991).contains(&seed),
            "safe selection seed",
        )?;
        let measurement = selection["measurementProfile"]
            .as_str()
            .ok_or(MeasurementError("measurement profile"))?;
        need(
            matches!(measurement, "full120s" | "diagnostic30s"),
            "measurement duration selection",
        )?;
        let scope = selection["scope"]
            .as_str()
            .ok_or(MeasurementError("selection scope"))?;
        need(
            matches!(scope, "profile" | "matrix")
                && (scope != "matrix" || measurement == "full120s"),
            "closed selection scope",
        )?;
        let selected = if scope == "profile" {
            let p = selection["profileId"]
                .as_str()
                .ok_or(MeasurementError("selected profile"))?;
            profile(p)?;
            Some(p)
        } else {
            None
        };
        let kind = v["kind"].as_str().ok_or(MeasurementError("phase kind"))?;
        let profile_id = v["profileId"]
            .as_str()
            .ok_or(MeasurementError("phase profile"))?;
        let (condition, mode, counts, activity, duration) = if kind == "startup" {
            need(profile_id == "startup", "startup profile")?;
            let condition = v["conditionId"]
                .as_str()
                .ok_or(MeasurementError("startup condition"))?;
            need(
                matches!(condition, "prepared-native-code" | "prepared-mixed-code"),
                "startup condition",
            )?;
            if let Some(p) = selected {
                need(profile(p)?.0 == condition, "selected startup condition")?;
            }
            let mixed = condition == "prepared-mixed-code";
            (
                condition,
                if mixed {
                    "mixed-webview"
                } else {
                    "native-only"
                },
                if mixed {
                    json!({"history":10000,"historyWindow":600,"streams":0,"work":1,"personalViews":3})
                } else {
                    json!({"history":10000,"historyWindow":600,"streams":0})
                },
                "startup",
                0,
            )
        } else {
            need(
                kind == "interactive" && selected.is_none_or(|p| p == profile_id),
                "interactive profile selection",
            )?;
            let (condition, mode, counts, activity) = profile(profile_id)?;
            (
                condition,
                mode,
                counts,
                activity,
                if measurement == "full120s" {
                    120000
                } else {
                    30000
                },
            )
        };
        let pair = v["pairId"]
            .as_str()
            .ok_or(MeasurementError("pair identity"))?;
        let prefix = if kind == "startup" {
            format!("{condition}-startup-")
        } else {
            format!("{profile_id}-")
        };
        let ordinal = pair
            .strip_prefix(&prefix)
            .and_then(|s| s.parse::<u8>().ok())
            .ok_or(MeasurementError("fixed pair identity"))?;
        let repetitions = if kind == "startup" {
            if scope == "matrix" {
                20
            } else {
                1
            }
        } else if measurement == "full120s" {
            5
        } else {
            1
        };
        need(
            ordinal < repetitions && pair == format!("{prefix}{ordinal}"),
            "fixed pair repetition",
        )?;
        let (actions, wire_actions) = if kind == "startup" {
            (Vec::new(), Vec::new())
        } else {
            actions(profile_id, duration)
        };
        let bucket_count = if activity == "idle" || kind == "startup" {
            0
        } else {
            duration as usize / 10000
        };
        let buckets: Vec<Value> = (0..bucket_count)
            .map(|i| json!({"startMs":i*10000,"endMs":(i+1)*10000}))
            .collect();
        let event_budget = 32 + actions.len() * 5 + bucket_count * 2 + 40;
        need(event_budget <= 512, "fixed event ceiling")?;
        let mut expected_selection =
            json!({"seed":seed,"measurementProfile":measurement,"scope":scope});
        if let Some(p) = selected {
            expected_selection["profileId"] = json!(p);
        }
        let guarded = kind == "interactive" && profile_id == "code-active120";
        let readiness = match profile_id {
            "code-active120" => "prepared-code-and-four-active-source-bodies",
            "code-idle120" => "prepared-idle-code",
            "work-finance-active120" => "prepared-work-finance-views",
            "mixed-edit-personal120" => "prepared-editor-and-three-personal-views",
            _ => "prepared-composer-condition",
        };
        let phase_source = if guarded {
            json!({"owner":"guarded-code-source","coordinator":"code-source-3c2","requiredSourceSlots":["ACTIVE","START","END","terminal"],"readiness":readiness,"sourceDurationMs":duration+4000})
        } else {
            json!({"owner":"prepared-ui-local","coordinator":"none","requiredSourceSlots":[],"readiness":readiness,"sourceDurationMs":0})
        };
        let mut expected = json!({"schemaVersion":3,"scope":"current-continuation","contractId":CONTRACT,"contractSha256":DEFINITION_SHA,"selection":expected_selection,"pairId":pair,"sessionId":binding.session_id,"target":"native","sourceSha256":binding.source_sha256,"artifactSha256":binding.artifact_sha256,"corpusSha256":binding.corpus_sha256,"preparationSha256":binding.preparation_sha256});
        let extra = json!({"kind":kind,"profileId":profile_id,"conditionId":condition,"mode":mode,"counts":counts,"durationMs":duration,"providers":false,"viewport":{"width":1200,"height":850},"actions":wire_actions,"activity":{"kind":activity,"buckets":buckets},"eventBudget":event_budget,"deadlines":{"readinessMs":60000,"phaseObservationAllowanceMs":5000,"normalCloseByMs":195000,"supervisorByMs":210000},"execution":{"enabled":false,"missingCapabilities":["actual registered runtime consumers and source-owned collector admission unavailable"]},"phaseSource":phase_source,"sourcePolicy":{"id":"code-source-v3-guard4-cadence250-policy-1","sha256":POLICY_SHA},"preparationRecipeSha256":RECIPE_SHA});
        expected
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        need(
            v == expected,
            "plan differs from complete frozen contract2 template",
        )?;
        Ok(Self {
            actions,
            duration_ms: duration,
            event_budget,
            bucket_count,
            phase_source: if guarded {
                PhaseSource::GuardedCode {
                    source_duration_ms: duration + 4000,
                }
            } else {
                PhaseSource::PreparedLocal
            },
            profile_id: profile_id.into(),
            binding: binding.clone(),
        })
    }
}
fn profile(id: &str) -> Result<(&'static str, &'static str, Value, &'static str)> {
    Ok(match id {
        "code-active120" => (
            "prepared-native-code",
            "native-only",
            json!({"history":10000,"historyWindow":600,"streams":4}),
            "continuous-four-streams-and-actions",
        ),
        "code-idle120" => (
            "prepared-native-code",
            "native-only",
            json!({"history":10000,"historyWindow":600,"streams":0}),
            "idle",
        ),
        "work-finance-active120" => (
            "prepared-native-code",
            "native-only",
            json!({"work":1000,"finance":25000}),
            "alternating-library-and-finance",
        ),
        "mixed-edit-personal120" => (
            "prepared-mixed-code",
            "mixed-webview",
            json!({"work":1,"personalViews":3}),
            "editor-and-local-personal",
        ),
        _ => return Err(MeasurementError("unknown fixed profile")),
    })
}
fn actions(id: &str, duration: u64) -> (Vec<MeasurementAction>, Vec<Value>) {
    use MeasurementOperation::*;
    let mut typed = Vec::new();
    let mut wire = Vec::new();
    let mut add = |cycle: u8, at: u64, end: u64, operation: MeasurementOperation| {
        if at >= duration {
            return;
        }
        let index = typed.len() as u16;
        let action_id = format!("{id}-{}", index + 1);
        let (name, value) = operation.wire();
        let mut row = json!({"id":action_id,"operation":name,"atMs":at,"deadlineMs":end.min(duration),"cycle":cycle});
        if let Some(v) = value {
            row["value"] = v;
        }
        wire.push(row);
        typed.push(MeasurementAction {
            index,
            id: action_id,
            cycle,
            at_ms: at,
            deadline_ms: end.min(duration),
            operation,
        });
    };
    match id {
        "code-active120" => {
            for c in 0u8..6 {
                let b = c as u64 * 20000;
                for (offset, op) in [
                    (0, CodeSelect(c % 5)),
                    (4000, CodeHistoryPrepend(c)),
                    (8000, CodeDraft(format!("Measurement Code {c} café 漢字"))),
                    (12000, CodeSave),
                ] {
                    add(c, b + offset, b + 18000, op);
                }
            }
        }
        "work-finance-active120" => {
            for c in 0u8..12 {
                let b = c as u64 * 10000;
                if c % 2 == 0 {
                    let n = if c == 10 { 999 } else { c as u16 * 80 };
                    for (offset, op) in [
                        (0, LibraryQuery(format!("Synthetic library {:02}", n / 100))),
                        (3000, LibraryScroll(n)),
                        (6000, LibrarySelectOnly(n)),
                    ] {
                        add(c, b + offset, b + 10000, op);
                    }
                } else {
                    for (offset, op) in [
                        (0, FinanceQuery(format!("Synthetic transaction {c}"))),
                        (3000, FinanceScroll(c as u16 * 1000)),
                        (
                            6000,
                            FinanceBudget(if c % 4 == 1 { 250000 } else { 260000 }),
                        ),
                        (8000, FinanceSummary),
                    ] {
                        add(c, b + offset, b + 10000, op);
                    }
                }
            }
        }
        "mixed-edit-personal120" => {
            for c in 0u8..6 {
                let b = c as u64 * 20000;
                for (offset, op) in [
                    (0, EditorOpen),
                    (2000, EditorTitle(format!("Measurement design {c}"))),
                    (4000, EditorUndo),
                    (6000, EditorRedo),
                    (8000, EditorSave),
                    (10000, PersonalChat),
                    (12000, PersonalType(format!("Measurement local {c} 🌐"))),
                    (14000, PersonalCollections),
                    (16000, PersonalMeta),
                    (17000, PersonalChatReturn),
                ] {
                    add(c, b + offset, b + 20000, op);
                }
            }
        }
        _ => {}
    }
    (typed, wire)
}
// serde_json::Value alone overwrites duplicate keys. Reject them at every level.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("bounded duplicate-free integer JSON")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> std::result::Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> std::result::Result<Unique, E> {
                if !(-9007199254740991..=9007199254740991).contains(&v) {
                    return Err(E::custom("unsafe integer"));
                }
                Ok(Unique(json!(v)))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> std::result::Result<Unique, E> {
                if v > 9007199254740991 {
                    return Err(E::custom("unsafe integer"));
                }
                Ok(Unique(json!(v)))
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> std::result::Result<Unique, E> {
                Err(E::custom("integer required"))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> std::result::Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_string<E: serde::de::Error>(
                self,
                v: String,
            ) -> std::result::Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut a: A,
            ) -> std::result::Result<Unique, A::Error> {
                let mut out = Vec::new();
                while let Some(Unique(v)) = a.next_element::<Unique>()? {
                    out.push(v);
                }
                Ok(Unique(Value::Array(out)))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut a: A,
            ) -> std::result::Result<Unique, A::Error> {
                let mut out = serde_json::Map::new();
                while let Some((k, Unique(v))) = a.next_entry::<String, Unique>()? {
                    if out.insert(k, v).is_some() {
                        return Err(serde::de::Error::custom("duplicate key"));
                    }
                }
                Ok(Unique(Value::Object(out)))
            }
        }
        d.deserialize_any(V)
    }
}
fn depth(v: &Value, n: usize) -> usize {
    match v {
        Value::Array(a) => a.iter().map(|v| depth(v, n + 1)).max().unwrap_or(n),
        Value::Object(m) => m.values().map(|v| depth(v, n + 1)).max().unwrap_or(n),
        _ => n,
    }
}
