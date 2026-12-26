//! Local, inert installed-version highlights. The former historical browser
//! remains test-only so parser and offline-render regressions can still run.
use super::Palette;
#[cfg(test)]
use crate::update_state::{Status as UpdateStatus, REPO};
use eframe::egui::{self, *};
use std::sync::Arc;
#[cfg(test)]
use std::{
    collections::{BTreeSet, HashSet},
    io::Read,
    sync::Mutex,
    time::Duration,
};

const INSTALLED: &str = env!("CARGO_PKG_VERSION");
const BUNDLED: &str = include_str!("../CHANGELOG.md");
#[cfg(test)]
const HISTORY_LIMIT: usize = 12;
#[cfg(test)]
const NOTES_PER_PAGE: usize = 24;
#[cfg(test)]
const MAX_RESPONSE: u64 = 1_048_576;
const MAX_NOTE_CHARS: usize = 32_000;
const MAX_NOTE_LINES: usize = 800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Category {
    Features,
    Improvements,
    Fixes,
    KnownIssues,
    Other,
}
#[cfg(test)]
impl Category {
    const ALL: [Self; 5] = [
        Self::Features,
        Self::Improvements,
        Self::Fixes,
        Self::KnownIssues,
        Self::Other,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Features => "Features",
            Self::Improvements => "Improvements",
            Self::Fixes => "Fixes",
            Self::KnownIssues => "Known issues",
            Self::Other => "Other",
        }
    }
}

fn section_category(title: &str) -> Category {
    let lower = title.to_lowercase();
    if lower.contains("known issue")
        || lower.contains("limitation")
        || lower.contains("compatibility issue")
    {
        Category::KnownIssues
    } else if lower.contains("fix")
        || lower.contains("bug")
        || lower.contains("stability")
        || lower.contains("security")
    {
        Category::Fixes
    } else if lower.contains("improvement")
        || lower.contains("enhancement")
        || lower.contains("changed")
        || lower.contains("performance")
    {
        Category::Improvements
    } else if lower.contains("feature") || lower.contains("added") || lower.starts_with("new") {
        Category::Features
    } else {
        Category::Other
    }
}

fn entry_category(section: Category, text: &str) -> Category {
    // Known limitations and fix sections retain their explicit editorial
    // classification. In other sections recognize common changelog verbs.
    if matches!(section, Category::KnownIssues | Category::Fixes) {
        return section;
    }
    let lower = text
        .trim_start_matches(|c: char| matches!(c, '*' | '_' | '`'))
        .to_lowercase();
    if ["added ", "introduced ", "new ", "enabled ", "implemented "]
        .iter()
        .any(|&s| lower.starts_with(s))
    {
        Category::Features
    } else if [
        "fixed ",
        "resolved ",
        "corrected ",
        "addressed ",
        "prevented ",
    ]
    .iter()
    .any(|&s| lower.starts_with(s))
    {
        Category::Fixes
    } else if [
        "improved ",
        "updated ",
        "redesigned ",
        "refined ",
        "optimized ",
        "enhanced ",
        "strengthened ",
    ]
    .iter()
    .any(|&s| lower.starts_with(s))
    {
        Category::Improvements
    } else {
        section
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum NoteKind {
    Paragraph,
    Bullet,
    Numbered(String),
    Code,
    Quote,
}
#[derive(Clone, Debug)]
struct NoteLine {
    kind: NoteKind,
    text: String,
    #[cfg_attr(not(test), allow(dead_code))]
    category: Category,
}
#[derive(Clone, Debug)]
struct Section {
    title: String,
    category: Category,
    lines: Vec<NoteLine>,
}
impl Section {
    fn new(title: &str) -> Self {
        Self {
            title: title.to_owned(),
            category: section_category(title),
            lines: Vec::new(),
        }
    }
}
#[derive(Clone, Debug)]
struct Document {
    version: String,
    #[cfg_attr(not(test), allow(dead_code))]
    date: Option<String>,
    #[cfg_attr(not(test), allow(dead_code))]
    raw: String,
    sections: Vec<Section>,
    limited: bool,
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let s = line.trim();
    let count = s.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&count) && s.as_bytes().get(count) == Some(&b' ') {
        let title = s[count + 1..].trim().trim_end_matches('#').trim();
        if !title.is_empty() {
            return Some((count, title));
        }
    }
    None
}
fn fence(line: &str) -> Option<&'static str> {
    let s = line.trim_start();
    if s.starts_with("```") {
        Some("```")
    } else if s.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}
