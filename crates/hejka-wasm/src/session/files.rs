//! Przesyłanie plików w sieci wtyczki – API 3, funkcja `files` w `protocol.features`.
//!
//! Odbiór: wtyczka zgłasza plik (`file-offer`), program pyta użytkownika i odpowiada
//! (`file-accept` / `file-reject`), wtyczka przysyła porcje (`file-data`, base64 do [`CHUNK`])
//! i koniec (`file-done`) albo błąd (`file-error`); porcje zapisuje program (plik tymczasowy,
//! po końcu – w folderze odebranych). Wysyłka: program zgłasza plik (`file-send`), wtyczka prosi
//! o kolejne porcje (`file-next`) i dostaje je zdarzeniem `file-read` – ścieżki pliku nie zna.
//! Każdą stronę może przerwać użytkownik (`file-cancel` do wtyczki).
//!
//! Granica danych: numery transferów wtyczki – poniżej [`OUT_BASE`] (od niego numeruje program),
//! do [`MAX_TRANSFERS`] naraz, rozmiar do [`MAX_FILE`], porcje tylko w przyjętym transferze i nie
//! ponad zgłoszony rozmiar, `file-done` odbioru – tylko po wszystkich bajtach.

use std::collections::HashMap;

use base64::Engine;
use hejka_core::media;
use serde_json::{Value, json};

use super::{B64, Session, reason, str_id, u32_arg};

/// Najwięcej transferów sesji naraz (obie strony).
pub const MAX_TRANSFERS: usize = 8;
/// Największy plik (bajty) – jak pobieranie z odnośnika.
pub const MAX_FILE: u64 = 1024 * 1024 * 1024;
/// Największa porcja danych (bajty).
pub const CHUNK: usize = 64 * 1024;
/// Numery transferów wysyłanych z programu zaczynają się od tej wartości.
pub const OUT_BASE: u32 = 0x8000_0000;

/// Transfer w toku.
pub(super) struct Transfer {
    incoming: bool,
    size: u64,
    done: u64,
    /// Odbiór przyjęty przez użytkownika (wysyłka – zawsze).
    accepted: bool,
}

impl Transfer {
    /// Kierunek, rozmiar i bajty już przekazane (`http-request` z plikiem).
    pub(super) fn state(&self) -> (bool, u64, u64) {
        (self.incoming, self.size, self.done)
    }
    /// Plik wysyłki przeczytany w całości przez żądanie HTTP wtyczki.
    pub(super) fn mark_read(&mut self, size: u64) {
        self.done = size;
    }
}

pub(super) type Transfers = HashMap<u32, Transfer>;

impl Session {
    pub(super) fn files_on(&self) -> bool {
        self.v3() && self.cfg.features.iter().any(|f| f == "files")
    }

    fn file_host(&self) -> Result<std::sync::Arc<dyn super::PluginHost>, String> {
        self.cfg
            .host
            .clone()
            .ok_or_else(|| "pliki niedostępne".into())
    }

    /// Koniec transferu po stronie programu (plik gotowy, błąd, przerwanie).
    fn file_end(&mut self, transfer: u32, result: Result<(), String>) {
        if self.transfers.remove(&transfer).is_some()
            && let Some(host) = &self.cfg.host
        {
            host.file_end(transfer, result);
        }
    }

    /// Koniec sesji – trwające transfery kończą się błędem.
    pub(super) fn files_closed(&mut self) {
        let ids: Vec<u32> = self.transfers.keys().copied().collect();
        for id in ids {
            self.file_end(id, Err("konto rozłączone".into()));
        }
    }

    /// Polecenia z okien programu: `file-answer` (`transfer`, `accept`), `file-send` (`transfer`
    /// ≥ [`OUT_BASE`], `to`, `name`, `size`), `file-cancel` (`transfer`).
    pub(super) fn file_command(
        &mut self,
        name: &str,
        data: &Value,
    ) -> Result<Option<Value>, String> {
        if !self.files_on() {
            return Err(format!("Sieć {} nie obsługuje plików", self.cfg.name));
        }
        let id = u32_arg(data, "transfer").ok_or("brak „transfer”")?;
        match name {
            "file-answer" => {
                let accept = data
                    .get("accept")
                    .and_then(Value::as_bool)
                    .ok_or("brak „accept”")?;
                let t = self
                    .transfers
                    .get_mut(&id)
                    .filter(|t| t.incoming && !t.accepted)
                    .ok_or("nie ma takiego pliku czekającego na odpowiedź")?;
                if accept {
                    t.accepted = true;
                    Ok(Some(self.event("file-accept", json!({ "transfer": id }))))
                } else {
                    self.file_end(id, Err("odrzucony".into()));
                    Ok(Some(self.event("file-reject", json!({ "transfer": id }))))
                }
            }
            "file-send" => {
                if id < OUT_BASE {
                    return Err("numer transferu programu poniżej OUT_BASE".into());
                }
                if self.transfers.contains_key(&id) {
                    return Err(format!("transfer {id} już trwa"));
                }
                if self.transfers.len() >= MAX_TRANSFERS {
                    return Err(format!("Najwięcej {MAX_TRANSFERS} transferów naraz"));
                }
                // Kontakt (`to`) albo konferencja, w której sesja jest (`room`, od 0.9.4).
                let (key, to) = data
                    .get("to")
                    .and_then(Value::as_str)
                    .and_then(|j| self.send_target(j))
                    .ok_or("Nieprawidłowy adres odbiorcy pliku")?;
                let name = data
                    .get("name")
                    .and_then(Value::as_str)
                    .map(media::safe_file_name)
                    .unwrap_or_default();
                let size = data
                    .get("size")
                    .and_then(Value::as_u64)
                    .filter(|s| (1..=MAX_FILE).contains(s))
                    .ok_or("zły rozmiar pliku")?;
                self.transfers.insert(
                    id,
                    Transfer {
                        incoming: false,
                        size,
                        done: 0,
                        accepted: true,
                    },
                );
                let mut ev = json!({ "transfer": id, key: to, "name": name, "size": size });
                // Wiadomość głosowa nagrana w oknie rozmowy (od 0.8.8) – tylko prawdziwe `true`.
                if data.get("voice") == Some(&Value::Bool(true)) {
                    ev["voice"] = Value::Bool(true);
                }
                Ok(Some(self.event("file-send", ev)))
            }
            "file-cancel" => {
                if !self.transfers.contains_key(&id) {
                    return Ok(None);
                }
                self.file_end(id, Err("przerwany".into()));
                Ok(Some(self.event("file-cancel", json!({ "transfer": id }))))
            }
            _ => Err(format!("nieznane polecenie „{name}”")),
        }
    }

