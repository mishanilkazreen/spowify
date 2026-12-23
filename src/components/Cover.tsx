import { useState } from "react";
import { Icon, type IconName } from "./icons";

interface Props {
  url: string | null;
  size?: "row" | "list" | "dock" | "card" | "header" | "panel";
  fallback?: IconName;
}

export function Cover({ url, size = "row", fallback = "album" }: Props) {
  const [failed, setFailed] = useState<string | null>(null);
  return (
    <span className={`cover cover-${size}`}>
      {url && url !== failed ? (
        <img src={url} alt="" loading="lazy" decoding="async" onError={() => setFailed(url)} />
      ) : (
        <Icon name={fallback} />
      )}
    </span>
  );
}
