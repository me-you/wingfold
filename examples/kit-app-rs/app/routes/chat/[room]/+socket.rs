use wingfold_server::prelude::*;
use wingfold_server::socket::{publish, Socket};

// ws://…/chat/lobby?name=ada — everyone in the room gets what anyone says.
// From the browser: socket("/chat/:room").connect({ params: { room }, query: { name } }) (app/$api.ts).

#[derive(Deserialize)]
pub struct Said {
    pub text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Joined,
    Said,
    Left,
}

#[derive(Serialize)]
pub struct Event {
    pub kind: Kind,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Deserialize)]
pub struct Who {
    #[serde(default = "guest")]
    pub name: String,
}

fn guest() -> String {
    "guest".into()
}

/// What the server sends (the typed client's type), and the query it takes.
pub type Out = Event;
pub type Query = Who;

fn name(ws: &Socket) -> String {
    ws.query::<Who>().map(|w| w.name).unwrap_or_else(|_| guest())
}

pub fn open(ws: &mut Socket) {
    let room = ws.param("room").to_string();
    ws.subscribe(&room);
    publish(&room, &Event { kind: Kind::Joined, name: name(ws), text: None });
}

pub fn message(ws: &mut Socket, m: Said) -> Result<()> {
    if m.text.is_empty() || m.text.chars().count() > 200 {
        ws.send(&serde_json::json!({ "error": "invalid", "issues": [{ "path": "text", "message": "Must be 1–200 characters" }] }));
        return Ok(());
    }
    publish(ws.param("room"), &Event { kind: Kind::Said, name: name(ws), text: Some(m.text) });
    Ok(())
}

pub fn close(ws: &mut Socket) {
    publish(ws.param("room"), &Event { kind: Kind::Left, name: name(ws), text: None });
}
