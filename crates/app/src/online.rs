//! Finding subtitles on the internet (SubDL). Everything here blocks, so it is only ever called from
//! a worker thread. Nothing runs unless the user asked for it from the Subtitles menu.
//!
//! What leaves the PC: the video's file name (not the file), the chosen language, and the user's
//! IP address (as with any website). The search uses the app's own API key; the download needs no
//! key and no login.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::media::is_subtitle_file;

/// A pasted SubDL key, cleaned up. `None` if it cannot be a key. Keys are never built into the program:
/// each user pastes one, and it is kept in their settings file.
pub fn clean_key(text: &str) -> Option<String> {
    let key = text.trim();
    ((1..=128).contains(&key.len()) && key.chars().all(|c| c.is_ascii_graphic())).then(|| key.to_owned())
}

const SEARCH_URL: &str = "https://api.subdl.com/api/v2/files/search";
const SUBTITLES_URL: &str = "https://api.subdl.com/api/v2/subtitles/search";
const DOWNLOAD_HOST: &str = "https://dl.subdl.com";
const USER_AGENT: &str = concat!("rust-vp/", env!("CARGO_PKG_VERSION"));
const MAX_HITS: usize = 20;
const MAX_REPLY_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ZIP_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SUBTITLE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 500;
const MAX_REDIRECTS: u32 = 3;

/// Languages offered in the menu: (code SubDL expects, name shown).
pub const LANGUAGES: &[(&str, &str)] = &[
    ("EN", "English"),
    ("AR", "Arabic"),
    ("FA", "Persian"),
    ("UR", "Urdu"),
    ("HI", "Hindi"),
    ("BN", "Bengali"),
    ("ES", "Spanish"),
    ("FR", "French"),
    ("DE", "German"),
    ("IT", "Italian"),
    ("PT", "Portuguese"),
    ("BR_PT", "Portuguese (Brazil)"),
    ("RU", "Russian"),
    ("TR", "Turkish"),
    ("NL", "Dutch"),
    ("PL", "Polish"),
    ("ID", "Indonesian"),
    ("JA", "Japanese"),
    ("KO", "Korean"),
    ("ZH", "Chinese"),
];

/// One subtitle offered by the search.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// The release the subtitle was made for, e.g. `Movie.2024.1080p.BluRay.x264-GROUP`.
    pub release: String,
    pub language: String,
    /// How well it matches the file name, 0.0..=1.0 (0.8 and up is a confident match).
    pub score: f64,
    pub hearing_impaired: bool,
    /// Where to download it (`https://dl.subdl.com/...`, already checked).
    pub url: String,
}

fn agent() -> ureq::Agent {
    agent_with(true)
}

/// `status_as_error`: whether a 4xx/5xx answer is an error before its body can be read (the download
/// wants to read it, to say why SubDL refused).
fn agent_with(status_as_error: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(status_as_error)
        .timeout_global(Some(Duration::from_secs(30)))
        // Redirects are never followed blindly: the app's key must not travel to another host, and a
        // download may only be sent on to SubDL's own addresses (see `download`).
        .max_redirects(0)
        .max_redirects_will_error(false)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                // The certificates the operating system already trusts. The library's default is its
                // own bundled list, which Windows' TLS (SChannel) cannot use: "unable to find any
                // user-specified roots in the final cert chain".
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent(USER_AGENT)
        .build()
        .into()
}

/// A readable message for a failed request.
fn explain(error: &ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(401 | 403) => "SubDL refused the request (the app's key is not accepted).".to_owned(),
        ureq::Error::StatusCode(429) => "SubDL's limit is used up for now. Try again later.".to_owned(),
        ureq::Error::StatusCode(code) => format!("SubDL answered with an error ({code})."),
        ureq::Error::Timeout(_) => "SubDL did not answer in time.".to_owned(),
        // The request itself could not be built: in practice, a character in the app's key that a web request cannot carry.
        ureq::Error::Http(_) => "The request to SubDL could not be made. The app's SubDL key may contain a character that is not allowed (for example from copying it).".to_owned(),
        // The technical reason stays in brackets, so a failure can be reported and understood.
        other => format!("Could not reach SubDL. Is the internet connection working? ({})", short(&other.to_string())),
    }
}

/// The first 160 characters of a technical message (messages from libraries can be long).
fn short(text: &str) -> String {
    text.chars().take(160).collect()
}

