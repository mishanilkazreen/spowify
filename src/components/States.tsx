import { useEffect, useState, type ReactNode } from "react";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import type { AppError } from "../lib/contract";
import { errorText } from "../lib/errors";
import { refreshSetup } from "../stores/setup";
import { openRoute } from "../stores/tabs";

export function Loading({ rows = 6 }: { rows?: number }) {
  return (
    <div className="loading" role="status" aria-label="Loading">
      {Array.from({ length: rows }, (_, i) => (
        <span key={i} />
      ))}
    </div>
  );
}

export function Empty({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="state">
      <h2>{title}</h2>
      {children}
    </div>
  );
}

function useCountdown(from: number) {
  const [left, setLeft] = useState(from);
  useEffect(() => {
    if (left <= 0) return;
    const timer = setTimeout(() => setLeft(left - 1), 1000);
    return () => clearTimeout(timer);
  }, [left]);
  return left;
}

export function ErrorState({ error, retry }: { error: AppError; retry: () => void }) {
  const wait = useCountdown(error.kind === "rateLimited" ? (error.retryAfterSecs ?? 5) : 0);
  const signIn = async () => {
    if (await attempt(call("sign_in"))) {
      await refreshSetup();
      retry();
    }
  };

  return (
    <div className="state" role="alert">
      <h2>{errorText(error)}</h2>
      {error.kind === "notSignedIn" ? (
        <button type="button" className="button primary" onClick={signIn}>
          Sign in
        </button>
      ) : (
        <button type="button" className="button" onClick={retry} disabled={wait > 0}>
          {wait > 0 ? `Try again in ${wait}s` : "Try again"}
        </button>
      )}
      {error.kind === "playerUnavailable" && (
        <button type="button" className="link" onClick={() => openRoute({ kind: "setup" })}>
          Open setup
        </button>
      )}
    </div>
  );
}

interface ResourceProps<T> {
  data?: T;
  error?: AppError;
  reload: () => void;
  children: (data: T) => ReactNode;
}

export function Resource<T>({ data, error, reload, children }: ResourceProps<T>) {
  if (data !== undefined) return children(data);
  if (error) return <ErrorState key={error.message} error={error} retry={reload} />;
  return <Loading />;
}
