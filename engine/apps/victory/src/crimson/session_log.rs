use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Mutex;

const MAX_BYTES: u64 = 8 << 20;

/// Tee one session into a bounded local log. A new session replaces the old
/// log and disk errors leave the console and the child process usable.
pub(super) fn run(command: &mut Command, root: &Path, paths: &[&Path]) -> io::Result<ExitStatus> {
    let log = root.join("last-run.log");
    let file = fs::create_dir_all(root).and_then(|()| File::create(&log));
    let Ok(file) = file else {
        eprintln!("Could not create the local diagnostic log.");
        return command.status();
    };
    println!("Diagnostics: {}", log.display());

    let mut private: Vec<String> = paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    for name in ["USERPROFILE", "USERNAME", "COMPUTERNAME"] {
        if let Ok(value) = std::env::var(name) {
            private.push(value);
        }
    }
    private.retain(|text| text.len() >= 3);
    private.sort_unstable_by_key(|text| std::cmp::Reverse(text.len()));
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let file = Mutex::new(Some((file, 0)));
    std::thread::scope(|scope| {
        scope.spawn(|| copy(stdout, io::stdout(), &private, &file));
        scope.spawn(|| copy(stderr, io::stderr(), &private, &file));
        child.wait()
    })
}

fn copy(
    source: impl Read,
    mut console: impl Write,
    private: &[String],
    log: &Mutex<Option<(File, u64)>>,
) {
    let mut source = BufReader::new(source);
    let mut line = Vec::new();
    while source
        .read_until(b'\n', &mut line)
        .is_ok_and(|size| size != 0)
    {
        let _ = console.write_all(&line);
        let _ = console.flush();
        let mut text = String::from_utf8_lossy(&line).into_owned();
        line.clear();
        for value in private {
            text = replace_ascii_case(&text, value);
        }
        let mut saved = log.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((ref mut file, ref mut bytes)) = *saved
            && append(file, bytes, text.as_bytes()).is_err()
        {
            *saved = None;
        }
    }
}

fn append(file: &mut File, bytes: &mut u64, line: &[u8]) -> io::Result<()> {
    let line = &line[..line.len().min(MAX_BYTES as usize / 2)];
    if *bytes + line.len() as u64 > MAX_BYTES {
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        const MARKER: &[u8] =
            b"[Older lines rotated. This file contains the latest diagnostics.]\n";
        file.write_all(MARKER)?;
        *bytes = MARKER.len() as u64;
    }
    file.write_all(line)?;
    *bytes += line.len() as u64;
    Ok(())
}

fn replace_ascii_case(text: &str, secret: &str) -> String {
    let folded = text.to_ascii_lowercase();
    let secret = secret.to_ascii_lowercase();
    let mut redacted = String::new();
    let mut end = 0;
    for (start, found) in folded.match_indices(secret.as_str()) {
        redacted.push_str(&text[end..start]);
        redacted.push_str("[redacted]");
        end = start + found.len();
    }
    redacted.push_str(&text[end..]);
    redacted
}

#[cfg(test)]
#[test]
fn local_log_redacts_paths_without_changing_non_ascii_text() {
    let text = r"室内 C:\Example\Player\save 4090 41.3 ms";
    assert_eq!(
        replace_ascii_case(text, r"c:\example\player"),
        r"室内 [redacted]\save 4090 41.3 ms"
    );
}
