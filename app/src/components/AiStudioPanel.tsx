import React, { useEffect, useState } from "react";
import { Sparkles, MessageSquare, Languages, Wand2 } from "lucide-react";
import { api } from "../api";
import type { JobDetails, PromptTemplate } from "../types";

interface Props {
  details: JobDetails;
  onSeekMs: (ms: number) => void;
  onRefresh: () => void;
}

export const AiStudioPanel: React.FC<Props> = ({ details, onSeekMs, onRefresh }) => {
  const [templates, setTemplates] = useState<PromptTemplate[]>([]);
  const [customPrompt, setCustomPrompt] = useState("");
  const [targetLang, setTargetLang] = useState("angol");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api.getPromptTemplates().then(setTemplates).catch(() => {});
  }, []);

  const runPrompt = async (kind: string, title: string, prompt: string) => {
    setBusy(true);
    setError(null);
    try {
      await api.runAiPostProcess(details.job.id, kind, title, prompt);
      onRefresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const runLayer = async (lang?: string) => {
    setBusy(true);
    setError(null);
    try {
      await api.generateSegmentLayer(details.job.id, lang);
      onRefresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  // Renders markdown text with clickable [MM:SS] / [HH:MM:SS] timestamps
  const renderWithTimestamps = (text: string) => {
    const parts = text.split(/(\[\d{1,2}:\d{2}(?::\d{2})?\])/g);
    return parts.map((part, idx) => {
      const m = part.match(/^\[(\d{1,2}):(\d{2})(?::(\d{2}))?\]$/);
      if (m) {
        const ms = m[3]
          ? (Number(m[1]) * 3600 + Number(m[2]) * 60 + Number(m[3])) * 1000
          : (Number(m[1]) * 60 + Number(m[2])) * 1000;
        return (
          <button
            key={idx}
            className="btn"
            style={{ padding: "1px 6px", fontSize: 12, margin: "0 2px" }}
            onClick={() => onSeekMs(ms)}
          >
            {part}
          </button>
        );
      }
      return <React.Fragment key={idx}>{part}</React.Fragment>;
    });
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
      {/* Quick Layers: Clean Read & Translation */}
      <div className="card">
        <div className="row" style={{ justifyContent: "space-between" }}>
          <div className="row">
            <button
              className="btn btn-primary"
              disabled={busy}
              onClick={() => runLayer(undefined)}
            >
              <Wand2 size={15} /> Tisztított „Clean Read” réteg generálása
            </button>
          </div>
          <div className="row">
            <input
              className="input"
              style={{ width: 130 }}
              value={targetLang}
              onChange={(e) => setTargetLang(e.target.value)}
              placeholder="Célnyelv..."
            />
            <button className="btn" disabled={busy} onClick={() => runLayer(targetLang)}>
              <Languages size={15} /> Fordítás (Dual SRT-hez)
            </button>
          </div>
        </div>
      </div>

      {/* Prompt Templates */}
      <div className="card">
        <div className="row" style={{ marginBottom: 10 }}>
          <Sparkles size={16} color="#60a5fa" />
          <strong>Gemini Prompt Sablonok (teljes átiraton)</strong>
        </div>
        <div className="grid-2">
          {templates.map((t) => (
            <div key={t.id} className="card" style={{ background: "var(--panel-alt)" }}>
              <div style={{ fontWeight: 600, marginBottom: 4 }}>{t.name}</div>
              <div className="muted" style={{ marginBottom: 8 }}>
                {t.description}
              </div>
              <button
                className="btn"
                disabled={busy}
                onClick={() => runPrompt(t.id, t.name, t.prompt)}
              >
                Futtatás
              </button>
            </div>
          ))}
        </div>
      </div>

      {/* Custom Prompt / Q&A Chat */}
      <div className="card">
        <div className="row" style={{ marginBottom: 8 }}>
          <MessageSquare size={16} color="#34d399" />
          <strong>Beszélgetés az átirattal (Q&amp;A) / Egyedi prompt</strong>
        </div>
        <div className="row">
          <input
            className="input"
            style={{ flex: 1 }}
            placeholder="Pl.: Milyen határidőkben egyeztek meg a költségvetésről? Adj [MM:SS] hivatkozásokat!"
            value={customPrompt}
            onChange={(e) => setCustomPrompt(e.target.value)}
          />
          <button
            className="btn btn-primary"
            disabled={busy || !customPrompt.trim()}
            onClick={() => runPrompt("qa", "Q&A / Egyedi elemzés", customPrompt)}
          >
            {busy ? "Feldolgozás..." : "Küldés"}
          </button>
        </div>
        {error && <div style={{ color: "#f87171", marginTop: 8 }}>{error}</div>}
      </div>

      {/* Generated Outputs */}
      {details.ai_outputs.map((out) => (
        <div key={out.id} className="card">
          <div className="row" style={{ justifyContent: "space-between", marginBottom: 8 }}>
            <strong>{out.title}</strong>
            <span className="muted">
              {out.model} · ${out.cost_usd.toFixed(4)}
            </span>
          </div>
          <div style={{ whiteSpace: "pre-wrap", fontSize: 13.5 }}>
            {renderWithTimestamps(out.content_md)}
          </div>
        </div>
      ))}
    </div>
  );
};
