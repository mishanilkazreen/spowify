const still = window.matchMedia("(prefers-reduced-motion: reduce)");

// Hides the top bar on the way down and brings it back on the way up.
const bar = document.querySelector(".bar");
let lastScroll = window.scrollY;
window.addEventListener("scroll", () => {
  const scroll = Math.max(window.scrollY, 0);
  if (Math.abs(scroll - lastScroll) < 6) return;
  bar.classList.toggle("away", scroll > lastScroll && scroll > bar.offsetHeight);
  lastScroll = scroll;
}, { passive: true });

if (!still.matches && "IntersectionObserver" in window) {
  const observer = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      // A section above the window has been scrolled past, for example by following a link.
      if (entry.isIntersecting || entry.boundingClientRect.top < 0) {
        entry.target.classList.add("seen");
        observer.unobserve(entry.target);
      }
    }
  }, { threshold: 0.15 });
  document.querySelectorAll(".feature").forEach((section) => observer.observe(section));
  document.documentElement.classList.add("reveal");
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