/// Searches for subtitles for a video, by its file name, in one language (a SubDL code such as `EN`,
/// sent in lower case as in SubDL's v2 examples). If SubDL cannot match the file name, one more
/// search is made by the title (and year, season and episode) found in the name. Every request counts
/// against the app's shared daily search limit, so there are never more than two.
pub fn search(key: &str, file_name: &str, language: &str) -> Result<Vec<Hit>, String> {
    let language = language.to_lowercase();
    let body = get_body(key, SEARCH_URL, &[("filename", file_name), ("languages", &language), ("subs_per_page", "30")])?;
    let hits = parse_hits(&body)?;
    if !hits.is_empty() {
        return Ok(hits);
    }
    let Some(guess) = guess_title(file_name) else { return Ok(hits) };
    let year = guess.year.map(|y| y.to_string());
    let season = guess.episode.map(|(season, _)| season.to_string());
    let episode = guess.episode.map(|(_, episode)| episode.to_string());
    // `unpack=0`: without it every hit lists all files inside its zip, which can be huge for packs.
    let mut query: Vec<(&str, &str)> = vec![("film_name", &guess.title), ("languages", &language), ("subs_per_page", "30"), ("unpack", "0")];
    if let Some(year) = &year {
        query.push(("year", year));
    }
    if let (Some(season), Some(episode)) = (&season, &episode) {
        query.extend([("type", "tv"), ("season", season), ("episode", episode)]);
    }
    parse_hits(&get_body(key, SUBTITLES_URL, &query)?)
}

/// One request to SubDL with the app's key; the reply text.
fn get_body(key: &str, url: &str, query: &[(&str, &str)]) -> Result<String, String> {
    let mut request = agent().get(url).header("Authorization", &format!("Bearer {key}")).header("Accept", "application/json");
    for (name, value) in query {
        request = request.query(name, value);
    }
    let mut reply = request.call().map_err(|e| explain(&e))?;
    if reply.status().is_redirection() {
        return Err("SubDL answered in an unexpected way.".to_owned());
    }
    reply
        .body_mut()
        .with_config()
        .limit(MAX_REPLY_BYTES)
        .read_to_string()
        .map_err(|_| "SubDL sent an answer that could not be read.".to_owned())
}

/// What a video's file name says about it.
#[derive(Debug, Clone, PartialEq)]
pub struct TitleGuess {
    pub title: String,
    pub year: Option<u32>,
    /// Season and episode, for a series (`S02E05`).
    pub episode: Option<(u32, u32)>,
}

/// Words that start the technical part of a release name (`1080p`, `BluRay`, `x265`...).
const JUNK: &[&str] = &[
    "480p", "576p", "720p", "1080p", "1080i", "2160p", "4k", "uhd", "bluray", "bdrip", "brrip", "webrip", "web-dl",
    "webdl", "web", "hdtv", "dvdrip", "hdrip", "remux", "x264", "x265", "h264", "h265", "hevc", "xvid", "10bit", "hdr",
    "hdr10", "dv", "aac", "ac3", "dts", "atmos", "proper", "repack", "extended", "unrated", "remastered",
];

/// Finds the title (and year, season and episode) in a file name such as
/// `The Godfather - Part II (1974) (2160p BluRay x265 10bit HDR Tigole).mkv` or
/// `Show.Name.S02E05.1080p.WEB.mkv`. `None` if nothing usable is left.
pub fn guess_title(file_name: &str) -> Option<TitleGuess> {
    let stem = Path::new(file_name).file_stem()?.to_string_lossy().into_owned();
    let cleaned: String = stem.chars().map(|c| if "._()[]{}".contains(c) { ' ' } else { c }).collect();
    let mut title_words: Vec<&str> = Vec::new();
    let (mut year, mut episode) = (None, None);
    for (index, word) in cleaned.split_whitespace().enumerate() {
        let lower = word.to_lowercase();
        if let Some(found) = season_episode(&lower) {
            episode = Some(found);
            break;
        }
        // A year counts only after the first word (a film can be called "2001 A Space Odyssey").
        if index > 0
            && lower.len() == 4
            && let Ok(number) = lower.parse::<u32>()
            && (1900..=2100).contains(&number)
        {
            year = Some(number);
            break;
        }
        if index > 0 && JUNK.contains(&lower.as_str()) {
            break;
        }
        title_words.push(word);
    }
    let title = title_words.join(" ").trim_matches(|c: char| c == '-' || c.is_whitespace()).to_owned();
    (!title.is_empty()).then_some(TitleGuess { title, year, episode })
}

