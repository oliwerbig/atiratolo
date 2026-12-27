import React, { useEffect, useState } from "react";
import { X, Save, ShieldCheck } from "lucide-react";
import { api } from "../api";
import type { AppConfig, Glossary } from "../types";

interface Props {
  onClose: () => void;
  onSaved: () => void;
}

export const SettingsModal: React.FC<Props> = ({ onClose, onSaved }) => {
  const [cfg, setCfg] = useState<AppConfig | null>(null);
  const [apiKey, setApiKey] = useState("");
  const [vertexToken, setVertexToken] = useState("");
  const [notionToken, setNotionToken] = useState("");
  const [glossaries, setGlossaries] = useState<Glossary[]>([]);
  const [newGlossName, setNewGlossName] = useState("");
  const [newGlossTerms, setNewGlossTerms] = useState("");
  const [msg, setMsg] = useState<string | null>(null);

  useEffect(() => {
    api.getConfig().then(setCfg).catch(() => {});
    api.listGlossaries().then(setGlossaries).catch(() => {});
  }, []);

  if (!cfg) return null;

  const handleSave = async () => {
    await api.updateConfig(cfg);
    if (apiKey.trim()) await api.setApiKey(apiKey);
    if (vertexToken.trim()) await api.setVertexToken(vertexToken);
    if (notionToken.trim()) await api.setNotionToken(notionToken);
    setMsg("Beállítások elmentve!");
    onSaved();
  };

  const handleAddGlossary = async () => {
    if (!newGlossName.trim()) return;
    const terms = newGlossTerms
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    await api.saveGlossary(newGlossName.trim(), terms);
    setNewGlossName("");
    setNewGlossTerms("");
    setGlossaries(await api.listGlossaries());
  };

  return (
    <div
      style={{
        position: "fixed",
        inset: 0,
        background: "rgba(0,0,0,0.65)",
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        zIndex: 50,
        padding: 20,
      }}
    >
      <div
        className="card"
        style={{ maxWidth: 740, width: "100%", maxHeight: "90vh", overflowY: "auto", padding: 20 }}
      >
        <div className="row" style={{ justifyContent: "space-between", marginBottom: 14 }}>
          <div className="row">
            <ShieldCheck size={20} color="#3b82f6" />
            <h3 style={{ margin: 0 }}>Beállítások, Költségplafon és Integrációk</h3>
          </div>
          <button className="btn" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        <div className="grid-2">
          <div>
            <label className="muted">API szint &amp; Adatvédelmi mód</label>
            <select
              className="select"
              value={cfg.api_tier}
              onChange={(e) => setCfg({ ...cfg, api_tier: e.target.value as AppConfig["api_tier"] })}
            >
              <option value="free">Ingyenes AI Studio (tanításra használt)</option>
              <option value="paid">Fizetős AI Studio (privát, Pay-As-You-Go)</option>
              <option value="vertex_eu">Vertex AI EU (céges GDPR / DPA)</option>
            </select>
          </div>

          <div>
            <label className="muted">Alapértelmezett átíró modell</label>
            <select
              className="select"
              value={cfg.default_model}
              onChange={(e) => setCfg({ ...cfg, default_model: e.target.value })}
            >
              <option value="gemini-transcribe-1">gemini-transcribe-1 (Dedikált ASR – Ajánlott)</option>
              <option value="gemini-helium">gemini-helium (Alapértelmezett / AI Műhely / Batch -50%)</option>
              <option value="gemini-3.5-flash-lite">gemini-3.5-flash-lite (Ultra-takarékos / Batch -50%)</option>
              <option value="gemini-4-neon">gemini-4-neon (Csúcsmodell – gyors)</option>
              <option value="gemini-4-carbon">gemini-4-carbon (Maximális gondolkodási mélység)</option>
            </select>
          </div>

          <div>
            <label className="muted">Új Gemini API-kulcs (OS kulcstartóba)</label>
            <input
              className="input"
              type="password"
              placeholder="Hagyd üresen, ha változatlan"
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
            />
          </div>

          <div>
            <label className="muted">Vertex AI Projekt ID + Régió (EU)</label>
            <div className="row">
              <input
                className="input"
                placeholder="gcp-project-id"
                value={cfg.vertex_project_id ?? ""}
                onChange={(e) => setCfg({ ...cfg, vertex_project_id: e.target.value || null })}
              />
              <input
                className="input"
                style={{ width: 140 }}
                value={cfg.vertex_region}
                onChange={(e) => setCfg({ ...cfg, vertex_region: e.target.value })}
              />
            </div>
          </div>

          <div>
            <label className="muted">Vertex AI OAuth/ADC Token (opcionális)</label>
            <input
              className="input"
              type="password"
              placeholder="Bearer token..."
              value={vertexToken}
              onChange={(e) => setVertexToken(e.target.value)}
            />
          </div>

          <div>
            <label className="muted">Notion API Token (opcionális)</label>
            <input
              className="input"
              type="password"
              placeholder="secret_..."
              value={notionToken}
              onChange={(e) => setNotionToken(e.target.value)}
            />
          </div>

          <div>
            <label className="muted">Havi költségplafon (USD, auto-pause)</label>
            <input
              className="input"
              type="number"
              step="1"
              value={cfg.monthly_cost_cap_usd ?? ""}
              onChange={(e) =>
                setCfg({
                  ...cfg,
                  monthly_cost_cap_usd: e.target.value ? Number(e.target.value) : null,
                })
              }
            />
          </div>

          <div>
            <label className="muted">Alap job költségplafon (USD)</label>
            <input
              className="input"
              type="number"
              step="0.5"
              value={cfg.default_job_cost_cap_usd ?? ""}
              onChange={(e) =>
                setCfg({
                  ...cfg,
                  default_job_cost_cap_usd: e.target.value ? Number(e.target.value) : null,
                })
              }
            />
          </div>

          <div>
            <label className="muted">Obsidian Vault mappa (közvetlen mentéshez)</label>
            <input
              className="input"
              placeholder="C:\Users\...\ObsidianVault\Atiratok"
              value={cfg.obsidian_vault_path ?? ""}
              onChange={(e) => setCfg({ ...cfg, obsidian_vault_path: e.target.value || null })}
            />
          </div>

          <div>
            <label className="muted">Webhook URL (kész feladatnál POST)</label>
            <input
              className="input"
              placeholder="https://..."
              value={cfg.webhook_url ?? ""}
              onChange={(e) => setCfg({ ...cfg, webhook_url: e.target.value || null })}
            />
          </div>
        </div>

        {/* Glossaries */}
        <div style={{ marginTop: 16, borderTop: "1px solid var(--border)", paddingTop: 14 }}>
          <strong>Szószedetek (nevek, szakkifejezések)</strong>
          <div className="row" style={{ marginTop: 8 }}>
            <input
              className="input"
              style={{ width: 180 }}
              placeholder="Szószedet neve"
              value={newGlossName}
              onChange={(e) => setNewGlossName(e.target.value)}
            />
            <input
              className="input"
              style={{ flex: 1 }}
              placeholder="Kifejezések vesszővel (pl. Tauri, Sherpa-ONNX, Kovács Péter)"
              value={newGlossTerms}
              onChange={(e) => setNewGlossTerms(e.target.value)}
            />
            <button className="btn" onClick={handleAddGlossary}>
              Hozzáadás
            </button>
          </div>
          <div style={{ marginTop: 8, display: "flex", flexDirection: "column", gap: 6 }}>
            {glossaries.map((g) => (
              <div
                key={g.id}
                className="row"
                style={{
                  justifyContent: "space-between",
                  background: "var(--panel-alt)",
                  padding: "6px 10px",
                  borderRadius: 6,
                }}
              >
                <span>
                  <strong>{g.name}</strong>: <span className="muted">{g.terms.join(", ")}</span>
                </span>
                <button
                  className="btn btn-danger"
                  style={{ padding: "2px 8px", fontSize: 12 }}
                  onClick={async () => {
                    await api.deleteGlossary(g.id);
                    setGlossaries(await api.listGlossaries());
                  }}
                >
                  Törlés
                </button>
              </div>
            ))}
          </div>
        </div>

        <div className="row" style={{ marginTop: 18, justifyContent: "space-between" }}>
          <span style={{ color: "#34d399" }}>{msg}</span>
          <button className="btn btn-primary" onClick={handleSave}>
            <Save size={15} /> Mentés
          </button>
        </div>
      </div>
    </div>
  );
};
