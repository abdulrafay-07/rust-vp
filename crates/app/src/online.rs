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

/// The app's SubDL key. Put there at build time (GitHub secret `SUBDL_API_KEY`); a build without it
/// simply has no "Find subtitles online" menu entry.
pub fn api_key() -> Option<&'static str> {
    // An empty value (secret not set in GitHub) counts as no key.
    option_env!("SUBDL_API_KEY").map(str::trim).filter(|key| !key.is_empty())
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
    ureq::Agent::config_builder()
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

/// Searches for subtitles for a video, by its file name, in one language (a SubDL code such as `EN`).
/// If SubDL cannot match the file name, it is searched by the title (and year, season and episode)
/// found in the name, with the language written in lower and then in upper case.
pub fn search(key: &str, file_name: &str, language: &str) -> Result<Vec<Hit>, String> {
    let lower = language.to_lowercase();
    let upper = language.to_uppercase();
    let mut notes: Vec<String> = Vec::new();
    let mut attempt = |url: &str, query: &[(&str, &str)], what: &str| -> Result<Vec<Hit>, String> {
        let body = get_body(key, url, query)?;
        let hits = parse_hits(&body)?;
        notes.push(format!("{what}: {}", describe(&body)));
        Ok(hits)
    };
    let hits = attempt(SEARCH_URL, &[("filename", file_name), ("languages", &lower), ("subs_per_page", "30")], "by file name")?;
    if !hits.is_empty() {
        return Ok(hits);
    }
    if let Some(guess) = guess_title(file_name) {
        let year = guess.year.map(|y| y.to_string());
        let season = guess.episode.map(|(season, _)| season.to_string());
        let episode = guess.episode.map(|(_, episode)| episode.to_string());
        for (languages, what) in [(&lower, "by title, lower case"), (&upper, "by title, upper case")] {
            let mut query: Vec<(&str, &str)> = vec![("film_name", &guess.title), ("languages", languages), ("subs_per_page", "30")];
            if let Some(year) = &year {
                query.push(("year", year));
            }
            if let (Some(season), Some(episode)) = (&season, &episode) {
                query.extend([("type", "tv"), ("season", season), ("episode", episode)]);
            }
            let hits = attempt(SUBTITLES_URL, &query, what)?;
            if !hits.is_empty() {
                return Ok(hits);
            }
        }
    }
    // Nothing found: say what SubDL answered (no key or personal data in it), so that a wrong guess
    // about its reply shows up instead of hiding behind "not found".
    Err(format!("No subtitles found. SubDL answered: {}", notes.join(" | ").chars().take(700).collect::<String>()))
}

/// One request to SubDL with the app's key; the reply text.
fn get_body(key: &str, url: &str, query: &[(&str, &str)]) -> Result<String, String> {
    let mut request = agent().get(url).header("Authorization", &format!("Bearer {key}"));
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

/// A short, harmless description of a reply: its fields, how many subtitles it lists and what the
/// first one looks like. Only for explaining an empty result.
fn describe(body: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(body) else { return "not JSON".to_owned() };
    let Some(object) = value.as_object() else { return "not an object".to_owned() };
    let keys: Vec<&str> = object.keys().map(String::as_str).collect();
    let list = object.get("subtitles").and_then(Value::as_array);
    let first = list.and_then(|l| l.first()).map(|entry| {
        let fields: Vec<&str> = entry.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
        // Without the query part: SubDL puts the app's key there.
        let link: String = entry.get("url").and_then(Value::as_str).and_then(|u| u.split(['?', '#']).next()).unwrap_or("-").chars().take(80).collect();
        format!(" url={link} first[{}]", fields.join(","))
    });
    format!("fields [{}], {} subtitles{}", keys.join(","), list.map_or(0, Vec::len), first.unwrap_or_default())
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
    // SubDL appends `?api_key=...` (the app's own key) to the links in its replies. Everything from the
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

/// Downloads a subtitle (a zip file) and returns the subtitle inside: its extension (`srt`) and bytes.
pub fn download(url: &str) -> Result<(String, Vec<u8>), String> {
    let mut url = download_url(url).ok_or_else(|| "That subtitle has no usable download link.".to_owned())?;
    let agent = agent();
    let mut hops = 0;
    let mut reply = loop {
        let reply = agent.get(&url).call().map_err(|e| explain(&e))?;
        if !reply.status().is_redirection() {
            break reply;
        }
        // Followed only to SubDL's own addresses, a few times.
        hops += 1;
        let next = reply.headers().get("location").and_then(|v| v.to_str().ok()).filter(|l| is_subdl_address(l));
        match next {
            Some(next) if hops <= MAX_REDIRECTS => url = next.to_owned(),
            _ => return Err("SubDL sent the download somewhere unexpected, so it was not fetched.".to_owned()),
        }
    };
    let bytes = reply
        .body_mut()
        .with_config()
        .limit(MAX_ZIP_BYTES)
        .read_to_vec()
        .map_err(|_| "The subtitle download failed or was too large.".to_owned())?;
    extract_subtitle(&bytes)
}

/// Takes the first subtitle file out of a zip (its extension and bytes). Nothing is written by this;
/// names inside the zip are only looked at, never used as a path.
pub fn extract_subtitle(zip_bytes: &[u8]) -> Result<(String, Vec<u8>), String> {
    let bad = || "The downloaded subtitle file is damaged.".to_owned();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|_| bad())?;
    for index in 0..archive.len().min(MAX_ZIP_ENTRIES) {
        let Ok(file) = archive.by_index(index) else { continue };
        if !file.is_file() {
            continue;
        }
        let Ok(name) = file.name().map(|n| n.into_owned()) else { continue };
        let name_path = Path::new(&name);
        if !is_subtitle_file(name_path) {
            continue;
        }
        let extension = name_path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let mut data = Vec::new();
        file.take(MAX_SUBTITLE_BYTES + 1).read_to_end(&mut data).map_err(|_| bad())?;
        if data.len() as u64 > MAX_SUBTITLE_BYTES {
            return Err("The subtitle file is too large.".to_owned());
        }
        return Ok((extension, data));
    }
    Err("There is no subtitle file inside the download.".to_owned())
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
    fn an_empty_or_odd_reply_is_described_without_trouble() {
        assert_eq!(describe("not json"), "not JSON");
        assert_eq!(describe("[]"), "not an object");
        assert_eq!(describe(r#"{"status":true,"subtitles":[]}"#), "fields [status,subtitles], 0 subtitles");
        let text = describe(r#"{"subtitles":[{"url":"/subtitle/1-2.zip","name":"x"}]}"#);
        assert!(text.contains("1 subtitles") && text.contains("url=/subtitle/1-2.zip"), "{text}");
    }

    #[test]
    fn the_key_that_subdl_puts_in_links_never_survives() {
        let body = r#"{"subtitles":[{"release_name":"A","match_score":0.9,"url":"/subtitle/784331-1771259.zip?api_key=subdl_SECRET"}]}"#;
        let hits = parse_hits(body).expect("valid reply");
        assert_eq!(hits.len(), 1, "a link with a query part is still a usable link");
        assert_eq!(hits[0].url, "https://dl.subdl.com/subtitle/784331-1771259.zip");
        assert!(!describe(body).contains("SECRET") && !describe(body).contains("api_key"));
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
        let (extension, data) = extract_subtitle(&zip).expect("a subtitle inside");
        assert_eq!(extension, "srt");
        assert!(data.starts_with(b"1\n"));
        assert!(extract_subtitle(&zip_with(&[("a.txt", b"x")])).is_err());
        assert!(extract_subtitle(b"not a zip").is_err());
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