/// `s02e05` -> (2, 5).
fn season_episode(lower: &str) -> Option<(u32, u32)> {
    let rest = lower.strip_prefix('s')?;
    let (season, episode) = rest.split_once('e')?;
    let digits = |t: &str| !t.is_empty() && t.len() <= 3 && t.chars().all(|c| c.is_ascii_digit());
    (digits(season) && digits(episode)).then(|| (season.parse().unwrap_or(0), episode.parse().unwrap_or(0)))
}

/// Reads a search reply. Lenient: an entry without a usable link is skipped, the rest stay.
pub fn parse_hits(body: &str) -> Result<Vec<Hit>, String> {
    let value: Value = serde_json::from_str(body).map_err(|_| "SubDL sent an answer that could not be read.".to_owned())?;
    if let Some(error) = value.get("error") {
        let text = error.get("message").and_then(Value::as_str).or_else(|| error.as_str()).unwrap_or("unknown error");
        return Err(format!("SubDL says: {text}"));
    }
    let mut hits: Vec<Hit> = value
        .get("subtitles")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(hit_from_json).collect())
        .unwrap_or_default();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    hits.truncate(MAX_HITS);
    Ok(hits)
}

fn hit_from_json(entry: &Value) -> Option<Hit> {
    let url = download_url(entry.get("url")?.as_str()?)?;
    let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    Some(Hit {
        release: text("release_name").or_else(|| text("name")).unwrap_or("(no name)").chars().take(120).collect(),
        language: text("lang").or_else(|| text("language")).unwrap_or("").to_owned(),
        score: entry.get("match_score").and_then(Value::as_f64).filter(|s| s.is_finite()).unwrap_or(0.0).clamp(0.0, 1.0),
        hearing_impaired: entry.get("hi").and_then(Value::as_bool).unwrap_or(false),
        url,
    })
}

/// Turns the link of a search result into a download address, only ever on SubDL's download host:
/// a reply must not be able to send the app to some other site.
pub fn download_url(link: &str) -> Option<String> {
    // SubDL appends `?api_key=...` (the user's key) to the links in its replies. Everything from the
    // `?` on is dropped at once: the key must never be kept, shown or sent again, and the download
    // works without it (anonymous downloads have their own limit per internet address).
    let link = link.split(['?', '#']).next().unwrap_or("");
    let path = link.strip_prefix(DOWNLOAD_HOST).unwrap_or(link);
    // With or without the leading slash.
    let path = format!("/{}", path.strip_prefix('/').unwrap_or(path));
    let safe = path.starts_with("/subtitle/")
        && !path.contains("..")
        && !path.contains("//")
        && path.chars().all(|c| c.is_ascii_alphanumeric() || "/-_.%~+".contains(c));
    safe.then(|| format!("{DOWNLOAD_HOST}{path}"))
}

/// Whether `link` is an `https://` address on subdl.com or one of its subdomains (nothing else, no
/// user name, port or odd characters in the host).
pub fn is_subdl_address(link: &str) -> bool {
    let Some(rest) = link.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let plain = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    plain && (host == "subdl.com" || host.ends_with(".subdl.com"))
}

/// Printable ASCII only, cut short: for showing what a server answered without surprises.
fn printable(bytes: &[u8], limit: usize) -> String {
    bytes.iter().take(limit).map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect()
}

/// Why a download did not work. `refused` is true when SubDL answered 401 or 403 (it wants the key).
struct DownloadFailure {
    refused: bool,
    text: String,
}

impl DownloadFailure {
    fn other(text: impl Into<String>) -> Self {
        Self { refused: false, text: text.into() }
    }
}

/// The key may only ever be sent to SubDL's download server itself, in a header, never in the address.
fn may_send_key_to(url: &str) -> bool {
    url.starts_with("https://dl.subdl.com/")
}

