//! Zapis i odczyt plików danych użytkownika.
//!
//! Zapis jest atomowy: plik tymczasowy w tym samym katalogu, `fsync`, `rename`, a na Uniksie
//! jeszcze `fsync` katalogu. Odczyt ma limit rozmiaru. Uszkodzonego pliku nigdy się nie
//! nadpisuje: [`load_or_default`] najpierw odkłada go obok pod nazwą `*.uszkodzony-N`.

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Największy plik JSON, jaki wczytujemy (ustawienia, konta). Większy uznajemy za uszkodzony.
pub const MAX_JSON_SIZE: u64 = 4 * 1024 * 1024;

/// Błąd odczytu albo zapisu pliku danych.
#[derive(Debug)]
pub enum StoreError {
    /// Błąd systemu plików (brak uprawnień, pełny dysk…).
    Io { path: PathBuf, source: io::Error },
    /// Plik większy niż [`MAX_JSON_SIZE`].
    TooLarge { path: PathBuf, size: u64 },
    /// Plik nie jest poprawnym JSON-em albo ma złą strukturę.
    Corrupt { path: PathBuf, reason: String },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::TooLarge { path, size } => {
                write!(
                    f,
                    "{}: plik za duży ({size} B, limit {MAX_JSON_SIZE} B)",
                    path.display()
                )
            }
            Self::Corrupt { path, reason } => {
                write!(f, "{}: uszkodzony plik ({reason})", path.display())
            }
        }
    }
}

impl std::error::Error for StoreError {}

fn io_err(path: &Path, source: io::Error) -> StoreError {
    StoreError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Zapisuje `body` do `path` atomowo. Przy błędzie stary plik zostaje nietknięty.
pub fn write_atomic(path: &Path, body: &[u8]) -> Result<(), StoreError> {
    write_atomic_inner(path, body, false)
}

/// Jak [`write_atomic`], ale plik jest czytelny tylko dla właściciela (na Uniksie `0600`).
/// Dla plików z sekretami (hasła kont).
pub fn write_atomic_private(path: &Path, body: &[u8]) -> Result<(), StoreError> {
    write_atomic_inner(path, body, true)
}

fn write_atomic_inner(path: &Path, body: &[u8], private: bool) -> Result<(), StoreError> {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path.file_name().ok_or_else(|| {
        io_err(
            path,
            io::Error::new(io::ErrorKind::InvalidInput, "brak nazwy pliku"),
        )
    })?;
    let tmp = dir.join(format!(
        ".{}.tmp.{}",
        name.to_string_lossy(),
        std::process::id()
    ));

    let result = (|| {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        #[cfg(not(unix))]
        let _ = private;
        let mut file = opts.open(&tmp)?;
        file.write_all(body)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        fs::File::open(dir)?.sync_all()?;
        Ok(())
    })();

    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(io_err(path, e));
    }
    Ok(())
}

/// Zapisuje wartość jako sformatowany JSON (atomowo).
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
    let body = to_json(path, value)?;
    write_atomic(path, &body)
}

/// Jak [`save_json`], ale plik tylko dla właściciela.
pub fn save_json_private<T: Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
    let body = to_json(path, value)?;
    write_atomic_private(path, &body)
}

fn to_json<T: Serialize>(path: &Path, value: &T) -> Result<Vec<u8>, StoreError> {
    let mut body = serde_json::to_vec_pretty(value).map_err(|e| StoreError::Corrupt {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })?;
    body.push(b'\n');
    Ok(body)
}

/// Wczytuje JSON. `Ok(None)`, gdy pliku nie ma.
pub fn load_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, StoreError> {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(path, e)),
    };
    if meta.len() > MAX_JSON_SIZE {
        return Err(StoreError::TooLarge {
            path: path.to_path_buf(),
            size: meta.len(),
        });
    }
    let body = fs::read(path).map_err(|e| io_err(path, e))?;
    // Plik mógł urosnąć między `metadata` a `read`.
    if body.len() as u64 > MAX_JSON_SIZE {
        return Err(StoreError::TooLarge {
            path: path.to_path_buf(),
            size: body.len() as u64,
        });
    }
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| StoreError::Corrupt {
            path: path.to_path_buf(),
            reason: e.to_string(),
        })
}

