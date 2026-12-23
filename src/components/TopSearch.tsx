import { useEffect, useRef } from "react";
import { openRoute } from "../stores/tabs";
import { useUi } from "../stores/ui";
import { Icon } from "./icons";

export function TopSearch() {
  const query = useUi((s) => s.searchQuery);
  const focus = useUi((s) => s.searchFocus);
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (focus) input.current!.select();
  }, [focus]);

  const show = () => openRoute({ kind: "search" });

  return (
    <label className="search-box">
      <Icon name="search" />
      <input
        ref={input}
        type="search"
        aria-label="Search Spotify (Ctrl+K)"
        placeholder="Search"
        value={query}
        onChange={(event) => {
          useUi.getState().setSearchQuery(event.target.value);
          show();
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter") show();
          if (event.key === "Escape") event.currentTarget.blur();
        }}
      />
    </label>
  );
}