/// Fetches the zip file at `url`. `key` is sent as the `x-api-key` header, only to `dl.subdl.com`.
fn fetch_zip(url: &str, key: Option<&str>) -> Result<Vec<u8>, DownloadFailure> {
    let mut url = url.to_owned();
    let agent = agent_with(false);
    let mut hops = 0;
    let mut reply = loop {
        let mut request = agent.get(&url);
        if let Some(key) = key.filter(|_| may_send_key_to(&url)) {
            request = request.header("x-api-key", key);
        }
        let reply = request.call().map_err(|e| DownloadFailure::other(explain(&e)))?;
        if reply.status().is_redirection() {
            // Followed only to SubDL's own addresses, a few times.
            hops += 1;
            let next = reply.headers().get("location").and_then(|v| v.to_str().ok()).filter(|l| is_subdl_address(l));
            match next {
                Some(next) if hops <= MAX_REDIRECTS => url = next.to_owned(),
                _ => return Err(DownloadFailure::other("SubDL sent the download somewhere unexpected, so it was not fetched.")),
            }
            continue;
        }
        break reply;
    };
    let status = reply.status();
    let token = reply
        .headers()
        .get("x-download-token")
        .and_then(|v| v.to_str().ok())
        .map(|t| printable(t.as_bytes(), 40));
    let bytes = reply
        .body_mut()
        .with_config()
        .limit(MAX_ZIP_BYTES)
        .read_to_vec()
        .map_err(|_| DownloadFailure::other("The subtitle download failed or was too large."))?;
    if !status.is_success() {
        let token = token.map(|t| format!(", download token: {t}")).unwrap_or_default();
        return Err(DownloadFailure {
            refused: matches!(status.as_u16(), 401 | 403),
            text: format!("SubDL refused the download (HTTP {}{token}). It said: {}", status.as_u16(), printable(&bytes, 120)),
        });
    }
    if !bytes.starts_with(b"PK") {
        return Err(DownloadFailure::other(format!("SubDL did not send a zip file. It sent: {}", printable(&bytes, 120))));
    }
    Ok(bytes)
}

/// Downloads a subtitle (a zip file) and returns the subtitle inside: its extension (`srt`) and bytes.
/// `want` is the season and episode of the video, if it is a series episode (see `extract_subtitle`).
/// The download is tried without the key first (it works from many internet connections and does not
/// use the app's shared download allowance); only if SubDL refuses it (401 or 403) is it tried once more
/// with the app's key in a header.
pub fn download(url: &str, want: Option<(u32, u32)>, key: Option<&str>) -> Result<(String, Vec<u8>), String> {
    let url = download_url(url).ok_or_else(|| "That subtitle has no usable download link.".to_owned())?;
    let bytes = match fetch_zip(&url, None) {
        Ok(bytes) => bytes,
        Err(first) if first.refused && key.is_some() => fetch_zip(&url, key).map_err(|second| second.text)?,
        Err(failure) => return Err(failure.text),
    };
    let (extension, data) = extract_subtitle(&bytes, want)?;
    let data = normalize_subtitle(&extension, data)?;
    Ok((extension, data))
}

/// Makes a downloaded text subtitle something the player can read, or says why it cannot: UTF-16 text is
/// converted to UTF-8, a byte order mark is dropped, and a file that does not look like a subtitle at all
/// (an empty file, a web page) is refused instead of being saved and then failing to load.
pub fn normalize_subtitle(extension: &str, data: Vec<u8>) -> Result<Vec<u8>, String> {
    if !matches!(extension, "srt" | "vtt" | "ass" | "ssa") {
        return Ok(data);
    }
    let text = if data.starts_with(&[0xFF, 0xFE]) || data.starts_with(&[0xFE, 0xFF]) {
        let little = data.starts_with(&[0xFF, 0xFE]);
        // Pairs of bytes after the two-byte mark; a stray last byte is ignored.
        let units: Vec<u16> = (2..data.len().saturating_sub(1))
            .step_by(2)
            .map(|at| if little { u16::from_le_bytes([data[at], data[at + 1]]) } else { u16::from_be_bytes([data[at], data[at + 1]]) })
            .collect();
        String::from_utf16_lossy(&units).into_bytes()
    } else {
        data.strip_prefix(&[0xEF, 0xBB, 0xBF]).map(<[u8]>::to_vec).unwrap_or(data)
    };
    if crate::media::looks_like_subtitle(extension, &text[..text.len().min(8192)]) {
        Ok(text)
    } else if text.iter().all(u8::is_ascii_whitespace) {
        Err("SubDL sent an empty subtitle file. Try another one from the list.".to_owned())
    } else {
        Err("That download does not look like a subtitle file. Try another one from the list.".to_owned())
    }
}

