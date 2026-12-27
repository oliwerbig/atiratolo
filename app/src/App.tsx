import { useEffect, useState } from "react";
import {
  FileAudio,
  Search,
  Settings,
  Plus,
  Link2,
  Mic,
  Square,
  Trash2,
  Pause,
  Play,
  Shield,
} from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api } from "./api";
import { OnboardingWizard } from "./components/OnboardingWizard";
import { TranscriptEditor } from "./components/TranscriptEditor";
import { AiStudioPanel } from "./components/AiStudioPanel";
import { SettingsModal } from "./components/SettingsModal";
import {
  defaultJobOptions,
  formatTimeMs,
  type AuthStatus,
  type Glossary,
  type Job,
  type JobDetails,
  type JobOptions,
  type SearchHit,
} from "./types";

export default function App() {
  const [auth, setAuth] = useState<AuthStatus | null>(null);
  const [showOnboarding, setShowOnboarding] = useState(false);
  const [showSettings, setShowSettings] = useState(false);

  const [jobs, setJobs] = useState<Job[]>([]);
  const [selectedJobId, setSelectedJobId] = useState<string | null>(null);
  const [details, setDetails] = useState<JobDetails | null>(null);
  const [activeTab, setActiveTab] = useState<"editor" | "ai" | "chunks">("editor");
  const [seekToMs, setSeekToMs] = useState<number | null>(null);

  const [options, setOptions] = useState<JobOptions>(defaultJobOptions());
  const [availableModels, setAvailableModels] = useState<Array<{ id: string; display_name: string }>>([
    { id: "gemini-transcribe-1", display_name: "Gemini Transcribe 1 (Dedikált ASR – Ajánlott)" },
    { id: "gemini-helium", display_name: "Gemini Helium (Multimodális / AI Műhely / Batch -50%)" },
    { id: "gemini-3.5-flash-lite", display_name: "Gemini 3.5 Flash-Lite (Ultra-takarékos / Batch -50%)" },
    { id: "gemini-4-neon", display_name: "Gemini 4 Neon (Csúcsmodell – gyors)" },
    { id: "gemini-4-carbon", display_name: "Gemini 4 Carbon (Maximális mélység)" },
  ]);
  const [glossaries, setGlossaries] = useState<Glossary[]>([]);
  const [urlInput, setUrlInput] = useState("");
  const [searchQuery, setSearchQuery] = useState("");
  const [searchHits, setSearchHits] = useState<SearchHit[]>([]);
  const [recording, setRecording] = useState(false);
  const [progressMsg, setProgressMsg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refreshAll = async () => {
    try {
      const [st, jl, gl] = await Promise.all([
        api.getAuthStatus(),
        api.listJobs(),
        api.listGlossaries(),
      ]);
      setAuth(st);
      setJobs(jl);
      setGlossaries(gl);
      if (!st.has_api_key && !st.has_vertex_token && jl.length === 0) {
        setShowOnboarding(true);
      } else if (st.has_api_key || st.has_vertex_token) {
        api
          .testApiConnection()
          .then((liveModels) => {
            if (liveModels.length > 0) {
              setAvailableModels((prev) => {
                const seen = new Set(prev.map((m) => m.id));
                const merged = [...prev];
                for (const m of liveModels) {
                  if (!seen.has(m.id)) merged.push(m);
                }
                return merged;
              });
            }
          })
          .catch(() => {});
      }
    } catch {
      // Running outside Tauri (e.g. unit test / browser preview)
    }
  };

  const refreshSelected = async (id: string) => {
    try {
      const d = await api.getJobDetails(id);
      setDetails(d);
    } catch {
      setDetails(null);
    }
  };

  useEffect(() => {
    refreshAll();
    let unlisten: (() => void) | undefined;
    let unlistenDrop: (() => void) | undefined;
    api
      .onJobProgress((ev) => {
        setProgressMsg(`${ev.progress_pct.toFixed(0)}% · ${ev.message}`);
        refreshAll();
        if (ev.job_id === selectedJobId) {
          refreshSelected(ev.job_id);
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    try {
      getCurrentWebview()
        .onDragDropEvent(async (event) => {
          if (event.payload.type === "drop" && event.payload.paths.length > 0) {
            setError(null);
            try {
              for (const p of event.payload.paths) {
                const job = await api.createAndStartJob(p, options);
                setSelectedJobId(job.id);
              }
              await refreshAll();
            } catch (e) {
              setError(String(e));
            }
          }
        })
        .then((fn) => {
          unlistenDrop = fn;
        })
        .catch(() => {});
    } catch {
      // Outside Tauri webview (unit tests)
    }

    return () => {
      if (unlisten) unlisten();
      if (unlistenDrop) unlistenDrop();
    };
  }, [selectedJobId, options]);

  useEffect(() => {
    if (selectedJobId) {
      refreshSelected(selectedJobId);
    } else {
      setDetails(null);
    }
  }, [selectedJobId]);

  const handlePickFiles = async () => {
    setError(null);
    try {
      const selected = await open({
        multiple: true,
        filters: [
          {
            name: "Hang és videó",
            extensions: ["mp3", "wav", "m4a", "ogg", "flac", "mp4", "mkv", "mov", "webm"],
          },
        ],
      });
      if (!selected) return;
      const paths = Array.isArray(selected) ? selected : [selected];
      for (const p of paths) {
        const job = await api.createAndStartJob(p, options);
        setSelectedJobId(job.id);
      }
      await refreshAll();
    } catch (e) {
      setError(String(e));
    }
  };

  const handleUrlIngest = async () => {
    if (!urlInput.trim()) return;
    setError(null);
    try {
      const job = await api.ingestUrlAndStart(urlInput, options);
      setUrlInput("");
      setSelectedJobId(job.id);
      await refreshAll();
    } catch (e) {
      setError(String(e));
    }
  };

  const handleToggleRecording = async () => {
    setError(null);
    try {
      if (!recording) {
        await api.startRecording("mic_only");
        setRecording(true);
      } else {
        const path = await api.stopRecording();
        setRecording(false);
        const job = await api.createAndStartJob(path, options);
        setSelectedJobId(job.id);
        await refreshAll();
      }
    } catch (e) {
      setRecording(false);
      setError(String(e));
    }
  };

  const handleSearch = async (q: string) => {
    setSearchQuery(q);
    if (!q.trim()) {
      setSearchHits([]);
      return;
    }
    try {
      setSearchHits(await api.searchLibrary(q));
    } catch {
      setSearchHits([]);
    }
  };

  if (showOnboarding) {
    return (
      <OnboardingWizard
        onComplete={() => {
          setShowOnboarding(false);
          refreshAll();
        }}
      />
    );
  }

  return (
    <div className="layout">
      {/* Sidebar */}
      <aside className="sidebar">
        <div className="brand">
          <span>Átiratoló</span>
          {auth && (
            <span
              className={`badge ${
                auth.api_tier === "free" ? "badge-free" : "badge-paid"
              }`}
            >
              <Shield size={11} />
              {auth.api_tier === "free"
                ? "Ingyenes"
                : auth.api_tier === "vertex_eu"
                ? "Vertex EU"
                : "Fizetős"}
            </span>
          )}
        </div>

        {auth && (
          <div className="muted">
            Havi költség: <strong>${auth.monthly_cost_usd.toFixed(3)}</strong>
            {auth.monthly_cap_usd != null && ` / $${auth.monthly_cap_usd.toFixed(2)}`}
          </div>
        )}

        <div className="row">
          <button
            className="btn btn-primary"
            style={{ flex: 1, justifyContent: "center" }}
            onClick={() => setSelectedJobId(null)}
          >
            <Plus size={15} /> Új átirat
          </button>
          <button
            className={`btn ${recording ? "btn-danger" : ""}`}
            title="Meeting / Mikrofon felvétel"
            onClick={handleToggleRecording}
          >
            {recording ? <Square size={15} /> : <Mic size={15} />}
          </button>
          <button className="btn" title="Beállítások" onClick={() => setShowSettings(true)}>
            <Settings size={15} />
          </button>
        </div>

        {/* Global FTS5 Search */}
        <div style={{ position: "relative" }}>
          <input
            className="input"
            placeholder="Keresés minden átiratban..."
            value={searchQuery}
            onChange={(e) => handleSearch(e.target.value)}
            style={{ paddingLeft: 30 }}
          />
          <Search
            size={14}
            color="#939bb4"
            style={{ position: "absolute", left: 10, top: 10 }}
          />
        </div>

        {searchHits.length > 0 && (
          <div className="card" style={{ padding: 8, maxHeight: 200, overflowY: "auto" }}>
            <div className="muted" style={{ marginBottom: 4 }}>
              Találatok ({searchHits.length})
            </div>
            {searchHits.map((h) => (
              <div
                key={h.segment_id}
                className="job-item"
                style={{ padding: 6 }}
                onClick={() => {
                  setSelectedJobId(h.job_id);
                  setActiveTab("editor");
                  setSeekToMs(h.start_ms);
                  setSearchHits([]);
                }}
              >
                <div style={{ fontSize: 12, fontWeight: 600 }}>
                  {h.job_title} · {formatTimeMs(h.start_ms)}
                </div>
                <div className="muted" style={{ fontSize: 11 }}>
                  {h.snippet}
                </div>
              </div>
            ))}
          </div>
        )}

        {/* Job List */}
        <div style={{ flex: 1, overflowY: "auto", display: "flex", flexDirection: "column", gap: 4 }}>
          {jobs.map((j) => (
            <div
              key={j.id}
              className={`job-item ${selectedJobId === j.id ? "active" : ""}`}
              onClick={() => setSelectedJobId(j.id)}
            >
              <div className="row" style={{ justifyContent: "space-between" }}>
                <strong
                  style={{
                    fontSize: 13,
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                    maxWidth: 180,
                  }}
                >
                  {j.title}
                </strong>
                <span className="muted" style={{ fontSize: 11 }}>
                  {j.status}
                </span>
              </div>
              <div className="row" style={{ justifyContent: "space-between" }}>
                <span className="muted">
                  {formatTimeMs(j.duration_ms)} · {j.mode === "batch" ? "Batch -50%" : "Standard"}
                </span>
                <span className="muted">${j.cost_usd_actual.toFixed(3)}</span>
              </div>
            </div>
          ))}
        </div>
      </aside>

      {/* Main Content */}
      <main className="main">
        <header className="topbar">
          <div>
            <strong>{details ? details.job.title : "Új fájl vagy URL átírása"}</strong>
            {progressMsg && (
              <span className="muted" style={{ marginLeft: 12 }}>
                {progressMsg}
              </span>
            )}
          </div>

          {details && (
            <div className="row">
              {details.job.status === "transcribing" && (
                <button className="btn" onClick={() => api.pauseJob(details.job.id)}>
                  <Pause size={14} /> Szünet
                </button>
              )}
              {(details.job.status === "paused" || details.job.status === "failed") && (
                <button className="btn btn-primary" onClick={() => api.resumeJob(details.job.id)}>
                  <Play size={14} /> Folytatás
                </button>
              )}
              <button
                className="btn btn-danger"
                onClick={async () => {
                  await api.deleteJob(details.job.id);
                  setSelectedJobId(null);
                  refreshAll();
                }}
              >
                <Trash2 size={14} /> Törlés
              </button>
            </div>
          )}
        </header>

        <div className="content">
          {error && (
            <div
              className="card"
              style={{
                marginBottom: 14,
                borderColor: "rgba(239, 68, 68, 0.5)",
                color: "#fca5a5",
              }}
            >
              {error}
            </div>
          )}

          {details && details.job.error && (
            <div
              className="card"
              style={{
                marginBottom: 14,
                borderColor: "rgba(239, 68, 68, 0.5)",
                background: "rgba(239, 68, 68, 0.08)",
                color: "#fca5a5",
              }}
            >
              <strong>Állapot ({details.job.status}):</strong> {details.job.error}
            </div>
          )}

          {!details ? (
            <div style={{ maxWidth: 780, margin: "0 auto", display: "flex", flexDirection: "column", gap: 16 }}>
              <div className="dropzone">
                <FileAudio size={36} color="#3b82f6" />
                <h3 style={{ margin: "8px 0 4px" }}>Helyi hang- vagy videófájl kiválasztása</h3>
                <p className="muted">
                  Támogatott: MP3, WAV, M4A, OGG, FLAC, MP4, MKV, MOV, WEBM — akár 5–10+ órás
                  felvételek is.
                </p>
                <button className="btn btn-primary" onClick={handlePickFiles}>
                  Fájlok tallózása (kötegelt)
                </button>
              </div>

              <div className="card">
                <div className="row" style={{ marginBottom: 8 }}>
                  <Link2 size={16} color="#60a5fa" />
                  <strong>YouTube / Podcast / URL átírás (yt-dlp)</strong>
                </div>
                <div className="row">
                  <input
                    className="input"
                    style={{ flex: 1 }}
                    placeholder="https://www.youtube.com/watch?v=..."
                    value={urlInput}
                    onChange={(e) => setUrlInput(e.target.value)}
                  />
                  <button className="btn btn-primary" onClick={handleUrlIngest}>
                    Letöltés és átírás
                  </button>
                </div>
              </div>

              <div className="card">
                <strong style={{ display: "block", marginBottom: 10 }}>Átírási beállítások</strong>
                <div className="grid-2">
                  <div>
                    <label className="muted">Átíró modell (élő API lista)</label>
                    <select
                      className="select"
                      value={options.model}
                      onChange={(e) => setOptions({ ...options, model: e.target.value })}
                    >
                      {availableModels.map((m) => (
                        <option key={m.id} value={m.id}>
                          {m.display_name} ({m.id})
                        </option>
                      ))}
                    </select>
                  </div>
                  <div>
                    <label className="muted">Feldolgozási mód</label>
                    <select
                      className="select"
                      value={options.mode}
                      onChange={(e) =>
                        setOptions({ ...options, mode: e.target.value as "standard" | "batch" })
                      }
                    >
                      <option value="standard">Standard (gyors, párhuzamos)</option>
                      <option value="batch">Gazdaságos / Batch API (-50% ár, aszinkron)</option>
                    </select>
                  </div>
                  <div>
                    <label className="muted">Nyelv</label>
                    <select
                      className="select"
                      value={options.lang_hint ?? "auto"}
                      onChange={(e) =>
                        setOptions({
                          ...options,
                          lang_hint: e.target.value === "auto" ? null : e.target.value,
                        })
                      }
                    >
                      <option value="hu">Magyar (+ angol kódváltás)</option>
                      <option value="en">Angol</option>
                      <option value="de">Német</option>
                      <option value="auto">Automatikus felismerés</option>
                    </select>
                  </div>
                  <div>
                    <label className="muted">Szószedet</label>
                    <select
                      className="select"
                      value={options.glossary_id ?? ""}
                      onChange={(e) =>
                        setOptions({ ...options, glossary_id: e.target.value || null })
                      }
                    >
                      <option value="">Nincs szószedet</option>
                      {glossaries.map((g) => (
                        <option key={g.id} value={g.id}>
                          {g.name} ({g.terms.length} szó)
                        </option>
                      ))}
                    </select>
                  </div>
                </div>
                <div className="row" style={{ marginTop: 12 }}>
                  <label className="row">
                    <input
                      type="checkbox"
                      checked={options.enable_diarization}
                      onChange={(e) =>
                        setOptions({ ...options, enable_diarization: e.target.checked })
                      }
                    />
                    Beszélőfelismerés
                  </label>
                  <label className="row">
                    <input
                      type="checkbox"
                      checked={options.split_stereo_channels}
                      onChange={(e) =>
                        setOptions({ ...options, split_stereo_channels: e.target.checked })
                      }
                    />
                    Sztereó sávbontás (ha külön beszélők)
                  </label>
                  <label className="row">
                    <input
                      type="checkbox"
                      checked={options.incognito}
                      onChange={(e) => setOptions({ ...options, incognito: e.target.checked })}
                    />
                    Incognito (törlés export után)
                  </label>
                </div>
              </div>
            </div>
          ) : (
            <div>
              <div className="tabs">
                <button
                  className={`tab ${activeTab === "editor" ? "active" : ""}`}
                  onClick={() => setActiveTab("editor")}
                >
                  Szerkesztő ({details.segments.length})
                </button>
                <button
                  className={`tab ${activeTab === "ai" ? "active" : ""}`}
                  onClick={() => setActiveTab("ai")}
                >
                  AI Műhely ({details.ai_outputs.length})
                </button>
                <button
                  className={`tab ${activeTab === "chunks" ? "active" : ""}`}
                  onClick={() => setActiveTab("chunks")}
                >
                  Darabok ({details.chunks.length})
                </button>
              </div>

              {activeTab === "editor" && (
                <TranscriptEditor
                  details={details}
                  seekToMs={seekToMs}
                  onRefresh={() => refreshSelected(details.job.id)}
                />
              )}

              {activeTab === "ai" && (
                <AiStudioPanel
                  details={details}
                  onSeekMs={(ms) => {
                    setActiveTab("editor");
                    setSeekToMs(ms);
                  }}
                  onRefresh={() => refreshSelected(details.job.id)}
                />
              )}

              {activeTab === "chunks" && (
                <div className="card">
                  <div className="muted" style={{ marginBottom: 8 }}>
                    Darabok állapota (4–6 perces VAD csend-tömörített szakaszok):
                  </div>
                  {details.chunks.map((c) => (
                    <div
                      key={c.id}
                      className="row"
                      style={{
                        justifyContent: "space-between",
                        padding: "8px 0",
                        borderBottom: "1px solid var(--border)",
                      }}
                    >
                      <span>
                        <strong>#{c.idx + 1}</strong> (csatorna {c.channel_idx + 1}) ·{" "}
                        {formatTimeMs(c.offset_ms)} · hossz: {formatTimeMs(c.dur_ms)}
                      </span>
                      <div className="row">
                        {c.suspect_reason && (
                          <span className="badge badge-suspect">{c.suspect_reason}</span>
                        )}
                        <span className="muted">
                          {c.status} · ${c.cost_usd.toFixed(4)}
                        </span>
                        {(c.status === "failed" || c.status === "suspect") && (
                          <button
                            className="btn"
                            style={{ padding: "3px 8px", fontSize: 12 }}
                            onClick={async () => {
                              await api.retryChunk(details.job.id, c.id, "gemini-transcribe-1");
                              refreshSelected(details.job.id);
                            }}
                          >
                            Újra (Transcribe 1)
                          </button>
                        )}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>
      </main>

      {showSettings && (
        <SettingsModal
          onClose={() => setShowSettings(false)}
          onSaved={() => {
            setShowSettings(false);
            refreshAll();
          }}
        />
      )}
    </div>
  );
}