    /// Akcje plików (API 3).
    pub(super) fn file_action(&mut self, name: &str, args: &Value) -> Result<(), String> {
        if !self.files_on() {
            return Err("sieć bez funkcji „files” w protocol.features".into());
        }
        let id = u32_arg(args, "transfer").ok_or("brak „transfer”")?;
        match name {
            "file-offer" => {
                if id >= OUT_BASE {
                    return Err(format!("numery transferów wtyczki – poniżej {OUT_BASE}"));
                }
                if self.transfers.contains_key(&id) {
                    return Err(format!("transfer {id} już trwa"));
                }
                if self.transfers.len() >= MAX_TRANSFERS {
                    return Err(format!("najwięcej {MAX_TRANSFERS} transferów naraz"));
                }
                let from = self.jid(str_id(args, "from")?);
                let file = args
                    .get("name")
                    .and_then(Value::as_str)
                    .map(media::safe_file_name)
                    .ok_or("brak „name”")?;
                let size = args
                    .get("size")
                    .and_then(Value::as_u64)
                    .filter(|s| (1..=MAX_FILE).contains(s))
                    .ok_or_else(|| format!("„size”: od 1 do {MAX_FILE} bajtów"))?;
                self.file_host()?.file_offer(id, &from, &file, size)?;
                self.transfers.insert(
                    id,
                    Transfer {
                        incoming: true,
                        size,
                        done: 0,
                        accepted: false,
                    },
                );
            }
            "file-data" => {
                let t = self
                    .transfers
                    .get(&id)
                    .filter(|t| t.incoming && t.accepted)
                    .ok_or("transfer nie jest przyjęty")?;
                let data = args
                    .get("data")
                    .and_then(Value::as_str)
                    .filter(|d| d.len() <= CHUNK * 4 / 3 + 4)
                    .and_then(|d| B64.decode(d).ok())
                    .filter(|d| d.len() <= CHUNK)
                    .ok_or_else(|| format!("zły „data” (base64, do {CHUNK} bajtów)"))?;
                if t.done + data.len() as u64 > t.size {
                    self.file_end(id, Err("więcej danych niż zgłoszony rozmiar".into()));
                    let ev = self.event("file-cancel", json!({ "transfer": id }));
                    self.queue.push_back(ev);
                    return Err("dane ponad rozmiar pliku".into());
                }
                if let Err(e) = self.file_host()?.file_data(id, &data) {
                    self.file_end(id, Err(e.clone()));
                    let ev = self.event("file-cancel", json!({ "transfer": id }));
                    self.queue.push_back(ev);
                    return Err(e);
                }
                if let Some(t) = self.transfers.get_mut(&id) {
                    t.done += data.len() as u64;
                }
            }
            "file-next" => {
                let t = self
                    .transfers
                    .get(&id)
                    .filter(|t| !t.incoming)
                    .ok_or("nie ma takiej wysyłki")?;
                let (done, size) = (t.done, t.size);
                let max = args
                    .get("max")
                    .and_then(Value::as_u64)
                    .map_or(CHUNK, |m| (m as usize).clamp(1, CHUNK));
                let want = max.min((size - done) as usize);
                let data = if want == 0 {
                    Vec::new()
                } else {
                    match self.file_host()?.file_read(id, done, want) {
                        Ok(d) if d.len() <= want => d,
                        Ok(_) => return Err("program oddał za dużo danych".into()),
                        Err(e) => {
                            self.file_end(id, Err(e.clone()));
                            let ev = self.event("file-cancel", json!({ "transfer": id }));
                            self.queue.push_back(ev);
                            return Err(e);
                        }
                    }
                };
                let done = done + data.len() as u64;
                if let Some(t) = self.transfers.get_mut(&id) {
                    t.done = done;
                }
                let ev = self.event(
                    "file-read",
                    json!({ "transfer": id, "data": B64.encode(&data), "eof": done >= size || data.is_empty() }),
                );
                self.queue.push_back(ev);
            }
            "file-done" => {
                let t = self.transfers.get(&id).ok_or("nie ma takiego transferu")?;
                if t.incoming && (!t.accepted || t.done != t.size) {
                    self.file_end(id, Err("plik niepełny".into()));
                    return Err("file-done przed wszystkimi danymi".into());
                }
                self.file_end(id, Ok(()));
            }
            "file-error" => {
                if !self.transfers.contains_key(&id) {
                    return Err("nie ma takiego transferu".into());
                }
                let text = reason(args, "text");
                self.file_end(
                    id,
                    Err(if text.is_empty() {
                        "błąd sieci".into()
                    } else {
                        text
                    }),
                );
            }
            other => return Err(format!("nieznana akcja „{other}”")),
        }
        Ok(())
    }
}
