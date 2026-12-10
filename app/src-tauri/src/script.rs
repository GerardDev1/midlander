//! Reading and writing script files. Shared by the desktop app and Android.
//!
//! Fade In scripts (.fadein) are only ever read. Saving always writes a
//! Midlander script (.midlander), so an original Fade In file can't be
//! overwritten by accident.

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Largest script file Midlander will try to open (a feature-length script is well under 1 MB).
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptKind {
    Fadein,
    Midlander,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RawScript {
    /// File name shown in the window title, e.g. "My Script.fadein".
    pub name: String,
    /// Where the script lives: a file path, or on Android a content:// address from the file picker.
    pub path: String,
    pub kind: ScriptKind,
    /// Open Screenplay Format XML (.fadein) or Midlander JSON (.midlander).
    pub content: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SavedScript {
    pub name: String,
    pub path: String,
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".into())
}

pub fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension().map(|e| e.eq_ignore_ascii_case(ext)).unwrap_or(false)
}

pub fn kind_of(path: &Path) -> Option<ScriptKind> {
    if has_ext(path, "fadein") {
        Some(ScriptKind::Fadein)
    } else if has_ext(path, "midlander") {
        Some(ScriptKind::Midlander)
    } else {
        None
    }
}

/// Reads a script file from disk.
pub fn read_script(path: &Path) -> Result<RawScript, String> {
    let name = file_name(path);
    let fail = |why: &str| format!("{name} couldn't be opened: {why}");
    let kind = kind_of(path).ok_or_else(|| fail("Midlander opens Midlander (.midlander) and Fade In (.fadein) scripts."))?;
    let meta = std::fs::metadata(path).map_err(|e| fail(&e.to_string()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(fail("the file is too large to be a screenplay."));
    }
    let bytes = std::fs::read(path).map_err(|e| fail(&e.to_string()))?;
    parse_script(name, path.to_string_lossy().into_owned(), &bytes, Some(kind))
}

/// Reads a script from its bytes: a zip archive holding document.xml (.fadein)
/// or document.json (.midlander). Without a kind (Android's file picker
/// doesn't always give a file name), the contents decide.
pub fn parse_script(name: String, location: String, bytes: &[u8], kind: Option<ScriptKind>) -> Result<RawScript, String> {
    let fail = |why: &str| format!("{name} couldn't be opened: {why}");
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(fail("the file is too large to be a screenplay."));
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| match kind {
        Some(ScriptKind::Fadein) => fail("it isn't a Fade In (.fadein) file, or it is damaged."),
        Some(ScriptKind::Midlander) => fail("it isn't a Midlander script, or it is damaged."),
        None => fail("Midlander opens Midlander (.midlander) and Fade In (.fadein) scripts."),
    })?;
    let names: Vec<String> = archive.file_names().map(String::from).collect();
    let json = names.iter().find(|n| n.as_str() == "document.json");
    let xml = names
        .iter()
        .find(|n| n.as_str() == "document.xml")
        .or_else(|| names.iter().find(|n| n.ends_with(".xml")));
    let (kind, entry_name) = match (kind, json, xml) {
        (Some(ScriptKind::Midlander), Some(j), _) | (None, Some(j), _) => (ScriptKind::Midlander, j.clone()),
        (Some(ScriptKind::Fadein), _, Some(x)) | (None, None, Some(x)) => (ScriptKind::Fadein, x.clone()),
        _ => return Err(fail("there is no screenplay inside the file.")),
    };
    let mut entry = archive.by_name(&entry_name).map_err(|e| fail(&e.to_string()))?;
    if entry.size() > MAX_FILE_BYTES {
        return Err(fail("the screenplay inside is too large."));
    }
    let mut content = String::new();
    entry
        .read_to_string(&mut content)
        .map_err(|_| fail("the screenplay inside couldn't be read as text."))?;
    Ok(RawScript { name, path: location, kind, content })
}

/// The path a save goes to: always a .midlander file.
pub fn midlander_path(path: PathBuf) -> PathBuf {
    if has_ext(&path, "midlander") {
        path
    } else {
        let mut s = path.into_os_string();
        s.push(".midlander");
        PathBuf::from(s)
    }
}

/// A Midlander script's bytes: a zip containing document.json.
pub fn midlander_bytes(json: &str) -> Result<Vec<u8>, String> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        w.start_file("document.json", opts).map_err(|e| e.to_string())?;
        w.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
        w.finish().map_err(|e| e.to_string())?;
    }
    Ok(buf.into_inner())
}