/// Whether a file name inside a zip is for this season and episode (`S02E05`, `2x05`).
fn name_has_episode(name: &str, season: u32, episode: u32) -> bool {
    let name = name.to_lowercase();
    [format!("s{season:02}e{episode:02}"), format!("s{season}e{episode}"), format!("{season}x{episode:02}")]
        .iter()
        .any(|tag| {
            name.match_indices(tag.as_str()).any(|(at, _)| !name[at + tag.len()..].starts_with(|c: char| c.is_ascii_digit()))
        })
}

/// Takes one subtitle file out of a zip (its extension and bytes). Nothing is written by this; names
/// inside the zip are only looked at, never used as a path. If the zip holds several subtitle files
/// (a season pack) and `want` is the season and episode of the video, the file for that episode is
/// taken, and if there is none the answer is an error rather than a wrong episode. Without `want`
/// the first subtitle file is taken.
pub fn extract_subtitle(zip_bytes: &[u8], want: Option<(u32, u32)>) -> Result<(String, Vec<u8>), String> {
    let bad = || "The downloaded subtitle file is damaged.".to_owned();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|_| bad())?;
    let mut candidates: Vec<(usize, String)> = Vec::new();
    for index in 0..archive.len().min(MAX_ZIP_ENTRIES) {
        let Ok(file) = archive.by_index(index) else { continue };
        let Ok(name) = file.name().map(|n| n.into_owned()) else { continue };
        if file.is_file() && is_subtitle_file(Path::new(&name)) {
            candidates.push((index, name));
        }
    }
    let chosen = match (want, candidates.len()) {
        (_, 0) => return Err("There is no subtitle file inside the download.".to_owned()),
        (Some((season, episode)), n) if n > 1 => candidates
            .iter()
            .find(|(_, name)| name_has_episode(name, season, episode))
            .ok_or_else(|| format!("This download holds {n} subtitle files and none is for S{season:02}E{episode:02}."))?,
        _ => &candidates[0],
    };
    let file = archive.by_index(chosen.0).map_err(|_| bad())?;
    let extension = Path::new(&chosen.1).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut data = Vec::new();
    file.take(MAX_SUBTITLE_BYTES + 1).read_to_end(&mut data).map_err(|_| bad())?;
    if data.len() as u64 > MAX_SUBTITLE_BYTES {
        return Err("The subtitle file is too large.".to_owned());
    }
    Ok((extension, data))
}

