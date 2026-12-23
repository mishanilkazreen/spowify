import { useState } from "react";
import { ScrollPage } from "../components/Page";
import { useResource } from "../hooks/useResource";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import type { Profile } from "../lib/contract";
import { resetSession, signOut } from "../stores/setup";
import { openRoute } from "../stores/tabs";
import { useUi, type Theme } from "../stores/ui";
import { ClientIdForm, SoloistKeyForm } from "./setup/forms";

const fetchProfile = () => call("get_profile");

const themes: [Theme, string][] = [
  ["system", "Match the system"],
  ["light", "Light"],
  ["dark", "Dark"],
];

function install() {
  openRoute({ kind: "setup" });
  attempt(call("install_soloist"));
}

export default function Settings() {
  const profile = useResource<Profile>("settings", fetchProfile);
  const reduceMotion = useUi((s) => s.reduceMotion);
  const theme = useUi((s) => s.theme);
  const [editing, setEditing] = useState<"clientId" | "key" | null>(null);

  const toggle = (name: "clientId" | "key") => setEditing(editing === name ? null : name);
  return (
    <ScrollPage memoryKey="settings">
      <h1>Settings</h1>
      <section className="setting">
        <h2>Account</h2>
        <p>{profile.data ? `Signed in as ${profile.data.name}` : "Your Spotify account"}</p>
        <div className="actions">
          <button type="button" className="button" onClick={() => attempt(signOut())}>
            Sign out
          </button>
          <button
            type="button"
            className="button"
            aria-expanded={editing === "clientId"}
            onClick={() => toggle("clientId")}
          >
            Change Client ID
          </button>
        </div>
        {editing === "clientId" && <ClientIdForm onSaved={resetSession} />}
      </section>

      <section className="setting">
        <h2>Player</h2>
        <p>Playback runs through Soloist, Spotify's own player.</p>
        <div className="actions">
          <button
            type="button"
            className="button"
            aria-expanded={editing === "key"}
            onClick={() => toggle("key")}
          >
            Replace Soloist key
          </button>
          <button type="button" className="button" onClick={install}>
            Reinstall Soloist
          </button>
          <button
            type="button"
            className="button"
            onClick={() => attempt(call("restart_soloist"), "Player restarting")}
          >
            Restart player
          </button>
        </div>
        {editing === "key" && <SoloistKeyForm onSaved={() => setEditing(null)} />}
      </section>

      <section className="setting">
        <h2>Theme</h2>
        <fieldset className="choices">
          <legend className="visually-hidden">Theme</legend>
          {themes.map(([value, label]) => (
            <label key={value} className="check">
              <input
                type="radio"
                name="theme"
                checked={theme === value}
                onChange={() => useUi.getState().prefer({ theme: value })}
              />
              {label}
            </label>
          ))}
        </fieldset>
      </section>

      <section className="setting">
        <h2>Motion</h2>
        <label className="check">
          <input
            type="checkbox"
            checked={reduceMotion}
            onChange={(event) => useUi.getState().prefer({ reduceMotion: event.target.checked })}
          />
          Reduce motion
        </label>
        <p className="muted">Your system's reduced motion setting is always respected.</p>
      </section>

      <p className="muted about">
        Music, artwork and playlists come from Spotify. Undertone is an independent app and is not
        made or endorsed by Spotify.
      </p>
    </ScrollPage>
  );
}
