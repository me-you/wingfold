// An ordinary React component (an island in ReactBox.wf).
import { useState } from "react";

export default function Chart({ points, onPick }: { points: number[]; onPick?: (n: number) => void }) {
  const [clicks, setClicks] = useState(0);
  return (
    <div className="chart">
      <span className="sum">{points.reduce((a, b) => a + b, 0)}</span>
      <button
        className="react-btn"
        onClick={() => {
          setClicks((c) => c + 1);
          onPick?.(points.length);
        }}
      >
        clicked {clicks}
      </button>
    </div>
  );
}
