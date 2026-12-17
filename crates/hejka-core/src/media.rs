//! Obrazki i pliki z zewnątrz: rozpoznanie rodzaju obrazka po zawartości, limity awatarów,
//! pamięć awatarów w katalogu danych i bezpieczne nazwy plików odbieranych z sieci.
//!
//! Wszystko, co tu wchodzi, jest obce (awatar z wizytówki albo PEP, nazwa pliku z oferty, adres
//! z wiadomości) – rodzaj ustalamy po sygnaturze, nie po deklaracji nadawcy, a nazwa pliku nigdy
//! nie wychodzi poza wskazany katalog.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::store::{self, StoreError};

/// Największy awatar cudzy (po zdekodowaniu Base64) – zapas ponad limit własnego (100 KB we wzorze).
pub const MAX_AVATAR: usize = 256 * 1024;
/// Największa liczba zapamiętanych przypisań „adres → awatar”.
pub const MAX_AVATAR_INDEX: usize = 10_000;
/// Najdłuższa nazwa pliku (znaki), jaką zapisujemy na dysku.
pub const MAX_FILE_NAME: usize = 120;

/// Rodzaj obrazka rozpoznany po sygnaturze.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageKind {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl ImageKind {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Gif => "gif",
            Self::Webp => "webp",
        }
    }
}

/// Rodzaj obrazka po pierwszych bajtach; inne formaty (SVG, BMP, ICO…) – `None`.
pub fn sniff(data: &[u8]) -> Option<ImageKind> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageKind::Png)
    } else if data.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageKind::Jpeg)
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some(ImageKind::Gif)
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some(ImageKind::Webp)
    } else {
        None
    }
}

/// Największy obrazek w wiadomości sieci wtyczki (API 3 wtyczek protokołowych).
pub const MAX_CHAT_IMAGE: usize = 1024 * 1024;
/// Katalog obrazków z wiadomości sieci wtyczek w katalogu danych programu.
pub const CHAT_IMAGES_DIR: &str = "obrazki";

/// Nazwa pliku obrazka z wiadomości: `<SHA-1 treści>.<rozszerzenie>` (nadaje ją rdzeń, nie nadawca).
pub fn is_chat_image_name(name: &str) -> bool {
    name.split_once('.')
        .is_some_and(|(hash, ext)| is_hash(hash) && matches!(ext, "png" | "jpg" | "gif" | "webp"))
}

/// Największy odebrany plik (obrazek ponad [`MAX_CHAT_IMAGE`] albo nagranie) pokazywany w oknie rozmowy.
pub const MAX_CHAT_MEDIA: usize = 16 * 1024 * 1024;
/// Katalog kopii odebranych obrazków i nagrań pokazywanych w rozmowie (w katalogu danych programu).
pub const CHAT_MEDIA_DIR: &str = "media";

/// Rodzaj nagrania dźwiękowego rozpoznany po sygnaturze (i rozszerzeniu, gdy sygnatura jest wspólna
/// z innymi formatami – kontener MP4, ramka MPEG).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioKind {
    M4a,
    Mp3,
    Ogg,
    Wav,
    Aac,
    Webm,
}

impl AudioKind {
    pub fn mime(self) -> &'static str {
        match self {
            Self::M4a => "audio/mp4",
            Self::Mp3 => "audio/mpeg",
            Self::Ogg => "audio/ogg",
            Self::Wav => "audio/wav",
            Self::Aac => "audio/aac",
            Self::Webm => "audio/webm",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::M4a => "m4a",
            Self::Mp3 => "mp3",
            Self::Ogg => "ogg",
            Self::Wav => "wav",
            Self::Aac => "aac",
            Self::Webm => "webm",
        }
    }

    fn from_ext(ext: &str) -> Option<Self> {
        Some(match ext {
            "m4a" => Self::M4a,
            "mp3" => Self::Mp3,
            "ogg" => Self::Ogg,
            "wav" => Self::Wav,
            "aac" => Self::Aac,
            "webm" => Self::Webm,
            _ => return None,
        })
    }
}

