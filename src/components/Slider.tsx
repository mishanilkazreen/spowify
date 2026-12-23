import { useImperativeHandle, useRef, type KeyboardEvent, type PointerEvent, type Ref } from "react";

export interface SliderHandle {
  // Ignored, returning false, while the user is dragging.
  show: (fraction: number) => boolean;
}

interface Props {
  ref: Ref<SliderHandle>;
  label: string;
  className?: string;
  disabled?: boolean;
  keyStep: () => number;
  text: (fraction: number) => string;
  onScrub?: (fraction: number) => void;
  onCommit: (fraction: number) => void;
}

const clamp = (value: number) => Math.max(0, Math.min(1, value));

export function Slider(props: Props) {
  const { ref, label, className = "", disabled, keyStep, text, onScrub, onCommit } = props;
  const root = useRef<HTMLDivElement>(null);
  const fill = useRef<HTMLSpanElement>(null);
  const knob = useRef<HTMLSpanElement>(null);
  const value = useRef(0);
  const dragging = useRef(false);

  const paint = (fraction: number) => {
    value.current = fraction;
    fill.current!.style.transform = `scaleX(${fraction})`;
    knob.current!.style.transform = `translateX(${fraction * 100}%)`;
    root.current!.setAttribute("aria-valuenow", String(Math.round(fraction * 100)));
    root.current!.setAttribute("aria-valuetext", text(fraction));
  };

  useImperativeHandle(ref, () => ({
    show: (fraction) => {
      if (dragging.current) return false;
      paint(clamp(fraction));
      return true;
    },
  }));

  const follow = (event: PointerEvent) => {
    const box = root.current!.getBoundingClientRect();
    paint(clamp((event.clientX - box.left) / box.width));
    onScrub?.(value.current);
  };

  const release = () => {
    if (!dragging.current) return;
    dragging.current = false;
    onCommit(value.current);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const targets: Record<string, number> = {
      ArrowLeft: value.current - keyStep(),
      ArrowDown: value.current - keyStep(),
      ArrowRight: value.current + keyStep(),
      ArrowUp: value.current + keyStep(),
      Home: 0,
      End: 1,
    };
    if (disabled || event.altKey || !(event.key in targets)) return;
    event.preventDefault();
    paint(clamp(targets[event.key]));
    onCommit(value.current);
  };

  return (
    <div
      ref={root}
      className={`slider ${className}`}
      role="slider"
      tabIndex={disabled ? -1 : 0}
      aria-label={label}
      aria-disabled={disabled}
      aria-valuemin={0}
      aria-valuemax={100}
      onKeyDown={onKeyDown}
      onPointerDown={(event) => {
        if (disabled || event.button !== 0) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        dragging.current = true;
        follow(event);
      }}
      onPointerMove={(event) => {
        if (dragging.current) follow(event);
      }}
      onPointerUp={release}
      onPointerCancel={release}
    >
      <span className="slider-track">
        <span ref={fill} className="slider-fill" />
      </span>
      <span ref={knob} className="slider-knob" />
    </div>
  );
}
