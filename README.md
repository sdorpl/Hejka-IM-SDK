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
