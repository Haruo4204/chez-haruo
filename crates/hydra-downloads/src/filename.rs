//! Download file names: from Content-Disposition or the URL, made safe for
//! the file system.

/// Decodes percent escapes; `None` when the escapes are invalid.
pub fn decode_uri_component(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = value.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A name Windows accepts, for one file: characters it refuses become "_", and
/// it never names a folder above (`..`) or a device (`NUL`).
pub fn sanitize_filename(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| (*c as u32) >= 32)
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    // Windows drops the dots and spaces at the end: "..." is ".."
    let name = name.trim_start().trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return "download".into();
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_lowercase();
    let is_port = |port: &str| {
        stem.strip_prefix(port)
            .is_some_and(|n| n.len() == 1 && n != "0" && n.as_bytes()[0].is_ascii_digit())
    };
    if matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || is_port("com") || is_port("lpt") {
        return format!("_{name}");
    }
    name.to_string()
}

/// The folder an archive called `archive` is extracted to: always a new name
/// right below the download folder, whatever the archive is called.
pub fn extracted_name(archive: &str) -> String {
    let path = std::path::Path::new(archive);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let stem = std::path::Path::new(&*name)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let below = path.parent().filter(|parent| {
        parent.components().count() > 0
            && parent
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
    });
    let name = sanitize_filename(&stem);
    match below {
        Some(parent) => parent.join(name).to_string_lossy().into_owned(),
        None => name,
    }
}

