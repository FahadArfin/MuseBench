use musebench_platform::ordinary_profile::OrdinaryAppearance;
type Choice = (&'static str, &'static str, &'static str, &'static str, bool);
type Group = (&'static str, &'static str, Vec<Choice>);
pub(crate) fn groups(current: &OrdinaryAppearance) -> [Group; 6] {
    [
        (
            "ordinary.appearance.theme.group",
            "Theme",
            vec![
                (
                    "ordinary.appearance.dark",
                    "Dark theme",
                    "theme",
                    "dark",
                    current.theme == "dark",
                ),
                (
                    "ordinary.appearance.light",
                    "Light theme",
                    "theme",
                    "light",
                    current.theme == "light",
                ),
                (
                    "ordinary.appearance.system",
                    "System theme",
                    "theme",
                    "system",
                    current.theme == "system",
                ),
            ],
        ),
        (
            "ordinary.appearance.size.group",
            "Text size",
            vec![
                (
                    "ordinary.appearance.small",
                    "Small text",
                    "size",
                    "small",
                    current.text_size == "small",
                ),
                (
                    "ordinary.appearance.medium",
                    "Medium text",
                    "size",
                    "medium",
                    current.text_size == "medium",
                ),
                (
                    "ordinary.appearance.large",
                    "Large text",
                    "size",
                    "large",
                    current.text_size == "large",
                ),
            ],
        ),
        (
            "ordinary.appearance.font.group",
            "Font",
            vec![
                (
                    "ordinary.appearance.font.system",
                    "System font",
                    "font",
                    "system",
                    current.font == "system",
                ),
                (
                    "ordinary.appearance.font.mono",
                    "Monospace font",
                    "font",
                    "mono",
                    current.font == "mono",
                ),
            ],
        ),
        (
            "ordinary.appearance.motion.group",
            "Motion",
            vec![
                (
                    "ordinary.appearance.motion.on",
                    "Reduced motion on",
                    "motion",
                    "on",
                    current.reduced_motion,
                ),
                (
                    "ordinary.appearance.motion.off",
                    "Reduced motion off",
                    "motion",
                    "off",
                    !current.reduced_motion,
                ),
            ],
        ),
        (
            "ordinary.appearance.transcript.group",
            "Transcript and composer width",
            vec![
                (
                    "ordinary.appearance.transcript.narrow",
                    "Narrow transcript",
                    "transcript",
                    "narrow",
                    !current.wide_transcript,
                ),
                (
                    "ordinary.appearance.transcript.wide",
                    "Wide transcript",
                    "transcript",
                    "wide",
                    current.wide_transcript,
                ),
            ],
        ),
        (
            "ordinary.appearance.sidebar.group",
            "Default sidebar",
            vec![
                (
                    "ordinary.appearance.sidebar.show",
                    "Show sidebar",
                    "sidebar",
                    "show",
                    !current.sidebar_collapsed,
                ),
                (
                    "ordinary.appearance.sidebar.hide",
                    "Hide sidebar",
                    "sidebar",
                    "hide",
                    current.sidebar_collapsed,
                ),
            ],
        ),
    ]
}
pub(crate) fn composer_groups(current: &OrdinaryAppearance) -> [Group; 4] {
    [
        (
            "ordinary.settings.compose.generated", "Preview generated files",
            vec![
                ("ordinary.settings.generated.on", "Open the first linked file after a reply", "autoPreviewFiles", "on", current.auto_preview_files),
                ("ordinary.settings.generated.off", "Open linked files manually", "autoPreviewFiles", "off", !current.auto_preview_files),
            ],
        ),
        (
            "ordinary.settings.compose.submit", "Send shortcut",
            vec![
                ("ordinary.settings.submit.enter", "Enter to send", "enterToSend", "on", current.enter_to_send),
                ("ordinary.settings.submit.ctrl", "Ctrl+Enter to send", "enterToSend", "off", !current.enter_to_send),
            ],
        ),
        (
            "ordinary.settings.compose.suggestions", "Local follow-up suggestions",
            vec![
                ("ordinary.settings.suggestions.on", "Show suggestions", "showPredictions", "on", current.show_predictions),
                ("ordinary.settings.suggestions.off", "Hide suggestions", "showPredictions", "off", !current.show_predictions),
            ],
        ),
        (
            "ordinary.settings.compose.muse-predictions", "Muse-assisted follow-up suggestions",
            vec![
                ("ordinary.settings.muse-predictions.on", "Use Muse for suggestions", "musePredictions", "on", current.muse_predictions),
                ("ordinary.settings.muse-predictions.off", "Use local suggestions only", "musePredictions", "off", !current.muse_predictions),
            ],
        ),
    ]
}
pub(crate) fn change(
    mut next: OrdinaryAppearance,
    which: &str,
    value: &str,
) -> Option<OrdinaryAppearance> {
    match (which, value) {
        ("theme", "dark" | "light" | "system") => next.theme = value.into(),
        ("size", "small" | "medium" | "large") => next.text_size = value.into(),
        ("font", "system" | "mono") => next.font = value.into(),
        ("motion", "on") => next.reduced_motion = true,
        ("motion", "off") => next.reduced_motion = false,
        ("transcript", "wide") => next.wide_transcript = true,
        ("transcript", "narrow") => next.wide_transcript = false,
        ("sidebar", "show") => next.sidebar_collapsed = false,
        ("sidebar", "hide") => next.sidebar_collapsed = true,
        ("enterToSend", "on" | "off") => next.enter_to_send = value == "on",
        ("notifyCompletion", "on" | "off") => next.notify_completion = value == "on",
        ("notifyAttention", "on" | "off") => next.notify_attention = value == "on",
        ("notificationTone", "system" | "bell" | "ripple" | "pulse") => next.notification_tone = value.into(),
        ("notificationIntensity", "soft" | "medium" | "strong") => next.notification_intensity = value.into(),
        ("windowsDictation", "on" | "off") => next.windows_dictation = value == "on",
        ("notificationSound", "on" | "off") => next.notification_sound = value == "on",
        ("autoPreviewFiles", "on" | "off") => next.auto_preview_files = value == "on",
        ("showPredictions", "on" | "off") => next.show_predictions = value == "on",
        ("musePredictions", "on" | "off") => next.muse_predictions = value == "on",
        // The privacy page changes both original switches in one reviewed save.
        // There is no additional persisted preference or provider configuration.
        ("suggestionSource", "off" | "local" | "muse") => {
            next.show_predictions = value != "off";
            next.muse_predictions = value == "muse";
        }
        ("defaultReasoning", value) if musebench_platform::ordinary_profile::NewChatDefaults::REASONING.contains(&value) => next.chat_defaults.reasoning = value.into(),
        ("defaultApproval", value) if musebench_platform::ordinary_profile::NewChatDefaults::APPROVAL.contains(&value) => next.chat_defaults.approval = value.into(),
        _ => return None,
    }
    Some(next)
}