fn list_line(line: &str) -> (NoteKind, &str) {
    let s = line.trim();
    if let Some(text) = s
        .strip_prefix("- ")
        .or_else(|| s.strip_prefix("* "))
        .or_else(|| s.strip_prefix("+ "))
    {
        return (NoteKind::Bullet, text);
    }
    let count = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if count > 0 && count <= 6 {
        if s[count..].starts_with(". ") || s[count..].starts_with(") ") {
            return (
                NoteKind::Numbered(format!("{}.", &s[..count])),
                &s[count + 2..],
            );
        }
    }
    if let Some(text) = s.strip_prefix("> ") {
        return (NoteKind::Quote, text);
    }
    (NoteKind::Paragraph, s)
}
fn parse_sections(raw: &str) -> Vec<Section> {
    let mut result = Vec::new();
    let mut current = Section::new("Release overview");
    let mut fenced = None;
    for line in raw.lines().take(MAX_NOTE_LINES) {
        if let Some(marker) = fence(line) {
            match fenced {
                None => {
                    fenced = Some(marker);
                    continue;
                }
                Some(open) if open == marker && line.trim() == marker => {
                    fenced = None;
                    continue;
                }
                _ => {}
            }
        }
        if fenced.is_some() {
            current.lines.push(NoteLine {
                kind: NoteKind::Code,
                text: line.to_owned(),
                category: current.category,
            });
            continue;
        }
        if let Some((_, title)) = heading(line) {
            if !current.lines.is_empty() {
                result.push(current);
            }
            current = Section::new(title);
            continue;
        }
        if line.trim().is_empty() || matches!(line.trim(), "---" | "***" | "___") {
            continue;
        }
        let (kind, text) = list_line(line);
        current.lines.push(NoteLine {
            kind,
            text: text.to_owned(),
            category: entry_category(current.category, text),
        });
    }
    if !current.lines.is_empty() {
        result.push(current);
    }
    result
}

fn date_only(raw: &str) -> Option<String> {
    let d = raw.get(..10)?;
    let b = d.as_bytes();
    if b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, &c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return None;
    }
    let year = d[..4].parse::<u32>().ok()?;
    let month = d[5..7].parse::<u32>().ok()?;
    let day = d[8..].parse::<u32>().ok()?;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => return None,
    };
    (year > 0 && day > 0 && day <= days).then(|| d.to_owned())
}
fn stable_version(tag: &str) -> Option<semver::Version> {
    let parsed = semver::Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
    (parsed.pre.is_empty() && parsed.build.is_empty()).then_some(parsed)
}
/// Accept common version headings: `## [1.2.3] - 2026-01-01`,
/// `# v1.2.3`, or `## Version 1.2.3`. Ordinary section headings aren't versions.
fn version_heading(line: &str) -> Option<(String, Option<String>)> {
    let (level, title) = heading(line)?;
    if level > 2 {
        return None;
    }
    let title = title
        .strip_prefix("Version ")
        .or_else(|| title.strip_prefix("version "))
        .unwrap_or(title);
    let mut words = title.split_whitespace();
    let first = words.next()?.trim_matches(|c| c == '[' || c == ']');
    let version = stable_version(first)?.to_string();
    let date = words
        .find_map(|w| date_only(w.trim_matches(|c| c == '(' || c == ')' || c == '[' || c == ']')));
    Some((version, date))
}
fn document(version: &str, date: Option<String>, notes: &str) -> Arc<Document> {
    let raw: String = notes.chars().take(MAX_NOTE_CHARS).collect();
    let limited = raw.len() < notes.len() || raw.lines().count() > MAX_NOTE_LINES;
    let sections = parse_sections(&raw);
    Arc::new(Document {
        version: version.to_owned(),
        date,
        raw,
        sections,
        limited,
    })
}
/// Unversioned bundled changelogs describe the installed version. If the
/// author supplies historical version headings, preserve the separate entries.
fn bundled_documents(notes: &str, installed: &str) -> Vec<Arc<Document>> {
    let mut docs = Vec::new();
    let mut active: Option<(String, Option<String>)> = None;
    let mut buffer = String::new();
    let mut fenced = None;
    for line in notes.lines() {
        if let Some(marker) = fence(line) {
            match fenced {
                None => fenced = Some(marker),
                Some(open) if open == marker && line.trim() == marker => fenced = None,
                _ => {}
            }
            buffer.push_str(line);
            buffer.push('\n');
            continue;
        }
        if fenced.is_none() {
            if let Some(next) = version_heading(line) {
                if let Some((v, d)) = active.take() {
                    docs.push(document(&v, d, &buffer));
                }
                active = Some(next);
                buffer.clear();
                continue;
            }
        }
        buffer.push_str(line);
        buffer.push('\n');
    }
    if let Some((v, d)) = active {
        docs.push(document(&v, d, &buffer));
    } else if docs.is_empty() {
        docs.push(document(installed, None, notes));
    }
    docs
}

