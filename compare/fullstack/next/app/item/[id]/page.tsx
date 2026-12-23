import { notFound } from "next/navigation";
import { story } from "../../../lib/stories";
import Vote from "../../Vote";

export const dynamic = "force-dynamic";

export async function generateMetadata({ params }: { params: Promise<{ id: string }> }) {
  const s = story(Number((await params).id));
  return { title: s ? s.story.title : "Not found" };
}

export default async function Item({ params }: { params: Promise<{ id: string }> }) {
  const s = story(Number((await params).id));
  if (!s) notFound();
  return (
    <article>
      <h1>
        <a href={s.story.url}>{s.story.title}</a>
      </h1>
      <div className="meta">
        <Vote points={s.story.points} /> by {s.story.by} {s.story.ago}
      </div>
      <ul className="comments">
        {s.comments.map((c) => (
          <li key={c.id}>
            <div className="meta">
              {c.by} {c.ago}
            </div>
            <p>{c.text}</p>
          </li>
        ))}
      </ul>
    </article>
  );
}
