import { publish, socket, v } from "@wingfold/kit";

// ws://…/chat/lobby?name=ada — everyone in the room gets what anyone says.
// From the browser: socket("/chat/:room").connect({ params: { room }, query: { name } }) (app/$api.ts).
export default socket(
  {
    params: v.object({ room: v.string({ max: 20, pattern: /[a-z0-9-]+/ }) }),
    query: v.object({ name: v.string({ min: 1, max: 20 }).default("guest") }),
    // What a client sends: checked (an invalid one gets { error: "invalid", issues } back).
    input: v.object({ text: v.string({ min: 1, max: 200 }) }),
    // What the server sends: the type of `send` / `publish` and of the typed client.
    output: v.object({ kind: v.enum(["joined", "said", "left"]), name: v.string(), text: v.string().optional(), at: v.int() }),
  },
  {
    open(ws) {
      ws.subscribe(ws.params.room);
      publish(ws.params.room, { kind: "joined", name: ws.query.name, at: Date.now() });
    },
    message(ws, m) {
      publish(ws.params.room, { kind: "said", name: ws.query.name, text: m.text, at: Date.now() });
    },
    close(ws) {
      publish(ws.params.room, { kind: "left", name: ws.query.name, at: Date.now() });
    },
  },
);