#[derive(Clone, Debug)]
#[cfg(test)]
enum History {
    Idle,
    Loading,
    Ready(Arc<Vec<Arc<Document>>>),
    Failed(String),
}
#[cfg(test)]
type HistoryHandle = Arc<Mutex<History>>;
#[cfg(test)]
fn history_snapshot(history: &HistoryHandle) -> History {
    history.lock().unwrap_or_else(|p| p.into_inner()).clone()
}
#[cfg(test)]
fn set_history(history: &HistoryHandle, state: History) {
    *history.lock().unwrap_or_else(|p| p.into_inner()) = state;
}

/// Display-only metadata. No installer assets, links or actions are retained.
/// Drafts, pre-releases and non-semver tags are ignored.
#[cfg(test)]
fn parse_history(json: &serde_json::Value) -> Vec<Arc<Document>> {
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    if let Some(items) = json.as_array() {
        for item in items.iter().take(HISTORY_LIMIT) {
            if item["draft"].as_bool() != Some(false) || item["prerelease"].as_bool() != Some(false)
            {
                continue;
            }
            let Some(v) = item["tag_name"].as_str().and_then(stable_version) else {
                continue;
            };
            if !seen.insert(v.clone()) {
                continue;
            }
            let date = item["published_at"].as_str().and_then(date_only);
            let notes = item["body"].as_str().unwrap_or_default();
            rows.push((v.clone(), document(&v.to_string(), date, notes)));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    rows.into_iter().map(|(_, row)| row).collect()
}

#[cfg(test)]
fn fetch_history() -> Result<Vec<Arc<Document>>, String> {
    if REPO.is_empty() {
        return Err("No GitHub repository is configured.".into());
    }
    // REPO is compile-time validated by update_state. No user-provided URLs,
    // no redirects, no credentials, bounded response and short timeout.
    let client = reqwest::blocking::Client::builder()
        .user_agent(concat!("DesktopUI/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "Could not initialize release history.".to_owned())?;
    let response = client
        .get(format!(
            "https://api.github.com/repos/{REPO}/releases?per_page={HISTORY_LIMIT}"
        ))
        .send()
        .map_err(|_| "Couldn't reach GitHub. Check your connection and retry.".to_owned())?;
    if !response.status().is_success() {
        return Err(format!(
            "GitHub returned HTTP {}. Try again later.",
            response.status().as_u16()
        ));
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Couldn't read the release history.".to_owned())?;
    if bytes.len() as u64 > MAX_RESPONSE {
        return Err("Release history exceeded the safe size limit.".into());
    }
    let json: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|_| "GitHub returned invalid release history.".to_owned())?;
    if !json.is_array() {
        return Err("GitHub returned unexpected release metadata.".into());
    }
    Ok(parse_history(&json))
}

#[cfg(test)]
fn start_history(history: &HistoryHandle, ctx: &Context) {
    // Only called from an explicit button click. One request per browser at a
    // time; results are never supplied to updater::check or installation.
    {
        let mut state = history.lock().unwrap_or_else(|p| p.into_inner());
        if matches!(&*state, History::Loading) {
            return;
        }
        *state = History::Loading;
    }
    let shared = Arc::clone(history);
    let ctx = ctx.clone();
    if std::thread::Builder::new()
        .name("desktopui-release-history".into())
        .spawn(move || {
            let outcome = match fetch_history() {
                Ok(rows) => History::Ready(Arc::new(rows)),
                Err(message) => History::Failed(message),
            };
            set_history(&shared, outcome);
            ctx.request_repaint();
        })
        .is_err()
    {
        set_history(
            history,
            History::Failed("Couldn't start the history request.".into()),
        );
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg(test)]
enum Source {
    #[default]
    Installed,
    Available,
    History,
}
#[derive(Clone)]
#[cfg(test)]
struct BrowserState {
    source: Source,
    query: String,
    category: Option<Category>,
    collapsed: BTreeSet<(u8, String, usize)>,
    selected_history: Option<String>,
    local: Arc<Vec<Arc<Document>>>,
    available: Option<Arc<Document>>,
    history: HistoryHandle,
    copied_until: f64,
    notes_page: usize,
    page_document: Option<Arc<Document>>,
}
#[cfg(test)]
impl Default for BrowserState {
    fn default() -> Self {
        Self {
            source: Source::Installed,
            query: String::new(),
            category: None,
            collapsed: BTreeSet::new(),
            selected_history: None,
            local: Arc::new(bundled_documents(BUNDLED, INSTALLED)),
            available: None,
            history: Arc::new(Mutex::new(History::Idle)),
            copied_until: -1.0,
            notes_page: 0,
            page_document: None,
        }
    }
}
#[cfg(test)]
impl BrowserState {
    fn key(&self, version: &str, index: usize) -> (u8, String, usize) {
        (self.source as u8, version.to_owned(), index)
    }
}

#[cfg(test)]
fn matches_line(
    section: &Section,
    line: &NoteLine,
    filter: Option<Category>,
    terms: &[String],
) -> bool {
    if filter.is_some_and(|c| c != line.category) {
        return false;
    }
    if terms.is_empty() {
        return true;
    }
    let haystack = format!("{} {}", section.title, line.text).to_lowercase();
    terms.iter().all(|t| haystack.contains(t))
}
#[cfg(test)]
fn search_terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .take(12)
        .map(str::to_lowercase)
        .collect()
}

// A small, inert Markdown subset. No HTML evaluation, network requests,
// images, executable links, or raw clipboard operations during rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Inline {
    Plain,
    Strong,
    Emphasis,
    Code,
    Strike,
    Link,
}
fn inline_parts(text: &str) -> Vec<(Inline, String)> {
    let mut result = Vec::new();
    let mut rest = text;
    while !rest.is_empty() && result.len() < 256 {
        let mut matched = false;
        if let Some(after) = rest.strip_prefix("![").or_else(|| rest.strip_prefix('[')) {
            if let Some((label, target)) = after.split_once("](") {
                if let Some((url, tail)) = target.split_once(')') {
                    // Display link data as literal text, never as an action.
                    result.push((Inline::Link, format!("{label} ({url})")));
                    rest = tail;
                    matched = true;
                }
            }
        }
        if matched {
            continue;
        }
        for (marker, style) in [
            ("**", Inline::Strong),
            ("__", Inline::Strong),
            ("~~", Inline::Strike),
            ("`", Inline::Code),
            ("*", Inline::Emphasis),
            ("_", Inline::Emphasis),
        ] {
            if let Some(after) = rest.strip_prefix(marker) {
                if let Some((inside, tail)) = after.split_once(marker) {
                    if !inside.is_empty() {
                        result.push((style, inside.to_owned()));
                        rest = tail;
                        matched = true;
                        break;
                    }
                }
            }
        }
        if matched {
            continue;
        }
        let first_len = rest.chars().next().map(char::len_utf8).unwrap_or(0);
        let end = rest[first_len..]
            .char_indices()
            .find(|(_, c)| matches!(*c, '!' | '[' | '*' | '_' | '~' | '`'))
            .map_or(rest.len(), |(i, _)| first_len + i);
        result.push((Inline::Plain, rest[..end].to_owned()));
        rest = &rest[end..];
    }
    if !rest.is_empty() {
        result.push((Inline::Plain, rest.to_owned()));
    }
    result
}
fn note_job(text: &str, p: Palette, code: bool) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let parts = if code {
        vec![(Inline::Code, text.to_owned())]
    } else {
        inline_parts(text)
    };
    for (kind, part) in parts {
        let mut format = egui::text::TextFormat {
            font_id: FontId::proportional(15.0),
            color: p.text,
            ..Default::default()
        };
        match kind {
            Inline::Plain => {}
            Inline::Strong => {
                format.font_id = FontId::proportional(15.5);
            }
            Inline::Emphasis => format.italics = true,
            Inline::Code => {
                format.font_id = FontId::monospace(14.0);
                format.background = p.panel;
            }
            Inline::Strike => format.strikethrough = Stroke::new(1.0_f32, p.muted),
            Inline::Link => {
                format.color = p.muted;
            }
        }
        job.append(&part, 0.0, format);
    }
    job
}
fn note_row(ui: &mut Ui, p: Palette, line: &NoteLine) {
    let marker = match &line.kind {
        NoteKind::Bullet => Some("•"),
        NoteKind::Numbered(n) => Some(n.as_str()),
        NoteKind::Quote => Some("│"),
        _ => None,
    };
    if let Some(marker) = marker {
        ui.horizontal_top(|ui| {
            ui.label(RichText::new(marker).color(p.muted));
            ui.add(Label::new(note_job(&line.text, p, false)).wrap());
        });
    } else {
        ui.add(Label::new(note_job(&line.text, p, line.kind == NoteKind::Code)).wrap());
    }
}

#[cfg(test)]
fn history_documents(
    local: &[Arc<Document>],
    remote: Option<&[Arc<Document>]>,
) -> Vec<Arc<Document>> {
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    // Remote publication data wins for the history view; bundled notes stay
    // authoritative in the installed tab and remain available offline.
    for doc in remote.unwrap_or(&[]).iter().chain(local.iter()) {
        if seen.insert(doc.version.clone()) {
            rows.push(Arc::clone(doc));
        }
    }
    rows.sort_by(|a, b| stable_version(&b.version).cmp(&stable_version(&a.version)));
    rows
}
#[cfg(test)]
fn find_date<'a>(doc: &'a Document, history: &'a History) -> Option<&'a str> {
    if let History::Ready(rows) = history {
        if let Some(date) = rows
            .iter()
            .find(|r| r.version == doc.version)
            .and_then(|r| r.date.as_deref())
        {
            return Some(date);
        }
    }
    doc.date.as_deref()
}

#[cfg(test)]
fn history_picker(
    ui: &mut Ui,
    p: Palette,
    state: &mut BrowserState,
    history: &History,
) -> Option<Arc<Document>> {
    ui.horizontal_wrapped(|ui| match history {
        History::Loading => {
            ui.spinner();
            ui.label("Loading GitHub history…");
        }
        History::Idle => {
            if ui
                .add_enabled(!REPO.is_empty(), Button::new("Load GitHub history"))
                .clicked()
            {
                start_history(&state.history, ui.ctx());
            }
        }
        History::Ready(_) | History::Failed(_) => {
            if ui
                .add_enabled(!REPO.is_empty(), Button::new("Refresh history"))
                .clicked()
            {
                start_history(&state.history, ui.ctx());
            }
        }
    });
    if let History::Failed(message) = history {
        ui.add(Label::new(RichText::new(message).color(p.danger)).wrap());
    }
    if matches!(history, History::Idle) {
        ui.add(Label::new(RichText::new("Bundled versions are available offline. Load up to 12 recent GitHub release entries to see published dates.").small().color(p.muted)).wrap());
    }
    let remote = if let History::Ready(rows) = history {
        Some(rows.as_slice())
    } else {
        None
    };
    let docs = history_documents(&state.local, remote);
    if docs.is_empty() {
        ui.label(RichText::new("No release history is available.").color(p.muted));
        return None;
    }
    if !docs
        .iter()
        .any(|doc| state.selected_history.as_deref() == Some(doc.version.as_str()))
    {
        state.selected_history = Some(docs[0].version.clone());
    }
    let selected = state.selected_history.as_deref().unwrap_or_default();
    ComboBox::from_id_salt("release-history-picker")
        .selected_text(
            docs.iter()
                .find(|d| d.version == selected)
                .map(|d| {
                    if let Some(date) = d.date.as_deref() {
                        format!("{} · {date}", d.version)
                    } else {
                        d.version.clone()
                    }
                })
                .unwrap_or_default(),
        )
        .width(ui.available_width().min(320.0))
        .show_ui(ui, |ui| {
            for doc in &docs {
                let title = if let Some(date) = doc.date.as_deref() {
                    format!("{} · {date}", doc.version)
                } else {
                    doc.version.clone()
                };
                ui.selectable_value(
                    &mut state.selected_history,
                    Some(doc.version.clone()),
                    title,
                );
            }
        });
    docs.into_iter()
        .find(|d| state.selected_history.as_deref() == Some(d.version.as_str()))
}

#[cfg(test)]
fn render_document(
    ui: &mut Ui,
    p: Palette,
    state: &mut BrowserState,
    doc: &Document,
    history: &History,
) {
    Frame::none()
        .fill(p.tile)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(12.)
        .inner_margin(14.)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("Version {}", doc.version))
                        .size(21.)
                        .strong()
                        .color(p.text),
                );
                let source = match state.source {
                    Source::Installed => "Installed",
                    Source::Available => "Available update",
                    Source::History => "Release history",
                };
                ui.label(RichText::new(source).size(13.0).color(p.muted));
            });
            if let Some(date) = find_date(doc, history) {
                ui.label(
                    RichText::new(format!("Published {date}"))
                        .small()
                        .color(p.muted),
                );
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Publication date unavailable")
                            .small()
                            .color(p.muted),
                    );
                    match history {
                        History::Idle | History::Failed(_) if !REPO.is_empty() => {
                            if ui
                                .small_button(if matches!(history, History::Failed(_)) {
                                    "Retry dates"
                                } else {
                                    "Load release dates"
                                })
                                .clicked()
                            {
                                start_history(&state.history, ui.ctx());
                            }
                        }
                        History::Loading => {
                            ui.spinner();
                        }
                        _ => {}
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!doc.raw.is_empty(), Button::new("Copy Markdown"))
                    .clicked()
                {
                    ui.output_mut(|o| o.copied_text = doc.raw.clone());
                    state.copied_until = ui.input(|i| i.time) + 2.0;
                    ui.ctx().request_repaint_after(Duration::from_secs(2));
                }
                if ui.input(|i| i.time) < state.copied_until {
                    ui.label(RichText::new("Copied").small().color(p.accent));
                }
            });
        });
    if doc.limited {
        ui.add(
            Label::new(
                RichText::new("Notes were limited to a safe display size.")
                    .small()
                    .color(p.muted),
            )
            .wrap(),
        );
    }
    if doc.sections.is_empty() {
        ui.label(RichText::new("No release notes were provided.").color(p.muted));
        return;
    }
    ui.add_space(2.);
    let response = ui.add(
        TextEdit::singleline(&mut state.query)
            .hint_text(RichText::new("Search release notes").color(p.muted))
            .char_limit(200)
            .desired_width(ui.available_width()),
    );
    let mut filter_changed = response.changed();
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Filter").color(p.muted));
        ComboBox::from_id_salt("release-note-category")
            .selected_text(state.category.map_or("All changes", Category::label))
            .show_ui(ui, |ui| {
                filter_changed |= ui
                    .selectable_value(&mut state.category, None, "All changes")
                    .changed();
                for category in Category::ALL {
                    filter_changed |= ui
                        .selectable_value(&mut state.category, Some(category), category.label())
                        .changed();
                }
            });
    });
    let terms = search_terms(&state.query);
    let mut visible = Vec::new();
    for (index, section) in doc.sections.iter().enumerate() {
        let lines: Vec<_> = section
            .lines
            .iter()
            .filter(|line| matches_line(section, line, state.category, &terms))
            .collect();
        if !lines.is_empty() {
            visible.push((index, section, lines));
        }
    }
    let matching: usize = visible.iter().map(|(_, _, lines)| lines.len()).sum();
    if filter_changed {
        state.notes_page = 0;
        // Make matching results visible immediately; manual collapse still works
        // after filtering. Do not change the other versions' collapse state.
        for (index, _, _) in &visible {
            let key = state.key(&doc.version, *index);
            state.collapsed.remove(&key);
        }
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("{matching} matching entries"))
                .small()
                .color(p.muted),
        );
        if ui
            .add_enabled(!visible.is_empty(), Button::new("Expand all"))
            .clicked()
        {
            for (index, _, _) in &visible {
                let key = state.key(&doc.version, *index);
                state.collapsed.remove(&key);
            }
        }
        if ui
            .add_enabled(!visible.is_empty(), Button::new("Collapse all"))
            .clicked()
        {
            for (index, _, _) in &visible {
                let key = state.key(&doc.version, *index);
                state.collapsed.insert(key);
            }
        }
        if (!state.query.is_empty() || state.category.is_some())
            && ui.small_button("Clear filters").clicked()
        {
            state.notes_page = 0;
            state.query.clear();
            state.category = None;
            for index in 0..doc.sections.len() {
                let key = state.key(&doc.version, index);
                state.collapsed.remove(&key);
            }
            ui.ctx().request_repaint();
        }
    });
    if matching == 0 {
        ui.label(RichText::new("No notes match your search or category.").color(p.muted));
        return;
    }
    // Bound the number of expensive wrapped text layouts per frame.
    let pages = matching.div_ceil(NOTES_PER_PAGE);
    state.notes_page = state.notes_page.min(pages - 1);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(state.notes_page > 0, Button::new("Previous"))
            .clicked()
        {
            state.notes_page -= 1;
        }
        ui.label(format!("Page {} of {}", state.notes_page + 1, pages));
        if ui
            .add_enabled(state.notes_page + 1 < pages, Button::new("Next"))
            .clicked()
        {
            state.notes_page += 1;
        }
    });
    let start = state.notes_page * NOTES_PER_PAGE;
    let end = start + NOTES_PER_PAGE;
    let mut offset = 0;
    for (index, section, lines) in visible {
        let section_start = offset;
        offset += lines.len();
        if offset <= start || section_start >= end {
            continue;
        }
        let from = start.saturating_sub(section_start);
        let to = (end - section_start).min(lines.len());
        let lines = &lines[from..to];
        let key = state.key(&doc.version, index);
        let mut open = !state.collapsed.contains(&key);
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button(if open { "▾" } else { "▸" })
                .on_hover_text(if open {
                    "Collapse section"
                } else {
                    "Expand section"
                })
                .clicked()
            {
                open = !open;
                if open {
                    state.collapsed.remove(&key);
                } else {
                    state.collapsed.insert(key.clone());
                }
            }
            ui.add(
                Label::new(
                    RichText::new(&section.title)
                        .size(18.0)
                        .strong()
                        .color(p.text),
                )
                .wrap(),
            );
        });
        if open {
            ui.add_space(5.0);
            ui.vertical(|ui| {
                ui.set_max_width(690.0);
                ui.spacing_mut().item_spacing.y = 10.0;
                for line in lines {
                    note_row(ui, p, line);
                }
            });
        }
    }
}

