import { useRef, type ReactNode } from "react";
import { useScrollMemory } from "../hooks/useScrollMemory";

export function ScrollPage({ memoryKey, children }: { memoryKey: string; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useScrollMemory(memoryKey, ref);
  return (
    <div ref={ref} className="page scroll">
      {children}
    </div>
  );
}
