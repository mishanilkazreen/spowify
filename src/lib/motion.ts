import { useGSAP } from "@gsap/react";
import gsap from "gsap";
import { Flip } from "gsap/Flip";
import { useUi } from "../stores/ui";

gsap.registerPlugin(useGSAP, Flip);

export const duration = { fast: 0.16, base: 0.22, slow: 0.3 };

const systemReduced = window.matchMedia("(prefers-reduced-motion: reduce)");

export function reducedMotion(): boolean {
  return systemReduced.matches || useUi.getState().reduceMotion;
}

/** Seconds for a tween, or 0 when motion is reduced. */
export function seconds(value: number): number {
  return reducedMotion() ? 0 : value;
}

export { gsap, Flip, useGSAP };
