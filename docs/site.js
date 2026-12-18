const one = selector => document.querySelector(selector);
const all = selector => [...document.querySelectorAll(selector)];
const english = new URLSearchParams(location.search).get("lang") === "en";

if (english) {
  document.documentElement.lang = "en";
  document.title = "MicroSystem — Open-source microkernel OS";
  one('meta[name="description"]').content = one('meta[property="og:description"]').content;
  for (const element of all("[data-en]")) element.textContent = element.dataset.en;
  for (const element of all("[data-label]")) element.ariaLabel = element.dataset.label;
  const language = one(".language");
  language.href = "./";
  language.lang = language.hreflang = "zh-CN";
  language.lastChild.textContent = "中文";
  one(".readme").href = "https://github.com/SamuelSupe/microsystem/blob/main/README.md";
}

for (const control of all(".scenery [aria-label]:not(.switch), .preview")) {
  control.title = control.ariaLabel;
}

function select(controls, active) {
  for (const control of controls) control.setAttribute("aria-pressed", control === active);
}

const menu = one(".menu");
const nav = one("#nav");
function setMenu(open) {
  menu.setAttribute("aria-expanded", open);
  one(".menu use").setAttribute("href", open ? "#close" : "#menu");
  nav.classList.toggle("open", open);
}
menu.onclick = () => setMenu(!nav.classList.contains("open"));
document.addEventListener("click", event => {
  if (nav.classList.contains("open") && !menu.contains(event.target)) setMenu(false);
});
document.addEventListener("keydown", event => {
  if (event.key === "Escape" && nav.classList.contains("open")) {
    setMenu(false);
    menu.focus();
  }
});

// Portrait and landscape were composed separately to keep both landmarks in frame.
const scenes = all("[data-scene]");
const portrait = matchMedia(one(".landscape source").media);
function updateWallpaper() {
  const scene = one('[data-scene][aria-pressed="true"]').dataset.scene;
  const filename = scene + (portrait.matches ? "-mobile" : "") + ".webp";
  one("#wallpaper").href = "assets/" + filename;
  one("#wallpaper").download = "MicroSystem-" + filename;
}
for (const button of scenes) {
  button.onclick = () => {
    const scene = button.dataset.scene;
    select(scenes, button);
    one(".landscape source").srcset = "assets/" + scene + "-mobile.webp";
    one(".landscape img").src = "assets/" + scene + ".webp";
    updateWallpaper();
  };
}
portrait.addEventListener("change", updateWallpaper);
updateWallpaper();

const views = all("[data-view]");
const viewer = one("dialog");
let slide = 0;
function show(index) {
  slide = (index + views.length) % views.length;
  const view = views[slide];
  select(views, view);
  all(".captions p").forEach((caption, i) => caption.hidden = i !== slide);
  for (const img of all(".preview img, .viewer img")) {
    img.src = "assets/microsystem-" + view.dataset.view + ".png";
    img.alt = "MicroSystem · " + view.textContent;
  }
  one("#slide-title").textContent = view.textContent;
  one(".original").href = one(".viewer img").src;
  one(".viewer-bottom span").textContent = (slide + 1) + " / " + views.length;
}
views.forEach((view, i) => view.onclick = () => show(i));
show(0);
one(".preview").onclick = () => viewer.showModal();
one("#dismiss").onclick = () => viewer.close();
one("#next").onclick = () => show(slide + 1);
one("#previous").onclick = () => show(slide - 1);
viewer.onclick = event => {
  if (event.target === viewer) viewer.close();
};
viewer.onkeydown = event => {
  if (event.key === "ArrowRight") show(slide + 1);
  if (event.key === "ArrowLeft") show(slide - 1);
};

const layers = all(".layers details");
for (const layer of layers) {
  layer.ontoggle = () => {
    for (const slice of all("[data-layer]")) {
      slice.classList.toggle("selected", layers[slice.dataset.layer].open);
    }
  };
}

const code = one("#code");
const copyButton = one("#copy");
const copyLabel = one("#copy span").textContent;
let resetTimer;
function copyFeedback(message = copyLabel, copied = false) {
  clearTimeout(resetTimer);
  one("#copy span").textContent = message;
  one("#copy use").setAttribute("href", copied ? "#check" : "#copy-icon");
  if (message !== copyLabel) resetTimer = setTimeout(() => copyFeedback(), 2400);
}
for (const group of [all("[data-arch]"), all("[data-mode]")]) {
  for (const option of group) {
    option.onclick = () => {
      select(group, option);
      const arch = one('[data-arch][aria-pressed="true"]').dataset.arch;
      const mode = one('[data-mode][aria-pressed="true"]').dataset.mode;
      one("#make").textContent = "make " + (arch === "aarch64" ? "" : "ARCH=" + arch + " ") + mode;
      all(".hint").forEach((hint, i) => hint.hidden = (mode === "gui") !== (i === 0));
      copyFeedback();
    };
  }
}
copyButton.onclick = async () => {
  try {
    await navigator.clipboard.writeText(code.textContent);
    copyFeedback(english ? "Copied" : "已复制", true);
  } catch {
    const selection = window.getSelection();
    selection.selectAllChildren(code);
    copyFeedback(english ? "Copy selection" : "请手动复制");
  }
};