/// Writes a Midlander script safely: to a temporary file next to it first,
/// then renamed over the old one, so a failed save never leaves half a file.
pub fn write_midlander(path: &Path, json: &str) -> Result<(), String> {
    if !has_ext(path, "midlander") {
        return Err("Midlander only saves Midlander (.midlander) scripts.".into());
    }
    let bytes = midlander_bytes(json)?;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".{}.saving-{}", file_name(path), std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The name to show for a script picked on Android. Addresses without a file
/// name (e.g. "msf:12") get a plain name with the right extension.
#[cfg_attr(desktop, allow(dead_code))] // Used on Android.
pub fn display_name(uri: &str, kind: ScriptKind) -> String {
    let name = name_from_uri(uri);
    if kind_of(Path::new(&name)).is_some() {
        name
    } else {
        match kind {
            ScriptKind::Midlander => "Script.midlander".into(),
            ScriptKind::Fadein => "Script.fadein".into(),
        }
    }
}

/// A readable name for a script picked on Android, from its content:// address
/// (e.g. ".../document/primary%3ADocuments%2FDraft.midlander" → "Draft.midlander").
#[cfg_attr(desktop, allow(dead_code))] // Used on Android.
pub fn name_from_uri(uri: &str) -> String {
    let last = uri.rsplit('/').next().unwrap_or(uri);
    let decoded = percent_decode(last);
    let name = decoded.rsplit(['/', ':']).next().unwrap_or(&decoded).trim().to_string();
    if name.is_empty() {
        "Untitled".into()
    } else {
        name
    }
}

#[cfg_attr(desktop, allow(dead_code))] // Used on Android.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(v) = hex {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("midlander-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
        let path = temp_dir().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn zip_with(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            for (name, body) in entries {
                let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
                w.start_file(*name, opts).unwrap();
                w.write_all(body.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn reads_document_xml_from_a_fadein_zip() {
        let path = temp_file("Pier.fadein", &zip_with(&[("other.txt", "x"), ("document.xml", "<document/>")]));
        let script = read_script(&path).unwrap();
        assert_eq!(script.name, "Pier.fadein");
        assert_eq!(script.kind, ScriptKind::Fadein);
        assert_eq!(script.content, "<document/>");
    }

    #[test]
    fn falls_back_to_any_xml_entry() {
        let path = temp_file("Alt.fadein", &zip_with(&[("script.xml", "<document version=\"20\"/>")]));
        assert_eq!(read_script(&path).unwrap().content, "<document version=\"20\"/>");
    }

    #[test]
    fn explains_files_that_are_not_scripts() {
        let path = temp_file("Notes.fadein", b"plain text, not a zip");
        let err = read_script(&path).unwrap_err();
        assert!(err.starts_with("Notes.fadein couldn't be opened"), "{err}");

        let empty = temp_file("Empty.fadein", &zip_with(&[("readme.txt", "hi")]));
        assert!(read_script(&empty).unwrap_err().contains("no screenplay"));

        assert!(read_script(Path::new("/tmp/script.pdf")).unwrap_err().contains(".fadein"));
        assert_eq!(kind_of(Path::new("A.FADEIN")), Some(ScriptKind::Fadein));
    }

    #[test]
    fn saves_and_reopens_a_midlander_script() {
        let path = temp_dir().join("Draft.midlander");
        write_midlander(&path, "{\"format\":\"midlander\"}").unwrap();
        let back = read_script(&path).unwrap();
        assert_eq!(back.kind, ScriptKind::Midlander);
        assert_eq!(back.content, "{\"format\":\"midlander\"}");
        // Saving again replaces the file and leaves no temporary file behind.
        write_midlander(&path, "{\"v\":2}").unwrap();
        assert_eq!(read_script(&path).unwrap().content, "{\"v\":2}");
        let leftovers: Vec<_> = std::fs::read_dir(temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".saving-"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn never_writes_a_fade_in_file() {
        let original = temp_file("Original.fadein", b"original bytes");
        assert!(write_midlander(&original, "{}").is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"original bytes");
        // A name typed in the Save dialog always becomes a .midlander file.
        assert_eq!(midlander_path(PathBuf::from("/x/My Script.fadein")), PathBuf::from("/x/My Script.fadein.midlander"));
        assert_eq!(midlander_path(PathBuf::from("/x/Draft")), PathBuf::from("/x/Draft.midlander"));
        assert_eq!(midlander_path(PathBuf::from("/x/Draft.midlander")), PathBuf::from("/x/Draft.midlander"));
    }

    #[test]
    fn android_picks_are_recognised_by_their_contents() {
        // The file picker may hand over an address with no file name at all.
        let m = parse_script("Script".into(), "content://x/document/msf%3A12".into(), &midlander_bytes("{\"a\":1}").unwrap(), None).unwrap();
        assert_eq!(m.kind, ScriptKind::Midlander);
        let f = parse_script("Script".into(), "content://x/1".into(), &zip_with(&[("document.xml", "<document/>")]), None).unwrap();
        assert_eq!(f.kind, ScriptKind::Fadein);
        assert!(parse_script("Script".into(), "c".into(), b"not a zip", None).is_err());
        assert_eq!(
            name_from_uri("content://com.android.externalstorage.documents/document/primary%3ADocuments%2FDraft%20One.midlander"),
            "Draft One.midlander"
        );
        assert_eq!(name_from_uri("content://downloads/document/msf%3A12"), "12");
        assert_eq!(display_name("content://downloads/document/msf%3A12", ScriptKind::Midlander), "Script.midlander");
        assert_eq!(display_name("content://d/document/primary%3AOld.fadein", ScriptKind::Fadein), "Old.fadein");
    }
}
