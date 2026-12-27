//! Bounded filesystem I/O helpers shared by configuration and state persistence.

use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::Path,
};

use crate::i18n::{Language, diagnostic};

pub const MAX_FILE_BYTES: usize = 1024 * 1024;
const MAX_FILE_BYTES_U64: u64 = MAX_FILE_BYTES as u64;

pub fn read_bounded_bytes(path: &Path, language: Language) -> Result<Option<Vec<u8>>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(path, &error, language)),
    };
    if let Ok(metadata) = file.metadata()
        && metadata.len() > MAX_FILE_BYTES_U64
    {
        return Err(file_too_large_error(path, language));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES_U64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(path, &error, language))?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(file_too_large_error(path, language));
    }
    Ok(Some(bytes))
}

pub fn read_bounded_string(path: &Path, language: Language) -> Result<Option<String>, String> {
    let Some(bytes) = read_bounded_bytes(path, language)? else {
        return Ok(None);
    };
    String::from_utf8(bytes).map(Some).map_err(|error| {
        io_error(
            path,
            &std::io::Error::new(ErrorKind::InvalidData, error),
            language,
        )
    })
}

pub fn write_synced(path: &Path, bytes: &[u8], language: Language) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(path)
        .map_err(|error| io_error(path, &error, language))?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(io_error(path, &error, language));
    }
    Ok(())
}

pub fn remove_if_exists(path: &Path, language: Language) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(path, &error, language)),
    }
}

pub fn io_error(path: &Path, error: &std::io::Error, language: Language) -> String {
    diagnostic(
        language,
        "io",
        &[
            ("path", &path.display().to_string()),
            ("error", &error.to_string()),
        ],
    )
}

pub fn file_too_large_error(path: &Path, language: Language) -> String {
    diagnostic(
        language,
        "file.too_large",
        &[
            ("path", &path.display().to_string()),
            ("limit", &MAX_FILE_BYTES.to_string()),
        ],
    )
}

#[cfg(test)]
pub fn temporary_directory(tag: &str) -> std::path::PathBuf {
    use std::{
        process,
        sync::atomic::{AtomicU64, Ordering},
        time::SystemTime,
    };

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("tpsbar-{tag}-{}-{nanos}-{seq}", process::id()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{
        MAX_FILE_BYTES, read_bounded_bytes, read_bounded_string, remove_if_exists,
        temporary_directory,
    };
    use crate::i18n::Language;

    #[test]
    fn read_bounded_string_rejects_invalid_utf8() -> Result<(), String> {
        let directory = temporary_directory("invalid-utf8");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let path = directory.join("bad.txt");
        fs::write(&path, [0xff_u8, 0xfe, 0xfd]).map_err(|error| error.to_string())?;
        assert!(read_bounded_string(&path, Language::En).is_err());
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn read_bounded_bytes_enforces_exact_max_file_bytes_boundary() -> Result<(), String> {
        let directory = temporary_directory("bounded-limit");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let path = directory.join("limit.bin");

        fs::write(&path, vec![b'a'; MAX_FILE_BYTES]).map_err(|error| error.to_string())?;
        let read = read_bounded_bytes(&path, Language::En)?.ok_or("expected file contents")?;
        assert_eq!(read.len(), MAX_FILE_BYTES);

        fs::write(&path, vec![b'a'; MAX_FILE_BYTES + 1]).map_err(|error| error.to_string())?;
        let Err(error) = read_bounded_bytes(&path, Language::En) else {
            return Err("expected file.too_large error".to_string());
        };
        assert!(error.contains(&MAX_FILE_BYTES.to_string()));

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn remove_if_exists_handles_absent_and_present_paths() -> Result<(), String> {
        let directory = temporary_directory("remove-if-exists");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let path = directory.join("ephemeral.txt");
        remove_if_exists(&path, Language::En)?;
        fs::write(&path, "ok").map_err(|error| error.to_string())?;
        remove_if_exists(&path, Language::En)?;
        assert!(!path.exists());
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }
}
