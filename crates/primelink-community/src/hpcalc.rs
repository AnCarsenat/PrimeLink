//! hpcalc.org HP Prime archive (<https://www.hpcalc.org/prime/>): one page lists every entry.

use crate::{get, Item, Result, Source};

pub const INDEX_URL: &str = "https://www.hpcalc.org/prime/";
const SITE: &str = "https://www.hpcalc.org/";

pub fn list() -> Result<Vec<Item>> {
    let html = get(INDEX_URL, 8 * 1024 * 1024, Some("text/html"))?;
    Ok(parse(&String::from_utf8_lossy(&html)))
}

/// Parse the listing page. Each entry is a `<table ... class="listing">` block.
pub fn parse(html: &str) -> Vec<Item> {
    html.split("class=\"listing\"").skip(1).filter_map(parse_entry).collect()
}

fn parse_entry(block: &str) -> Option<Item> {
    // <a href="games/bejeweled.zip">Bejeweled 1.3</a> ... (<a href="../details/7768">details</a>)
    let (_, after) = block.split_once("<b><a href=\"")?;
    let (href, after) = after.split_once("\">")?;
    let (title, after) = after.split_once("</a>")?;
    if !href.ends_with(".zip") || href.contains("..") || href.contains("://") {
        return None;
    }
    let details = between(after, "href=\"../details/", "\"").unwrap_or_default();
    let lang = between(after, "<span class=\"lang", "\"").unwrap_or_default();
    let category = href.split('/').next().unwrap_or_default().to_string();

    // Description row: <tr><td colspan=2><img ... src="games/sshots/x.png" ...>TEXT</td></tr>
    let desc_row = between(after, "<td colspan=2>", "</td></tr>").unwrap_or_default();
    let screenshot = between(desc_row, "src=\"", "\"")
        .filter(|s| !s.contains("..") && !s.contains("://"))
        .map(|s| format!("{INDEX_URL}{s}"));
    let description = clean(strip_tags(desc_row).trim());

    // <td>By <a href="../authors/2375">Chong Wang</a>.</td>
    let by = between(after, "<td>By ", "</td>").unwrap_or_default();
    let author = clean(strip_tags(by).trim().trim_end_matches('.'));
    let date = between(after, "<td colspan=1 align=\"right\">", "</td>").unwrap_or_default().trim().to_string();

    Some(Item {
        source: Source::HpCalc,
        title: clean(strip_tags(title).trim()),
        author,
        description,
        category,
        date,
        download_url: format!("{INDEX_URL}{href}"),
        page_url: if details.is_empty() { INDEX_URL.to_string() } else { format!("{SITE}details/{details}") },
        screenshot_url: screenshot,
        extra: lang.to_uppercase(),
    })
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let (_, rest) = s.split_once(start)?;
    Some(rest.split_once(end)?.0)
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Decode the handful of HTML entities used on the site and collapse whitespace.
fn clean(s: &str) -> String {
    let s = s
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Excerpt of the real page (2026-12).
    const SAMPLE: &str = r##"<br>
<table width="100%" bgcolor="#000080" class="listing" cellspacing=0 cellpadding=1><tr><td>
<table border=0 width="100%" bgcolor="#e4e4e4" cellspacing=0 cellpadding=4>
<tr bgcolor="#cccccc"><td><b><a href="games/bejeweled.zip">Bejeweled 1.3</a></b>&nbsp;&nbsp;&nbsp;(<a href="../details/7768">details</a>)</td>
<td align="right" valign="top"><span class="calcprime" title="Prime">Prime</span> <span class="langeng" title="English">ENG</span> &nbsp;&nbsp;9 KB / 29 KB</td></tr>
<tr><td colspan=2><img align="right" src="games/sshots/bejeweled.png" width=320 height=240 alt="Screenshot">Clone of Bejeweled, where you must swap colored blocks in order to get three in a row of the same color to eliminate them.</td></tr>
<tr>
<td>By <a href="../authors/2375">Chong Wang</a>.</td>
<td colspan=1 align="right">2017-02-11</td></tr></table></td></tr></table>

<br>
<table width="100%" bgcolor="#000080" class="listing" cellspacing=0 cellpadding=1><tr><td>
<table border=0 width="100%" bgcolor="#e4e4e4" cellspacing=0 cellpadding=4>
<tr bgcolor="#cccccc"><td><b><a href="math/solver.zip">Solver &amp; Co</a></b>&nbsp;&nbsp;&nbsp;(<a href="../details/1">details</a>)</td>
<td align="right" valign="top"><span class="calcprime" title="Prime">Prime</span> <span class="langfre" title="French">FRE</span> 1 KB</td></tr>
<tr><td colspan=2>No screenshot here.</td></tr>
<tr>
<td>By <a href="../authors/1">A</a> and <a href="../authors/2">B</a>.</td>
<td colspan=1 align="right">2020-01-02</td></tr></table></td></tr></table>
<table class="listing"><tr><td><b><a href="../evil.zip">Bad</a></b></td></tr></table>"##;

    #[test]
    fn parses_entries() {
        let items = parse(SAMPLE);
        assert_eq!(items.len(), 2, "{items:#?}");
        let b = &items[0];
        assert_eq!(b.title, "Bejeweled 1.3");
        assert_eq!(b.author, "Chong Wang");
        assert_eq!(b.category, "games");
        assert_eq!(b.date, "2017-02-11");
        assert_eq!(b.extra, "ENG");
        assert_eq!(b.download_url, "https://www.hpcalc.org/prime/games/bejeweled.zip");
        assert_eq!(b.page_url, "https://www.hpcalc.org/details/7768");
        assert_eq!(b.screenshot_url.as_deref(), Some("https://www.hpcalc.org/prime/games/sshots/bejeweled.png"));
        assert!(b.description.starts_with("Clone of Bejeweled"));
        let s = &items[1];
        assert_eq!(s.title, "Solver & Co");
        assert_eq!(s.author, "A and B");
        assert_eq!(s.screenshot_url, None);
        assert_eq!(s.extra, "FRE");
    }
}
