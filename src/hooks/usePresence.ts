import { useEffect, useRef, useState } from "react";
import { duration, gsap, seconds, useGSAP } from "../lib/motion";

/** Keeps an element mounted while it animates out. Reversing midway continues from where it is. */
export function usePresence(open: boolean, hidden: gsap.TweenVars) {
  const ref = useRef<HTMLDivElement>(null);
  const [mounted, setMounted] = useState(open);
  if (open && !mounted) setMounted(true);
  const opener = useRef<HTMLElement>(null);

  useEffect(() => {
    const focused = document.activeElement as HTMLElement;
    const inside = ref.current?.contains(focused);
    if (open) {
      if (!inside) opener.current = focused;
    } else if (inside || focused === document.body) {
      opener.current?.focus({ preventScroll: true });
    }
  }, [open]);

  useGSAP(
    () => {
      const element = ref.current;
      if (!element) return;
      // The panel may hold cover art, so it slides without fading.
      if (!element.style.transform) gsap.set(element, hidden);
      gsap.to(element, {
        ...(open ? { x: 0, xPercent: 0 } : hidden),
        duration: seconds(open ? duration.slow : duration.base),
        ease: open ? "power3.out" : "power2.in",
        overwrite: true,
        onComplete: () => {
          if (!open) setMounted(false);
        },
      });
    },
    { dependencies: [open, mounted] },
  );

  return { ref, mounted };
}