/// Nagranie po pierwszych bajtach; `name` – nazwa z oferty (rozstrzyga tylko przy kontenerze MP4).
pub fn sniff_audio(data: &[u8], name: &str) -> Option<AudioKind> {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if data.starts_with(b"OggS") {
        Some(AudioKind::Ogg)
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WAVE" {
        Some(AudioKind::Wav)
    } else if data.len() >= 12 && &data[4..8] == b"ftyp" {
        // MP4 bywa też filmem – nagranie tylko z marką audio albo z rozszerzeniem nagrania.
        let brand = &data[8..12];
        (brand.starts_with(b"M4A")
            || brand.starts_with(b"M4B")
            || matches!(ext.as_str(), "m4a" | "aac"))
        .then_some(AudioKind::M4a)
    } else if data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        // WebM (EBML) bywa filmem – nagranie tylko z rozszerzeniem nagrania (zapis z okna rozmowy).
        matches!(ext.as_str(), "webm" | "weba").then_some(AudioKind::Webm)
    } else if data.starts_with(b"ID3") {
        Some(AudioKind::Mp3)
    } else if data.len() >= 2 && data[0] == 0xff && data[1] & 0xf6 == 0xf0 {
        Some(AudioKind::Aac)
    } else if data.len() >= 2 && data[0] == 0xff && data[1] & 0xe0 == 0xe0 && ext == "mp3" {
        Some(AudioKind::Mp3)
    } else {
        None
    }
}

/// Rodzaj kopii w [`CHAT_MEDIA_DIR`] po nazwie `<SHA-1 treści>.<rozszerzenie>` (nadaje ją rdzeń).
pub enum ChatMedia {
    Image(ImageKind),
    Audio(AudioKind),
}

/// Odebrany plik do pokazania w rozmowie: obrazek albo nagranie w limicie [`MAX_CHAT_MEDIA`].
pub fn sniff_chat_media(data: &[u8], name: &str) -> Option<ChatMedia> {
    if data.is_empty() || data.len() > MAX_CHAT_MEDIA {
        return None;
    }
    sniff(data)
        .map(ChatMedia::Image)
        .or_else(|| sniff_audio(data, name).map(ChatMedia::Audio))
}

impl ChatMedia {
    pub fn ext(&self) -> &'static str {
        match self {
            Self::Image(k) => k.ext(),
            Self::Audio(k) => k.ext(),
        }
    }

    pub fn mime(&self) -> &'static str {
        match self {
            Self::Image(k) => k.mime(),
            Self::Audio(k) => k.mime(),
        }
    }

    /// Rodzaj zapisanej kopii po nazwie; nazwa spoza rdzenia – `None`.
    pub fn from_name(name: &str) -> Option<Self> {
        let (hash, ext) = name.split_once('.')?;
        if !is_hash(hash) {
            return None;
        }
        match ext {
            "png" => Some(Self::Image(ImageKind::Png)),
            "jpg" => Some(Self::Image(ImageKind::Jpeg)),
            "gif" => Some(Self::Image(ImageKind::Gif)),
            "webp" => Some(Self::Image(ImageKind::Webp)),
            e => AudioKind::from_ext(e).map(Self::Audio),
        }
    }
}