/// Wynik [`load_or_default`].
#[derive(Debug)]
pub struct Loaded<T> {
    pub value: T,
    /// Gdzie odłożono uszkodzony plik (gdy był uszkodzony) – do pokazania użytkownikowi.
    pub quarantined: Option<PathBuf>,
}

/// Wczytuje JSON albo daje wartość domyślną, gdy pliku nie ma.
///
/// Uszkodzony albo za duży plik jest przenoszony obok (`*.uszkodzony-N`), więc późniejszy zapis
/// go nie nadpisze. Błąd systemu plików (np. brak uprawnień) jest zwracany: wtedy wywołujący nie
/// powinien zapisywać pod tą ścieżką, bo nie wie, co w niej jest.
pub fn load_or_default<T: DeserializeOwned + Default>(
    path: &Path,
) -> Result<Loaded<T>, StoreError> {
    match load_json(path) {
        Ok(Some(value)) => Ok(Loaded {
            value,
            quarantined: None,
        }),
        Ok(None) => Ok(Loaded {
            value: T::default(),
            quarantined: None,
        }),
        Err(StoreError::Io { path, source }) => Err(StoreError::Io { path, source }),
        Err(StoreError::TooLarge { .. } | StoreError::Corrupt { .. }) => {
            let aside = quarantine(path)?;
            Ok(Loaded {
                value: T::default(),
                quarantined: Some(aside),
            })
        }
    }
}

/// Przenosi plik pod pierwszą wolną nazwę `<nazwa>.uszkodzony-N`.
fn quarantine(path: &Path) -> Result<PathBuf, StoreError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    for n in 1..=1000 {
        let aside = path.with_file_name(format!("{name}.uszkodzony-{n}"));
        if !aside.exists() {
            fs::rename(path, &aside).map_err(|e| io_err(path, e))?;
            return Ok(aside);
        }
    }
    Err(io_err(
        path,
        io::Error::other("za dużo odłożonych uszkodzonych plików"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir;
    use serde::Deserialize;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Sample {
        a: u32,
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = test_dir("store-round-trip");
        let p = dir.join("x.json");
        assert!(load_json::<Sample>(&p).unwrap().is_none());
        save_json(&p, &Sample { a: 7 }).unwrap();
        assert_eq!(load_json::<Sample>(&p).unwrap(), Some(Sample { a: 7 }));
        // Bez pozostałości po pliku tymczasowym.
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("x.json")]);
    }

    #[test]
    fn corrupt_file_is_moved_aside_not_overwritten() {
        let dir = test_dir("store-corrupt");
        let p = dir.join("x.json");
        fs::write(&p, b"{ to nie json").unwrap();
        let loaded = load_or_default::<Sample>(&p).unwrap();
        assert_eq!(loaded.value, Sample::default());
        let aside = loaded.quarantined.expect("odłożony plik");
        assert_eq!(fs::read(&aside).unwrap(), b"{ to nie json");
        assert!(!p.exists());
        // Drugi uszkodzony plik nie nadpisuje pierwszego odłożonego.
        fs::write(&p, b"[]").unwrap();
        let second = load_or_default::<Sample>(&p).unwrap().quarantined.unwrap();
        assert_ne!(second, aside);
        assert_eq!(fs::read(&aside).unwrap(), b"{ to nie json");
    }

    #[test]
    fn too_large_file_is_rejected() {
        let dir = test_dir("store-large");
        let p = dir.join("x.json");
        let f = fs::File::create(&p).unwrap();
        f.set_len(MAX_JSON_SIZE + 1).unwrap();
        assert!(matches!(
            load_json::<Sample>(&p),
            Err(StoreError::TooLarge { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn private_file_has_owner_only_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = test_dir("store-private");
        let p = dir.join("s.json");
        save_json_private(&p, &Sample { a: 1 }).unwrap();
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
