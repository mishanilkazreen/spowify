// Hides the top bar on the way down and brings it back on the way up.
const bar = document.querySelector(".bar");
let lastScroll = window.scrollY;
window.addEventListener("scroll", () => {
  const scroll = Math.max(window.scrollY, 0);
  if (Math.abs(scroll - lastScroll) < 6) return;
  bar.classList.toggle("away", scroll > lastScroll && scroll > bar.offsetHeight);
  lastScroll = scroll;
}, { passive: true });

// Turns on the pinned feature sections, which the stylesheet limits to large screens.
const features = document.querySelectorAll(".feature");
document.documentElement.classList.add("pins");

// Browsers without scroll-driven animations get the progress through each section from here.
if (!CSS.supports("animation-timeline: view()")) {
  let waiting = false;
  const measure = () => {
    waiting = false;
    for (const section of features) {
      const { top, height } = section.getBoundingClientRect();
      // From the section's top reaching mid-screen to 70% of the way through the pinned stretch.
      const start = window.innerHeight / 2;
      const progress = (start - top) / (start + 0.7 * (height - window.innerHeight));
      section.style.setProperty("--p", Math.min(Math.max(progress, 0), 0.999));
    }
  };
  const queue = () => {
    if (waiting) return;
    waiting = true;
    requestAnimationFrame(measure);
  };
  window.addEventListener("scroll", queue, { passive: true });
  window.addEventListener("resize", queue);
  measure();
}

const menu = document.querySelector(".menu");
if (menu) {
  document.addEventListener("click", (event) => {
    if (!menu.contains(event.target)) menu.open = false;
  });
  menu.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !menu.open) return;
    menu.open = false;
    menu.querySelector("summary").focus();
  });
  menu.addEventListener("focusout", (event) => {
    if (event.relatedTarget && !menu.contains(event.relatedTarget)) menu.open = false;
  });
}

function detectOs() {
  const agent = navigator.userAgent;
  if (/Windows/.test(agent)) return "windows";
  if (/Linux/.test(agent) && !/Android/.test(agent)) return "linux";
  return "other";
}

const os = detectOs();
const download = document.querySelector("#download .button");
if (download && os !== "other") {
  download.querySelectorAll("[data-os]").forEach((icon) => icon.toggleAttribute("hidden", icon.dataset.os !== os));
  download.querySelector("span").textContent = os === "windows" ? "Download for Windows" : "Download for Linux";
}

// Points the download links straight at the newest files. They keep leading to the releases page if this fails.
async function linkInstallers() {
  const response = await fetch("https://api.github.com/repos/mishanilkazreen/spowify/releases/latest");
  if (!response.ok) return;
  const { assets } = await response.json();
  const find = (ending) => assets.find((asset) => asset.name.endsWith(ending))?.browser_download_url;
  const files = { windows: find("-setup.exe"), deb: find(".deb"), appimage: find(".AppImage") };
  files.detected = { windows: files.windows, linux: files.appimage }[os];
  document.querySelectorAll("[data-asset]").forEach((link) => {
    const url = files[link.dataset.asset];
    if (url) link.href = url;
  });
}

linkInstallers().catch(() => {});

// The count stays hidden if GitHub doesn't give one.
async function showStars() {
  const count = document.querySelector(".star .count");
  if (!count) return;
  const response = await fetch("https://api.github.com/repos/mishanilkazreen/spowify");
  if (!response.ok) return;
  const { stargazers_count: stars } = await response.json();
  if (!Number.isInteger(stars)) return;
  count.textContent = stars.toLocaleString("en");
  count.hidden = false;
}

showStars().catch(() => {});
