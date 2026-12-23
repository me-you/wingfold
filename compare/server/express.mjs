import express from "express";

const app = express();
app.disable("x-powered-by");
app.get("/", (req, res) => res.type("text/plain").send("Hello, World!"));
app.get("/json", (req, res) => res.json({ message: "Hello, World!" }));
app.get("/user/:id", (req, res) => res.json({ id: req.params.id }));
app.post("/echo", express.json(), (req, res) => res.json(req.body));
app.listen(Number(process.env.PORT), () => console.log("ready"));
