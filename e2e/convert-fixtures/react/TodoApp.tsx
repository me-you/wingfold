import { useState, useMemo, useRef } from "react";
import Card from "./Card";

interface Todo {
  id: number;
  title: string;
  done: boolean;
}

export default function TodoApp({ title = "To do" }: { title?: string }) {
  const [todos, setTodos] = useState<Todo[]>([]);
  const [draft, setDraft] = useState("");
  const [showDone, setShowDone] = useState(true);
  const input = useRef<HTMLInputElement>(null);
  const visible = useMemo(() => todos.filter((t) => showDone || !t.done), [todos, showDone]);
  const left = todos.filter((t) => !t.done).length;

  function add(e: React.FormEvent) {
    e.preventDefault();
    if (!draft.trim()) return;
    setTodos((prev) => [...prev, { id: prev.length + 1, title: draft, done: false }]);
    setDraft("");
  }

  const toggle = (id: number) => setTodos(todos.map((t) => (t.id === id ? { ...t, done: !t.done } : t)));

  return (
    <Card heading={<h2 className="title">{title}</h2>}>
      <form onSubmit={add}>
        <input ref={input} value={draft} onChange={(e) => setDraft(e.target.value)} />
        <button className="add">Add</button>
      </form>
      <label>
        <input type="checkbox" checked={showDone} onChange={(e) => setShowDone(e.target.checked)} /> Show done
      </label>
      <p className="left">Left {left}</p>
      {visible.length > 0 ? (
        <ul>
          {visible.map((t) => (
            <li key={t.id} className={t.done ? "done" : ""} onClick={() => toggle(t.id)}>
              {t.title}
            </li>
          ))}
        </ul>
      ) : (
        <p className="none">Nothing yet</p>
      )}
      {left > 2 && <p className="many" style={{ color: "red", fontSize: 12 }}>Many</p>}
    </Card>
  );
}
