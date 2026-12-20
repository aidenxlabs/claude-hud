use super::*;
use chrono::{DateTime, Duration, Utc};
const EVENTS: &str = "issues issue_comment schedule workflow_dispatch";
fn recorded(a: &V) -> Option<u64> {
    string(&a["name"])
        .strip_prefix("relay-tokens-")?
        .parse()
        .ok()
}
fn date(v: &V) -> Option<DateTime<Utc>> {
    string(v).parse().ok()
}
impl Github {
    pub(super) fn budget(&self) -> Result<u64> {
        let limit = setting("RELAY_BUDGET", "3000000").parse::<u64>()?;
        let daily =
            setting("RELAY_DAILY_BUDGET", &limit.saturating_mul(4).to_string()).parse::<u64>()?;
        let since = Utc::now() - Duration::days(1);
        let mut remaining = daily;
        for event in EVENTS.split_whitespace() {
            for page in 1..=5 {
                let v=self.get(&format!("actions/workflows/maintain.yml/runs?event={event}&created=%3E%3D{}&per_page=100&page={page}",since.date_naive()))?;
                let runs = list(&v["workflow_runs"])?;
                for r in runs {
                    let id = r["id"].as_u64().context("missing run id")?;
                    if r["event"] != event
                        || id.to_string() == var("GITHUB_RUN_ID")
                        || date(&r["created_at"]).context("invalid date")? <= since
                    {
                        continue;
                    }
                    let artifacts = self.get(&format!("actions/runs/{id}/artifacts"))?;
                    let spend =
                        if let Some(n) = list(&artifacts["artifacts"])?.iter().find_map(recorded) {
                            n
                        } else {
                            let jobs = self.get(&format!("actions/runs/{id}/jobs"))?;
                            if list(&jobs["jobs"])?.iter().any(|j| {
                                j["name"] == "agent"
                                    && j["conclusion"] != "skipped"
                                    && j["steps"].as_array().is_some_and(|s| !s.is_empty())
                            }) {
                                limit
                            } else {
                                0
                            }
                        };
                    remaining = remaining.saturating_sub(spend)
                }
                if runs.len() < 100 {
                    break;
                }
                ensure!(page < 5, "daily ledger exceeds 500 runs")
            }
        }
        Ok(remaining.min(limit))
    }
    #[cfg(unix)]
    fn issues(&self, since: &str) -> Result<(V, V)> {
        Ok((
            self.get(&format!("issues?state=all&since={since}&per_page=100"))?,
            self.get(&format!("issues/comments?since={since}&per_page=100"))?,
        ))
    }
    #[cfg(unix)]
    fn scorecard(&self) -> Result<V> {
        let start = Utc::now() - Duration::days(30);
        let since = start.format("%FT%TZ").to_string();
        let closed = self.get("pulls?state=closed&sort=updated&direction=desc&per_page=100")?;
        let commits = self.get(&format!("commits?sha=main&since={since}&per_page=100"))?;
        let commits = list(&commits)?;
        let runs = self.get(&format!(
            "actions/runs?event=pull_request&created=%3E{}&per_page=100",
            start.date_naive()
        ))?;
        let events = self.get("issues/events?per_page=100")?;
        let (issues, comments) = self.issues(&since)?;
        let comments = list(&comments)?;
        let artifacts = self.get("actions/artifacts?per_page=100")?;
        let merged = list(&closed)?
            .iter()
            .filter(|p| {
                string(&p["head"]["ref"]).starts_with("bot/") && date(&p["merged_at"]) > Some(start)
            })
            .collect::<Vec<_>>();
        let reverted = merged
            .iter()
            .filter(|p| {
                commits.iter().any(|c| {
                    string(&c["commit"]["message"]).contains(&format!(
                        "This reverts commit {}",
                        string(&p["merge_commit_sha"])
                    )) && date(&c["commit"]["committer"]["date"])
                        .is_some_and(|d| d - date(&p["merged_at"]).unwrap() < Duration::days(14))
                })
            })
            .count();
        let mut first = std::collections::HashMap::new();
        for r in list(&runs["workflow_runs"])? {
            let branch = string(&r["head_branch"]);
            if r["name"] == "verify" && branch.starts_with("bot/") {
                first.insert(branch, r);
            }
        }
        let mut waits = vec![];
        let mut waiting = 0;
        for issue in list(&issues)? {
            let opened = date(&issue["created_at"]);
            if !issue["pull_request"].is_null()
                || opened <= Some(start)
                || matches!(
                    string(&issue["author_association"]),
                    "OWNER" | "MEMBER" | "COLLABORATOR"
                )
            {
                continue;
            }
            if let Some(reply) = comments
                .iter()
                .find(|c| {
                    c["issue_url"] == issue["url"] && c["user"]["login"] != issue["user"]["login"]
                })
                .and_then(|c| date(&c["created_at"]))
            {
                waits.push((reply - opened.unwrap()).num_milliseconds())
            } else {
                waiting += 1
            }
        }
        waits.sort_unstable();
        let tokens = list(&artifacts["artifacts"])?
            .iter()
            .filter(|a| date(&a["created_at"]) > Some(start))
            .filter_map(recorded)
            .sum::<u64>();
        Ok(json!({
            "window_days":30,
            "bot_prs_merged":merged.len(),"bot_prs_reverted_within_14_days":reverted,
            "issues_reopened":list(&events)?.iter().filter(|e|e["event"]=="reopened"&&date(&e["created_at"])>Some(start)).count(),
            "bot_prs_red_on_first_ci_run":first.values().filter(|r|r["conclusion"]!="success").count(),
            "bot_prs_with_ci":first.len(),
            "median_minutes_to_first_reply":waits.get(waits.len()/2).map(|m|*m as f64/60000.),
            "issues_still_waiting_for_a_reply":waiting,
            "relay_tokens":tokens,
            "relay_tokens_per_merged_pr":(!merged.is_empty()).then(||(tokens as f64/merged.len() as f64).round() as u64)
        }))
    }
    #[cfg(unix)]
    pub(super) fn inbox(&self) -> Result<V> {
        let (issues, comments) = self.issues(
            &(Utc::now() - Duration::days(14))
                .format("%FT%TZ")
                .to_string(),
        )?;
        let comments = list(&comments)?;
        let mut ci = vec![];
        let mut items = vec![];
        for run in list(&self.get("actions/runs?status=failure&per_page=20")?["workflow_runs"])?
            .iter()
            .filter(|r| string(&r["head_branch"]).starts_with("bot/"))
            .take(5)
        {
            let mut jobs = vec![];
            for j in list(&self.get(&format!("actions/runs/{}/jobs", run["id"]))?["jobs"])?
                .iter()
                .filter(|j| j["conclusion"] == "failure")
            {
                jobs.push(json!({"name":j["name"],"log_tail":self.get(&format!("actions/jobs/{}/logs",j["id"]))?}))
            }
            ci.push(json!({"workflow":run["name"],"branch":run["head_branch"],"sha":run["head_sha"],"failed_jobs":jobs}))
        }
        let cut = |v: &V| string(v).chars().take(4000).collect::<String>();
        for i in list(&issues)? {
            let replies = comments
                .iter()
                .filter(|c| c["issue_url"] == i["url"])
                .map(|c| {
                    json!({
                        "author":c["user"]["login"],
                        "role":c["author_association"],
                        "at":c["created_at"],
                        "body":cut(&c["body"])
                    })
                })
                .collect::<Vec<_>>();
            items.push(json!({
                "number":i["number"],
                "kind":if i["pull_request"].is_null(){"issue"}else{"pr"},
                "state":i["state"],
                "title":i["title"],
                "body":cut(&i["body"]),
                "author":i["user"]["login"],
                "role":i["author_association"],
                "labels":list(&i["labels"])?.iter().map(|l|&l["name"]).collect::<Vec<_>>(),
                "updated":i["updated_at"],
                "comments":replies
            }))
        }
        Ok(
            json!({"repo":self.repo,"now":Utc::now().to_rfc3339(),"scorecard":self.scorecard()?,"ci":ci,"items":items}),
        )
    }
}
#[test]
fn events() {
    let yaml = include_str!("../../../../.github/workflows/maintain.yml");
    assert_eq!(yaml.matches(EVENTS).count(), 2);
    for e in EVENTS.split_whitespace() {
        assert!(yaml.contains(&format!("\n  {e}:")))
    }
}
