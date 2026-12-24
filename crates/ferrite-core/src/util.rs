use std::path::{Path, PathBuf};

/// Taille lisible en unités décimales (comme le Finder) : 1,2 Go.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["o", "Ko", "Mo", "Go", "To", "Po"];
    if bytes < 1000 {
        return format!("{bytes} o");
    }
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    let s = if v >= 100.0 { format!("{v:.0}") } else { format!("{v:.1}") };
    format!("{} {}", s.replace('.', ","), UNITS[i])
}

/// Débit lisible : 1,2 Go/s.
pub fn format_rate(bytes_per_sec: f64) -> String {
    format!("{}/s", format_size(bytes_per_sec.max(0.0) as u64))
}

/// Durée lisible : 1 h 02 min, 3 min 05 s, 12 s.
pub fn format_duration(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "—".into();
    }
    let s = secs.round() as u64;
    if s >= 3600 {
        format!("{} h {:02} min", s / 3600, (s % 3600) / 60)
    } else if s >= 60 {
        format!("{} min {:02} s", s / 60, s % 60)
    } else {
        format!("{s} s")
    }
}

/// Trouve un nom libre à la manière du Finder : `photo.jpg` → `photo 2.jpg`.
pub fn unique_path(path: &Path) -> PathBuf {
    if std::fs::symlink_metadata(path).is_err() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or(Path::new(""));
    let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    for n in 2.. {
        let candidate = parent.join(numbered_name(&file, n));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
    unreachable!()
}

/// `rapport.pdf`, 3 → `rapport 3.pdf` ; `dossier`, 2 → `dossier 2`.
pub fn numbered_name(file: &str, n: u32) -> String {
    match file.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && !ext.contains(' ') => {
            format!("{stem} {n}.{ext}")
        }
        _ => format!("{file} {n}"),
    }
}

/// Extensions déjà compressées : inutile de les recompresser sur le réseau.
pub fn is_incompressible_ext(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "jxl"
            | "mp4" | "m4v" | "mov" | "mkv" | "avi" | "webm" | "hevc"
            | "mp3" | "m4a" | "aac" | "ogg" | "opus" | "flac"
            | "zip" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "lz4" | "br"
            | "dmg" | "pkg" | "ipa" | "apk" | "jar" | "docx" | "xlsx" | "pptx" | "pages"
            | "numbers" | "key" | "pdf" | "sparsebundle" | "aar"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(format_size(999), "999 o");
        assert_eq!(format_size(1_234), "1,2 Ko");
        assert_eq!(format_size(5_000_000_000), "5,0 Go");
        assert_eq!(format_size(123_000_000), "123 Mo");
    }

    #[test]
    fn numbered() {
        assert_eq!(numbered_name("photo.jpg", 2), "photo 2.jpg");
        assert_eq!(numbered_name("dossier", 3), "dossier 3");
        assert_eq!(numbered_name(".zshrc", 2), ".zshrc 2");
    }
}
