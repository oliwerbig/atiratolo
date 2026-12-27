# Architektúra és Adatvédelem

## 1. Rétegek
- `core/` (`atiratolo-core`): Teljes Rust üzleti logika — SQLite WAL + FTS5, `ffmpeg`/`ffprobe` streamelt VAD + csend-tömörítés, `GeminiApiBackend` (Standard + Batch API), `VertexAiBackend` (EU), `FakeBackend`, diarizáció, merge + suspect detektor, exportok (TXT/MD/SRT/VTT/DOCX/PDF/JSON/Obsidian/Notion/Webhook), extrák (`yt-dlp`, watch folder, recorder, dictation, clip exporter, forced aligner, local HTTP API).
- `cli/` (`atiratolo-cli`): Parancssoros kliens ugyanazzal a core-ral.
- `app/` (Tauri 2 + React 19 + TypeScript): Natív asztali ablak, nulla lokális HTTP sidecar/port/zombi-folyamat, natív `invoke` + `emit` kommunikáció, OS kulcstartó (`keyring`).

## 2. Hitelesítés és Adatvédelem
1. **Google AI Studio (BYOK – alapértelmezett):**
   - A kulcs az OS kulcstartóban tárolódik (Windows Credential Manager / macOS Keychain / Linux libsecret). Soha nem kerül SQLite-ba vagy naplóba.
   - Az UI folyamatosan jelzi, hogy **Ingyenes** (a Google tanításra felhasználhatja) vagy **Fizetős** (privát, nem tanítanak rajta) szinten fut-e a felhasználó.
2. **Vertex AI EU (céges / GDPR mód):**
   - Saját GCP projekt + `europe-west1` / `europe-central2` régió + OAuth/ADC Bearer token + hivatalos Google Cloud DPA.
3. **Incognito mód:**
   - Bekapcsolva az exportálás után azonnal törli a hang-proxyt, a darabokat és a teljes SQLite bejegyzést.
