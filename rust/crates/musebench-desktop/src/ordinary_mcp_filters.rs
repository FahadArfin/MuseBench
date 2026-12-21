// Only the two validated name lists from a displayable server definition.
// No transport, raw arguments, environment or other option is a tool name.
#[derive(serde::Deserialize, Default)]
#[serde(default)]
pub(super) struct Lists {
    enabled_tools: Vec<String>,
    disabled_tools: Vec<String>,
}

impl Lists {
    pub(super) fn read(public_options: Option<&str>) -> Option<Self> {
        serde_json::from_str(public_options?).ok()
    }

    pub(super) fn description(&self) -> String {
        if self.enabled_tools.is_empty() && self.disabled_tools.is_empty() {
            return "No tool names listed in this configuration. The server may still offer tools."
                .into();
        }
        format!(
            "Tool filters in settings: {} names on enabled_tools and {} on disabled_tools. These lists do not confirm what is available to a chat.",
            self.enabled_tools.len(),
            self.disabled_tools.len()
        )
    }
}

#[derive(Clone, Copy)]
pub(super) enum Query<'a> {
    General,
    State(&'a str),
    Tools(&'a str, &'a str),
}

impl<'a> Query<'a> {
    pub(super) fn parse(input: &'a str) -> Self {
        match input.split_once(':') {
            Some(("state", value)) => Self::State(value.trim()),
            Some((kind @ ("tool" | "enabled-tool" | "disabled-tool"), value)) => {
                Self::Tools(kind, value.trim())
            }
            _ => Self::General,
        }
    }

    pub(super) fn tools(self, lists: Option<Lists>) -> Option<String> {
        let Self::Tools(kind, term) = self else {
            return None;
        };
        let term = term.to_lowercase();
        let lists = lists?;
        let mut hits = Vec::new();
        let mut count = 0;
        for (source, names) in [
            ("enabled-tool", lists.enabled_tools),
            ("disabled-tool", lists.disabled_tools),
        ] {
            if kind != "tool" && kind != source {
                continue;
            }
            for name in names {
                if name.to_lowercase().contains(term.as_str()) {
                    count += 1;
                    if hits.len() < 2 {
                        hits.push(format!("{source}: {name}"));
                    }
                }
            }
        }
        if count == 0 {
            return None;
        }
        if count > 2 {
            hits.push(format!("{} more", count - 2));
        }
        Some(hits.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn scopes_names_and_ignores_unrelated_options() {
        let options = r#"{"enabled_tools":["Read_File","read_next","read_all"],"disabled_tools":["read_private"],"cwd":"not_a_tool","headers":{"header":"value"}}"#;
        let find = |q: &str| Query::parse(q).tools(Lists::read(Some(options)));
        let all = find("tool:read").unwrap();
        assert!(all.contains("Read_File") && all.contains("2 more") && !all.contains("read_all"));
        assert_eq!(find("enabled-tool:private"), None);
        assert_eq!(
            find("disabled-tool: read").as_deref(),
            Some("disabled-tool: read_private")
        );
        assert_eq!(find("tool:not_a_tool"), None);
        assert_eq!(find("tool:header"), None);
        assert_eq!(find("tool:value"), None);
        assert!(matches!(
            Query::parse("https://example.com"),
            Query::General
        ));
        assert!(matches!(
            Query::parse("state: disabled"),
            Query::State("disabled")
        ));
    }
    #[::core::prelude::v1::test]
    fn absent_withheld_and_invalid_options_produce_no_tool_matches() {
        for options in [
            None,
            Some("{}"),
            Some("not json"),
            Some(r#"{"enabled_tools":"hidden"}"#),
        ] {
            assert_eq!(Query::parse("tool:").tools(Lists::read(options)), None);
        }
    }
    #[::core::prelude::v1::test]
    fn tool_search_matches_unicode_case_without_changing_display_name() {
        let options = r#"{"enabled_tools":["Écrire_Fichier"],"disabled_tools":[]}"#;
        assert_eq!(Query::parse("tool:écrire").tools(Lists::read(Some(options))).as_deref(),
            Some("enabled-tool: Écrire_Fichier"));
        assert_eq!(Query::parse("tool:ÉCRIRE").tools(Lists::read(Some(options))).as_deref(),
            Some("enabled-tool: Écrire_Fichier"));
    }
}
