//! Проверка обновлений по GitHub Releases (`/repos/{owner}/{repo}/releases/latest`).
//!
//! Запрос без авторизации (лимит 60/час на IP — для ручной проверки и одной
//! автопроверки в сутки хватает с запасом). Нужен только `User-Agent`.

use crate::error::{ApiError, ApiResult};
use serde::{Deserialize, Serialize};

/// Репозиторий проекта на GitHub (на macOS — macOS-форк с `.dmg`-сборками).
pub const GITHUB_REPO: &str = if cfg!(target_os = "macos") {
    "Kainggc/diskorust"
} else {
    "redgitor/diskorust"
};
/// Базовый адрес GitHub API (подменяется в тестах через `with_base`).
pub const GITHUB_API_BASE: &str = "https://api.github.com";

/// Сведения о последнем релизе на GitHub.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseInfo {
    /// Тег релиза как на GitHub (например `v0.2.0`).
    pub tag: String,
    /// Версия без ведущей `v` (`0.2.0`).
    pub version: String,
    /// Страница релиза (`html_url`).
    pub url: String,
    /// Описание изменений (`body`).
    pub notes: String,
    /// Дата публикации (`published_at`).
    pub published_at: Option<String>,
    /// Имена приложенных файлов (сборок).
    pub assets: Vec<String>,
}

impl ReleaseInfo {
    /// Короткая строка изменений: первая непустая строка описания.
    pub fn short_notes(&self) -> Option<String> {
        self.notes
            .lines()
            .map(|l| l.trim().trim_start_matches(['#', '*', '-', ' ']).trim())
            .find(|l| !l.is_empty())
            .map(|l| {
                let mut s: String = l.chars().take(120).collect();
                if l.chars().count() > 120 {
                    s.push('…');
                }
                s
            })
    }
}

#[derive(Clone)]
pub struct UpdateClient {
    http: reqwest::Client,
    base: String,
}

impl UpdateClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            base: GITHUB_API_BASE.to_string(),
        }
    }

    /// Клиент с другим базовым адресом API (для тестов с wiremock).
    pub fn with_base(http: reqwest::Client, base: impl Into<String>) -> Self {
        Self {
            http,
            base: base.into(),
        }
    }

    /// Последний опубликованный релиз репозитория.
    pub async fn latest(&self, repo: &str) -> ApiResult<ReleaseInfo> {
        let url = format!(
            "{}/repos/{repo}/releases/latest",
            self.base.trim_end_matches('/')
        );
        let resp = self
            .http
            .get(&url)
            .header(
                "User-Agent",
                format!("Diskorust/{}", env!("CARGO_PKG_VERSION")),
            )
            .header("Accept", "application/vnd.github+json")
            .send()
            .await?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(ApiError::Api {
                status: 404,
                code: "NoReleases".into(),
                message: "на GitHub ещё нет опубликованных релизов".into(),
                retry_after: None,
            });
        }
        if status == reqwest::StatusCode::FORBIDDEN
            || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            return Err(ApiError::Api {
                status: status.as_u16(),
                code: "GitHubRateLimit".into(),
                message: "GitHub временно ограничил число запросов — попробуйте позже".into(),
                retry_after: None,
            });
        }
        if !status.is_success() {
            return Err(ApiError::Api {
                status: status.as_u16(),
                code: "GitHubError".into(),
                message: format!("GitHub ответил {status}"),
                retry_after: None,
            });
        }
        let v: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| ApiError::Decode(format!("ответ GitHub: {e}")))?;
        let tag = v
            .get("tag_name")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .trim()
            .to_string();
        if tag.is_empty() {
            return Err(ApiError::Decode("в ответе GitHub нет tag_name".into()));
        }
        let assets = v
            .get("assets")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.get("name").and_then(|n| n.as_str()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Ok(ReleaseInfo {
            version: normalize_version(&tag),
            tag,
            url: v
                .get("html_url")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string(),
            notes: v
                .get("body")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string(),
            published_at: v
                .get("published_at")
                .and_then(|x| x.as_str())
                .map(str::to_string),
            assets,
        })
    }
}

/// Убрать ведущую `v`/`V` и пробелы: `v0.2.0` → `0.2.0`.
pub fn normalize_version(s: &str) -> String {
    s.trim().trim_start_matches(['v', 'V']).trim().to_string()
}

/// Числовая часть версии: `v1.2.3-rc1` → `(1, 2, 3)`.
pub fn parse_version(s: &str) -> (u64, u64, u64) {
    let s = normalize_version(s);
    let core = s.split(['-', '+']).next().unwrap_or("");
    let mut it = core.split('.').map(|p| {
        p.chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u64>()
            .unwrap_or(0)
    });
    (
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
    )
}

/// Новее ли версия `latest`, чем `current` (сравнение по числам `X.Y.Z`).
pub fn is_newer(latest: &str, current: &str) -> bool {
    parse_version(latest) > parse_version(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn version_compare() {
        assert_eq!(normalize_version("v0.2.0"), "0.2.0");
        assert_eq!(parse_version("v1.2.3-rc1"), (1, 2, 3));
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.1.10", "0.1.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
    }

    #[tokio::test]
    async fn fetches_latest_release() {
        let srv = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/redgitor/diskorust/releases/latest"))
            .and(header(
                "user-agent",
                format!("Diskorust/{}", env!("CARGO_PKG_VERSION")).as_str(),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "tag_name": "v0.2.0",
                "html_url": "https://github.com/redgitor/diskorust/releases/tag/v0.2.0",
                "body": "## Что нового\n- проверка обновлений\n- фиксы",
                "published_at": "2027-01-10T12:00:00Z",
                "assets": [{"name": "diskorust-0.2.0.zip"}]
            })))
            .mount(&srv)
            .await;
        let c = UpdateClient::with_base(reqwest::Client::new(), srv.uri());
        let r = c.latest("redgitor/diskorust").await.unwrap();
        assert_eq!(r.tag, "v0.2.0");
        assert_eq!(r.version, "0.2.0");
        assert!(is_newer(&r.version, "0.1.0"));
        assert_eq!(
            r.url,
            "https://github.com/redgitor/diskorust/releases/tag/v0.2.0"
        );
        assert_eq!(r.short_notes().as_deref(), Some("Что нового"));
        assert_eq!(r.assets, vec!["diskorust-0.2.0.zip"]);
    }

    #[tokio::test]
    async fn no_releases_is_404() {
        let srv = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&srv)
            .await;
        let c = UpdateClient::with_base(reqwest::Client::new(), srv.uri());
        let e = c.latest("redgitor/diskorust").await.unwrap_err();
        assert_eq!(e.status(), Some(404));
        assert!(e.is_not_found());
    }

    #[tokio::test]
    async fn rate_limit_is_403() {
        let srv = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(403))
            .mount(&srv)
            .await;
        let c = UpdateClient::with_base(reqwest::Client::new(), srv.uri());
        let e = c.latest("redgitor/diskorust").await.unwrap_err();
        assert_eq!(e.status(), Some(403));
    }
}
