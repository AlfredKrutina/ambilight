import {
  cloneElement,
  isValidElement,
  useEffect,
  useId,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type ReactElement,
  type ReactNode,
} from "react";

export function Tip({ label, children }: { label: string; children: ReactNode }) {
  const id = useId();
  const child = isValidElement(children)
    ? cloneElement(children as ReactElement<{ "aria-describedby"?: string }>, { "aria-describedby": id })
    : children;
  return (
    <span className="tip">
      {child}
      <span className="tip-bubble" role="tooltip" id={id}>
        {label}
      </span>
    </span>
  );
}

export function IconBtn({
  label,
  active,
  loading,
  className,
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  label: string;
  active?: boolean;
  loading?: boolean;
}) {
  return (
    <Tip label={label}>
      <button
        type="button"
        className={`icon-btn${active ? " selected" : ""}${loading ? " loading" : ""}${className ? ` ${className}` : ""}`}
        aria-label={label}
        aria-pressed={active}
        disabled={rest.disabled || loading}
        {...rest}
      >
        {children}
      </button>
    </Tip>
  );
}

export function Toast({
  message,
  retryLabel,
  onRetry,
  onClose,
}: {
  message: string;
  retryLabel: string;
  onRetry?: () => void;
  onClose: () => void;
}) {
  useEffect(() => {
    const id = window.setTimeout(onClose, 5200);
    return () => window.clearTimeout(id);
  }, [onClose]);
  return (
    <div className="toast glass-panel" role="status">
      <span>{message}</span>
      {onRetry && (
        <button type="button" className="tiny" onClick={onRetry}>
          {retryLabel}
        </button>
      )}
      <button type="button" className="icon-btn compact" aria-label="Close" onClick={onClose}>
        ×
      </button>
    </div>
  );
}

export function usePaused() {
  const [paused, setPaused] = useState(document.hidden);
  useEffect(() => {
    const sync = () => {
      const hidden = document.hidden;
      setPaused(hidden);
      document.documentElement.dataset.paused = hidden ? "1" : "0";
    };
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => document.removeEventListener("visibilitychange", sync);
  }, []);
  return paused;
}

export function useEscape(onEsc: () => void, active: boolean) {
  const cb = useRef(onEsc);
  cb.current = onEsc;
  useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") cb.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [active]);
}