/// Whether `name` stays inside the folder it is joined to.
pub fn is_inside(name: &str) -> bool {
    let mut parts = std::path::Path::new(name).components().peekable();
    parts.peek().is_some() && parts.all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// `name`, or `name (2)`, `name (3)`… when `folder` already has it: a download
/// never touches a file it didn't write.
pub fn unused(folder: &std::path::Path, name: &str) -> String {
    if !folder.join(name).exists() {
        return name.to_string();
    }
    let path = std::path::Path::new(name);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .map(|ext| format!(".{}", ext.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| {
            path.with_file_name(format!("{stem} ({n}){ext}"))
                .to_string_lossy()
                .into_owned()
        })
        .find(|name| !folder.join(name).exists())
        .unwrap_or_default()
}

/// `name`, or `name (2)`… for a folder in `parent` that is neither there nor
/// `taken` by another download.
pub fn unused_folder(
    parent: &std::path::Path,
    name: &str,
    taken: impl Fn(&std::path::Path) -> bool,
) -> String {
    let free = |name: &String| {
        let path = parent.join(name);
        !path.exists() && !taken(&path)
    };
    std::iter::once(name.to_string())
        .chain((2..).map(|n| format!("{name} ({n})")))
        .find(free)
        .unwrap_or_default()
}

fn basename(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

fn decode_filename_value(value: &str) -> Option<String> {
    let normalized = value.trim();
    if normalized.is_empty() {
        return None;
    }
    let sanitize = |name: &str| {
        let name = basename(name);
        if name
            .chars()
            .all(|c| c == '.' || c.is_whitespace() || (c as u32) < 32)
        {
            return String::new();
        }
        sanitize_filename(name)
    };
    let sanitized = match decode_uri_component(normalized) {
        Some(decoded) => sanitize(&decoded),
        None => sanitize(normalized),
    };
    (!sanitized.is_empty()).then_some(sanitized)
}

fn strip_quotes(value: &str) -> &str {
    let v = value.trim();
    let v = v.strip_prefix(['"', '\'']).unwrap_or(v);
    v.strip_suffix(['"', '\'']).unwrap_or(v)
}

/// Every `name\s*=\s*value` (value up to the next ";"), case-insensitive.
fn params<'a>(header: &'a str, name: &str) -> Vec<&'a str> {
    let lower = header.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(pos) = lower[from..].find(name) {
        let after = from + pos + name.len();
        let rest = &header[after..];
        let trimmed = rest.trim_start();
        if let Some(value) = trimmed.strip_prefix('=') {
            let value = value.trim_start();
            let end = value.find(';').unwrap_or(value.len());
            if !value[..end].is_empty() {
                found.push(&value[..end]);
            }
        }
        from = after;
    }
    found
}

pub fn content_disposition_filename(header: Option<&str>) -> Option<String> {
    let header = header?;
    if let Some(raw) = params(header, "filename*").first() {
        let raw = strip_quotes(raw);
        let encoded = match raw.split_once("''") {
            Some((_, rest)) => rest,
            None => raw,
        };
        if let Some(decoded) = decode_filename_value(encoded) {
            return Some(decoded);
        }
    }
    // /filename\s*=/: the first "filename=" (not "filename*=").
    params(header, "filename")
        .first()
        .and_then(|raw| decode_filename_value(strip_quotes(raw)))
}

fn is_magnet(value: &str) -> bool {
    value.trim().to_lowercase().starts_with("magnet:")
}

fn hash_hint(value: Option<&str>) -> Option<String> {
    let value = value?;
    if is_magnet(value) || !value.contains('#') {
        return None;
    }
    let hash = value.split('#').nth(1)?;
    if hash.is_empty() || hash.starts_with("http") || !hash.contains('.') || hash.contains('=') {
        return None;
    }
    Some(hash.to_string())
}

/// The last path segment when it looks like a file name (has a dot).
pub fn filename_from_path(value: &str) -> Option<String> {
    if is_magnet(value) {
        return None;
    }
    let url = reqwest::Url::parse(value).ok()?;
    let name = url.path().rsplit('/').next()?;
    if name.contains('.') {
        decode_uri_component(name)
    } else {
        None
    }
}

pub fn extract_download_filename(url: &str, original_url: Option<&str>) -> Option<String> {
    hash_hint(original_url)
        .or_else(|| hash_hint(Some(url)))
        .or_else(|| filename_from_path(url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_never_leaves_the_download_folder() {
        for archive in [
            "...zip", "..zip", "....zip", " ..zip", ".. .zip", ".zip", "a/...zip",
        ] {
            let name = extracted_name(archive);
            assert!(is_inside(&name), "{archive} gave {name}");
            assert_ne!(name.trim_end_matches(['.', ' ']), "", "{archive}");
        }
        assert_eq!(extracted_name("Game v1.2.zip"), "Game v1.2");
        assert_eq!(extracted_name("../../Game.zip"), "Game");
        assert_eq!(sanitize_filename(".."), "download");
        assert_eq!(sanitize_filename("nul.zip"), "_nul.zip");
        assert_eq!(sanitize_filename("COM1"), "_COM1");
        assert_eq!(sanitize_filename("company.zip"), "company.zip");
        assert!(!is_inside("../a") && !is_inside("C:\\a") && !is_inside(""));
        assert_eq!(
            content_disposition_filename(Some("attachment; filename=\"..\"")),
            None
        );
    }

    #[test]
    fn a_name_in_use_gets_a_number() {
        let folder = std::env::temp_dir().join(format!("unused-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("Photos")).unwrap();
        std::fs::write(folder.join("setup.exe"), b"mine").unwrap();
        std::fs::write(folder.join("setup (2).exe"), b"mine").unwrap();
        assert_eq!(unused(&folder, "setup.exe"), "setup (3).exe");
        assert_eq!(unused(&folder, "Photos"), "Photos (2)");
        assert_eq!(unused(&folder, "new.zip"), "new.zip");
        std::fs::create_dir_all(folder.join("Dr. Mario")).unwrap();
        let queued = folder.join("Prey");
        let taken = |path: &std::path::Path| path == queued;
        assert_eq!(unused_folder(&folder, "Dr. Mario", taken), "Dr. Mario (2)");
        assert_eq!(unused_folder(&folder, "Prey", taken), "Prey (2)");
        assert_eq!(unused_folder(&folder, "Hades", taken), "Hades");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
