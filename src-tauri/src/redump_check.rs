//! Checks the live Redump site with the app's own code, so it fails when the app would.
//! The "Redump check" workflow runs `live_redump_check` every night; it is ignored in
//! normal test runs. To run it by hand, downloads included:
//!
//! REDUMP_CHECK_DOWNLOADS=1 cargo test --lib live_redump_check -- --ignored --nocapture

use crate::dat_parser::parse_dat;
use crate::redump_download::{
    datfile_url, extra_url, fetch_with_timeout, head_dat_info, parse_content_disposition_filename,
    parse_systems_from_html, read_dat_download, ExtraKind, SystemNameSlug, BUNDLED_SYSTEMS_JSON,
    DOWNLOADS_URL, DOWNLOAD_TIMEOUT_MS, REDUMP_BASE, SCRAPE_TIMEOUT_MS,
};
use crate::types::DatVariant;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

/// What the downloads page looked like when the app was last updated for it: each
/// heading, the columns of the table under it, and the kinds of link in that table.
/// After a change, teach the app about it if needed, then update this and
/// `redumpSystems.json` (scripts/parse-redump-systems.mjs).
const KNOWN_SECTIONS: &[(&str, &[&str], &[&str])] = &[
    (
        "Downloads",
        &["System", "Version", "Downloads"],
        &["cues", "datfile", "decrypted", "extras", "sbi"],
    ),
    ("BIOS", &["System", "Version", "Downloads"], &["bios"]),
];

/// One small download of each kind. Another system stands in if this one stops offering it.
const DAT_SAMPLES: [(DatVariant, &str); 4] = [
    (DatVariant::Standard, "QIS"),
    (DatVariant::Extras, "AUDIO-CD"),
    (DatVariant::Decrypted, "PS3"),
    (DatVariant::Bios, "XBOX"),
];
const ARCHIVE_SAMPLES: [(ExtraKind, &str); 2] = [(ExtraKind::Cues, "QIS"), (ExtraKind::Sbi, "PSX")];

const RETRY_DELAYS_SECS: [u64; 2] = [30, 120];
const MAX_LISTED: usize = 25;

#[derive(Default)]
struct Section {
    columns: Vec<String>,
    /// Link paths by kind, the first part of the path: "/cues/PSX" is under "cues".
    links: BTreeMap<String, BTreeSet<String>>,
}

enum Problem {
    /// Redump answered, but not with what the app needs.
    Changed(String),
    /// Redump answered with an error (403 or 5xx). It may pass, unless the rest works.
    Failing(String),
    /// Redump could not be reached, or asked us to slow down.
    Unreachable(String),
}

#[derive(Default)]
struct Report {
    changes: Vec<String>,
    outages: Vec<String>,
}

impl Report {
    fn add(&mut self, problem: Problem) {
        match problem {
            Problem::Changed(text) => self.changes.push(text),
            Problem::Failing(text) | Problem::Unreachable(text) => self.outages.push(text),
        }
    }

    fn status(&self) -> &'static str {
        if !self.changes.is_empty() {
            "changed"
        } else if !self.outages.is_empty() {
            "unreachable"
        } else {
            "ok"
        }
    }

    /// Outages are left out when something changed: this becomes the text of the issue,
    /// which should only differ from one night to the next when the changes do.
    fn markdown(&self) -> String {
        let (title, items) = match self.status() {
            "ok" => return String::new(),
            "changed" => ("What changed", &self.changes),
            _ => ("Could not check", &self.outages),
        };
        format!("### {title}\n\n- {}\n\n", items.join("\n- "))
    }
}

/// Text from the site as inline code, so nothing in it can act as Markdown or a mention.
fn code(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c == '`' || c.is_control() { ' ' } else { c })
        .take(120)
        .collect();
    format!("`{}`", clean.trim())
}

fn code_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let items: Vec<_> = items.into_iter().map(code).collect();
    let mut out = items[..items.len().min(MAX_LISTED)].join(", ");
    if items.len() > MAX_LISTED {
        out.push_str(&format!(" and {} more", items.len() - MAX_LISTED));
    }
    out
}