/// Skrót awatara (SHA-1, 40 małych cyfr szesnastkowych – XEP-0153 i XEP-0084).
pub fn is_hash(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Awatar sprawdzony: rodzaj z sygnatury, rozmiar w limicie.
pub fn check_avatar(data: &[u8]) -> Option<ImageKind> {
    if data.is_empty() || data.len() > MAX_AVATAR {
        return None;
    }
    sniff(data)
}

/// Pamięć awatarów: pliki `avatars/<skrót>` i przypisanie adresu do skrótu (`avatars/index.json`).
/// Plik jest nazwany skrótem – nazwa nie pochodzi od nadawcy; odczyt sprawdza rozmiar i rodzaj.
#[derive(Clone, Debug)]
pub struct AvatarStore {
    dir: PathBuf,
    index: AvatarIndex,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AvatarIndex {
    #[serde(default)]
    pub by_jid: BTreeMap<String, String>,
}

impl AvatarIndex {
    fn sanitize(&mut self) {
        self.by_jid
            .retain(|jid, hash| !jid.is_empty() && jid.len() <= 3071 && is_hash(hash));
        while self.by_jid.len() > MAX_AVATAR_INDEX {
            let Some(k) = self.by_jid.keys().next().cloned() else {
                break;
            };
            self.by_jid.remove(&k);
        }
    }
}

impl AvatarStore {
    pub const DIR: &'static str = "avatars";
    pub const INDEX: &'static str = "index.json";

    /// Otwiera pamięć w `root/avatars`; uszkodzony spis – odłożony, pamięć od nowa.
    pub fn open(root: &Path) -> Result<Self, StoreError> {
        let dir = root.join(Self::DIR);
        fs::create_dir_all(&dir).map_err(|source| StoreError::Io {
            path: dir.clone(),
            source,
        })?;
        let mut index: AvatarIndex = store::load_or_default(&dir.join(Self::INDEX))?.value;
        index.sanitize();
        Ok(Self { dir, index })
    }

    /// Skrót awatara przypisany do adresu.
    pub fn hash_of(&self, jid: &str) -> Option<&str> {
        self.index.by_jid.get(jid).map(String::as_str)
    }

    /// Wszystkie przypisania „adres → skrót”.
    pub fn index(&self) -> &BTreeMap<String, String> {
        &self.index.by_jid
    }

    /// Czy obrazek o tym skrócie jest na dysku.
    pub fn has(&self, hash: &str) -> bool {
        is_hash(hash) && self.dir.join(hash).is_file()
    }

    /// Zapisuje obrazek (po sprawdzeniu) pod skrótem; skrót liczy wywołujący (SHA-1 treści).
    pub fn put(&self, hash: &str, data: &[u8]) -> Result<ImageKind, String> {
        if !is_hash(hash) {
            return Err("Nieprawidłowy skrót awatara".into());
        }
        let kind = check_avatar(data).ok_or("Awatar nie jest obrazkiem albo jest za duży")?;
        let path = self.dir.join(hash);
        if !path.is_file() {
            store::write_atomic(&path, data).map_err(|e| e.to_string())?;
        }
        Ok(kind)
    }

    /// Obrazek o skrócie z dysku (sprawdzony jak przy zapisie).
    pub fn get(&self, hash: &str) -> Option<(ImageKind, Vec<u8>)> {
        if !is_hash(hash) {
            return None;
        }
        let f = fs::File::open(self.dir.join(hash)).ok()?;
        let mut data = Vec::new();
        f.take(MAX_AVATAR as u64 + 1).read_to_end(&mut data).ok()?;
        check_avatar(&data).map(|k| (k, data))
    }

    /// Przypisuje adresowi skrót (pusty – brak awatara). Zwraca `true`, gdy coś się zmieniło.
    pub fn assign(&mut self, jid: &str, hash: Option<&str>) -> Result<bool, StoreError> {
        let jid = jid.trim();
        if jid.is_empty() || jid.len() > 3071 {
            return Ok(false);
        }
        let changed = match hash {
            Some(h) if !is_hash(h) => return Ok(false),
            Some(h) => {
                self.index
                    .by_jid
                    .insert(jid.to_owned(), h.to_owned())
                    .as_deref()
                    != Some(h)
            }
            None => self.index.by_jid.remove(jid).is_some(),
        };
        if changed {
            self.index.sanitize();
            store::save_json(&self.dir.join(Self::INDEX), &self.index)?;
        }
        Ok(changed)
    }
}

/// Nazwa pliku z sieci zdatna do zapisu: tylko ostatni człon ścieżki, bez znaków sterujących
/// i zabronionych w Windows, bez kropek i spacji na końcach, bez nazw urządzeń (`CON`, `NUL`…),
/// do [`MAX_FILE_NAME`] znaków (rozszerzenie zostaje). Pusta – „plik”.
pub fn safe_file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut s: String = last
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    s = s
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_owned();
    if s.chars().count() > MAX_FILE_NAME {
        let (stem, ext) = match s.rsplit_once('.') {
            Some((a, b)) if !a.is_empty() && b.chars().count() <= 10 => {
                (a.to_owned(), format!(".{b}"))
            }
            _ => (s.clone(), String::new()),
        };
        let keep = MAX_FILE_NAME - ext.chars().count();
        s = stem
            .chars()
            .take(keep)
            .collect::<String>()
            .trim_end()
            .to_owned()
            + &ext;
    }
    let stem = s.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        s.insert(0, '_');
    }
    if s.is_empty() { "plik".into() } else { s }
}

