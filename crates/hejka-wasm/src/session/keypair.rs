//! Pary kluczy liczone przez program (API 3, od programu 0.9.2): wtyczka prosi o klucz
//! (`keypair-create`), dostaje klucz publiczny (`keypair`), a odszyfrowanie zleca programowi
//! (`keypair-decrypt` → `keypair-decrypted`). Klucz prywatny zostaje w pamięci sesji programu –
//! nie trafia do wtyczki ani na dysk – i znika z końcem sesji albo po `keypair-drop`.
//!
//! Po co: interpreter WASM liczy klucz RSA-2048 kilkanaście sekund (arytmetyka dużych liczb),
//! natywnie – ułamek sekundy; losowość – z systemu (wtyczka nie ma własnego źródła).
//! Wzór: logowanie kodem QR w sieci Discord (szyfrowanie RSA-OAEP SHA-256).
//!
//! Granica danych: rodzaj klucza z listy ([`KIND`]), najwyżej [`MAX_KEYS`] kluczy naraz,
//! szyfrogram do [`MAX_CIPHERTEXT`] bajtów, numery próśb i kluczy – liczby `u32`.

use std::collections::HashMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use rsa::pkcs8::EncodePublicKey;
use rsa::{Oaep, RsaPrivateKey};
use serde_json::{Value, json};
use sha2::Sha256;

/// Jedyny rodzaj klucza: RSA 2048 bitów do szyfrowania OAEP z SHA-256.
pub const KIND: &str = "rsa-oaep-2048";
/// Najwięcej kluczy (gotowych i liczonych) naraz w jednej sesji.
pub const MAX_KEYS: usize = 4;
/// Najdłuższy szyfrogram do odszyfrowania (RSA-2048 – 256 bajtów; zapas).
pub const MAX_CIPHERTEXT: usize = 512;

/// Klucze sesji.
#[derive(Default)]
pub(crate) struct Keys {
    keys: HashMap<u32, RsaPrivateKey>,
    /// Prośby o klucz w toku (numery próśb wtyczki).
    pending: Vec<u32>,
    next: u32,
}

fn request_of(args: &Value) -> Result<u32, String> {
    args.get("request")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| "brak „request”".into())
}

fn key_of(args: &Value) -> Result<u32, String> {
    args.get("key")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| "brak „key”".into())
}

/// Nowy klucz (natywnie, losowość systemu) – wołane poza wątkiem sesji.
pub(crate) fn generate() -> Result<RsaPrivateKey, String> {
    RsaPrivateKey::new(&mut rand_core::OsRng, 2048).map_err(|e| format!("RSA: {e}"))
}

impl Keys {
    /// `keypair-create`: sprawdzenie prośby; `Ok(numer)` – program liczy klucz.
    pub(crate) fn begin(&mut self, args: &Value) -> Result<u32, String> {
        let request = request_of(args)?;
        match args.get("kind").and_then(Value::as_str) {
            Some(KIND) => {}
            _ => return Err(format!("zły „kind” (jedyny: „{KIND}”)")),
        }
        if self.pending.contains(&request) {
            return Err(format!("prośba {request} już trwa"));
        }
        if self.keys.len() + self.pending.len() >= MAX_KEYS {
            return Err(format!(
                "najwięcej {MAX_KEYS} kluczy naraz (zwolnij „keypair-drop”)"
            ));
        }
        self.pending.push(request);
        Ok(request)
    }

    /// Klucz policzony – zdarzenie `keypair` (z kluczem publicznym albo błędem). `None` – prośba
    /// już nieaktualna.
    pub(crate) fn done(
        &mut self,
        request: u32,
        key: Result<RsaPrivateKey, String>,
    ) -> Option<Value> {
        let i = self.pending.iter().position(|r| *r == request)?;
        self.pending.remove(i);
        let public = key.and_then(|k| {
            let der = k
                .to_public_key()
                .to_public_key_der()
                .map_err(|e| format!("RSA: {e}"))?;
            Ok((k, B64.encode(der.as_bytes())))
        });
        Some(match public {
            Ok((k, spki)) => {
                self.next = self.next.wrapping_add(1).max(1);
                while self.keys.contains_key(&self.next) {
                    self.next = self.next.wrapping_add(1).max(1);
                }
                let id = self.next;
                self.keys.insert(id, k);
                json!({ "request": request, "key": id, "kind": KIND, "public_key": spki })
            }
            Err(e) => json!({ "request": request, "error": e }),
        })
    }