fn plain_text(html: &str) -> String {
    let text = Regex::new(r"(?s)<[^>]+>").unwrap().replace_all(html, " ");
    let text = text.replace("&nbsp;", " ").replace("&amp;", "&");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Every heading on the page with the tables below it. Unlike the app's own parser this
/// keeps what it doesn't recognise, which is how something new gets noticed.
fn read_sections(html: &str) -> BTreeMap<String, Section> {
    let html = Regex::new(r"(?is)<!--.*?-->|<script\b.*?</script>").unwrap().replace_all(html, "");
    let block_re =
        Regex::new(r"(?is)<h[1-6]\b[^>]*>(.*?)</h[1-6]>|<table\b[^>]*>(.*?)</table>").unwrap();
    let column_re = Regex::new(r"(?is)<th\b[^>]*>(.*?)</th>").unwrap();
    let href_re = Regex::new(r#"(?i)href\s*=\s*["']([^"']+)["']"#).unwrap();

    let mut sections: BTreeMap<String, Section> = BTreeMap::new();
    let mut heading = "(no heading)".to_string();
    for block in block_re.captures_iter(&html) {
        if let Some(text) = block.get(1) {
            heading = plain_text(text.as_str());
            sections.entry(heading.clone()).or_default();
            continue;
        }
        let table = block.get(2).map_or("", |m| m.as_str());
        let section = sections.entry(heading.clone()).or_default();
        section.columns.extend(column_re.captures_iter(table).map(|c| plain_text(&c[1])));
        for link in href_re.captures_iter(table) {
            let path = link[1].strip_prefix(REDUMP_BASE).unwrap_or(&link[1]);
            let kind = match path.strip_prefix('/') {
                Some(rest) => rest.split('/').next().unwrap_or_default(),
                None => path,
            };
            section.links.entry(kind.to_string()).or_default().insert(path.to_string());
        }
    }
    sections
}

fn check_sections(sections: &BTreeMap<String, Section>, changes: &mut Vec<String>) {
    for name in sections.keys() {
        if !KNOWN_SECTIONS.iter().any(|(known, ..)| known == name) {
            changes.push(format!("New section on the downloads page: {}.", code(name)));
        }
    }

    let known_kinds: BTreeSet<&str> =
        KNOWN_SECTIONS.iter().flat_map(|(.., kinds)| kinds.iter().copied()).collect();
    for (kind, paths) in sections.values().flat_map(|section| &section.links) {
        if !known_kinds.contains(kind.as_str()) {
            changes.push(format!(
                "New kind of download the app doesn't know: {} ({}).",
                code(kind),
                code_list(paths.iter().map(String::as_str))
            ));
        }
    }

    for (name, columns, kinds) in KNOWN_SECTIONS {
        let Some(section) = sections.get(*name) else {
            changes.push(format!("Section {} is gone or was renamed.", code(name)));
            continue;
        };
        if section.columns != *columns {
            changes.push(format!(
                "Columns in {} changed from {} to {}.",
                code(name),
                code_list(columns.iter().copied()),
                if section.columns.is_empty() {
                    "none".to_string()
                } else {
                    code_list(section.columns.iter().map(String::as_str))
                }
            ));
        }
        for kind in *kinds {
            if !section.links.contains_key(*kind) {
                changes.push(format!("Section {} has no {} links any more.", code(name), code(kind)));
            }
        }
        for kind in section.links.keys() {
            if known_kinds.contains(kind.as_str()) && !kinds.contains(&kind.as_str()) {
                changes.push(format!("Section {} now has {} links.", code(name), code(kind)));
            }
        }
    }
}

/// The paths the app would download from for these systems.
fn app_paths(systems: &[SystemNameSlug]) -> BTreeSet<String> {
    let mut urls = Vec::new();
    for system in systems {
        let offered = DatVariant::ALL.into_iter().filter(|variant| system.offers(*variant));
        urls.extend(offered.map(|variant| datfile_url(&system.slug, variant)));
        if system.has_cues {
            urls.push(extra_url(&system.slug, ExtraKind::Cues));
        }
        if system.has_sbi {
            urls.push(extra_url(&system.slug, ExtraKind::Sbi));
        }
    }
    urls.iter().map(|url| url.replacen(REDUMP_BASE, "", 1)).collect()
}

fn check_systems(live: &[SystemNameSlug], known: &[SystemNameSlug], changes: &mut Vec<String>) {
    let find = |list: &[SystemNameSlug], slug: &str| list.iter().find(|s| s.slug == slug).cloned();
    let label = |system: &SystemNameSlug| format!("{} ({})", system.name, system.slug);

    let added: Vec<_> =
        live.iter().filter(|s| find(known, &s.slug).is_none()).map(label).collect();
    let removed: Vec<_> =
        known.iter().filter(|s| find(live, &s.slug).is_none()).map(label).collect();
    for (title, list) in [("New systems", added), ("Systems no longer listed", removed)] {
        if !list.is_empty() {
            let names = code_list(list.iter().map(String::as_str));
            changes.push(format!("{title} ({}): {names}.", list.len()));
        }
    }

    let mut renamed = Vec::new();
    let mut gained = Vec::new();
    let mut lost = Vec::new();
    for system in live {
        let Some(before) = find(known, &system.slug) else {
            continue;
        };
        if before.name != system.name {
            renamed.push(format!("{} to {}", before.name, system.name));
        }
        let now = app_paths(std::slice::from_ref(system));
        let then = app_paths(&[before]);
        gained.extend(now.difference(&then).cloned());
        lost.extend(then.difference(&now).cloned());
    }
    for (title, list) in [
        ("Renamed systems", renamed),
        ("New downloads for known systems", gained),
        ("Downloads no longer offered", lost),
    ] {
        if !list.is_empty() {
            let names = code_list(list.iter().map(String::as_str));
            changes.push(format!("{title} ({}): {names}.", list.len()));
        }
    }
}

/// Everything about the page that differs from what the app was built for.
fn check_page(html: &str, known: &[SystemNameSlug]) -> (Vec<SystemNameSlug>, Vec<String>) {
    let mut changes = Vec::new();
    let sections = read_sections(html);
    check_sections(&sections, &mut changes);

    let live = parse_systems_from_html(html);
    if live.is_empty() {
        changes.push("The app can't read any systems from the downloads page.".to_string());
        return (live, changes);
    }
    check_systems(&live, known, &mut changes);

    // Known kinds of link the app would not offer, e.g. a BIOS DAT without a main DAT.
    let reachable = app_paths(&live);
    let missed: Vec<&str> = KNOWN_SECTIONS
        .iter()
        .flat_map(|(.., kinds)| kinds.iter())
        .flat_map(|kind| sections.values().filter_map(move |section| section.links.get(*kind)))
        .flatten()
        .map(String::as_str)
        .filter(|path| !reachable.contains(*path))
        .collect();
    if !missed.is_empty() {
        changes.push(format!(
            "Downloads on the page that the app doesn't offer ({}): {}.",
            missed.len(),
            code_list(missed.iter().copied())
        ));
    }
    (live, changes)
}

struct Download {
    body: Vec<u8>,
    filename: Option<String>,
    content_type: String,
}

fn status_problem(url: &str, status: u16) -> Problem {
    let text = format!("{} answers HTTP {status}", code(url));
    match status {
        408 | 429 => Problem::Unreachable(text),
        403 | 500.. => Problem::Failing(text),
        _ => Problem::Changed(text),
    }
}

async fn fetch_once(client: &reqwest::Client, url: &str, timeout_ms: u64) -> Result<Download, Problem> {
    let unreachable = |error: String| Problem::Unreachable(format!("{}: {}", code(url), code(&error)));
    let response = fetch_with_timeout(client, reqwest::Method::GET, url, timeout_ms)
        .await
        .map_err(unreachable)?;
    let status = response.status().as_u16();
    if !response.status().is_success() {
        return Err(status_problem(url, status));
    }
    let header = |name| response.headers().get(name).and_then(|value| value.to_str().ok());
    let filename = parse_content_disposition_filename(header(reqwest::header::CONTENT_DISPOSITION));
    let content_type = header(reqwest::header::CONTENT_TYPE).unwrap_or("").to_string();
    let body = response.bytes().await.map_err(|e| unreachable(e.to_string()))?.to_vec();
    Ok(Download { body, filename, content_type })
}

/// Fetch `url`, waiting and trying again while Redump is failing or unreachable.
fn fetch(client: &reqwest::Client, url: &str, timeout_ms: u64) -> Result<Download, Problem> {
    let mut delays = RETRY_DELAYS_SECS.into_iter();
    loop {
        let result = tauri::async_runtime::block_on(fetch_once(client, url, timeout_ms));
        match (result, delays.next()) {
            (Err(Problem::Failing(error) | Problem::Unreachable(error)), Some(delay)) => {
                println!("{error}; trying again in {delay}s");
                std::thread::sleep(Duration::from_secs(delay));
            }
            (result, _) => return result,
        }
    }
}

/// The app finds updates by comparing the filename a HEAD request gives with the one
/// it downloaded, so both have to be there and agree.
fn check_update_probe(
    client: &reqwest::Client,
    slug: &str,
    variant: DatVariant,
    downloaded: Option<&str>,
) -> Result<(), String> {
    let probe = || match tauri::async_runtime::block_on(head_dat_info(client, slug, variant)) {
        Ok((Some(filename), _)) if Some(filename.as_str()) == downloaded => Ok(()),
        Ok((filename, _)) => Err(format!(
            "the update check sees the filename {filename:?} but the download has {downloaded:?}"
        )),
        Err(error) => Err(format!("the update check fails: {error}")),
    };
    probe().or_else(|_| {
        std::thread::sleep(Duration::from_secs(RETRY_DELAYS_SECS[0]));
        probe()
    })
}

fn check_dat(download: Download, slug: &str, variant: DatVariant) -> Result<String, String> {
    let filename = download.filename.as_deref();
    let (xml, _) = read_dat_download(download.body, filename, &download.content_type, slug)?;
    let parsed = parse_dat(&xml)?;
    if parsed.games.is_empty() {
        return Err("the app reads no entries from it".to_string());
    }
    if parsed.is_bios() != (variant == DatVariant::Bios) {
        return Err(format!("the app misjudges whether {} is a BIOS DAT", parsed.header.name));
    }
    if variant == DatVariant::Standard && parsed.games.iter().all(|game| game.regions.is_empty()) {
        return Err("the app finds no regions in it".to_string());
    }
    Ok(format!("{} entries", parsed.games.len()))
}

fn check_archive(download: Download) -> Result<String, String> {
    let archive = zip::ZipArchive::new(Cursor::new(download.body)).map_err(|e| e.to_string())?;
    match archive.len() {
        0 => Err("the ZIP is empty".to_string()),
        count => Ok(format!("{count} files")),
    }
}

fn check_downloads(client: &reqwest::Client, live: &[SystemNameSlug], report: &mut Report) {
    // A kind nobody offers any more is already reported by the page check.
    let pick = |preferred: &str, offers: &dyn Fn(&SystemNameSlug) -> bool| {
        let mut offering = live.iter().filter(|system| offers(system));
        let first = offering.clone().next();
        offering.find(|system| system.slug == preferred).or(first).map(|system| system.slug.clone())
    };

    type Check<'a> = Box<dyn Fn(Download) -> Result<String, String> + 'a>;
    let mut samples: Vec<(String, Check)> = Vec::new();
    for (variant, preferred) in DAT_SAMPLES {
        if let Some(slug) = pick(preferred, &|system| system.offers(variant)) {
            let url = datfile_url(&slug, variant);
            let check = move |download: Download| {
                check_update_probe(client, &slug, variant, download.filename.as_deref())?;
                check_dat(download, &slug, variant)
            };
            samples.push((url, Box::new(check)));
        }
    }
    for (kind, preferred) in ARCHIVE_SAMPLES {
        let offers = |system: &SystemNameSlug| match kind {
            ExtraKind::Cues => system.has_cues,
            ExtraKind::Sbi => system.has_sbi,
        };
        if let Some(slug) = pick(preferred, &offers) {
            samples.push((extra_url(&slug, kind), Box::new(check_archive)));
        }
    }

    let mut any_worked = false;
    let mut failing = Vec::new();
    for (url, check) in samples {
        std::thread::sleep(Duration::from_secs(1));
        match fetch(client, &url, DOWNLOAD_TIMEOUT_MS) {
            Ok(download) => match check(download) {
                Ok(summary) => {
                    any_worked = true;
                    println!("{url}: {summary}");
                }
                Err(error) => {
                    let text = format!("Download {} is broken: {}.", code(&url), code(&error));
                    report.changes.push(text);
                }
            },
            Err(Problem::Failing(text)) => failing.push(text),
            Err(Problem::Changed(text)) => report.add(Problem::Changed(text)),
            // Each attempt may hang for minutes, so don't put the others through it too.
            Err(Problem::Unreachable(text)) => {
                report.add(Problem::Unreachable(format!("{text}; other downloads were skipped")));
                break;
            }
        }
    }
    settle_failing(failing, any_worked, report);
}

/// Downloads that keep failing while others work are broken, not an outage.
fn settle_failing(failing: Vec<String>, any_worked: bool, report: &mut Report) {
    for text in failing {
        report.add(if any_worked {
            Problem::Changed(format!("{text}, while other downloads work."))
        } else {
            Problem::Failing(text)
        });
    }
}

#[test]
#[ignore = "contacts redump.info; run by the Redump check workflow"]
fn live_redump_check() {
    let client = reqwest::Client::builder()
        .user_agent("RedumpDATFilter-check (+https://github.com/scdemanett/redump-dat-filter)")
        .build()
        .unwrap();
    let known: Vec<SystemNameSlug> = serde_json::from_str(BUNDLED_SYSTEMS_JSON).unwrap();
    let with_downloads = std::env::var("REDUMP_CHECK_DOWNLOADS").is_ok_and(|value| value == "1");

    let mut report = Report::default();
    match fetch(&client, DOWNLOADS_URL, SCRAPE_TIMEOUT_MS) {
        Ok(page) => {
            let (live, changes) = check_page(&String::from_utf8_lossy(&page.body), &known);
            println!("{} systems on the downloads page", live.len());
            report.changes = changes;
            if with_downloads {
                check_downloads(&client, &live, &mut report);
            }
        }
        Err(problem) => report.add(problem),
    }

    println!("Result: {}\n\n{}", report.status(), report.markdown());
    for outage in &report.outages {
        println!("Could not check: {outage}");
    }
    if let Ok(dir) = std::env::var("REDUMP_CHECK_DIR") {
        std::fs::write(Path::new(&dir).join("report.md"), report.markdown()).unwrap();
        std::fs::write(Path::new(&dir).join("status"), report.status()).unwrap();
    }
    assert_eq!(report.status(), "ok");
}

mod tests {
    use super::*;

    const PAGE: &str = r#"
        <h3>Downloads</h3>
        <table><tr><th>System</th><th>Version</th><th>Downloads</th></tr>
          <tr><td>Sony PlayStation 2</td><td></td><td>
            <a href="/datfile/PS2">Datfile</a> <a href="/cues/PS2">Cuesheets</a></td></tr>
          <tr><td>Sony PlayStation 3</td><td></td><td>
            <a href="/datfile/PS3">Datfile</a> <a href="/decrypted/PS3">Decrypted</a>
            <a href="/extras/PS3">Extras</a> <a href="/sbi/PS3">SBI</a></td></tr>
        </table>
        <h4>BIOS</h4>
        <table><tr><th>System</th><th>Version</th><th>Downloads</th></tr>
          <tr><td>Sony PlayStation 2</td><td></td><td><a href="/bios/PS2">Datfile</a></td></tr>
        </table>"#;

    fn changes(html: &str) -> Vec<String> {
        check_page(html, &parse_systems_from_html(PAGE)).1
    }

    /// The page with one edit yields exactly these changes, matched by their text.
    fn assert_changes(from: &str, to: &str, expected: &[&str]) {
        assert!(PAGE.contains(from), "{from}");
        let found = changes(&PAGE.replacen(from, to, 1));
        assert_eq!(found.len(), expected.len(), "{found:#?}");
        for text in expected {
            assert!(found.iter().any(|change| change.contains(text)), "{text}: {found:#?}");
        }
    }

    #[test]
    fn an_unchanged_page_reports_nothing() {
        assert_eq!(changes(PAGE), Vec::<String>::new());
    }

    #[test]
    fn page_changes_are_reported() {
        assert_changes("<h4>BIOS</h4>", "<h4>Firmware</h4>", &[
            "New section on the downloads page: `Firmware`",
            "Section `BIOS` is gone",
        ]);
        assert_changes("<h4>BIOS</h4>", "<h4>Keys</h4><p>soon</p><h4>BIOS</h4>", &["New section"]);
        assert_changes("<th>Version</th>", "<th>Version</th><th>Size</th>", &["Columns in"]);
        assert_changes(
            r#"<a href="/cues/PS2">"#,
            r#"<a href="/keys/PS2">Keys</a> <a href="/cues/PS2">"#,
            &["New kind of download the app doesn't know: `keys` (`/keys/PS2`)"],
        );
    }

    #[test]
    fn system_changes_are_reported() {
        assert_changes("<td>Sony PlayStation 3</td>", "<td>PS3</td>", &["Renamed systems (1)"]);
        assert_changes(
            r#"<a href="/cues/PS2">"#,
            r#"<a href="/sbi/PS2">SBI</a> <a href="/cues/PS2">"#,
            &["New downloads for known systems (1): `/sbi/PS2`"],
        );
        assert_changes("/bios/PS2", "/bios/PSP", &[
            "Downloads no longer offered (1): `/bios/PS2`",
            "the app doesn't offer (1): `/bios/PSP`",
        ]);
        assert_changes("/datfile/PS3", "/datfile/PSX", &[
            "New systems (1): `Sony PlayStation 3 (PSX)`",
            "Systems no longer listed (1): `Sony PlayStation 3 (PS3)`",
            "the app doesn't offer (3)",
        ]);
    }

    #[test]
    fn a_page_the_app_cannot_read_is_reported() {
        let found = changes("<html><h3>Downloads</h3><div>moved</div></html>");
        assert!(found.iter().any(|change| change.contains("can't read any systems")), "{found:#?}");
    }

    #[test]
    fn site_text_cannot_break_out_of_the_report() {
        assert_eq!(code("a`b\n@someone"), "`a b @someone`");
        let many: Vec<_> = (0..30).map(|n| n.to_string()).collect();
        assert!(code_list(many.iter().map(String::as_str)).ends_with("and 5 more"));
    }

    #[test]
    fn outages_are_kept_apart_from_changes() {
        assert!(matches!(status_problem("u", 503), Problem::Failing(_)));
        assert!(matches!(status_problem("u", 429), Problem::Unreachable(_)));
        assert!(matches!(status_problem("u", 404), Problem::Changed(_)));

        let mut report = Report::default();
        assert_eq!(report.status(), "ok");
        report.add(Problem::Unreachable("down".into()));
        assert_eq!(report.status(), "unreachable");
        report.add(Problem::Changed("new".into()));
        assert_eq!(report.status(), "changed");
        assert_eq!(report.markdown(), "### What changed\n\n- new\n\n");
    }

    #[test]
    fn a_download_failing_on_its_own_is_a_change() {
        for (any_worked, status) in [(true, "changed"), (false, "unreachable")] {
            let mut report = Report::default();
            settle_failing(vec!["`/bios/XBOX` answers HTTP 403".into()], any_worked, &mut report);
            assert_eq!(report.status(), status);
        }
    }
}
