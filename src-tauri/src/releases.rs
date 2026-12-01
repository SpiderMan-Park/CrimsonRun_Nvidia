//! Release notes bundled with CrimsonRun, with current releases from GitHub if configured.

use serde::{Deserialize, Serialize};

const GITHUB: &str = "https://github.com/";

pub fn repository() -> Option<&'static str> {
    let url = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
    let (owner, name) = url.strip_prefix(GITHUB)?.split_once('/')?;
    let is_slug = |part: &str| {
        !matches!(part, "" | "." | "..")
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    };
    (is_slug(owner) && is_slug(name)).then_some(url)
}

pub fn updates_configured(config: &tauri::Config) -> bool {
    config.plugins.0.get("updater").is_some_and(|updater| {
        updater["pubkey"].as_str().is_some_and(|key| !key.trim().is_empty())
            && updater["endpoints"]
                .as_array()
                .is_some_and(|endpoints| !endpoints.is_empty())
    })
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    html_url: String,
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// One published version, newest first.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    version: String,
    name: String,
    notes: String,
    url: String,
    /// RFC 3339, as GitHub sends it.
    published_at: Option<String>,
    prerelease: bool,
}

fn local_release() -> Vec<Release> {
    vec![Release {
        version: env!("CARGO_PKG_VERSION").into(),
        name: "CrimsonRun".into(),
        notes: include_str!("../../CHANGELOG.md").into(),
        url: String::new(),
        published_at: None,
        prerelease: false,
    }]
}

/// Published releases, newest first. Uses the bundled notes before the first upload.
pub async fn fetch(http: &reqwest::Client) -> Result<Vec<Release>, String> {
    let Some(repository) = repository().and_then(|url| url.strip_prefix(GITHUB)) else {
        return Ok(local_release());
    };
    let response = http
        .get(format!(
            "https://api.github.com/repos/{repository}/releases?per_page=30"
        ))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|_| "GitHub could not be reached. Check your connection and try again.".to_owned())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(local_release());
    }
    if response.status() == reqwest::StatusCode::FORBIDDEN
        || response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS
    {
        return Err("GitHub is limiting requests right now. Try again in a few minutes.".into());
    }
    let releases: Vec<GithubRelease> = response
        .error_for_status()
        .map_err(|e| format!("GitHub answered with an error: {e}"))?
        .json()
        .await
        .map_err(|e| format!("GitHub sent an unexpected answer: {e}"))?;

    let releases: Vec<_> = releases
        .into_iter()
        .filter(|r| !r.draft)
        .map(|r| Release {
            version: r.tag_name.trim_start_matches('v').to_owned(),
            name: r.name.unwrap_or_default(),
            notes: r.body.unwrap_or_default(),
            url: r.html_url,
            published_at: r.published_at,
            prerelease: r.prerelease,
        })
        .collect();
    Ok(if releases.is_empty() { local_release() } else { releases })
}