/// Wolna ścieżka w `dir` dla nazwy `name` (po [`safe_file_name`]): `plik.txt`, `plik (2).txt`…
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let name = safe_file_name(name);
    let first = dir.join(&name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((a, b)) if !a.is_empty() => (a.to_owned(), format!(".{b}")),
        _ => (name.clone(), String::new()),
    };
    for n in 2..10_000 {
        let p = dir.join(format!("{stem} ({n}){ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem} ({}){ext}", std::process::id()))
}

/// Rozmiar w czytelnej postaci (wzór: „12,3 KB” w oknie transferów).
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", UNITS[u]).replace('.', ",")
}

#[cfg(test)]
mod tests {
    #[test]
    fn chat_image_names_come_only_from_the_core() {
        let h = "0123456789abcdef0123456789abcdef01234567";
        assert!(is_chat_image_name(&format!("{h}.png")));
        assert!(is_chat_image_name(&format!("{h}.webp")));
        for bad in [
            format!("{h}.svg"),
            format!("../{h}.png"),
            "a.png".into(),
            format!("{h}.png.png"),
            h.to_owned(),
        ] {
            assert!(!is_chat_image_name(&bad), "{bad}");
        }
    }

    use super::*;

    #[test]
    fn received_media_is_recognised_by_content() {
        let mut m4a = vec![0, 0, 0, 0x20];
        m4a.extend_from_slice(b"ftypM4A \0\0\0\0");
        assert_eq!(sniff_audio(&m4a, "x.bin"), Some(AudioKind::M4a));
        let mut mp4 = vec![0, 0, 0, 0x20];
        mp4.extend_from_slice(b"ftypisom\0\0\0\0");
        assert_eq!(sniff_audio(&mp4, "film.mp4"), None);
        assert_eq!(sniff_audio(&mp4, "glos.m4a"), Some(AudioKind::M4a));
        assert_eq!(sniff_audio(b"OggS\0\x02", "a"), Some(AudioKind::Ogg));
        assert_eq!(sniff_audio(b"ID3\x04\0", "a"), Some(AudioKind::Mp3));
        assert_eq!(
            sniff_audio(&[0xff, 0xfb, 0x90], "a.mp3"),
            Some(AudioKind::Mp3)
        );
        assert_eq!(sniff_audio(&[0xff, 0xf1, 0x50], "a"), Some(AudioKind::Aac));
        assert_eq!(sniff_audio(b"<svg>", "a.mp3"), None);
        let ebml = [0x1a, 0x45, 0xdf, 0xa3, 0x9f];
        assert_eq!(sniff_audio(&ebml, "1.webm"), Some(AudioKind::Webm));
        assert_eq!(sniff_audio(&ebml, "film.mkv"), None);
        assert!(matches!(
            sniff_chat_media(b"GIF89a....", "a.txt"),
            Some(ChatMedia::Image(ImageKind::Gif))
        ));
        assert!(sniff_chat_media(b"", "a.mp3").is_none());
        assert!(sniff_chat_media(&vec![b'O'; MAX_CHAT_MEDIA + 1], "a").is_none());
    }

