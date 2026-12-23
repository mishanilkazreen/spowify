import { useLayoutEffect, type RefObject } from "react";

const positions = new Map<string, number>();

export function forgetScroll(key: string) {
  positions.delete(key);
}

export function clearScroll() {
  positions.clear();
}

export function useScrollMemory(key: string | undefined, ref: RefObject<HTMLElement | null>) {
  useLayoutEffect(() => {
    const element = ref.current;
    if (!key || !element) return;
    element.scrollTop = positions.get(key) ?? 0;
    const remember = () => positions.set(key, element.scrollTop);
    element.addEventListener("scroll", remember, { passive: true });
    return () => element.removeEventListener("scroll", remember);
  }, [key, ref]);
}
