//! One window only: when a second copy of the program is started (for example by opening another video
//! from Explorer), it hands its files to the copy that is already running and quits, so that there is
//! one window, one playlist and one settings file.
//!
//! How: the first copy listens on a local port (127.0.0.1 only) and writes the port and a secret into
//! `instance.json` next to the settings. A later copy reads that file, connects, sends the secret and the
//! file names, and exits. A file that names a dead copy (nobody answers) is simply replaced. Copies started
//! in the same moment are sorted out by a lock on `instance.lock`, which the system frees when its holder
//! ends. Only the standard library is used; nothing leaves this PC.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const FILE_NAME: &str = "instance.json";
const LOCK_NAME: &str = "instance.lock";
const HELLO: &str = "RUSTVP1";
const MAX_PATHS: usize = 2000;
const MAX_REQUEST_BYTES: u64 = 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(600);
const IO_TIMEOUT: Duration = Duration::from_secs(3);
/// How long one hand-over may take in total, however slowly the sender writes.
const REQUEST_DEADLINE: Duration = Duration::from_secs(3);
/// How many hand-overs are handled at the same moment; more are turned away.
const MAX_AT_ONCE: usize = 8;
/// How long a copy that finds the lock taken keeps trying to reach its holder, which may still be starting.
const WAIT_FOR_HOLDER: Duration = Duration::from_secs(3);
const RETRY_EVERY: Duration = Duration::from_millis(10);

/// What this copy of the program is.
pub enum Role {
    /// The first copy: opens its window and listens for later copies.
    Primary(Primary),
    /// A later copy: its files were handed over, it has nothing more to do.
    Forwarded,
}

/// The right to be the one window (not yet listening).
pub struct Primary {
    listener: Option<TcpListener>,
    info: Option<PathBuf>,
    token: String,
    lock: Option<File>,
}

/// The listening side, kept by the app. Dropping it gives the place back.
pub struct Listening {
    pub files: Receiver<Vec<PathBuf>>,
    info: Option<PathBuf>,
    token: String,
    /// Held for as long as this copy is the one window.
    _lock: Option<File>,
}

impl Primary {
    /// Starts listening. `wake` is called after each batch of files arrives (to repaint the window).
    pub fn listen(mut self, wake: impl Fn() + Send + Sync + 'static) -> Listening {
        let (sender, files) = mpsc::channel();
        if let Some(listener) = self.listener.take() {
            let token = self.token.clone();
            let wake = Arc::new(wake);
            std::thread::spawn(move || {
                let busy = Arc::new(AtomicUsize::new(0));
                for stream in listener.incoming().flatten() {
                    // One thread per hand-over: a slow or silent sender cannot hold up the others.
                    if busy.fetch_add(1, Ordering::SeqCst) >= MAX_AT_ONCE {
                        busy.fetch_sub(1, Ordering::SeqCst);
                        continue; // too many at once: turned away
                    }
                    let (token, sender, wake, busy) = (token.clone(), sender.clone(), Arc::clone(&wake), Arc::clone(&busy));
                    std::thread::spawn(move || {
                        if let Some(paths) = read_request(stream, &token, REQUEST_DEADLINE)
                            && sender.send(paths).is_ok()
                        {
                            wake();
                        }
                        busy.fetch_sub(1, Ordering::SeqCst);
                    });
                }
            });
        }
        Listening { files, info: self.info.take(), token: std::mem::take(&mut self.token), _lock: self.lock.take() }
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        // Only remove the file if it still names this copy.
        if let Some(info) = &self.info
            && read_info(info).is_some_and(|(_, token)| token == self.token)
        {
            let _ = std::fs::remove_file(info);
        }
    }
}

/// Decides whether this is the first copy, or hands `files` to the one that is running. `dir` is the folder of
/// the settings (`None`: no place to keep the file, so there is no single-window logic and this copy runs).
pub fn claim(files: &[PathBuf], dir: Option<&Path>) -> Role {
    let primary_without = || Role::Primary(Primary { listener: None, info: None, token: String::new(), lock: None });
    let Some(dir) = dir else { return primary_without() };
    let info = dir.join(FILE_NAME);

    if forward_to_running(&info, files) {
        return Role::Forwarded;
    }
    // Nobody (alive) there: take the place.
    if std::fs::create_dir_all(dir).is_err() {
        return primary_without();
    }
    let lock = match lock_or_forward(&dir.join(LOCK_NAME), &info, files) {
        Claim::Forwarded => return Role::Forwarded,
        Claim::Ours(lock) => lock,
    };
    let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) else { return primary_without() };
    let Ok(address) = listener.local_addr() else { return primary_without() };
    let token = random_token();
    if write_info(&info, address.port(), &token).is_err() {
        return primary_without();
    }
    Role::Primary(Primary { listener: Some(listener), info: Some(info), token, lock })
}

