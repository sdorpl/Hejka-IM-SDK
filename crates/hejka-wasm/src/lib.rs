//! Wykonawca wtyczek WASM Hejka IM: piaskownica modułu ([`sandbox`]) i sesja konta wtyczki
//! protokołowej ([`session`]) – gniazda TCP/TLS z listą dozwolonych adresów, zegary
//! i tłumaczenie na zdarzenia konta znane z `hejka-xmpp`.
//!
//! Protokół wiadomości (JSON, `api` 1–3) ma tę samą postać co dla wtyczek JS; opis dla autorów –
//! `docs/WTYCZKI.md`, „Wtyczki protokołowe (WASM)”.

pub mod sandbox;
pub mod session;

pub use sandbox::{Instance, Limits, PluginError};
pub use session::{Allow, Config, Dialog, MAX_USER_FILE, Open, PluginHost};