    /// `keypair-decrypt` – zdarzenie `keypair-decrypted` (tekst jawny albo błąd odszyfrowania).
    /// `Err` – zła akcja (odrzucona, bez zdarzenia).
    pub(crate) fn decrypt(&self, args: &Value) -> Result<Value, String> {
        let request = request_of(args)?;
        let id = key_of(args)?;
        let data = args
            .get("data")
            .and_then(Value::as_str)
            .filter(|d| d.len() <= MAX_CIPHERTEXT * 2)
            .and_then(|d| B64.decode(d).ok())
            .filter(|d| !d.is_empty() && d.len() <= MAX_CIPHERTEXT)
            .ok_or_else(|| format!("zły „data” (base64, do {MAX_CIPHERTEXT} bajtów)"))?;
        let key = self
            .keys
            .get(&id)
            .ok_or_else(|| format!("nie ma klucza {id}"))?;
        Ok(match key.decrypt(Oaep::new::<Sha256>(), &data) {
            Ok(plain) => json!({ "request": request, "key": id, "data": B64.encode(plain) }),
            Err(_) => {
                json!({ "request": request, "key": id, "error": "nie udało się odszyfrować" })
            }
        })
    }

    /// `keypair-drop` – usunięcie klucza (nieznany – bez błędu).
    pub(crate) fn drop_key(&mut self, args: &Value) -> Result<(), String> {
        let id = key_of(args)?;
        self.keys.remove(&id);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.keys.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::RsaPublicKey;
    use rsa::pkcs8::DecodePublicKey;

    #[test]
    fn create_decrypt_drop() {
        let mut k = Keys::default();
        assert!(
            k.begin(&json!({ "request": 1, "kind": "rsa-1024" }))
                .is_err()
        );
        assert!(k.begin(&json!({ "kind": KIND })).is_err());
        assert_eq!(k.begin(&json!({ "request": 1, "kind": KIND })), Ok(1));
        assert!(k.begin(&json!({ "request": 1, "kind": KIND })).is_err());
        // Nieznana prośba – bez zdarzenia.
        assert!(k.done(9, generate()).is_none());
        let ev = k.done(1, generate()).unwrap();
        let id = ev["key"].as_u64().unwrap();
        let der = B64.decode(ev["public_key"].as_str().unwrap()).unwrap();
        let public = RsaPublicKey::from_public_key_der(&der).unwrap();
        let enc = public
            .encrypt(&mut rand_core::OsRng, Oaep::new::<Sha256>(), b"nonce")
            .unwrap();
        let out = k
            .decrypt(&json!({ "request": 2, "key": id, "data": B64.encode(&enc) }))
            .unwrap();
        assert_eq!(B64.decode(out["data"].as_str().unwrap()).unwrap(), b"nonce");
        // Zły szyfrogram – zdarzenie z błędem; zły base64, za długi, nieznany klucz – odmowa.
        let bad = k
            .decrypt(&json!({ "request": 3, "key": id, "data": B64.encode([1u8; 256]) }))
            .unwrap();
        assert!(bad.get("error").is_some());
        assert!(
            k.decrypt(&json!({ "request": 4, "key": id, "data": "!!" }))
                .is_err()
        );
        let long = B64.encode(vec![0u8; MAX_CIPHERTEXT + 1]);
        assert!(
            k.decrypt(&json!({ "request": 4, "key": id, "data": long }))
                .is_err()
        );
        assert!(
            k.decrypt(&json!({ "request": 4, "key": 77, "data": B64.encode(&enc) }))
                .is_err()
        );
        k.drop_key(&json!({ "key": id })).unwrap();
        assert_eq!(k.len(), 0);
        assert!(
            k.decrypt(&json!({ "request": 5, "key": id, "data": B64.encode(&enc) }))
                .is_err()
        );
    }

    #[test]
    fn key_limit() {
        let mut k = Keys::default();
        for r in 0..MAX_KEYS as u64 {
            assert!(k.begin(&json!({ "request": r, "kind": KIND })).is_ok());
        }
        assert!(k.begin(&json!({ "request": 99, "kind": KIND })).is_err());
        // Błąd liczenia zwalnia miejsce.
        let ev = k.done(0, Err("brak losowości".into())).unwrap();
        assert_eq!(ev["error"], "brak losowości");
        assert!(k.begin(&json!({ "request": 99, "kind": KIND })).is_ok());
    }
}
