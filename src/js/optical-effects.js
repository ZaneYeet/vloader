/**
 * Optical Liquid Glass Physics Engine:
 * 1. SVG Edge Lens Refraction displacement map generator (#liquid-glass-rim-map)
 * 2. 60fps Pointer-Tracked Specular Sheen & ±3.5deg 3D Tilt
 * 3. Horizontal Carousel Cylindrical Edge Bending (requestAnimationFrame scroll observer)
 */

export function initEdgeRefractionMap() {
  const feImage = document.getElementById("liquid-glass-rim-map");
  if (!feImage) return;

  const size = 64;
  const canvas = document.createElement("canvas");
  canvas.width = size;
  canvas.height = size;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  const img = ctx.createImageData(size, size);
  const data = img.data;

  for (let y = 0; y < size; y++) {
    const ny = (y / (size - 1)) * 2 - 1;
    for (let x = 0; x < size; x++) {
      const nx = (x / (size - 1)) * 2 - 1;
      const edgeX = Math.max(0, Math.abs(nx) - 0.65) / 0.35;
      const edgeY = Math.max(0, Math.abs(ny) - 0.65) / 0.35;
      const r = Math.round(128 + Math.sign(nx) * Math.pow(edgeX, 1.5) * 110);
      const g = Math.round(128 + Math.sign(ny) * Math.pow(edgeY, 1.5) * 110);
      const idx = (y * size + x) * 4;
      data[idx] = Math.max(0, Math.min(255, r));
      data[idx + 1] = Math.max(0, Math.min(255, g));
      data[idx + 2] = 128;
      data[idx + 3] = 255;
    }
  }
  ctx.putImageData(img, 0, 0);
  const dataUrl = canvas.toDataURL("image/png");
  feImage.setAttribute("href", dataUrl);
  feImage.setAttributeNS("http://www.w3.org/1999/xlink", "href", dataUrl);
}

export function attachPointerSpecular(root = document) {
  const elements = root.querySelectorAll(".glass-sheen");
  elements.forEach((el) => {
    if (el.dataset.sheenBound === "1") return;
    el.dataset.sheenBound = "1";

    let rafId = null;
    let lastEvent = null;

    const update = () => {
      rafId = null;
      if (!lastEvent) return;
      const rect = el.getBoundingClientRect();
      if (!rect.width || !rect.height) return;

      const x = lastEvent.clientX - rect.left;
      const y = lastEvent.clientY - rect.top;
      const px = (x / rect.width) * 100;
      const py = (y / rect.height) * 100;

      const normX = (x / rect.width - 0.5) * 2;
      const normY = (y / rect.height - 0.5) * 2;
      const tiltY = (normX * 3.5).toFixed(2);
      const tiltX = (-normY * 3.5).toFixed(2);

      el.style.setProperty("--mx", `${px.toFixed(1)}%`);
      el.style.setProperty("--my", `${py.toFixed(1)}%`);
      el.style.setProperty("--tilt-x", `${tiltX}deg`);
      el.style.setProperty("--tilt-y", `${tiltY}deg`);
    };

    el.addEventListener("pointermove", (e) => {
      lastEvent = e;
      if (!rafId) {
        rafId = requestAnimationFrame(update);
      }
    });

    el.addEventListener("pointerleave", () => {
      lastEvent = null;
      if (rafId) {
        cancelAnimationFrame(rafId);
        rafId = null;
      }
      el.style.setProperty("--tilt-x", "0deg");
      el.style.setProperty("--tilt-y", "0deg");
    });
  });
}

export function attachCylindricalRefraction(strip) {
  if (!strip || strip.dataset.cylBound === "1") return;
  strip.dataset.cylBound = "1";

  let rafId = null;
  const compute = () => {
    rafId = null;
    const rect = strip.getBoundingClientRect();
    if (!rect.width) return;

    const edgeZone = Math.min(110, rect.width * 0.25);
    const items = strip.querySelectorAll(".cylindrical-item");

    items.forEach((item) => {
      const ir = item.getBoundingClientRect();
      const center = ir.left + ir.width / 2;
      const distLeft = center - rect.left;
      const distRight = rect.right - center;

      let edge = 0;
      if (distLeft < edgeZone) {
        edge = -Math.min(1, Math.max(0, 1 - distLeft / edgeZone));
      } else if (distRight < edgeZone) {
        edge = Math.min(1, Math.max(0, 1 - distRight / edgeZone));
      }

      const absEdge = Math.abs(edge);
      item.style.setProperty("--edge", edge.toFixed(3));
      item.style.setProperty("--edge-abs", absEdge.toFixed(3));
      item.style.setProperty("--rim-boost", absEdge.toFixed(3));
    });
  };

  const schedule = () => {
    if (!rafId) {
      rafId = requestAnimationFrame(compute);
    }
  };

  strip.addEventListener("scroll", schedule, { passive: true });
  strip.addEventListener(
    "wheel",
    (e) => {
      if (strip.scrollWidth <= strip.clientWidth) return;
      if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
        e.preventDefault();
        strip.scrollLeft += e.deltaY;
      }
    },
    { passive: false }
  );

  let isDragging = false;
  let startX = 0;
  let startScroll = 0;
  let didDrag = false;

  strip.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || strip.scrollWidth <= strip.clientWidth) return;
    isDragging = true;
    didDrag = false;
    startX = e.clientX;
    startScroll = strip.scrollLeft;
  });

  window.addEventListener("pointermove", (e) => {
    if (!isDragging) return;
    const dx = e.clientX - startX;
    if (Math.abs(dx) > 4) {
      didDrag = true;
      strip.classList.add("is-dragging");
      strip.scrollLeft = startScroll - dx;
    }
  });

  window.addEventListener("pointerup", () => {
    if (!isDragging) return;
    isDragging = false;
    strip.classList.remove("is-dragging");
  });

  strip.addEventListener(
    "click",
    (e) => {
      if (didDrag) {
        e.preventDefault();
        e.stopPropagation();
        didDrag = false;
      }
    },
    true
  );

  window.addEventListener("resize", schedule, { passive: true });
  requestAnimationFrame(compute);
}

export function refreshAllOpticalEffects(root = document) {
  attachPointerSpecular(root);
  root.querySelectorAll(".cylindrical-strip").forEach(attachCylindricalRefraction);
}
