import React, { useState } from "react";
import { KeyRound, ShieldAlert, CheckCircle2, ExternalLink } from "lucide-react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { api } from "../api";

interface Props {
  onComplete: () => void;
}

export const OnboardingWizard: React.FC<Props> = ({ onComplete }) => {
  const [key, setKey] = useState("");
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);

  const handleSaveAndTest = async () => {
    setError(null);
    setStatus(null);
    setTesting(true);
    try {
      await api.setApiKey(key);
      const models = await api.testApiConnection();
      setStatus(`Sikeres kapcsolat! ${models.length} Gemini modell elérhető.`);
      setTimeout(onComplete, 900);
    } catch (e) {
      setError(String(e));
    } finally {
      setTesting(false);
    }
  };

  return (
    <div
      style={{
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        minHeight: "100vh",
        padding: 24,
      }}
    >
      <div className="card" style={{ maxWidth: 560, width: "100%", padding: 24 }}>
        <div className="row" style={{ marginBottom: 12 }}>
          <KeyRound size={24} color="#3b82f6" />
          <h2 style={{ margin: 0 }}>Üdv az Átiratolóban!</h2>
        </div>
        <p className="muted" style={{ fontSize: 13 }}>
          Az alkalmazás helyben, a gépeden dolgozza fel a hang- és videófájlokat (4–6 perces
          darabokra bontva, csend-eltávolítással), és a saját Google Gemini API-kulcsoddal írja át
          őket. A kulcs kizárólag a rendszer kulcstartójában tárolódik.
        </p>

        <div
          className="card"
          style={{
            background: "rgba(245, 158, 11, 0.08)",
            borderColor: "rgba(245, 158, 11, 0.35)",
            marginBottom: 16,
          }}
        >
          <div className="row" style={{ marginBottom: 4 }}>
            <ShieldAlert size={16} color="#fbbf24" />
            <strong>Adatvédelmi tájékoztató</strong>
          </div>
          <div className="muted" style={{ color: "#fde68a" }}>
            Az <strong>ingyenes</strong> AI Studio szinten a Google termékfejlesztésre
            felhasználhatja a beküldött hangot. Bizalmas/céges anyagokhoz válts{" "}
            <strong>Fizetős (Pay-As-You-Go)</strong> szintre (~$0,10–$0,25/óra Batch API-val) vagy{" "}
            <strong>Vertex AI EU</strong> módra a Beállításokban.
          </div>
        </div>

        <label style={{ display: "block", marginBottom: 6, fontWeight: 500 }}>
          Google AI Studio API-kulcs
        </label>
        <input
          className="input"
          type="password"
          placeholder="AIza..."
          value={key}
          onChange={(e) => setKey(e.target.value)}
        />

        <div className="row" style={{ marginTop: 12, justifyContent: "space-between" }}>
          <button
            type="button"
            className="btn"
            style={{ background: "none", border: "none", padding: 0, color: "#60a5fa", fontSize: 12 }}
            onClick={() => openUrl("https://aistudio.google.com/apikey").catch(() => {})}
          >
            Kulcs létrehozása (aistudio.google.com) <ExternalLink size={13} />
          </button>

          <div className="row">
            <button className="btn" onClick={onComplete}>
              Kihagyás most
            </button>
            <button
              className="btn btn-primary"
              disabled={!key.trim() || testing}
              onClick={handleSaveAndTest}
            >
              {testing ? "Ellenőrzés..." : "Mentés és teszt"}
            </button>
          </div>
        </div>

        {status && (
          <div className="row" style={{ marginTop: 12, color: "#34d399" }}>
            <CheckCircle2 size={16} />
            <span>{status}</span>
          </div>
        )}
        {error && (
          <div style={{ marginTop: 12, color: "#f87171", fontSize: 13 }}>{error}</div>
        )}
      </div>
    </div>
  );
};
