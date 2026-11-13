/** Bounded, deterministic force layout. No idle animation or graphics dependency. */
export function graphLayout(
  ids: string[],
  edges: { from: string; to: string }[],
) {
  const nodes = ids
    .slice(0, 60)
    .map((id, i, a) => ({
      id,
      x: 380 + Math.cos((i / a.length) * Math.PI * 2) * 210,
      y: 210 + Math.sin((i / a.length) * Math.PI * 2) * 140,
    }));
  const byId = new Map(nodes.map((n, i) => [n.id, i]));
  for (let step = 0; step < 100; step++) {
    const force = nodes.map(() => ({ x: 0, y: 0 }));
    for (let i = 0; i < nodes.length; i++)
      for (let j = i + 1; j < nodes.length; j++) {
        const dx = nodes[i].x - nodes[j].x,
          dy = nodes[i].y - nodes[j].y,
          d = Math.max(8, Math.hypot(dx, dy)),
          f = 1800 / (d * d);
        force[i].x += (dx / d) * f;
        force[i].y += (dy / d) * f;
        force[j].x -= (dx / d) * f;
        force[j].y -= (dy / d) * f;
      }
    for (const edge of edges.slice(0, 120)) {
      const i = byId.get(edge.from),
        j = byId.get(edge.to);
      if (i === undefined || j === undefined || i === j) continue;
      const a = nodes[i],
        b = nodes[j],
        dx = b.x - a.x,
        dy = b.y - a.y,
        d = Math.max(1, Math.hypot(dx, dy)),
        f = (d - 95) * 0.015;
      force[i].x += (dx / d) * f;
      force[i].y += (dy / d) * f;
      force[j].x -= (dx / d) * f;
      force[j].y -= (dy / d) * f;
    }
    nodes.forEach((n, i) => {
      n.x = Math.max(
        65,
        Math.min(
          695,
          n.x + Math.max(-7, Math.min(7, force[i].x + (380 - n.x) * 0.003)),
        ),
      );
      n.y = Math.max(
        35,
        Math.min(
          385,
          n.y + Math.max(-7, Math.min(7, force[i].y + (210 - n.y) * 0.003)),
        ),
      );
    });
  }
  return nodes;
}