/// Bounded offline highlights for the installed version only.
pub(super) fn installed_highlights(ui: &mut Ui, p: Palette) {
    static DOCS: std::sync::OnceLock<Vec<Arc<Document>>> = std::sync::OnceLock::new();
    let docs = DOCS.get_or_init(|| bundled_documents(BUNDLED, INSTALLED));
    let Some(doc) = docs.iter().find(|doc| doc.version == INSTALLED) else {
        ui.label("No bundled changes for this version.");
        return;
    };
    if doc.limited {
        ui.label(RichText::new("Highlights were limited to a safe display size.").color(p.muted));
    }
    for section in doc.sections.iter().take(8) {
        ui.add_space(10.0);
        ui.separator();
        ui.label(
            RichText::new(&section.title)
                .size(18.0)
                .strong()
                .color(p.text),
        );
        ui.vertical(|ui| {
            ui.set_max_width(690.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            for line in section.lines.iter().take(12) {
                note_row(ui, p, line);
            }
        });
    }
}

#[cfg(test)]
pub(super) fn show(ui: &mut Ui, p: Palette, update: &UpdateStatus) {
    let id = ui.make_persistent_id("release-notes-browser-v1");
    let mut state = ui
        .ctx()
        .data_mut(|d| d.get_temp::<BrowserState>(id).unwrap_or_default());
    let history = history_snapshot(&state.history);
    // Keep separate versions in memory. A status transition must never present
    // notes from an old available update as the new release.
    if let Some(release) = update.release() {
        if state
            .available
            .as_ref()
            .is_none_or(|d| d.version != release.version || d.raw != release.notes)
        {
            state.available = Some(document(&release.version, None, &release.notes));
        }
    } else {
        state.available = None;
        if state.source == Source::Available {
            state.source = Source::Installed;
        }
    }
    ui.push_id(id, |ui| {
        ui.add_space(8.);
        ui.label(RichText::new("What's new").size(20.).strong().color(p.text));
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(state.source == Source::Installed, "Installed")
                .clicked()
            {
                state.source = Source::Installed;
                state.copied_until = -1.0;
            }
            if let Some(doc) = state.available.as_ref() {
                if ui
                    .selectable_label(
                        state.source == Source::Available,
                        format!("Available {}", doc.version),
                    )
                    .clicked()
                {
                    state.source = Source::Available;
                    state.copied_until = -1.0;
                }
            }
            if ui
                .selectable_label(state.source == Source::History, "History")
                .clicked()
            {
                state.source = Source::History;
                state.copied_until = -1.0;
            }
        });
        let doc = match state.source {
            Source::Installed => state.local.iter().find(|d| d.version == INSTALLED).cloned(),
            Source::Available => state.available.clone(),
            Source::History => history_picker(ui, p, &mut state, &history),
        };
        if let Some(doc) = doc {
            if state
                .page_document
                .as_ref()
                .is_none_or(|old| !Arc::ptr_eq(old, &doc))
            {
                state.notes_page = 0;
                state.page_document = Some(Arc::clone(&doc));
            }
            render_document(ui, p, &mut state, &doc, &history);
        } else if state.source == Source::Installed {
            ui.label(RichText::new("No bundled notes for this installed version.").color(p.muted));
        }
    });
    // UI-only state, never persisted as a Windows or DesktopUI setting.
    // Keep the session map bounded even with repeatedly refreshed histories.
    if state.collapsed.len() > 4096 {
        state.collapsed.clear();
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, state));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_upgrade_highlights_render_offline() {
        for light in [true, false] {
            let ctx = Context::default();
            let result = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(460.0, 340.0))),
                    ..Default::default()
                },
                |ctx| {
                    let done = super::super::whats_new_window(
                        ctx,
                        &crate::settings::Settings::default(),
                        light,
                    );
                    assert!(!done);
                },
            );
            assert!(!result.shapes.is_empty());
            assert!(result.platform_output.copied_text.is_empty());
        }
    }

    #[test]
    fn sections_search_and_filters_are_meaningful() {
        let doc = document("1.2.3", None, "## Improvements\n- Added Bluetooth\n- Improved glass\n- Fixed crash\n## Known Issues\n- Bluetooth policy");
        assert_eq!(doc.sections.len(), 2);
        let notes = &doc.sections[0].lines;
        assert_eq!(notes[0].category, Category::Features);
        assert_eq!(notes[1].category, Category::Improvements);
        assert_eq!(notes[2].category, Category::Fixes);
        assert!(matches_line(
            &doc.sections[0],
            &notes[0],
            Some(Category::Features),
            &search_terms("bluETOOTH improvements")
        ));
        assert!(!matches_line(
            &doc.sections[0],
            &notes[0],
            Some(Category::Fixes),
            &[]
        ));
        assert_eq!(doc.sections[1].lines[0].category, Category::KnownIssues);
    }

    #[test]
    fn versioned_and_unversioned_bundles_stay_separate() {
        let old = bundled_documents("## Improvements\n- Added a feature", "1.2.3");
        assert_eq!(old[0].version, "1.2.3");
        let docs = bundled_documents(
            "# Changelog\n## [1.2.3] - 2026-12-19\n### Added\n- One\n## 1.2.2\n### Fixes\n- Two",
            "1.2.3",
        );
        assert_eq!(docs.len(), 2);
        assert_eq!(docs[0].date.as_deref(), Some("2026-12-19"));
        assert_eq!(docs[1].version, "1.2.2");
        assert_eq!(docs[0].sections[0].lines[0].text, "One");
        assert!(date_only("2026-02-29").is_none());
        assert!(date_only("2024-02-29").is_some());
    }

    #[test]
    fn history_has_only_stable_public_versions() {
        let payload = serde_json::json!([
            {"tag_name":"v1.2.2","draft":false,"prerelease":false,"published_at":"2026-12-18T01:00:00Z","body":"older"},
            {"tag_name":"v1.3.0-beta.1","draft":false,"prerelease":true,"body":"beta"},
            {"tag_name":"v9.0.0","draft":true,"prerelease":false,"body":"draft"},
            {"tag_name":"v1.2.3","draft":false,"prerelease":false,"published_at":"2026-12-19T01:00:00Z","body":"new"}
        ]);
        let result = parse_history(&payload);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].version, "1.2.3");
        assert_eq!(result[1].date.as_deref(), Some("2026-12-18"));
        let bundled = bundled_documents("## Added\n- local", "1.2.3");
        assert_eq!(history_documents(&bundled, Some(&result)).len(), 2);
        assert_eq!(bundled[0].sections[0].lines[0].text, "local");
    }

    #[test]
    fn markdown_is_inert_and_unicode_is_safe() {
        let parts = inline_parts("**new** *style* `value` [label](https://example.test) héllo");
        assert!(parts
            .iter()
            .any(|(style, text)| *style == Inline::Strong && text == "new"));
        assert!(parts
            .iter()
            .any(|(style, text)| *style == Inline::Link && text == "label (https://example.test)"));
        assert!(parts.iter().any(|(_, text)| text.contains("héllo")));
        let notes = parse_sections("## Example\n```text\n## Not a heading\n```\n1. Numbered");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].lines[0].kind, NoteKind::Code);
        assert_eq!(notes[0].lines[1].kind, NoteKind::Numbered("1.".into()));
    }

    #[test]
    fn no_requests_or_clipboard_writes_on_render() {
        let ctx = Context::default();
        for light in [true, false] {
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(420., 560.))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        ScrollArea::vertical().show(ui, |ui| {
                            let id = ui.make_persistent_id("release-notes-browser-v1");
                            show(ui, Palette::new(light), &UpdateStatus::Current);
                            let state = ctx
                                .data_mut(|d| d.get_temp::<BrowserState>(id))
                                .expect("browser view state");
                            assert!(matches!(history_snapshot(&state.history), History::Idle));
                        });
                    });
                },
            );
            assert!(output.platform_output.copied_text.is_empty());
        }
    }
}
