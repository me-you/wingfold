import Link from "next/link";
import { topStories } from "../lib/stories";
import Vote from "./Vote";

// Rendered on every request (no static cache), like the other apps.
export const dynamic = "force-dynamic";
export const metadata = { title: "Top stories" };

export default function Page() {
  const stories = topStories();
  return (
    <ol className="stories">
      {stories.map((s) => (
        <li key={s.id}>
          <a href={s.url}>{s.title}</a>
          <span className="host">({s.host})</span>
          <div className="meta">
            <Vote points={s.points} /> by {s.by} {s.ago} | <Link href={`/item/${s.id}`}>{s.comments} comments</Link>
          </div>
        </li>
      ))}
    </ol>
  );
}
