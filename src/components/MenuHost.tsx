import { useEffect, useLayoutEffect, useRef, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { closeMenu, useOverlays, type MenuItem, type MenuState } from "../stores/overlays";
import { useSaved } from "../stores/saved";

function Item({ item }: { item: MenuItem }) {
  const saved = useSaved((s) => (item.savedUri ? s.saved[item.savedUri] : undefined));
  return (
    <button
      type="button"
      role="menuitem"
      tabIndex={-1}
      disabled={item.disabled}
      onClick={() => {
        closeMenu();
        item.onSelect();
      }}
    >
      {saved ? "Remove from library" : item.label}
    </button>
  );
}

function Menu({ menu }: { menu: MenuState }) {
  const ref = useRef<HTMLDivElement>(null);
  const items = () => [...ref.current!.querySelectorAll<HTMLButtonElement>("button:enabled")];

  useLayoutEffect(() => {
    const element = ref.current!;
    const { offsetWidth: width, offsetHeight: height } = element;
    element.style.left = `${Math.max(8, Math.min(menu.x, window.innerWidth - width - 8))}px`;
    element.style.top = `${Math.max(8, Math.min(menu.y, window.innerHeight - height - 8))}px`;
    element.querySelector<HTMLButtonElement>("button:enabled")?.focus();
  }, [menu]);

  useEffect(() => {
    const outside = (event: Event) => {
      if (!ref.current?.contains(event.target as Node)) closeMenu();
    };
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("wheel", outside, true);
    window.addEventListener("resize", closeMenu);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("wheel", outside, true);
      window.removeEventListener("resize", closeMenu);
    };
  }, []);

  const onKeyDown = (event: KeyboardEvent) => {
    event.stopPropagation();
    const list = items();
    const index = list.indexOf(document.activeElement as HTMLButtonElement);
    const targets: Record<string, number> = {
      ArrowDown: (index + 1) % list.length,
      ArrowUp: (index - 1 + list.length) % list.length,
      Home: 0,
      End: list.length - 1,
    };
    if (event.key === "Escape" || event.key === "Tab") closeMenu();
    else if (event.key in targets) list[targets[event.key]]?.focus();
    else return;
    event.preventDefault();
  };

  return (
    <div ref={ref} className="menu" role="menu" aria-label={menu.label} onKeyDown={onKeyDown}>
      {menu.items.map((item) => (
        <Item key={item.label} item={item} />
      ))}
    </div>
  );
}

export function MenuHost() {
  const menu = useOverlays((s) => s.menu);
  return menu && createPortal(<Menu menu={menu} />, document.body);
}
