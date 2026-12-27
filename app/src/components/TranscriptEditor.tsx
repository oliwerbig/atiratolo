import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Play,
  Pause,
  AlertTriangle,
  Download,
  Copy,
  Bookmark,
  Scissors,
  Merge,
  Undo2,
  Redo2,
  Check,
  RefreshCw,
} from "lucide-react";
import { save } from "@tauri-apps/plugin-dialog";
import { api } from "../api";
import { formatTimeMs, type JobDetails, type Segment } from "../types";

interface Props {
  details: JobDetails;
  seekToMs: number | null;
  onRefresh: () => void;
}

export const TranscriptEditor: React.FC<Props> = ({ details, seekToMs, onRefresh }) => {
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const [playing, setPlaying] = useState(false);
  const [currentMs, setCurrentMs] = useState(0);
  const [playbackRate, setPlaybackRate] = useState(1);
  const [viewMode, setViewMode] = useState<"verbatim" | "clean" | "translated">("verbatim");
  const [speakerFilter, setSpeakerFilter] = useState<string>("all");
  const [findText, setFindText] = useState("");
  const [replaceText, setReplaceText] = useState("");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState("");
  const [undoStack, setUndoStack] = useState<Array<{ id: string; prev: string; next: string }>>([]);
  const [redoStack, setRedoStack] = useState<Array<{ id: string; prev: string; next: string }>>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [suspectCursor, setSuspectCursor] = useState(0);

  const audioSrc = useMemo(() => {
    const p = details.job.proxy_path || details.job.source_path;
    try {
      return api.toAssetUrl(p);
    } catch {
      return "";
    }
  }, [details.job.proxy_path, details.job.source_path]);

  useEffect(() => {
    if (seekToMs != null && audioRef.current) {
      audioRef.current.currentTime = seekToMs / 1000;
      audioRef.current.play().catch(() => {});
      setPlaying(true);
    }
  }, [seekToMs]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.altKey && e.code === "Space") {
        e.preventDefault();
        togglePlay();
      } else if (e.altKey && e.code === "ArrowLeft" && audioRef.current) {
        e.preventDefault();
        audioRef.current.currentTime = Math.max(0, audioRef.current.currentTime - 5);
      } else if (e.altKey && e.code === "ArrowRight" && audioRef.current) {
        e.preventDefault();
        audioRef.current.currentTime += 5;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [playing]);

  const togglePlay = () => {
    if (!audioRef.current) return;
    if (audioRef.current.paused) {
      audioRef.current.play().catch(() => {});
      setPlaying(true);
    } else {
      audioRef.current.pause();
      setPlaying(false);
    }
  };

  const jumpTo = (ms: number) => {
    if (!audioRef.current) return;
    audioRef.current.currentTime = ms / 1000;
    setCurrentMs(ms);
  };

  const filteredSegments = useMemo(() => {
    return details.segments.filter((s) => {
      if (speakerFilter !== "all" && s.speaker_id !== speakerFilter) return false;
      return true;
    });
  }, [details.segments, speakerFilter]);

  const suspectSegments = useMemo(
    () => details.segments.filter((s) => s.suspect),
    [details.segments]
  );

  const jumpNextSuspect = () => {
    if (suspectSegments.length === 0) return;
    const target = suspectSegments[suspectCursor % suspectSegments.length];
    setSuspectCursor((c) => c + 1);
    jumpTo(target.start_ms);
    setNotice(`Gyanús szakasz: ${formatTimeMs(target.start_ms)}`);
  };

  const saveEdit = async (seg: Segment) => {
    if (editDraft !== seg.text) {
      setUndoStack((s) => [...s, { id: seg.id, prev: seg.text, next: editDraft }]);
      setRedoStack([]);
      await api.updateSegment(seg.id, { text: editDraft });
      onRefresh();
    }
    setEditingId(null);
  };

  const handleUndo = async () => {
    const last = undoStack[undoStack.length - 1];
    if (!last) return;
    setUndoStack((s) => s.slice(0, -1));
    setRedoStack((s) => [...s, last]);
    await api.updateSegment(last.id, { text: last.prev });
    onRefresh();
  };

  const handleRedo = async () => {
    const last = redoStack[redoStack.length - 1];
    if (!last) return;
    setRedoStack((s) => s.slice(0, -1));
    setUndoStack((s) => [...s, last]);
    await api.updateSegment(last.id, { text: last.next });
    onRefresh();
  };

  const handleReplaceAll = async () => {
    if (!findText) return;
    const count = await api.findAndReplace(details.job.id, findText, replaceText);
    setNotice(`${count} szegmens frissítve.`);
    onRefresh();
  };

  const handleExport = async (fmt: string) => {
    const ext = fmt.replace("dual_", "");
    const dest = await save({
      defaultPath: `${details.job.title}.${ext}`,
      filters: [{ name: fmt.toUpperCase(), extensions: [ext] }],
    });
    if (!dest) return;
    await api.exportJobFile(details.job.id, fmt, dest, viewMode === "clean");
    setNotice(`Exportálva: ${dest}`);
  };

  const handleCopy = async (preset: string) => {
    const txt = await api.renderClipboardText(details.job.id, preset, viewMode === "clean");
    await navigator.clipboard.writeText(txt);
    setNotice(`Vágólapra másolva (${preset}).`);
  };

  const handleObsidian = async () => {
    try {
      const path = await api.exportObsidian(details.job.id, viewMode === "clean");
      setNotice(`Mentve Obsidianba: ${path}`);
    } catch (e) {
      setNotice(String(e));
    }
  };

  const speakerColor = (id: string | null) =>
    details.speakers.find((s) => s.id === id)?.color ?? "#3b82f6";

  const playedRatio =
    details.job.duration_ms > 0 ? currentMs / details.job.duration_ms : 0;

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      {/* Audio Player + Compact Waveform */}
      <div className="card">
        <audio
          ref={audioRef}
          src={audioSrc}
          onTimeUpdate={(e) => setCurrentMs(Math.floor(e.currentTarget.currentTime * 1000))}
          onEnded={() => setPlaying(false)}
        />
        <div className="row" style={{ justifyContent: "space-between", marginBottom: 8 }}>
          <div className="row">
            <button className="btn btn-primary" onClick={togglePlay}>
              {playing ? <Pause size={15} /> : <Play size={15} />}
              {playing ? "Szünet" : "Lejátszás"}
            </button>
            <span style={{ fontVariantNumeric: "tabular-nums", fontWeight: 600 }}>
              {formatTimeMs(currentMs)} / {formatTimeMs(details.job.duration_ms)}
            </span>
            <select
              className="select"
              style={{ width: 82 }}
              value={playbackRate}
              onChange={(e) => {
                const r = Number(e.target.value);
                setPlaybackRate(r);
                if (audioRef.current) audioRef.current.playbackRate = r;
              }}
            >
              {[0.75, 1, 1.25, 1.5, 2, 2.5].map((r) => (
                <option key={r} value={r}>
                  {r}×
                </option>
              ))}
            </select>
          </div>

          <div className="row">
            <button
              className={`btn ${viewMode === "verbatim" ? "btn-primary" : ""}`}
              onClick={() => setViewMode("verbatim")}
            >
              Szó szerinti
            </button>
            <button
              className={`btn ${viewMode === "clean" ? "btn-primary" : ""}`}
              onClick={() => setViewMode("clean")}
            >
              Clean Read
            </button>
            <button
              className={`btn ${viewMode === "translated" ? "btn-primary" : ""}`}
              onClick={() => setViewMode("translated")}
            >
              Fordítás
            </button>
          </div>
        </div>

        {details.job.waveform_peaks.length > 0 && (
          <div
            className="waveform"
            onClick={(e) => {
              const rect = e.currentTarget.getBoundingClientRect();
              const ratio = (e.clientX - rect.left) / rect.width;
              jumpTo(Math.floor(ratio * details.job.duration_ms));
            }}
          >
            {details.job.waveform_peaks.map((p, idx) => (
              <div
                key={idx}
                className={`waveform-bar ${
                  idx / details.job.waveform_peaks.length <= playedRatio ? "played" : ""
                }`}
                style={{ height: `${Math.max(10, Math.round(p * 100))}%` }}
              />
            ))}
          </div>
        )}
      </div>

      {/* Speakers & 1-click Name Suggestions */}
      {details.speakers.length > 0 && (
        <div className="card">
          <div className="row" style={{ justifyContent: "space-between", marginBottom: 6 }}>
            <strong>Beszélők ({details.speakers.length})</strong>
            <select
              className="select"
              style={{ width: 190 }}
              value={speakerFilter}
              onChange={(e) => setSpeakerFilter(e.target.value)}
            >
              <option value="all">Minden beszélő</option>
              {details.speakers.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.display_name}
                </option>
              ))}
            </select>
          </div>
          <div className="row">
            {details.speakers.map((sp) => (
              <div
                key={sp.id}
                className="row"
                style={{
                  background: "var(--panel-alt)",
                  padding: "5px 10px",
                  borderRadius: 8,
                  borderLeft: `3px solid ${sp.color}`,
                }}
              >
                <input
                  className="input"
                  style={{ width: 120, padding: "3px 6px" }}
                  defaultValue={sp.display_name}
                  onBlur={async (e) => {
                    if (e.target.value.trim() && e.target.value !== sp.display_name) {
                      await api.renameSpeaker(sp.id, e.target.value);
                      onRefresh();
                    }
                  }}
                />
                {sp.suggested_name && (
                  <button
                    className="btn"
                    style={{ padding: "3px 8px", fontSize: 12 }}
                    title="Gemini névjavaslat elfogadása"
                    onClick={async () => {
                      await api.renameSpeaker(sp.id, sp.suggested_name!);
                      onRefresh();
                    }}
                  >
                    <Check size={12} /> {sp.suggested_name}?
                  </button>
                )}
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Toolbar: Find & Replace, Undo/Redo, Suspect Stepper, Export */}
      <div className="card">
        <div className="row" style={{ justifyContent: "space-between" }}>
          <div className="row">
            <input
              className="input"
              style={{ width: 150 }}
              placeholder="Keresés..."
              value={findText}
              onChange={(e) => setFindText(e.target.value)}
            />
            <input
              className="input"
              style={{ width: 150 }}
              placeholder="Csere erre..."
              value={replaceText}
              onChange={(e) => setReplaceText(e.target.value)}
            />
            <button className="btn" onClick={handleReplaceAll}>
              Összes cseréje
            </button>
            <button className="btn" disabled={undoStack.length === 0} onClick={handleUndo}>
              <Undo2 size={14} />
            </button>
            <button className="btn" disabled={redoStack.length === 0} onClick={handleRedo}>
              <Redo2 size={14} />
            </button>
            {suspectSegments.length > 0 && (
              <button className="btn btn-danger" onClick={jumpNextSuspect}>
                <AlertTriangle size={14} /> Gyanús ({suspectSegments.length})
              </button>
            )}
          </div>

          <div className="row">
            <button className="btn" onClick={() => handleCopy("txt")}>
              <Copy size={14} /> Másolás
            </button>
            <button className="btn" onClick={handleObsidian}>
              Obsidian
            </button>
            {(["txt", "md", "srt", "vtt", "dual_srt", "docx", "pdf", "json"] as const).map(
              (fmt) => (
                <button
                  key={fmt}
                  className="btn"
                  style={{ padding: "5px 8px", fontSize: 12 }}
                  onClick={() => handleExport(fmt)}
                >
                  <Download size={12} /> {fmt.toUpperCase()}
                </button>
              )
            )}
          </div>
        </div>
        {notice && <div className="muted" style={{ marginTop: 6, color: "#60a5fa" }}>{notice}</div>}
      </div>

      {/* Segment List */}
      <div className="card" style={{ padding: 0, overflow: "hidden" }}>
        {filteredSegments.length === 0 ? (
          <div style={{ padding: 24, textAlign: "center" }} className="muted">
            Még nincsenek szegmensek ehhez a feladathoz.
          </div>
        ) : (
          filteredSegments.map((seg, idx) => {
            const isPlayingHere = currentMs >= seg.start_ms && currentMs <= seg.end_ms;
            const displayTxt =
              viewMode === "clean"
                ? seg.clean_text ?? seg.text
                : viewMode === "translated"
                ? seg.translated_text ?? seg.text
                : seg.text;

            return (
              <div
                key={seg.id}
                className={`segment-row ${isPlayingHere ? "active-play" : ""} ${
                  seg.suspect ? "suspect" : ""
                }`}
              >
                <button
                  className="btn"
                  style={{ padding: "3px 6px", fontSize: 12, fontVariantNumeric: "tabular-nums" }}
                  onClick={() => jumpTo(seg.start_ms)}
                >
                  {formatTimeMs(seg.start_ms)}
                </button>

                <span
                  style={{
                    color: speakerColor(seg.speaker_id),
                    fontWeight: 600,
                    fontSize: 13,
                  }}
                >
                  {seg.speaker_label ?? "Beszélő"}
                </span>

                <div>
                  {editingId === seg.id ? (
                    <textarea
                      className="textarea"
                      rows={2}
                      value={editDraft}
                      autoFocus
                      onChange={(e) => setEditDraft(e.target.value)}
                      onBlur={() => saveEdit(seg)}
                    />
                  ) : (
                    <div
                      style={{ cursor: "text" }}
                      onClick={() => {
                        setEditingId(seg.id);
                        setEditDraft(seg.text);
                      }}
                    >
                      {displayTxt}
                    </div>
                  )}
                </div>

                <div className="row" style={{ gap: 4 }}>
                  <button
                    className="btn"
                    style={{ padding: 4 }}
                    title="Könyvjelző / Kiemelt idézet"
                    onClick={async () => {
                      await api.updateSegment(seg.id, { bookmarked: !seg.bookmarked });
                      onRefresh();
                    }}
                  >
                    <Bookmark
                      size={13}
                      fill={seg.bookmarked ? "#f59e0b" : "none"}
                      color={seg.bookmarked ? "#f59e0b" : "currentColor"}
                    />
                  </button>
                  <button
                    className="btn"
                    style={{ padding: 4 }}
                    title="Szegmens felezése"
                    onClick={async () => {
                      const mid = Math.floor(seg.text.length / 2);
                      if (mid > 1) {
                        await api.splitSegment(seg.id, mid);
                        onRefresh();
                      }
                    }}
                  >
                    <Scissors size={13} />
                  </button>
                  {idx + 1 < filteredSegments.length && (
                    <button
                      className="btn"
                      style={{ padding: 4 }}
                      title="Összevonás a következővel"
                      onClick={async () => {
                        await api.mergeSegments(seg.id, filteredSegments[idx + 1].id);
                        onRefresh();
                      }}
                    >
                      <Merge size={13} />
                    </button>
                  )}
                  {seg.suspect && seg.chunk_id && (
                    <button
                      className="btn btn-danger"
                      style={{ padding: "3px 6px", fontSize: 11 }}
                      title="Darab újrafuttatása Gemini Transcribe 1 modellel"
                      onClick={async () => {
                        await api.retryChunk(details.job.id, seg.chunk_id!, "gemini-transcribe-1");
                        onRefresh();
                      }}
                    >
                      <RefreshCw size={11} /> Újra
                    </button>
                  )}
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
};