    #[test]
    fn chat_media_names_come_only_from_the_core() {
        let h = "0123456789abcdef0123456789abcdef01234567";
        assert!(matches!(
            ChatMedia::from_name(&format!("{h}.m4a")),
            Some(ChatMedia::Audio(AudioKind::M4a))
        ));
        assert!(matches!(
            ChatMedia::from_name(&format!("{h}.jpg")),
            Some(ChatMedia::Image(ImageKind::Jpeg))
        ));
        for bad in [
            format!("{h}.exe"),
            format!("../{h}.m4a"),
            "a.m4a".into(),
            format!("{h}.m4a.m4a"),
        ] {
            assert!(ChatMedia::from_name(&bad).is_none(), "{bad}");
        }
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nreszta";

    #[test]
    fn images_are_recognised_by_signature() {
        assert_eq!(sniff(PNG), Some(ImageKind::Png));
        assert_eq!(sniff(&[0xff, 0xd8, 0xff, 0xe0]), Some(ImageKind::Jpeg));
        assert_eq!(sniff(b"GIF89a..."), Some(ImageKind::Gif));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some(ImageKind::Webp));
        assert_eq!(sniff(b"<svg xmlns='http://www.w3.org/2000/svg'/>"), None);
        assert_eq!(sniff(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(sniff(b""), None);
        assert_eq!(check_avatar(&vec![0x89; MAX_AVATAR + 1]), None);
        let mut big = PNG.to_vec();
        big.resize(MAX_AVATAR + 1, 0);
        assert_eq!(check_avatar(&big), None);
    }

    #[test]
    fn hashes_are_strict() {
        assert!(is_hash("da39a3ee5e6b4b0d3255bfef95601890afd80709"));
        assert!(!is_hash("DA39A3EE5E6B4B0D3255BFEF95601890AFD80709"));
        assert!(!is_hash("../../etc/passwd/aaaaaaaaaaaaaaaaaaaaaaaaa"));
        assert!(!is_hash(""));
    }

    #[test]
    fn avatar_store_round_trip() {
        let root = crate::test_dir("avatars");
        let mut s = AvatarStore::open(&root).unwrap();
        let h = "0123456789abcdef0123456789abcdef01234567";
        assert!(s.put("zły", PNG).is_err());
        assert!(s.put(h, b"to nie obrazek").is_err());
        assert_eq!(s.put(h, PNG).unwrap(), ImageKind::Png);
        assert!(s.has(h));
        assert_eq!(s.get(h).unwrap().1, PNG);
        assert!(s.assign("ola@example.org", Some(h)).unwrap());
        assert!(!s.assign("ola@example.org", Some(h)).unwrap());
        assert!(!s.assign("ola@example.org", Some("zły")).unwrap());
        let s2 = AvatarStore::open(&root).unwrap();
        assert_eq!(s2.hash_of("ola@example.org"), Some(h));
        assert_eq!(s2.hash_of("jan@example.org"), None);
        // Plik podmieniony na dysku na coś innego – nie jest obrazkiem.
        std::fs::write(root.join("avatars").join(h), b"<svg/>").unwrap();
        assert!(s2.get(h).is_none());
        let mut s3 = s2.clone();
        assert!(s3.assign("ola@example.org", None).unwrap());
        assert_eq!(s3.hash_of("ola@example.org"), None);
        // Uszkodzony spis – pamięć od nowa, bez błędu.
        std::fs::write(root.join("avatars").join("index.json"), b"{").unwrap();
        assert!(AvatarStore::open(&root).is_ok());
    }

    #[test]
    fn file_names_from_the_network_are_made_safe() {
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name("C:\\Windows\\system32\\cmd.exe"), "cmd.exe");
        assert_eq!(
            safe_file_name("a<b>:c\"d|e?f*g\u{7}.txt"),
            "a_b__c_d_e_f_g_.txt"
        );
        assert_eq!(safe_file_name("  ..ukryty.  "), "ukryty");
        assert_eq!(safe_file_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_file_name("com1"), "_com1");
        assert_eq!(safe_file_name("comma.txt"), "comma.txt");
        assert_eq!(safe_file_name(""), "plik");
        assert_eq!(safe_file_name("/"), "plik");
        let long = format!("{}.jpeg", "ż".repeat(300));
        let s = safe_file_name(&long);
        assert_eq!(s.chars().count(), MAX_FILE_NAME);
        assert!(s.ends_with(".jpeg"));
    }

    #[test]
    fn free_path_does_not_overwrite() {
        let dir = crate::test_dir("free-path");
        let p1 = free_path(&dir, "zdjęcie.png");
        assert_eq!(p1, dir.join("zdjęcie.png"));
        std::fs::write(&p1, b"x").unwrap();
        assert_eq!(free_path(&dir, "zdjęcie.png"), dir.join("zdjęcie (2).png"));
        assert_eq!(
            free_path(&dir, "../zdjęcie.png"),
            dir.join("zdjęcie (2).png")
        );
    }

    #[test]
    fn sizes_are_human() {
        assert_eq!(human_size(10), "10 B");
        assert_eq!(human_size(1536), "1,5 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5,0 MB");
    }
}