enum Claim {
    /// The place is this copy's. `None`: without the lock (not supported here, or its holder does not answer).
    Ours(Option<File>),
    Forwarded,
}

/// Takes the lock. If another copy holds it, hands the files to that copy as soon as it can be reached.
fn lock_or_forward(path: &Path, info: &Path, files: &[PathBuf]) -> Claim {
    let Ok(file) = OpenOptions::new().write(true).create(true).truncate(false).open(path) else {
        return Claim::Ours(None);
    };
    let until = Instant::now() + WAIT_FOR_HOLDER;
    loop {
        match file.try_lock() {
            Ok(()) => return Claim::Ours(Some(file)),
            Err(TryLockError::Error(_)) => return Claim::Ours(None),
            Err(TryLockError::WouldBlock) => {}
        }
        if forward_to_running(info, files) {
            return Claim::Forwarded;
        }
        if Instant::now() >= until {
            return Claim::Ours(None); // the holder is stuck: better a second window than none
        }
        std::thread::sleep(RETRY_EVERY);
    }
}

/// Tries to hand the files to the copy named in `info`. True if it answered "ok".
fn forward_to_running(info: &Path, files: &[PathBuf]) -> bool {
    let Some((port, token)) = read_info(info) else { return false };
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) else { return false };
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    if stream.write_all(encode_request(&token, files).as_bytes()).is_err() {
        return false;
    }
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).is_ok() && answer.trim() == "ok"
}

/// The text sent to the running copy: a greeting, the secret, one path per line, and a closing dot.
fn encode_request(token: &str, files: &[PathBuf]) -> String {
    let mut text = format!("{HELLO}\n{token}\n");
    for file in files.iter().take(MAX_PATHS) {
        let path = file.to_string_lossy();
        if !path.contains('\n') && !path.contains('\r') {
            text.push_str(&path);
            text.push('\n');
        }
    }
    text.push_str(".\n");
    text
}

/// Reads from a connection, but only until a fixed moment: a sender that writes a byte every few seconds is cut off
/// when the total time is up.
struct Deadline<'a> {
    stream: &'a TcpStream,
    until: Instant,
}

impl Read for Deadline<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        (&mut &*self.stream).read(buffer)
    }
}

/// Reads one request (within `deadline` in total); the paths if the greeting and the secret are right.
/// Answers "ok" or "no".
fn read_request(mut stream: TcpStream, token: &str, deadline: Duration) -> Option<Vec<PathBuf>> {
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let reader = Deadline { stream: &stream, until: Instant::now() + deadline };
    let paths = parse_request(BufReader::new(reader.take(MAX_REQUEST_BYTES)), token);
    let _ = stream.write_all(if paths.is_some() { b"ok\n" } else { b"no\n" });
    paths
}

fn parse_request(reader: impl BufRead, token: &str) -> Option<Vec<PathBuf>> {
    let mut lines = reader.lines().map_while(Result::ok);
    if lines.next()? != HELLO || lines.next()? != token {
        return None;
    }
    let mut paths = Vec::new();
    for line in lines {
        if line == "." {
            return Some(paths);
        }
        if paths.len() >= MAX_PATHS {
            break;
        }
        // Only what exists: a request cannot make the player open something that is not there.
        let path = PathBuf::from(line);
        if path.is_absolute() && path.exists() {
            paths.push(path);
        }
    }
    None
}

fn read_info(info: &Path) -> Option<(u16, String)> {
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(info).ok()?).ok()?;
    let port = u16::try_from(value.get("port")?.as_u64()?).ok()?;
    let token = value.get("token")?.as_str()?.to_owned();
    (port != 0 && !token.is_empty()).then_some((port, token))
}

