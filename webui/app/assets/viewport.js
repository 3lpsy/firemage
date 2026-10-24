// Browser keyboard and toolbar changes resize overlays without remounting their contents.
const viewport = window.visualViewport;
let pending;
function updateViewport() {
  pending = undefined;
  if (viewport && viewport.scale !== 1) return;
  document.documentElement.style.setProperty('--usable-height', `${viewport?.height ?? innerHeight}px`);
  document.documentElement.style.setProperty('--viewport-top', `${viewport?.offsetTop ?? 0}px`);
}
function scheduleViewport() {
  if (pending === undefined) pending = requestAnimationFrame(updateViewport);
}
viewport?.addEventListener('resize', scheduleViewport);
viewport?.addEventListener('scroll', scheduleViewport);
window.addEventListener('resize', scheduleViewport);
updateViewport();
