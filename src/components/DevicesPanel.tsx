import { useCallback, useEffect, useRef, useState } from "react";
import { attempt } from "../lib/actions";
import { call } from "../lib/api";
import type { AppError, Device } from "../lib/contract";
import { errorText, toAppError } from "../lib/errors";
import { useToasts } from "../stores/toasts";
import { Empty, Resource } from "./States";

export function DevicesPanel() {
  const [devices, setDevices] = useState<Device[]>();
  const [error, setError] = useState<AppError>();
  const loaded = useRef(false);

  const refresh = useCallback(
    () =>
      call("get_devices").then(
        (list) => {
          loaded.current = true;
          setDevices(list);
          setError(undefined);
        },
        (reason) => {
          if (loaded.current) useToasts.getState().push(errorText(reason), "error");
          else setError(toAppError(reason));
        },
      ),
    [],
  );

  useEffect(() => {
    refresh();
  }, [refresh]);

  const transfer = async (deviceId: string) => {
    if (await attempt(call("transfer_playback", { deviceId }))) await refresh();
  };

  return (
    <Resource data={devices} error={error} reload={refresh}>
      {(list) => (
        <>
          {list.length === 0 && (
            <Empty title="No devices found">
              <p>Open a Spotify app on the same account, then refresh.</p>
            </Empty>
          )}
          <ul className="devices">
            {list.map((device, index) => (
              <li key={device.id ?? index}>
                <button
                  type="button"
                  aria-current={device.active ? "true" : undefined}
                  disabled={!device.id || device.restricted}
                  onClick={() => transfer(device.id!)}
                >
                  <span className="name truncate" title={device.name}>
                    {device.name}
                  </span>
                  <span className="sub">
                    {device.isThisApp ? "This app" : device.kind}
                    {device.active && <span className="tag live">playing here</span>}
                    {device.restricted && <span className="tag">can't be controlled</span>}
                  </span>
                </button>
              </li>
            ))}
          </ul>
          <button type="button" className="button" onClick={refresh}>
            Refresh
          </button>
        </>
      )}
    </Resource>
  );
}