fn write_info(info: &Path, port: u16, token: &str) -> std::io::Result<()> {
    let text = serde_json::json!({ "port": port, "token": token }).to_string();
    let temporary = info.with_extension("json.tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, info)
}

/// A secret that other programs on this PC cannot guess: random bits from the system (each `RandomState`
/// is seeded by the operating system) mixed with the time.
fn random_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    (0..3)
        .map(|round: u128| {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write_u128(nanos.wrapping_add(round));
            hasher.write_u32(std::process::id());
            format!("{:016x}", hasher.finish())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rust-vp-instance-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the temp dir");
        dir
    }

    #[test]
    fn a_request_needs_the_right_secret_and_existing_files() {
        let dir = temp("parse");
        let file = dir.join("a.mkv");
        std::fs::write(&file, b"x").expect("write");
        let good = encode_request("secret", &[file.clone(), dir.join("missing.mkv")]);
        assert_eq!(parse_request(good.as_bytes(), "secret"), Some(vec![file]), "the missing file is dropped");
        assert_eq!(parse_request(good.as_bytes(), "other"), None, "wrong secret");
        assert_eq!(parse_request(b"HELLO\nsecret\n.\n".as_slice(), "secret"), None, "wrong greeting");
        assert_eq!(parse_request(b"RUSTVP1\nsecret\n/never/ended\n".as_slice(), "secret"), None, "no closing dot");
        assert_eq!(parse_request(b"RUSTVP1\nsecret\nrelative.mkv\n.\n".as_slice(), "secret"), Some(vec![]), "relative paths are dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_second_copy_hands_its_files_to_the_first() {
        let dir = temp("two");
        let video = dir.join("film.mkv");
        std::fs::write(&video, b"x").expect("write");

        let Role::Primary(first) = claim(&[], Some(&dir)) else { panic!("the first copy must become the primary") };
        let listening = first.listen(|| {});
        assert!(dir.join(FILE_NAME).exists());

        assert!(matches!(claim(std::slice::from_ref(&video), Some(&dir)), Role::Forwarded), "the second copy hands over");
        let received = listening.files.recv_timeout(Duration::from_secs(3)).expect("the first copy gets the files");
        assert_eq!(received, vec![video]);

        drop(listening);
        assert!(!dir.join(FILE_NAME).exists(), "the place is given back");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copies_started_in_the_same_moment_end_up_as_one() {
        let dir = temp("together");
        let gate = Arc::new(std::sync::Barrier::new(4));
        let (sender, roles) = mpsc::channel();
        for _ in 0..4 {
            let (dir, gate, sender) = (dir.clone(), Arc::clone(&gate), sender.clone());
            std::thread::spawn(move || {
                gate.wait();
                let _ = sender.send(claim(&[], Some(&dir)));
            });
        }
        drop(sender);
        let mut listening = Vec::new();
        let mut forwarded = 0;
        // The first answer is the primary's; it has to listen before the others can be served.
        for role in roles {
            match role {
                Role::Primary(primary) => listening.push(primary.listen(|| {})),
                Role::Forwarded => forwarded += 1,
            }
        }
        assert_eq!((listening.len(), forwarded), (1, 3));
        drop(listening);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_slow_sender_is_cut_off_and_does_not_hold_up_others() {
        let dir = temp("slow");
        let video = dir.join("film.mkv");
        std::fs::write(&video, b"x").expect("write");
        let Role::Primary(first) = claim(&[], Some(&dir)) else { panic!("primary") };
        let listening = first.listen(|| {});
        let (port, _) = read_info(&dir.join(FILE_NAME)).expect("info");

        // A sender that greets and then writes one byte every 300 ms, never finishing.
        let slow = std::thread::spawn(move || {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
            let _ = stream.write_all(b"RUSTVP1\n");
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(6) {
                if stream.write_all(b"x").is_err() {
                    break; // the listener closed the connection: cut off
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            started.elapsed()
        });
        std::thread::sleep(Duration::from_millis(300));

        // While it hangs on, a proper second copy is still served at once.
        let begun = Instant::now();
        assert!(matches!(claim(std::slice::from_ref(&video), Some(&dir)), Role::Forwarded));
        assert!(begun.elapsed() < Duration::from_secs(2), "not held up by the slow sender");
        assert_eq!(listening.files.recv_timeout(Duration::from_secs(3)).expect("files"), vec![video]);
        // And the slow sender is dropped after the total time (about 3 s), not left hanging for ever.
        let lasted = slow.join().expect("the slow sender thread");
        assert!(lasted < Duration::from_secs(5), "cut off after the deadline, lasted {lasted:?}");
        drop(listening);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_left_by_a_dead_copy_is_replaced() {
        let dir = temp("stale");
        // Nobody listens on this port (a port number that was just free, then closed).
        let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind").local_addr().expect("addr").port();
        write_info(&dir.join(FILE_NAME), closed, "old").expect("write");
        assert!(matches!(claim(&[], Some(&dir)), Role::Primary(_)), "a dead copy does not block a new one");
        let (_, token) = read_info(&dir.join(FILE_NAME)).expect("a new info file");
        assert_ne!(token, "old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_settings_folder_the_program_just_runs() {
        assert!(matches!(claim(&[], None), Role::Primary(_)));
    }

    #[test]
    fn tokens_are_long_and_different() {
        let (a, b) = (random_token(), random_token());
        assert_eq!(a.len(), 48);
        assert_ne!(a, b);
    }
}
