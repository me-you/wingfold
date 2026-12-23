import { topStories } from "../lib/stories.ts";

export function load() {
  return { stories: topStories() };
}

export function title() {
  return "Top stories";
}
