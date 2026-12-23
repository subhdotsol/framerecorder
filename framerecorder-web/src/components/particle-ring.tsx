"use client";

import { useEffect, useRef } from "react";

const COUNT = 7000;
const INNER = 0.56;
const TRAVEL_MS = 1100;
/** How much denser the filled part of the ring is than the rest. */
const DENSITY = 5;

type Fill = { low: number; high: number };

/** The share of all grains that sit inside the first `part` of the ring. */
const share = (part: number) => (DENSITY * part) / (DENSITY * part + 1 - part);
const ease = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2);

/**
 * A ring of grains, filled clockwise from the top. Up to `low` it is blue, and
 * from there to `high` it glows. When the numbers change the same grains lift
 * off and settle into the new shape.
 */
export function ParticleRing({ low, high }: Fill) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const change = useRef<((to: Fill) => void) | null>(null);

  useEffect(() => {
    const el = canvas.current;
    const ctx = el?.getContext("2d");
    if (!el || !ctx) return;
    const reduced = matchMedia("(prefers-reduced-motion: reduce)");
    const grains = Array.from({ length: COUNT }, () => ({
      rank: Math.random(),
      // Square root, so grains spread evenly over the area; more at the rim
      radius: Math.sqrt(INNER ** 2 + (1 - INNER ** 2) * Math.random() ** 0.8),
      lift: Math.random() * 2 - 1,
      drift: Math.random() * 2 - 1,
      late: Math.random() * 0.3,
      size: 0.7 + Math.random() * 0.8,
      glow: Math.random(),
    }));

    let from: Fill = { low: 0, high: 0 };
    let to: Fill = from;
    let began = 0;
    let frame = 0;
    let mouse: { x: number; y: number } | null = null;

    const place = (rank: number, { high }: Fill) => {
      const inside = share(high);
      return rank < inside ? (rank / inside) * high : high + ((rank - inside) / (1 - inside)) * (1 - high);
    };

    const draw = (now: number) => {
      const size = el.width;
      const half = size / 2;
      const scale = size / 500;
      const t = reduced.matches ? 1 : Math.min(1, (now - began) / TRAVEL_MS);
      ctx.clearRect(0, 0, size, size);
      for (const g of grains) {
        const own = ease(Math.min(1, Math.max(0, (t - g.late) / (1 - g.late))));
        const a = place(g.rank, from);
        const b = place(g.rank, to);
        const loose = Math.sin(own * Math.PI);
        const turn = a + (b - a) * own + g.drift * 0.03 * loose;
        const radius = g.radius + g.lift * 0.14 * loose;
        const angle = turn * Math.PI * 2 - Math.PI / 2;
        let x = half + Math.cos(angle) * radius * half * 0.88;
        let y = half + Math.sin(angle) * radius * half * 0.88;
        if (mouse) {
          const dx = x - mouse.x;
          const dy = y - mouse.y;
          const far = Math.hypot(dx, dy);
          const reach = 46 * scale;
          if (far < reach && far > 0) {
            const push = (1 - far / reach) ** 2 * 26 * scale;
            x += (dx / far) * push;
            y += (dy / far) * push;
          }
        }
        const goal = own < 0.5 ? from : to;
        const filled = g.rank < share(goal.high);
        const hot = filled && turn > goal.low;
        ctx.fillStyle = hot ? (g.glow > 0.8 ? "#ffa05e" : "#ee5a3a") : filled ? (g.glow > 0.85 ? "#8ea4ff" : "#2f4fd0") : "#8f97bd";
        const s = g.size * scale * (filled ? 1.5 : 1.15);
        ctx.fillRect(x - s / 2, y - s / 2, s, s);
      }
      frame = t < 1 ? requestAnimationFrame(draw) : 0;
    };
    const wake = () => {
      if (!frame) frame = requestAnimationFrame(draw);
    };

    const resize = new ResizeObserver(() => {
      el.width = el.height = Math.round(el.clientWidth * Math.min(2, devicePixelRatio));
      wake();
    });
    resize.observe(el);

    // Wait to fill until someone is looking
    let seen = false;
    let wanted: Fill = from;
    const go = () => {
      from = to;
      to = wanted;
      began = performance.now();
      wake();
    };
    const watch = new IntersectionObserver(
      ([entry]) => {
        if (!entry.isIntersecting || seen) return;
        seen = true;
        watch.disconnect();
        go();
      },
      { threshold: 0.4 },
    );
    watch.observe(el);
    change.current = (next) => {
      wanted = next;
      if (seen) go();
    };

    const move = (e: PointerEvent) => {
      if (e.pointerType !== "mouse" || reduced.matches) return;
      const box = el.getBoundingClientRect();
      const k = el.width / box.width;
      mouse = { x: (e.clientX - box.left) * k, y: (e.clientY - box.top) * k };
      wake();
    };
    const leave = () => {
      mouse = null;
      wake();
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerleave", leave);
    return () => {
      cancelAnimationFrame(frame);
      resize.disconnect();
      watch.disconnect();
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerleave", leave);
      change.current = null;
    };
  }, []);

  useEffect(() => {
    change.current?.({ low, high });
  }, [low, high]);

  return <canvas ref={canvas} aria-hidden className="absolute inset-0 size-full" />;
}
