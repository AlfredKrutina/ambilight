import { useEffect, useMemo, useRef, useState } from "react";
import { api, deviceId, lampTitle, ledCountOrUnset, type Device, type ScanLamp } from "./api";
import { CanvasWizard } from "./Canvas";
import type { StripLayout } from "./canvasGeom";
import { StepDialScrubber } from "./controls/StepDialScrubber";
import { Check, ChevronLeft } from "lucide-react";
import { copy, type Lang } from "./i18n";

const PREVIEW_MS = 67;
const SLIDER_MAX = 300;
const COUNT_MAX = 1000;

type MonitorBox = {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
  logicalW?: number;
  logicalH?: number;
  aspectLabel?: string;
  resolution?: string;
};

export function SetupWizard({
  lang,
  lamps,
  monitors,
  initialId,
  onClose,
  onFail,
}: {
  lang: Lang;
  lamps: Device[];
  monitors: MonitorBox[];
  initialId?: string;
  onClose: () => void;
  onFail: () => void;
}) {
  const t = copy[lang];
  const [step, setStep] = useState(1);
  const [scanBusy, setScanBusy] = useState(false);
  const [scanDone, setScanDone] = useState(false);
  const [scanLamps, setScanLamps] = useState<ScanLamp[]>([]);
  const [scanIp, setScanIp] = useState("");
  const [picked, setPicked] = useState(initialId || "");
  const [name, setName] = useState("");
  const [count, setCount] = useState(60);
  const [layout, setLayout] = useState<StripLayout | null>(null);
  const [extended, setExtended] = useState(false);
  const previewTimer = useRef<number | null>(null);
  const lastPreview = useRef(0);
  const pendingPreview = useRef(60);
  const found = useMemo(() => {
    const map = new Map<string, ScanLamp>();
    for (const d of lamps) map.set(deviceId(d), d);
    for (const d of scanLamps) map.set(deviceId(d), d);
    return [...map.values()];
  }, [lamps, scanLamps]);
  const current = found.find((d) => deviceId(d) === picked) || lamps.find((d) => deviceId(d) === picked);
  const sliderMax = extended ? COUNT_MAX : SLIDER_MAX;

  const runScan = (ip?: string) => {
    setScanBusy(true);
    setScanDone(false);
    api
      .scanLamps(ip)
      .then((r) => setScanLamps(r.lamps || []))
      .catch(() => onFail())
      .finally(() => {
        setScanBusy(false);
        setScanDone(true);
      });
  };

  useEffect(() => {
    api.wizard(true).catch(() => undefined);
    runScan();
    const lease = window.setInterval(() => {
      api.wizard(true).catch(() => undefined);
    }, 2000);
    return () => {
      window.clearInterval(lease);
      if (previewTimer.current) window.clearTimeout(previewTimer.current);
      api.preview({ on: false }).catch(() => undefined);
      api.wizard(false).catch(() => undefined);
    };
  }, []);

  useEffect(() => {
    if (!picked && found[0]) setPicked(deviceId(found[0]));
  }, [found, picked]);

  useEffect(() => {
    if (current) {
      setName(current.display_name || "");
      const n = ledCountOrUnset(current.led_count);
      if (n) {
        setCount(n);
        if (n > SLIDER_MAX) setExtended(true);
      }
    }
  }, [current?.id]);

  useEffect(() => {
    if (step === 2 && picked) sendPreview(count);
    if (step !== 2 || !picked) return;
    const keep = window.setInterval(() => sendPreview(count), 800);
    return () => window.clearInterval(keep);
  }, [step, picked, count]);

  const sendPreview = (n: number) => {
    if (!picked) return;
    lastPreview.current = Date.now();
    api.calibrate(picked, n).catch(() => onFail());
  };

  const applyCount = (n: number) => {
    const next = Math.max(1, Math.min(COUNT_MAX, Math.round(n)));
    setCount(next);
    pendingPreview.current = next;
    if (next > SLIDER_MAX) setExtended(true);
    const wait = PREVIEW_MS - (Date.now() - lastPreview.current);
    if (wait <= 0) {
      if (previewTimer.current) {
        window.clearTimeout(previewTimer.current);
        previewTimer.current = null;
      }
      sendPreview(next);
      return;
    }
    if (previewTimer.current) window.clearTimeout(previewTimer.current);
    previewTimer.current = window.setTimeout(() => {
      previewTimer.current = null;
      sendPreview(pendingPreview.current);
    }, wait);
  };

  const persistCount = async () => {
    if (!picked) return false;
    const saved = await api.saveSetup({ id: picked, count, name: name.trim() || undefined });
    return !!saved.ok;
  };

  const goNextFromCount = async () => {
    try {
      const ok = await persistCount();
      if (!ok) {
        onFail();
        return;
      }
      setStep(3);
    } catch {
      onFail();
    }
  };

  const saveAndFinish = async () => {
    if (!picked) return;
    try {
      const ok = await persistCount();
      if (!ok) {
        onFail();
        return;
      }
      await api.addLamp(picked);
      if (layout) {
        await api.saveSetup({
          id: picked,
          count,
          name: name.trim() || undefined,
          strips: [
            {
              device_id: picked,
              led_count: count,
              layout,
              segments: [],
            },
          ],
        });
      }
      onClose();
    } catch {
      onFail();
    }
  };

  return (
    <div className="setup-wizard-backdrop" onClick={onClose}>
      <div className="setup-wizard" role="dialog" aria-modal="true" onClick={(e) => e.stopPropagation()}>
        <div className="add-lamp-head">
          <strong>{t.wizardTitle}</strong>
          <button type="button" className="tiny" onClick={onClose}>{t.close}</button>
        </div>
        <div className="wizard-steps">
          {[1, 2, 3, 4].map((n) => (
            <span key={n} className={step === n ? "on" : ""}>{n}</span>
          ))}
        </div>

        {step === 1 && (
          <div className="wizard-body">
            <p className="add-lamp-hint">{t.wizardStep1}</p>
            <div className="add-lamp-ip">
              <input value={scanIp} onChange={(e) => setScanIp(e.target.value)} placeholder={t.manualIp} />
              <button className="tiny" disabled={scanBusy} onClick={() => runScan(scanIp)}>
                {scanIp.trim() ? t.probeIp : t.scanAgain}
              </button>
            </div>
            {scanBusy && (
              <div className="add-lamp-hint scan-busy">
                <span className="scan-spinner" aria-hidden />
                {t.scanning}
              </div>
            )}
            {!scanBusy && scanDone && found.length === 0 && <div className="add-lamp-hint">{t.noLampsFound}</div>}
            {!scanBusy && scanDone && found.length > 0 && (
              <div className="add-lamp-hint">{t.foundLamps.replace("{n}", String(found.length))}</div>
            )}
            <div className="add-lamp-list">
              {found.map((lamp) => {
                const id = deviceId(lamp);
                return (
                  <article key={id} className={`device-card wizard-card${picked === id ? " picked" : ""}`} onClick={() => setPicked(id)}>
                    <strong>{lampTitle(lamp)}</strong>
                    <div className="inline-engine copyable">{id}</div>
                    <div className="add-lamp-actions">
                      <button className="tiny" onClick={() => api.identify(id).catch(() => onFail())}>{t.identify}</button>
                      <input
                        value={picked === id ? name : lamp.display_name || ""}
                        placeholder={t.renameLamp}
                        onChange={(e) => {
                          setPicked(id);
                          setName(e.target.value);
                        }}
                      />
                    </div>
                  </article>
                );
              })}
            </div>
            <button className="tiny" disabled={!picked} onClick={() => setStep(2)}>{t.next}</button>
          </div>
        )}

        {step === 2 && (
          <div className="wizard-body">
            <p className="add-lamp-hint">{t.wizardStep2}</p>
            <StepDialScrubber min={1} max={sliderMax} value={count} ariaLabel={t.ledCount} onChange={applyCount} />
            <label className="wizard-extended">
              <input
                type="checkbox"
                checked={extended}
                onChange={(e) => setExtended(e.target.checked)}
              />
              {t.ledCountExtended}
            </label>
            <label className="wizard-manual">
              {t.ledCountManual}
              <input
                type="number"
                min={1}
                max={COUNT_MAX}
                value={count}
                onChange={(e) => applyCount(Number(e.target.value) || 1)}
              />
            </label>
            <div className="nudge-row">
              <button className="tiny" onClick={() => applyCount(count - 10)}>-10</button>
              <button className="tiny" onClick={() => applyCount(count - 1)}>-1</button>
              <strong>{count} LED</strong>
              <button className="tiny" onClick={() => applyCount(count + 1)}>+1</button>
              <button className="tiny" onClick={() => applyCount(count + 10)}>+10</button>
            </div>
            <div className="add-lamp-actions">
              <button className="icon-btn" aria-label={t.back} onClick={() => setStep(1)}><ChevronLeft size={18} /></button>
              <button className="icon-btn" aria-label={t.next} onClick={() => void goNextFromCount()}><Check size={18} /></button>
            </div>
          </div>
        )}

        {step === 3 && (
          <div className="wizard-body">
            <p className="add-lamp-hint">{t.wizardStep3}</p>
            <CanvasWizard
              monitors={monitors}
              lang={lang}
              lampName={name || (current ? lampTitle(current) : "")}
              lampId={picked}
              ledCount={count}
              preview
              variant="shape"
              onLayout={setLayout}
            />
            <div className="add-lamp-actions">
              <button className="tiny" onClick={() => setStep(2)}>{t.back}</button>
              <button className="tiny" onClick={() => setStep(4)}>{t.next}</button>
            </div>
          </div>
        )}

        {step === 4 && (
          <div className="wizard-body">
            <p className="add-lamp-hint">{t.wizardStep4}</p>
            <CanvasWizard
              monitors={monitors}
              lang={lang}
              lampName={name || (current ? lampTitle(current) : "")}
              lampId={picked}
              ledCount={count}
              preview
              variant="corners"
              onLayout={setLayout}
            />
            <div className="add-lamp-actions">
              <button className="tiny" onClick={() => setStep(3)}>{t.back}</button>
              <button className="tiny" onClick={() => saveAndFinish()}>{t.saveFinish}</button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
