import { useRef, useState } from "react";
import { duration, gsap, seconds, useGSAP } from "../lib/motion";

/** Keeps an element mounted while it animates out. Reversing midway continues from where it is. */
export function usePresence(open: boolean, hidden: gsap.TweenVars) {
  const ref = useRef<HTMLDivElement>(null);
  const [mounted, setMounted] = useState(open);
  if (open && !mounted) setMounted(true);

  useGSAP(
    () => {
      const element = ref.current;
      if (!element) return;
      if (!element.style.opacity) gsap.set(element, { ...hidden, opacity: 0 });
      gsap.to(element, {
        ...(open ? { x: 0, y: 0, opacity: 1 } : { ...hidden, opacity: 0 }),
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
