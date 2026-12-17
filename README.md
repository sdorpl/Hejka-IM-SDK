# Hejka IM SDK

SDK oraz środowisko uruchomieniowe (runner WASM) do tworzenia wtyczek protokołowych dla komunikatora **Hejka IM**.

## Czy potrzebne są pliki nagłówkowe?

**Nie.** Wtyczki do Hejka IM są modułami **WebAssembly (`wasm32-unknown-unknown`)** i komunikują się z hostem (`hejka-wasm`) za pomocą komunikatów JSON przekazywanych przez pamięć WASM (bez FFI C/C++ i bez plików `.h`).

## Struktura repozytorium

- `crates/hejka-net-demo` – przykładowa wtyczka protokołowa („Przekaźnik”), gotowy wzór dla twórców.
- `crates/hejka-wasm` – wykonawca wtyczek WASM (host `wasmi`, obsługa gniazd TCP/TLS, WebSocket, zegarów, sesji konta i testy integracyjne).
- `crates/hejka-core` – współdzielone typy i logika rdzenia Hejka IM.
- `crates/hejka-xmpp` – warstwa sieciowa / transportowa używana przez hosta.

## Wymagania

- Rust (MSRV `1.88`, edition `2024`)
- Target WASM:
  ```bash
  rustup target add wasm32-unknown-unknown
  ```

## Szybki start

### 1. Zbuduj przykładową wtyczkę do WASM

```bash
cargo build -p hejka-net-demo --target wasm32-unknown-unknown --release
```

Gotowy moduł `.wasm` znajdziesz w `target/wasm32-unknown-unknown/release/hejka_net_demo.wasm`.

### 2. Uruchom testy hosta

```bash
cargo check -p hejka-wasm
cargo test -p hejka-wasm
```

## Jak działa wtyczka (model zdarzeń i akcji)

1. Host uruchamia instancję modułu WASM (jedno konto = jedna instancja) i wysyła wiadomość inicjalizującą:
   ```json
   { "type": "start", "api": 2, "settings": { ... } }
   ```
2. Kolejne zdarzenia z aplikacji (np. `connect`, `socket-open`, dane z gniazda, zegary) trafiają do wtyczki jako:
   ```json
   { "type": "event", "name": "...", "data": { ... } }
   ```
3. Wtyczka zwraca listę akcji do wykonania przez hosta, np.:
   ```json
   { "api": 2, "type": "action", "name": "socket-open", "args": { "socket": 1, "host": "demo.example.net", "port": 7000, "tls": true } }
   ```

Szczegółowy przykład implementacji znajdziesz w [crates/hejka-net-demo/src/lib.rs](crates/hejka-net-demo/src/lib.rs), a pełną obsługę po stronie hosta w [crates/hejka-wasm/src/session.rs](crates/hejka-wasm/src/session.rs).

## Tworzenie własnej prostej wtyczki (krok po kroku)

1. **Utwórz nowy projekt Rust:**
   ```bash
   cargo new --lib moja-wtyczka
   cd moja-wtyczka
   ```

2. **Skonfiguruj `Cargo.toml` jako bibliotekę `cdylib`:**
   ```toml
   [package]
   name = "moja-wtyczka"
   version = "0.1.0"
   edition = "2024"

   [lib]
   crate-type = ["cdylib"]

   [dependencies]
   serde_json = "1"
   ```

3. **Zaimplementuj obsługę zdarzeń w `src/lib.rs`:**
   Wtyczka utrzymuje swój stan i na każdą wiadomość wejściową (`start` lub `event`) zwraca tablicę akcji JSON, np.:
   ```rust
   use serde_json::{Value, json};

   pub fn handle(msg: &Value) -> Vec<Value> {
       match msg.get("type").and_then(Value::as_str) {
           Some("start") => vec![],
           Some("event") => {
               let name = msg.get("name").and_then(Value::as_str).unwrap_or("");
               if name == "connect" {
                   vec![json!({
                       "api": 2,
                       "type": "action",
                       "name": "connection",
                       "args": { "state": "connected" }
                   })]
               } else {
                   vec![]
               }
           }
           _ => vec![],
       }
   }
   ```
   Pełny wzorzec (wraz z obsługą gniazd TCP/TLS i buforowaniem) znajduje się w [crates/hejka-net-demo/src/lib.rs](crates/hejka-net-demo/src/lib.rs).

4. **Zbuduj moduł `.wasm`:**
   ```bash
   cargo build --target wasm32-unknown-unknown --release
   ```
   Wynikowy plik znajdziesz w `target/wasm32-unknown-unknown/release/moja_wtyczka.wasm`.

5. **Spakuj wtyczkę jako `.hjk`:**
   Paczka wtyczki to archiwum ZIP z rozszerzeniem `.hjk` zawierające `addon.json` oraz skompilowany moduł `.wasm` (lub pliki JS/HTML dla wtyczek interfejsu):
   ```json
   {
     "id": "moja-wtyczka",
     "name": "Moja Wtyczka",
     "version": "0.1.0",
     "api": 3,
     "protocol": {
       "wasm": "moja_wtyczka.wasm"
     }
   }
   ```

## Pełna dokumentacja SDK

Pełny opis API (wersje API 1–3, `addon.json`, uprawnienia, ABI modułu WASM, zdarzenia i akcje, obsługa gniazd, WebSocket, okien, pokoi, kanałów, plików i magazynu) znajduje się w pliku [docs/sdk.html](docs/sdk.html) — otwórz go w przeglądarce.


