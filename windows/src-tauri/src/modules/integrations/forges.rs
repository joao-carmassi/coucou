// GitLab and Gitea/Forgejo: the two self-hostable forges, each one pill with the same card as a
// short GitHub. Open merge/pull requests of mine, the ones waiting on my review, and the default
// branch's CI of my most recently active repositories. Ported from upstream Coucou's pollers
// (integrations.rs, Windows and Linux 0.5.2 / 0.5.8), without the contribution calendar.
//
// The token goes only to the instance the user typed, and a redirect is never followed: a token
// must not leave for another server because the instance answered 30x.

use std::sync::LazyLock;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use tauri::AppHandle;

use super::integrations::{emit, is_new, status_error, IntegrationEvent, IntegrationUpdate};
use super::secrets;

pub const GITLAB: &str = "integration_gitlab";
pub const GITEA: &str = "integration_gitea";
const GITLAB_COM: &str = "https://gitlab.com";
/// Repositories whose default-branch CI is shown (each costs one request per poll).
const CI_REPOS: usize = 10;

fn http() -> reqwest::Client {
    static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default()
    });
    HTTP.clone()
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Ci {
    Success,
    Pending,
    Failure,
    Unknown,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Pr {
    pub id: String,
    pub title: String,
    pub url: String,
    pub repo: String,
    pub number: i64,
    pub draft: bool,
    pub ci: Ci,
}

#[derive(Serialize, Debug)]
pub struct RepoCi {
    pub repo: String,
    pub url: String,
    pub branch: String,
    pub ci: Ci,
    /// The pipeline / status / run behind `ci`, so a failure is announced once.
    #[serde(skip)]
    pub run: String,
}

/// `https://git.example.com/` → `https://git.example.com`. None unless http(s) with a host.
pub fn instance(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    Some(url.as_str().trim_end_matches('/').to_string())
}

pub fn gitlab_ci(raw: Option<&str>) -> Ci {
    match raw {
        Some("success") => Ci::Success,
        Some("failed" | "canceled") => Ci::Failure,
        Some("running" | "pending" | "created" | "preparing" | "waiting_for_resource" | "scheduled") => Ci::Pending,
        _ => Ci::Unknown,
    }
}

/// A commit status (`success`, `pending`, `failure`, `error`, `warning`).
pub fn gitea_status_ci(state: Option<&str>) -> Ci {
    match state.map(str::to_ascii_lowercase).as_deref() {
        Some("success") => Ci::Success,
        Some("pending") => Ci::Pending,
        Some("failure" | "error") => Ci::Failure,
        _ => Ci::Unknown,
    }
}

/// A Gitea/Forgejo Actions run: GitHub's status + conclusion words.
pub fn gitea_run_ci(status: Option<&str>, conclusion: Option<&str>) -> Ci {
    let s = status.map(str::to_ascii_lowercase);
    let c = conclusion.map(str::to_ascii_lowercase);
    match (s.as_deref(), c.as_deref()) {
        (Some("completed" | "done"), Some("success" | "skipped" | "neutral")) => Ci::Success,
        (Some("completed" | "done"), Some("failure" | "timed_out" | "cancelled" | "action_required")) => Ci::Failure,
        (Some("running" | "in_progress" | "queued" | "waiting" | "pending" | "blocked" | "requested"), _) => Ci::Pending,
        (Some("success"), _) | (_, Some("success")) => Ci::Success,
        (Some("failure"), _) | (_, Some("failure")) => Ci::Failure,
        _ => Ci::Unknown,
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn gitlab_pr(v: &Value) -> Option<Pr> {
    let repo = v.get("references")?.get("full")?.as_str()?.split('!').next()?.to_string();
    let number = v.get("iid")?.as_i64()?;
    Some(Pr {
        id: format!("{repo}!{number}"),
        title: v.get("title")?.as_str()?.to_string(),
        url: v.get("web_url")?.as_str()?.to_string(),
        repo,
        number,
        draft: v.get("draft").and_then(Value::as_bool).unwrap_or(false),
        ci: gitlab_ci(v.get("head_pipeline").and_then(|p| p.get("status")).and_then(Value::as_str)),
    })
}

pub fn gitea_pr(v: &Value) -> Option<Pr> {
    let repo = v.get("repository")?.get("full_name")?.as_str()?.to_string();
    let number = v.get("number")?.as_i64()?;
    Some(Pr {
        id: format!("{repo}#{number}"),
        title: str_of(v, "title").to_string(),
        url: str_of(v, "html_url").to_string(),
        repo,
        number,
        draft: v.get("is_draft").and_then(Value::as_bool).unwrap_or(false),
        ci: Ci::Unknown,
    })
}

/// One GET with the forge's auth header; a list (or an empty one on any failure).
async fn list(url: String, auth: (&str, &str)) -> Vec<Value> {
    match http().get(url).header(auth.0, auth.1).send().await {
        Ok(r) if r.status().is_success() => r.json().await.unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn fail(app: &AppHandle, id: &'static str, code: u16) {
    emit(app, IntegrationUpdate { id, data: json!({}), error: Some(status_error(code, "O token não tem o escopo necessário")), event: None });
}

/// The poll's result as the island's card reads it, plus the one event worth a badge and a sound:
/// a review asked of me, else a default branch whose CI just failed.
fn publish(app: &AppHandle, id: &'static str, login: &str, profile: &str, mine: Vec<Pr>, review: Vec<Pr>, ci: Vec<RepoCi>) {
    let key: &'static str = if id == GITLAB { "gitlab-review" } else { "gitea-review" };
    let ci_key: &'static str = if id == GITLAB { "gitlab-ci" } else { "gitea-ci" };
    // Every row is marked seen (the first poll fills silently); the first new one speaks.
    let mut event = None;
    for pr in &review {
        if is_new(key, &pr.id) && event.is_none() {
            event = Some(IntegrationEvent { success: true, label: "Revisão pedida".into(), detail: Some(format!("{} · {}", pr.repo, pr.title)), open: None });
        }
    }
    for r in ci.iter().filter(|r| r.ci == Ci::Failure && !r.run.is_empty()) {
        if is_new(ci_key, &format!("{}:{}", r.repo, r.run)) && event.is_none() {
            event = Some(IntegrationEvent { success: false, label: "CI falhou".into(), detail: Some(format!("{} · {}", r.repo, r.branch)), open: None });
        }
    }
    emit(app, IntegrationUpdate {
        id,
        data: json!({ "login": login, "profileUrl": profile, "mine": mine, "review": review, "ci": ci }),
        error: None,
        event,
    });
}

// ── GitLab ───────────────────────────────────────────────────────────────────

pub async fn poll_gitlab(app: AppHandle) {
    let Some(token) = secrets::get("gitlab-token") else { return };
    let Some(base) = instance(&secrets::get("gitlab-url").unwrap_or_else(|| GITLAB_COM.into())) else { return };
    let auth = ("PRIVATE-TOKEN", token.as_str());
    let user = match http().get(format!("{base}/api/v4/user")).header(auth.0, auth.1).send().await {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.unwrap_or_default(),
        Ok(r) => return fail(&app, GITLAB, r.status().as_u16()),
        Err(_) => return,
    };
    let mine = list(format!("{base}/api/v4/merge_requests?scope=created_by_me&state=opened&per_page=20"), auth).await;
    let review = list(format!("{base}/api/v4/merge_requests?scope=reviews_for_me&state=opened&per_page=20"), auth).await;
    let projects = list(format!("{base}/api/v4/projects?membership=true&simple=true&archived=false&order_by=last_activity_at&per_page={CI_REPOS}"), auth).await;
    let mut ci = Vec::new();
    for p in &projects {
        let (Some(pid), repo) = (p.get("id").and_then(Value::as_i64), str_of(p, "path_with_namespace")) else { continue };
        let branch = p.get("default_branch").and_then(Value::as_str).unwrap_or("main");
        let pipes = list(format!("{base}/api/v4/projects/{pid}/pipelines?ref={}&per_page=1", urlencode(branch)), auth).await;
        let last = pipes.first();
        ci.push(RepoCi {
            repo: repo.into(),
            url: str_of(p, "web_url").into(),
            branch: branch.into(),
            ci: gitlab_ci(last.and_then(|x| x.get("status")).and_then(Value::as_str)),
            run: last.and_then(|x| x.get("id")).map(|v| v.to_string()).unwrap_or_default(),
        });
    }
    publish(
        &app,
        GITLAB,
        str_of(&user, "username"),
        str_of(&user, "web_url"),
        mine.iter().filter_map(gitlab_pr).collect(),
        review.iter().filter_map(gitlab_pr).collect(),
        ci.into_iter().filter(|r| r.ci != Ci::Unknown).collect(),
    );
}

// ── Gitea / Forgejo ──────────────────────────────────────────────────────────

pub async fn poll_gitea(app: AppHandle) {
    let (Some(token), Some(base)) = (secrets::get("gitea-token"), secrets::get("gitea-url").as_deref().and_then(instance)) else { return };
    let api = format!("{base}/api/v1");
    let header = format!("token {token}");
    let auth = ("Authorization", header.as_str());
    let user = match http().get(format!("{api}/user")).header(auth.0, auth.1).send().await {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.unwrap_or_default(),
        Ok(r) => return fail(&app, GITEA, r.status().as_u16()),
        Err(_) => return,
    };
    let mine = list(format!("{api}/repos/issues/search?state=open&type=pulls&created=true&limit=20"), auth).await;
    let review = list(format!("{api}/repos/issues/search?state=open&type=pulls&review_requested=true&limit=20"), auth).await;
    let repos = list(format!("{api}/user/repos?limit={CI_REPOS}&sort=updated"), auth).await;
    let mut ci = Vec::new();
    for r in &repos {
        let name = str_of(r, "full_name");
        if name.is_empty() {
            continue;
        }
        let branch = r.get("default_branch").and_then(Value::as_str).unwrap_or("main");
        // A commit status first (any CI that reports to the forge); else the newest Actions run (Gitea 1.21+, Forgejo 7+).
        let statuses = list(format!("{api}/repos/{name}/commits/{}/statuses?limit=1&sort=recentupdate", urlencode(branch)), auth).await;
        let (mut state, mut run) = (
            gitea_status_ci(statuses.first().and_then(|s| s.get("state")).and_then(Value::as_str)),
            statuses.first().and_then(|s| s.get("id")).map(|v| v.to_string()).unwrap_or_default(),
        );
        if state == Ci::Unknown {
            if let Some(last) = gitea_last_run(&api, name, branch, auth).await {
                state = gitea_run_ci(last.get("status").and_then(Value::as_str), last.get("conclusion").and_then(Value::as_str));
                run = last.get("id").map(|v| v.to_string()).unwrap_or_default();
            }
        }
        ci.push(RepoCi { repo: name.into(), url: str_of(r, "html_url").into(), branch: branch.into(), ci: state, run });
    }
    publish(
        &app,
        GITEA,
        str_of(&user, "login"),
        str_of(&user, "html_url"),
        mine.iter().filter_map(gitea_pr).collect(),
        review.iter().filter_map(gitea_pr).collect(),
        ci.into_iter().filter(|r| r.ci != Ci::Unknown).collect(),
    );
}

/// The newest Actions run on `branch` ({workflow_runs:[…]} on Gitea, a bare list on older Forgejo).
async fn gitea_last_run(api: &str, repo: &str, branch: &str, auth: (&str, &str)) -> Option<Value> {
    let resp = http().get(format!("{api}/repos/{repo}/actions/runs?branch={}&limit=5", urlencode(branch))).header(auth.0, auth.1).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let runs = body.get("workflow_runs").and_then(Value::as_array).or_else(|| body.as_array())?;
    runs.iter().find(|r| r.get("head_branch").and_then(Value::as_str).is_none_or(|b| b.eq_ignore_ascii_case(branch))).cloned()
}

/// A branch name as one query/path value (`feat/x` keeps working as a ref; `&`, `?`, `#`, spaces do not leak).
fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The instance or token changed: what the old one fetched belongs to another account.
pub fn forget(app: &AppHandle, key: &str) {
    let id = if key.starts_with("gitlab-") { GITLAB } else if key.starts_with("gitea-") { GITEA } else { return };
    emit(app, IntegrationUpdate { id, data: json!({}), error: None, event: None });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_needs_http_and_a_host() {
        assert_eq!(instance(" https://git.example.com/ ").as_deref(), Some("https://git.example.com"));
        assert_eq!(instance("http://10.0.0.2:3000").as_deref(), Some("http://10.0.0.2:3000"));
        assert_eq!(instance("https://example.com/gitea/").as_deref(), Some("https://example.com/gitea"));
        assert_eq!(instance("file:///c:/x"), None);
        assert_eq!(instance("git.example.com"), None);
    }

    #[test]
    fn ci_words_map() {
        assert_eq!(gitlab_ci(Some("success")), Ci::Success);
        assert_eq!(gitlab_ci(Some("failed")), Ci::Failure);
        assert_eq!(gitlab_ci(Some("running")), Ci::Pending);
        assert_eq!(gitlab_ci(Some("skipped")), Ci::Unknown);
        assert_eq!(gitlab_ci(None), Ci::Unknown);
        assert_eq!(gitea_status_ci(Some("ERROR")), Ci::Failure);
        assert_eq!(gitea_status_ci(Some("warning")), Ci::Unknown);
        assert_eq!(gitea_run_ci(Some("completed"), Some("success")), Ci::Success);
        assert_eq!(gitea_run_ci(Some("completed"), Some("cancelled")), Ci::Failure);
        assert_eq!(gitea_run_ci(Some("completed"), Some("skipped")), Ci::Success);
        assert_eq!(gitea_run_ci(Some("queued"), None), Ci::Pending);
        assert_eq!(gitea_run_ci(None, Some("success")), Ci::Success);
        assert_eq!(gitea_run_ci(None, None), Ci::Unknown);
    }

    #[test]
    fn prs_parse() {
        let mr = json!({"references":{"full":"grp/app!12"},"iid":12,"title":"Fix login","web_url":"https://gitlab.com/grp/app/-/merge_requests/12","draft":true,"head_pipeline":{"status":"failed"}});
        assert_eq!(gitlab_pr(&mr), Some(Pr { id: "grp/app!12".into(), title: "Fix login".into(), url: "https://gitlab.com/grp/app/-/merge_requests/12".into(), repo: "grp/app".into(), number: 12, draft: true, ci: Ci::Failure }));
        assert_eq!(gitlab_pr(&json!({"iid":1})), None);
        let pr = gitea_pr(&json!({"repository":{"full_name":"me/x"},"number":3,"title":"T","html_url":"u"})).unwrap();
        assert_eq!((pr.id.as_str(), pr.draft, pr.ci), ("me/x#3", false, Ci::Unknown));
    }

    #[test]
    fn branch_is_encoded_as_one_value() {
        assert_eq!(urlencode("feat/x-1"), "feat/x-1");
        assert_eq!(urlencode("a&b c#d?"), "a%26b%20c%23d%3F");
    }
}
