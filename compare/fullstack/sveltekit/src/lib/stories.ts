// The sample app's data: 500 stories with 40 comments each, generated the same way
// in every framework (a seeded generator; "now" is fixed so the HTML is stable).
export interface Story {
  id: number;
  title: string;
  url: string;
  host: string;
  points: number;
  by: string;
  ago: string;
  comments: number;
}
export interface Comment {
  id: number;
  by: string;
  ago: string;
  text: string;
}

const WORDS = ["rust", "wasm", "compiler", "signals", "server", "edge", "cache", "layout", "router", "stream", "render", "bundle", "types", "memory", "latency", "kernel", "database", "browser", "garbage", "parser"];
const USERS = ["ada", "grace", "linus", "ken", "barbara", "edsger", "donald", "margaret", "dennis", "radia"];
const HOSTS = ["example.com", "blog.dev", "news.org", "research.io", "docs.net"];

function rng(seed: number) {
  let s = seed;
  return (n: number) => (s = (s * 16807) % 2147483647) % n;
}
const ago = (m: number) => (m < 60 ? `${m} minutes ago` : m < 1440 ? `${Math.floor(m / 60)} hours ago` : `${Math.floor(m / 1440)} days ago`);
const sentence = (r: (n: number) => number, n: number) => Array.from({ length: n }, () => WORDS[r(WORDS.length)]).join(" ");

const r = rng(42);
export const stories: Story[] = Array.from({ length: 500 }, (_, i) => {
  const host = HOSTS[r(HOSTS.length)];
  const title = sentence(r, 4 + r(6));
  return { id: i + 1, title: title[0].toUpperCase() + title.slice(1), url: `https://${host}/${i + 1}`, host, points: 1 + r(900), by: USERS[r(USERS.length)], ago: ago(1 + r(4000)), comments: 40 };
});

export function topStories(page = 1): Story[] {
  return stories.slice((page - 1) * 30, page * 30);
}

export function story(id: number): { story: Story; comments: Comment[] } | undefined {
  const s = stories[id - 1];
  if (!s) return undefined;
  const c = rng(id);
  return { story: s, comments: Array.from({ length: 40 }, (_, k) => ({ id: id * 1000 + k, by: USERS[c(USERS.length)], ago: ago(1 + c(3000)), text: sentence(c, 8 + c(20)) })) };
}
