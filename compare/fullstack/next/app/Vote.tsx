"use client";
import { useState } from "react";

export default function Vote({ points }: { points: number }) {
  const [n, setN] = useState(points);
  return (
    <button className="vote" onClick={() => setN(n + 1)}>
      ▲ {n} points
    </button>
  );
}
