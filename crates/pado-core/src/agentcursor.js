// The agent's cursor, the same in every Pado shell (pado_core::agentcursor). Called with `ask`:
// how this shell asks Pado whether a pointer event at a physical screen point was the agent's,
// answering true or false (or a promise of it). Pado compares the point with where the real mouse
// is: the user's own events happen where the mouse is, the agent's leave it where it was.
//
// When the event was the agent's, its cursor (and a ring on a press) is drawn there, in a closed
// shadow root that takes no clicks, so neither the page nor the agent's own clicks are affected.
// It fades when the agent stops. Nothing is drawn for the user's own mouse.
((ask) => {
  let host = null, arrow = null, hide = 0, moved = 0;
  const draw = (x, y, down) => {
    if (!host) {
      host = document.createElement("pado-agent-cursor");
      host.style.cssText = "position:fixed;inset:0;pointer-events:none;z-index:2147483647;";
      const root = host.attachShadow({ mode: "closed" });
      root.innerHTML = '<style>.c{position:fixed;left:0;top:0;transition:transform .12s ease-out,opacity .3s;will-change:transform}'
        + '.r{position:fixed;width:28px;height:28px;margin:-14px 0 0 -14px;border:2px solid #3b82f6;border-radius:50%;animation:p .5s ease-out forwards}'
        + '@keyframes p{from{transform:scale(.3);opacity:1}to{transform:scale(1.4);opacity:0}}</style>'
        + '<svg class="c" width="22" height="22" viewBox="0 0 22 22"><path d="M3 2l14 8-6 1.5L8 18z" fill="#3b82f6" stroke="#fff" stroke-width="1.5" stroke-linejoin="round"/></svg>';
      arrow = root.querySelector(".c");
    }
    if (!host.isConnected) (document.documentElement || document.body).appendChild(host);
    arrow.style.opacity = "1";
    arrow.style.transform = "translate(" + x + "px," + y + "px)";
    if (down) {
      const r = document.createElement("div");
      r.className = "r";
      r.style.left = x + "px";
      r.style.top = y + "px";
      arrow.getRootNode().appendChild(r);
      setTimeout(() => r.remove(), 600);
    }
    clearTimeout(hide);
    hide = setTimeout(() => { arrow.style.opacity = "0"; }, 2000);
  };
  const pointer = (e) => {
    const down = e.type === "pointerdown";
    if (!down && Date.now() - moved < 40) return;
    moved = Date.now();
    const d = devicePixelRatio, x = e.clientX, y = e.clientY;
    Promise.resolve(ask(Math.round(e.screenX * d), Math.round(e.screenY * d), down))
      .then((agent) => { if (agent) draw(x, y, down); }).catch(() => {});
  };
  addEventListener("pointermove", pointer, { capture: true, passive: true });
  addEventListener("pointerdown", pointer, { capture: true, passive: true });
})
