// Folds the hare's ears, with the same shape as crates/spowify/src/ears.rs.
const STEPS = 48, LENGTH = 124, HALF_WIDTH = 25, BASE = [151, 133], LEAN = 12, FOLD = 176, OUTLINE = 24;

function earPath(bend, left) {
  const middle = [BASE];
  const turns = [];
  for (let i = 0; i <= STEPS; i++) {
    // The lowest fifth stays joined to the disc.
    const along = Math.max((i / STEPS - 0.2) / 0.8, 0);
    const share = along < 0.3 ? (along * along) / 0.51 : (0.6 * along - 0.09) / 0.51;
    turns.push(((LEAN + bend * FOLD * share) * Math.PI) / 180);
    if (i > 0) {
      const [x, y] = middle[i - 1];
      middle.push([x + (Math.sin(turns[i]) * LENGTH) / STEPS, y - (Math.cos(turns[i]) * LENGTH) / STEPS]);
    }
  }
  const points = Array.from({ length: OUTLINE }, (_, i) => {
    const angle = (i * Math.PI) / 12;
    const along = ((1 - Math.cos(angle)) / 2) * STEPS;
    const step = Math.min(Math.floor(along), STEPS - 1);
    const part = along - step;
    const turn = turns[step] + (turns[step + 1] - turns[step]) * part;
    const width = HALF_WIDTH * Math.sin(angle);
    const [from, to] = [middle[step], middle[step + 1]];
    const x = from[0] + (to[0] - from[0]) * part + Math.cos(turn) * width;
    const y = from[1] + (to[1] - from[1]) * part + Math.sin(turn) * width;
    return [left ? 256 - x : x, y];
  });
  const at = (i) => points[(i + OUTLINE) % OUTLINE];
  let path = `M${at(0)}`;
  for (let i = 0; i < OUTLINE; i++) {
    const [before, from, to, after] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
    path += `C${[0, 1].map((k) => from[k] + (to[k] - before[k]) / 6)} `;
    path += `${[0, 1].map((k) => to[k] - (after[k] - from[k]) / 6)} ${to}`;
  }
  return path + "Z";
}

const button = document.getElementById("ears");
const ears = [document.getElementById("ear-left"), document.getElementById("ear-right")];
const still = window.matchMedia("(prefers-reduced-motion: reduce)");
let bend = 0, target = 0, frame = 0;

function draw(value) {
  bend = value;
  ears.forEach((ear, i) => ear.setAttribute("d", earPath(bend, i === 0)));
}

button.hidden = false;
button.addEventListener("click", () => {
  target = target === 0 ? 1 : 0;
  button.textContent = target === 0 ? "Pause" : "Play";
  document.body.classList.toggle("paused", target === 1);
  cancelAnimationFrame(frame);
  if (still.matches) {
    draw(target);
    return;
  }
  const from = bend, began = performance.now();
  const step = (now) => {
    const t = Math.min((now - began) / 480, 1);
    // Overshoots a little before settling.
    const eased = 1 + 2.7 * (t - 1) ** 3 + 1.7 * (t - 1) ** 2;
    draw(from + (target - from) * eased);
    if (t < 1) frame = requestAnimationFrame(step);
  };
  frame = requestAnimationFrame(step);
});
