import { useRef, useState, type FormEvent } from "react";
import { attempt } from "../../lib/actions";
import { call } from "../../lib/api";
import { refreshSetup } from "../../stores/setup";

export function ClientIdForm({ onSaved }: { onSaved?: () => void }) {
  const [clientId, setClientId] = useState("");

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const saved = await attempt(call("save_client_id", { clientId: clientId.trim() }));
    if (!saved) return;
    onSaved?.();
    await refreshSetup();
  };

  return (
    <form className="inline-form" onSubmit={submit}>
      <label>
        Client ID
        <input
          className="field"
          value={clientId}
          onChange={(event) => setClientId(event.target.value)}
          autoComplete="off"
          spellCheck={false}
          required
        />
      </label>
      <button type="submit" className="button primary" disabled={!clientId.trim()}>
        Save Client ID
      </button>
    </form>
  );
}

export function SoloistKeyForm({ onSaved }: { onSaved?: () => void }) {
  // Uncontrolled, so the key never sits in React state.
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const key = input.current!.value.trim();
    input.current!.value = "";
    if (!key) return;
    setBusy(true);
    const saved = await attempt(call("save_soloist_key", { key }), "Key saved");
    setBusy(false);
    if (!saved) return;
    await refreshSetup();
    onSaved?.();
  };

  return (
    <form className="inline-form" onSubmit={submit}>
      <label>
        Soloist key
        <input
          ref={input}
          className="field"
          type="password"
          autoComplete="off"
          spellCheck={false}
          required
        />
      </label>
      <button type="submit" className="button primary" disabled={busy}>
        Save key
      </button>
    </form>
  );
}
