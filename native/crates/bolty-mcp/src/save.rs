//! Writes attachments to the Downloads folder.

use std::fs::OpenOptions;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

/// Room for " (99)" and an extension under the file system's limit of 255 bytes.
const MAX_NAME_BYTES: usize = 200;
const MAX_COPIES: usize = 1000;

/// The user's own folder: a sandboxed app's home has a link to it.
pub fn downloads() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    home.join("Downloads").canonicalize().ok()
}

/// Never replaces a file; a taken name gets a number, as in Finder.
pub fn save(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let name = safe_name(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name.as_str(), String::new()),
    };
    for copy in 1..=MAX_COPIES {
        let path = folder.join(match copy {
            1 => name.clone(),
            n => format!("{stem} ({n}){ext}"),
        });
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes) {
                    let _ = std::fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// The sender picks the name, so it can't leave the folder, hide itself or pose as another type.
fn safe_name(name: &str) -> String {
    let shown: String = name
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
        .map(|c| if matches!(c, '/' | '\\' | ':') { '-' } else { c })
        .collect();
    let shown = shown.trim().trim_start_matches('.').trim_start();
    if shown.is_empty() {
        return "attachment".into();
    }
    if shown.len() <= MAX_NAME_BYTES {
        return shown.into();
    }
    let ext = match shown.rsplit_once('.') {
        Some((_, ext)) if ext.len() <= 16 => format!(".{ext}"),
        _ => String::new(),
    };
    let mut end = MAX_NAME_BYTES - ext.len();
    while !shown.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ext}", &shown[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_the_folder() {
        assert_eq!(safe_name("../../.zshrc"), "-..-.zshrc");
        assert_eq!(safe_name(".bash_profile"), "bash_profile");
        assert_eq!(safe_name("a/b:c\\d\n.pdf"), "a-b-c-d.pdf");
        assert_eq!(safe_name("invoice\u{202e}fdp.exe"), "invoicefdp.exe");
        for empty in ["", " ", "..", "\u{200b}"] {
            assert_eq!(safe_name(empty), "attachment");
        }
        let long = safe_name(&format!("{}.pdf", "é".repeat(300)));
        assert!(long.len() <= MAX_NAME_BYTES && long.ends_with("é.pdf"));
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = tempfile::tempdir().unwrap();
        let names: Vec<String> = [&b"1"[..], b"2", b"3"]
            .iter()
            .map(|bytes| {
                let path = save(dir.path(), "a.tar.gz", bytes).unwrap();
                assert_eq!(std::fs::read(&path).unwrap(), *bytes);
                path.file_name().unwrap().to_str().unwrap().to_string()
            })
            .collect();
        assert_eq!(names, ["a.tar.gz", "a.tar (2).gz", "a.tar (3).gz"]);
    }
}
