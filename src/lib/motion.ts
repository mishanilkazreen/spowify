import { useGSAP } from "@gsap/react";
import gsap from "gsap";
import { Flip } from "gsap/Flip";
import { useUi } from "../stores/ui";
import { time } from "./tokens";

gsap.registerPlugin(useGSAP, Flip);

export const duration = {
  get base() {
    return time("--duration-base");
  },
  get slow() {
    return time("--duration-slow");
  },
};

const systemReduced = window.matchMedia("(prefers-reduced-motion: reduce)");

export function reducedMotion(): boolean {
  return systemReduced.matches || useUi.getState().reduceMotion;
}

/** Seconds for a tween, or 0 when motion is reduced. */
export function seconds(value: number): number {
  return reducedMotion() ? 0 : value;
}

export { gsap, Flip, useGSAP };
