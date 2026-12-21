//! The original Electron billing-payments destinations and navigation authorities.
//! This policy gives web content no application capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Destination {
    Reader,
    Subscriptions,
    ApiBilling,
    ApiKeys,
    PlanDetails,
}
impl Destination {
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "subscriptions" => Self::Subscriptions,
            "apiBilling" => Self::ApiBilling,
            "apiKeys" => Self::ApiKeys,
            "planDetails" => Self::PlanDetails,
            _ => return None,
        })
    }
    pub(crate) fn url(self) -> &'static str {
        match self {
            Self::Reader => "https://dev.meta.ai/billing",
            Self::Subscriptions => "https://accountscenter.meta.com/",
            Self::ApiBilling => "https://dev.meta.ai/billing/",
            Self::ApiKeys => "https://dev.meta.ai/",
            Self::PlanDetails => "https://dev.meta.ai/docs/muse-code/subscriptions",
        }
    }
    pub(crate) fn title(self) -> &'static str {
        if self == Self::Reader { "Meta billing" } else if self == Self::Subscriptions {
            "Meta · Muse Code subscriptions"
        } else {
            "Meta · Billing"
        }
    }
}

pub(super) fn allowed(value: &str) -> bool {
    // Reject parser fixups (slashes/control whitespace/userinfo) at the native
    // boundary. Explicit default HTTPS port and case-insensitive hosts/schemes
    // retain the original URL parser's normal checkout semantics.
    if value.len() > 8192
        || value
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    !host.contains(['@', ':', '%'])
        && matches!(
            host.to_ascii_lowercase().as_str(),
            "dev.meta.ai"
                | "billing.dev.meta.ai"
                | "accountscenter.meta.com"
                | "auth.meta.com"
                | "auth.meta.ai"
                | "www.facebook.com"
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_destinations_and_exact_authorities_only() {
        for id in ["subscriptions", "apiBilling", "apiKeys", "planDetails"] {
            assert!(allowed(Destination::from_id(id).unwrap().url()));
        }
        assert!(Destination::from_id("https://dev.meta.ai").is_none());
        assert!(allowed("HTTPS://DEV.META.AI:443/billing/"));
        for host in [
            "dev.meta.ai",
            "billing.dev.meta.ai",
            "accountscenter.meta.com",
            "auth.meta.com",
            "auth.meta.ai",
            "www.facebook.com",
        ] {
            assert!(allowed(&format!(
                "https://{host}/sign-in?redirect=ok#fragment"
            )));
        }
        for url in [
            "http://dev.meta.ai/",
            "file:///private",
            "javascript:alert(1)",
            "data:text/html,x",
            "about:blank",
            "https://dev.meta.ai.evil.test/",
            "https://evil.test/?dev.meta.ai",
            "https://user@dev.meta.ai/",
            "https://dev.meta.ai:8443/",
            "https://dev.meta.ai\\@evil.test/",
            "https://dev.meta.ai\n/",
            "https://%64ev.meta.ai/",
            "https:///dev.meta.ai/",
        ] {
            assert!(!allowed(url), "{url}");
        }
    }
}
