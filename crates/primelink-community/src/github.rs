//! GitHub repositories tagged with the `hp-prime` topic. No account needed to browse
//! (GitHub allows about 10 searches a minute without one).

use crate::{get, Error, Item, Result, Source};
use serde_json::Value;

/// Topic every HP Prime repository should carry (already used by existing projects).
pub const TOPIC: &str = "hp-prime";
/// Extra topic PrimeLink adds when sharing, marking repositories that contain programs to send
/// (as opposed to tools such as emulators).
pub const PROGRAM_TOPIC: &str = "hp-prime-program";

pub fn list() -> Result<Vec<Item>> {
    let url = format!("https://api.github.com/search/repositories?q=topic:{TOPIC}&sort=stars&order=desc&per_page=100");
    let body = get(&url, 4 * 1024 * 1024, Some("application/vnd.github+json"))?;
    parse_search(&body)
}

pub fn parse_search(body: &[u8]) -> Result<Vec<Item>> {
    let v: Value = serde_json::from_slice(body).map_err(|e| Error::GitHub(format!("bad search reply: {e}")))?;
    if let Some(msg) = v.get("message").and_then(Value::as_str) {
        return Err(Error::GitHub(msg.to_string()));
    }
    let items = v.get("items").and_then(Value::as_array).ok_or_else(|| Error::GitHub("no items in reply".into()))?;
    Ok(items.iter().filter_map(parse_repo).collect())
}

fn parse_repo(r: &Value) -> Option<Item> {
    let s = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let full = s("full_name");
    // Only `owner/name` made of safe characters goes into URLs.
    if !full.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.')) || full.matches('/').count() != 1 {
        return None;
    }
    let topics: Vec<String> = r
        .get("topics")
        .and_then(Value::as_array)
        .map(|t| t.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let stars = r.get("stargazers_count").and_then(Value::as_u64).unwrap_or(0);
    Some(Item {
        source: Source::GitHub,
        title: s("name"),
        author: r.pointer("/owner/login").and_then(Value::as_str).unwrap_or_default().to_string(),
        description: s("description"),
        category: if topics.iter().any(|t| t == PROGRAM_TOPIC) { "programs".into() } else { topics.join(", ") },
        date: s("pushed_at").chars().take(10).collect(),
        download_url: format!("https://api.github.com/repos/{full}/zipball"),
        page_url: format!("https://github.com/{full}"),
        screenshot_url: None,
        extra: format!("★ {stars}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search_reply() {
        let body = br#"{"total_count":2,"items":[
          {"name":"hp-prime-kit","full_name":"JordiRigau/hp-prime-kit","description":"PPL reference",
           "owner":{"login":"JordiRigau"},"topics":["hp-prime","ppl"],"stargazers_count":10,
           "pushed_at":"2026-05-01T10:00:00Z"},
          {"name":"x","full_name":"bad owner/x y","owner":{"login":"z"}}]}"#;
        let items = parse_search(body).unwrap();
        assert_eq!(items.len(), 1);
        let i = &items[0];
        assert_eq!(i.author, "JordiRigau");
        assert_eq!(i.download_url, "https://api.github.com/repos/JordiRigau/hp-prime-kit/zipball");
        assert_eq!(i.date, "2026-05-01");
        assert_eq!(i.extra, "★ 10");
        assert_eq!(i.category, "hp-prime, ppl");
    }

    #[test]
    fn rate_limit_message_is_an_error() {
        let e = parse_search(br#"{"message":"API rate limit exceeded"}"#).unwrap_err();
        assert!(e.to_string().contains("rate limit"));
    }
}
