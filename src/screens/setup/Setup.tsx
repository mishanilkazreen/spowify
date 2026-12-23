import { openUrl } from "@tauri-apps/plugin-opener";
import { useState, type ReactNode } from "react";
import { ErrorState, Loading } from "../../components/States";
import { attempt } from "../../lib/actions";
import { call } from "../../lib/api";
import type { SetupStatus, SoloistStatus } from "../../lib/contract";
import { megabytes } from "../../lib/format";
import { refreshSetup, useSetup } from "../../stores/setup";
import { useToasts } from "../../stores/toasts";
import { ClientIdForm, SoloistKeyForm } from "./forms";

const DASHBOARD = "https://developer.spotify.com/dashboard";
const SOLOIST_DOWNLOADS = "https://developer.spotify.com/documentation/soloist";
const REDIRECT_URI = "http://127.0.0.1:8989/login";

function External({ url, children }: { url: string; children: ReactNode }) {
  return (
    <button type="button" className="link accent" onClick={() => openUrl(url)}>
      {children}
    </button>
  );
}

function ClientIdStep() {
  const copy = () =>
    navigator.clipboard.writeText(REDIRECT_URI).then(
      () => useToasts.getState().push("Redirect URI copied"),
      () => useToasts.getState().push("Couldn't copy. Select the text instead.", "error"),
    );

  return (
    <>
      <p>
        A Client ID lets Undertone read your library with your own Spotify developer app. Create an
        app in the <External url={DASHBOARD}>developer dashboard</External>, add this redirect URI,
        then paste the Client ID here.
      </p>
      <div className="copy">
        <code>{REDIRECT_URI}</code>
        <button type="button" className="button" onClick={copy}>
          Copy
        </button>
      </div>
      <ClientIdForm />
    </>
  );
}

function SignInStep() {
  const [waiting, setWaiting] = useState(false);
  const signIn = async () => {
    setWaiting(true);
    await attempt(call("sign_in"));
    setWaiting(false);
    await refreshSetup();
  };
  return (
    <>
      <p>Your browser opens so you can approve access to your account.</p>
      <button type="button" className="button primary" onClick={signIn} disabled={waiting}>
        {waiting ? "Waiting for your browser" : "Sign in with Spotify"}
      </button>
    </>
  );
}

function Progress({ received, total }: { received: number; total: number | null }) {
  const fraction = total ? received / total : 0;
  return (
    <>
      <div
        className="progress"
        role="progressbar"
        aria-label="Downloading Soloist"
        aria-valuenow={total ? Math.round(fraction * 100) : undefined}
      >
        <span style={{ transform: `scaleX(${fraction})` }} />
      </div>
      <p className="muted">
        {megabytes(received)}
        {total ? ` of ${megabytes(total)}` : " downloaded"}
      </p>
    </>
  );
}

function InstallStep({ soloist }: { soloist: SoloistStatus }) {
  if (soloist.state === "installing") {
    return <Progress received={soloist.receivedBytes} total={soloist.totalBytes} />;
  }
  return (
    <>
      <p>
        {soloist.state === "expired"
          ? "Soloist builds expire after 90 days. Download the current one to keep playing."
          : "Soloist is Spotify's own player. Undertone downloads it from Spotify for you."}{" "}
        <External url={SOLOIST_DOWNLOADS}>Official downloads page</External>
      </p>
      <button type="button" className="button primary" onClick={() => attempt(call("install_soloist"))}>
        Install Soloist
      </button>
    </>
  );
}

function PairStep({ soloist }: { soloist: SoloistStatus }) {
  if (soloist.state === "needsPairing") {
    return (
      <p>
        On a phone or computer on the same network, open Spotify, show the device list and pick{" "}
        <strong>{soloist.deviceName}</strong>. You only do this once.
      </p>
    );
  }
  if (soloist.state === "failed") {
    return (
      <>
        <p role="alert">The player stopped: {soloist.message}</p>
        <button type="button" className="button primary" onClick={() => attempt(call("restart_soloist"))}>
          Restart player
        </button>
      </>
    );
  }
  return <p role="status">Starting the player.</p>;
}

const titles = ["Add your Client ID", "Sign in", "Install the player", "Add your Soloist key", "Pair the player"];

function currentStep({ hasClientId, signedIn, soloist }: SetupStatus): number {
  if (!hasClientId) return 0;
  if (!signedIn) return 1;
  switch (soloist.state) {
    case "notInstalled":
    case "installing":
    case "expired":
      return 2;
    case "needsKey":
      return 3;
    case "ready":
      return titles.length;
    default:
      return 4;
  }
}

function StepBody({ step, soloist }: { step: number; soloist: SoloistStatus }) {
  if (step === 0) return <ClientIdStep />;
  if (step === 1) return <SignInStep />;
  if (step === 2) return <InstallStep soloist={soloist} />;
  if (step === 4) return <PairStep soloist={soloist} />;
  return (
    <>
      <p>
        Create a key for Soloist as described in{" "}
        <External url={SOLOIST_DOWNLOADS}>Spotify's Soloist guide</External>. It goes straight to the
        player and Undertone doesn't keep a copy.
      </p>
      <SoloistKeyForm />
    </>
  );
}

export default function Setup() {
  const status = useSetup((s) => s.status);
  const error = useSetup((s) => s.error);

  if (!status) {
    return error ? <ErrorState error={error} retry={refreshSetup} /> : <Loading />;
  }
  const current = currentStep(status);

  return (
    <div className="page scroll setup">
      <h1>{current === titles.length ? "You're ready to listen" : "Set up Undertone"}</h1>
      <p className="muted">Playback needs Spotify Premium.</p>
      <ol>
        {titles.map((title, step) => (
          <li
            key={title}
            className={step < current ? "done" : step === current ? "current" : "todo"}
            aria-current={step === current ? "step" : undefined}
          >
            <h2>
              {title}
              {step < current && <span className="tag">done</span>}
            </h2>
            {step === current && <StepBody step={step} soloist={status.soloist} />}
          </li>
        ))}
      </ol>
      {status.signedIn && status.soloist.state !== "ready" && (
        <button
          type="button"
          className="link"
          onClick={() => useSetup.setState({ skipped: true })}
        >
          Browse without playback for now
        </button>
      )}
    </div>
  );
}