/// Where a downloaded subtitle goes: next to the video, `movie.<language>.srt`. A name that is taken
/// already gets a number (`movie.EN.2.srt`), so nothing the user has is ever overwritten.
pub fn output_path(video: &Path, language: &str, extension: &str) -> PathBuf {
    let stem = video.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "subtitle".to_owned());
    let folder = video.parent().map(Path::to_path_buf).unwrap_or_default();
    let tag: String = language.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(8).collect();
    let tag = if tag.is_empty() { "online".to_owned() } else { tag };
    let mut candidate = folder.join(format!("{stem}.{tag}.{extension}"));
    let mut number = 2;
    while candidate.exists() {
        candidate = folder.join(format!("{stem}.{tag}.{number}.{extension}"));
        number += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_with(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut out);
            for (name, data) in files {
                let _ = writer.start_file(*name, zip::write::SimpleFileOptions::default());
                let _ = writer.write_all(data);
            }
            let _ = writer.finish();
        }
        out.into_inner()
    }

    #[test]
    fn pasted_keys_are_trimmed_and_checked() {
        assert_eq!(super::clean_key("  subdl_Ab-12 \n").as_deref(), Some("subdl_Ab-12"));
        assert_eq!(super::clean_key("   "), None);
        assert_eq!(super::clean_key("two words"), None);
        assert_eq!(super::clean_key(&"x".repeat(129)), None);
    }

    #[test]
    fn it_reads_a_search_reply_and_ranks_by_score() {
        let body = r#"{"status":true,"subtitles":[
            {"release_name":"B.2024.720p","lang":"english","match_score":0.4,"url":"/subtitle/1-2.zip","hi":true},
            {"release_name":"A.2024.1080p","lang":"english","match_score":0.92,"url":"/subtitle/3-4.zip"},
            {"release_name":"no link","match_score":1.0},
            {"release_name":"elsewhere","match_score":0.99,"url":"https://evil.example/subtitle/9.zip"}]}"#;
        let hits = parse_hits(body).expect("valid reply");
        assert_eq!(hits.len(), 2, "entries without a safe link are dropped");
        assert_eq!(hits[0].release, "A.2024.1080p");
        assert_eq!(hits[0].url, "https://dl.subdl.com/subtitle/3-4.zip");
        assert!(hits[1].hearing_impaired);
    }

    #[test]
    fn it_reports_errors_and_nonsense_without_panicking() {
        assert!(parse_hits(r#"{"error":{"code":"quota_exceeded","message":"Daily request quota exceeded."}}"#)
            .is_err_and(|e| e.contains("Daily request quota")));
        assert!(parse_hits("not json").is_err());
        assert_eq!(parse_hits("{}").map(|h| h.len()), Ok(0));
        assert_eq!(parse_hits(r#"{"subtitles":[{"url":5,"match_score":"x"}]}"#).map(|h| h.len()), Ok(0));
    }

    #[test]
    fn only_subdl_download_links_are_accepted() {
        assert!(download_url("/subtitle/3197651-3213944.zip").is_some());
        assert!(download_url("https://dl.subdl.com/subtitle/3197651-3213944.zip").is_some());
        assert_eq!(download_url("https://evil.example/subtitle/1.zip"), None);
        assert_eq!(download_url("/subtitle/../secret"), None);
        assert_eq!(download_url("/other/1.zip"), None);
        assert_eq!(
            download_url("/subtitle/1.zip?api_key=secret").as_deref(),
            Some("https://dl.subdl.com/subtitle/1.zip"),
            "the query part (SubDL puts the key there) is dropped"
        );
        assert_eq!(download_url("subtitle/1.zip").as_deref(), Some("https://dl.subdl.com/subtitle/1.zip"), "no leading slash is fine");
        assert_eq!(download_url("/subtitle//x.zip"), None);
    }

    #[test]
    fn redirects_are_followed_only_to_subdl_addresses() {
        assert!(is_subdl_address("https://dl.subdl.com/subtitle/1.zip"));
        assert!(is_subdl_address("https://cdn.dl.subdl.com/x"));
        assert!(is_subdl_address("https://subdl.com/a"));
        assert!(!is_subdl_address("http://dl.subdl.com/x"), "no plain http");
        assert!(!is_subdl_address("https://evil.example/subdl.com"));
        assert!(!is_subdl_address("https://notsubdl.com/x"));
        assert!(!is_subdl_address("https://subdl.com.evil.example/x"));
        assert!(!is_subdl_address("https://subdl.com@evil.example/x"), "user name trick");
        assert!(!is_subdl_address("https://dl.subdl.com:8443/x"), "no ports");
        assert!(!is_subdl_address("//evil.example/x"));
        assert!(!is_subdl_address(""));
    }

    #[test]
    fn it_finds_the_title_in_release_names() {
        let guess = |name: &str| guess_title(name).map(|g| (g.title, g.year, g.episode));
        assert_eq!(
            guess("The Godfather - Part II (1974) (2160p BluRay x265 10bit HDR Tigole).mkv"),
            Some(("The Godfather - Part II".to_owned(), Some(1974), None))
        );
        assert_eq!(guess("Show.Name.S02E05.1080p.WEB.mkv"), Some(("Show Name".to_owned(), None, Some((2, 5)))));
        assert_eq!(guess("Movie.2020.720p.mkv"), Some(("Movie".to_owned(), Some(2020), None)));
        assert_eq!(guess("2001 A Space Odyssey (1968).mp4"), Some(("2001 A Space Odyssey".to_owned(), Some(1968), None)));
        assert_eq!(guess("my holiday video.mp4"), Some(("my holiday video".to_owned(), None, None)));
        assert_eq!(guess("1080p.mkv"), Some(("1080p".to_owned(), None, None)), "a name that is only junk still gives something");
        assert_eq!(guess(""), None);
    }

    #[test]
    fn the_key_that_subdl_puts_in_links_never_survives() {
        let body = r#"{"subtitles":[{"release_name":"A","match_score":0.9,"url":"/subtitle/784331-1771259.zip?api_key=subdl_SECRET"}]}"#;
        let hits = parse_hits(body).expect("valid reply");
        assert_eq!(hits.len(), 1, "a link with a query part is still a usable link");
        assert_eq!(hits[0].url, "https://dl.subdl.com/subtitle/784331-1771259.zip");
        assert!(!format!("{hits:?}").contains("SECRET"));
    }

    #[test]
    fn long_technical_messages_are_cut() {
        assert_eq!(short("abc"), "abc");
        assert_eq!(short(&"x".repeat(500)).len(), 160);
    }

    #[test]
    fn it_takes_the_subtitle_out_of_a_zip() {
        let zip = zip_with(&[("readme.txt", b"hi"), ("Movie.2024.EN.SRT", b"1\n00:00:01,000 --> 00:00:02,000\nHello\n")]);
        let (extension, data) = extract_subtitle(&zip, None).expect("a subtitle inside");
        assert_eq!(extension, "srt");
        assert!(data.starts_with(b"1\n"));
        assert!(extract_subtitle(&zip_with(&[("a.txt", b"x")]), None).is_err());
        assert!(extract_subtitle(b"not a zip", None).is_err());
    }

    #[test]
    fn a_season_pack_gives_the_right_episode_or_an_error() {
        let pack = zip_with(&[("Show.S02E04.srt", b"four"), ("Show.S02E05.srt", b"five"), ("Show.S02E50.srt", b"fifty")]);
        assert_eq!(extract_subtitle(&pack, Some((2, 5))).map(|(_, d)| d), Ok(b"five".to_vec()));
        assert!(extract_subtitle(&pack, Some((2, 9))).is_err(), "no wrong episode");
        assert_eq!(extract_subtitle(&pack, None).map(|(_, d)| d), Ok(b"four".to_vec()), "a film takes the first");
        let single = zip_with(&[("whatever.srt", b"only")]);
        assert_eq!(extract_subtitle(&single, Some((2, 5))).map(|(_, d)| d), Ok(b"only".to_vec()), "one file is taken as it is");
        assert!(name_has_episode("show.2x05.ass", 2, 5) && !name_has_episode("show.s02e050.srt", 2, 5));
    }

    #[test]
    fn downloaded_subtitles_are_made_readable_or_refused() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\nHello\n";
        assert_eq!(normalize_subtitle("srt", srt.as_bytes().to_vec()), Ok(srt.as_bytes().to_vec()));
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(srt.as_bytes());
        assert_eq!(normalize_subtitle("srt", bom), Ok(srt.as_bytes().to_vec()), "BOM dropped");
        let mut utf16 = vec![0xFF, 0xFE];
        for unit in srt.encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(normalize_subtitle("srt", utf16), Ok(srt.as_bytes().to_vec()), "UTF-16 converted");
        assert!(normalize_subtitle("srt", b"   \n".to_vec()).is_err());
        assert!(normalize_subtitle("srt", b"<html>nope</html>".to_vec()).is_err());
        assert!(normalize_subtitle("ass", b"[Script Info]\nTitle: x\n".to_vec()).is_ok());
        assert_eq!(normalize_subtitle("sub", vec![1, 2, 3]), Ok(vec![1, 2, 3]), "picture formats pass untouched");
    }

    #[test]
    fn the_key_goes_only_to_the_download_server() {
        assert!(may_send_key_to("https://dl.subdl.com/subtitle/1.zip"));
        assert!(!may_send_key_to("https://api.subdl.com/subtitle/1.zip"));
        assert!(!may_send_key_to("https://dl.subdl.com.evil.example/subtitle/1.zip"));
        assert!(!may_send_key_to("http://dl.subdl.com/subtitle/1.zip"));
        assert!(!may_send_key_to("https://evil.example/https://dl.subdl.com/"));
    }

    #[test]
    fn what_a_server_said_is_shown_safely() {
        assert_eq!(printable(b"{\"a\":1}\n\x00\xff", 100), "{\"a\":1}...");
        assert_eq!(printable(&[b'x'; 500], 120).len(), 120);
    }

    #[test]
    fn it_never_overwrites_and_never_uses_names_from_the_reply() {
        let dir = std::env::temp_dir().join(format!("rust-vp-online-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let video = dir.join("Movie.mkv");
        let first = output_path(&video, "EN", "srt");
        assert_eq!(first, dir.join("Movie.EN.srt"));
        let _ = std::fs::write(&first, b"x");
        assert_eq!(output_path(&video, "EN", "srt"), dir.join("Movie.EN.2.srt"));
        assert_eq!(output_path(&video, "../../x", "ass"), dir.join("Movie.x.ass"), "odd characters are dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
