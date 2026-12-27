# Átiratoló – Lokális Gemini Hang- és Tudásfeldolgozó Műhely

Nyílt forráskódú (MIT), **local-first**, **Tauri 2 + Rust + React** asztali alkalmazás és CLI, amely **Google Gemini** modellekkel ír át helyi hang- és videófájlokat — még ha azok 5–10+ órásak is.

## Fő képességek
- **Többórás fájlok biztonságosan:** Streamelt VAD (csend-eltávolítás időtérképpel), 4–6 perces párhuzamos darabolás, folytatható SQLite WAL állapotgép, crash-recovery.
- **Költségvédelem:** `thinking_budget=0` alapértelmezett, **Gemini Batch API (-50% ár)** gazdaságos mód, kemény **job/havi költségplafon** automatikus szüneteltetéssel.
- **Beszélőfelismerés (diarizáció):** Automatikus sztereó/többsávos csatornabontás + beszélő-egyeztetés + 1-kattintásos Gemini névjavaslatok („Péter?”).
- **Magyar-első minőség:** Explicit magyar–angol kódváltási szabályok, egyéni szószedetek, ékezetfüggetlen **SQLite FTS5** teljes könyvtári keresés.
- **Szerkesztő & AI Műhely:** Egységes `.m4a` (AAC 32k) hang-proxy (Windows/macOS/Linux WebView-kompatibilis), hullámforma, Undo/Redo, Keresés/Csere, split/merge, `suspect` léptető + 1-kattintásos Pro újrafuttatás, összefoglaló sablonok, Q&A chat kattintható `[MM:SS]` időbélyegekkel, Clean Read nézet, fordítás.
- **Export & Integrációk:** TXT, MD (Obsidian frontmatter), SRT, VTT, Dual SRT/VTT, DOCX, PDF, JSON, közvetlen Obsidian Vault mentés, Notion API, Webhook.
- **Bővített források:** YouTube/URL (`yt-dlp`), Meeting Recorder, Watch Folder, Wispr-szerű diktálás, Klipvágó, lokális HTTP API (`127.0.0.1`).
- **Google-natív hitelesítés:** Google AI Studio API-kulcs az OS kulcstartóban (BYOK), plusz céges/GDPR **Vertex AI EU** támogatás.

## Gyors indítás (Fejlesztés)

Előfeltételek: Rust (stable), Node.js 22+, LGPL `ffmpeg` / `ffprobe` a PATH-ban.

```powershell
# Rust tesztek (core + CLI)
cargo test -p atiratolo-core -p atiratolo-cli

# CLI használat (pl. teszt FakeBackenddel vagy saját API-kulccsal)
cargo run -p atiratolo-cli -- set-key "AIza..."
cargo run -p atiratolo-cli -- transcribe .\interju.mp4 --lang hu --mode batch --out-fmt srt

# Frontend tesztek és build
cd app
npm install
npm run test
npm run build

# Tauri desktop app fejlesztői mód
npm run tauri dev
```
