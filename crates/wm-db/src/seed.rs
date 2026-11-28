//! Default ready-URL patterns (port of `seed.go`).

use crate::db::Q;
use crate::error::Result;
use crate::queries::{CreateReadyUrlPatternParams, UpdateReadyUrlPatternSeedParams};
use std::collections::{HashMap, HashSet};

pub struct ReadyUrlSeed {
    pub key: &'static str,
    pub label: &'static str,
    pub pattern: &'static str,
    pub flags: &'static str,
}

macro_rules! seed {
    ($key:literal, $label:literal, $pattern:literal) => {
        ReadyUrlSeed {
            key: $key,
            label: $label,
            pattern: $pattern,
            flags: "i",
        }
    };
}

/// Default ready URL patterns, seeded when the table is empty.
pub const DEFAULT_READY_URL_PATTERNS: &[ReadyUrlSeed] = &[
    seed!(
        "next-local",
        "Next.js Local",
        r"-\s*Local:\s+(?<url>https?:\/\/\S+)"
    ),
    seed!(
        "next-ready",
        "Next.js Ready",
        r"\bReady (?:in .+ )?on\s+(?<url>https?:\/\/\S+)"
    ),
    seed!(
        "dev-local",
        "Dev server Local",
        r"\bLocal:\s+(?<url>https?:\/\/\S+)"
    ),
    seed!(
        "dev-network",
        "Dev server Network",
        r"\bNetwork:\s+(?<url>https?:\/\/\S+)"
    ),
    seed!(
        "spring-tomcat",
        "Spring Boot Tomcat",
        r"Tomcat started on port(?:\(s\))?:\s*(?<port>\d+)"
    ),
    seed!(
        "spring-netty",
        "Spring Boot Netty",
        r"Netty started on port\s+(?<port>\d+)"
    ),
    seed!(
        "spring-tomcat-init",
        "Spring Boot Tomcat init",
        r"Tomcat initialized with port(?:\(s\))?:\s*(?<port>\d+)"
    ),
    seed!(
        "dotnet-listening",
        ".NET Kestrel",
        r"Now listening on:\s+(?<url>https?:\/\/\S+)"
    ),
    seed!(
        "django-dev",
        "Django",
        r"Starting development server at\s+(?<url>https?:\/\/\S+)"
    ),
    seed!(
        "listening-on-url",
        "Listening on URL",
        r"\bListening on\s+(?<url>https?:\/\/\S+)"
    ),
    seed!(
        "listening-on-port",
        "Listening on port",
        r"\blisten(?:ing)? on port\s+(?<port>\d+)"
    ),
    seed!(
        "serving-http-port",
        "Serving HTTP",
        r"\bserving HTTP on\s+(?:\S*?:)?(?<port>\d+)"
    ),
    seed!(
        "generic-url",
        "Generic URL",
        r"\b(?:running|started|available|serving)\s+(?:at|on)\s+(?<url>https?:\/\/\S+)"
    ),
];

/// Seeds an empty table; otherwise gives legacy rows (same pattern, no key)
/// their key and appends the defaults that are missing.
pub fn ensure_ready_url_patterns_seeded(q: &Q<'_>) -> Result<()> {
    let rows = q.list_ready_url_patterns()?;
    if rows.is_empty() {
        for (i, e) in DEFAULT_READY_URL_PATTERNS.iter().enumerate() {
            q.create_ready_url_pattern(&CreateReadyUrlPatternParams {
                key: Some(e.key.into()),
                label: e.label.into(),
                pattern: e.pattern.into(),
                flags: e.flags.into(),
                sort_order: i as i64,
            })?;
        }
        return Ok(());
    }

    // Later rows win, as in Go's map assignment.
    let by_pattern: HashMap<&str, &crate::models::ReadyUrlPattern> =
        rows.iter().map(|r| (r.pattern.as_str(), r)).collect();
    for (i, e) in DEFAULT_READY_URL_PATTERNS.iter().enumerate() {
        if let Some(legacy) = by_pattern.get(e.pattern)
            && legacy.key.as_deref().is_none_or(str::is_empty)
        {
            q.update_ready_url_pattern_seed(&UpdateReadyUrlPatternSeedParams {
                key: Some(e.key.into()),
                label: e.label.into(),
                flags: e.flags.into(),
                sort_order: i as i64,
                id: legacy.id,
            })?;
        }
    }

    let rows = q.list_ready_url_patterns()?;
    let existing: HashSet<&str> = rows
        .iter()
        .filter_map(|r| r.key.as_deref())
        .filter(|k| !k.is_empty())
        .collect();
    let mut next = q.max_ready_url_sort_order()? + 1;
    for e in DEFAULT_READY_URL_PATTERNS {
        if existing.contains(e.key) {
            continue;
        }
        q.create_ready_url_pattern(&CreateReadyUrlPatternParams {
            key: Some(e.key.into()),
            label: e.label.into(),
            pattern: e.pattern.into(),
            flags: e.flags.into(),
            sort_order: next,
        })?;
        next += 1;
    }
    Ok(())
}

impl Q<'_> {
    pub fn ensure_ready_url_patterns_seeded(&self) -> Result<()> {
        ensure_ready_url_patterns_seeded(self)
    }

    /// Port of `CreateReadyURLPatternUser`: a user pattern goes last, no key.
    pub fn create_ready_url_pattern_user(
        &self,
        label: &str,
        pattern: &str,
        flags: &str,
    ) -> Result<crate::models::ReadyUrlPattern> {
        let max = self.max_ready_url_sort_order()?;
        self.create_ready_url_pattern(&CreateReadyUrlPatternParams {
            key: None,
            label: label.into(),
            pattern: pattern.into(),
            flags: flags.into(),
            sort_order: max + 1,
        })
    }
}
