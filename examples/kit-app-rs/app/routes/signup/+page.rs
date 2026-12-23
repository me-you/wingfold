use wingfold_server::prelude::*;

/// The form's fields: what does not fit (a missing name, an age that is not a number,
/// a plan not in the list) comes back as a message next to the field.
#[derive(Deserialize)]
pub struct Signup {
    pub name: String,
    pub email: String,
    pub age: i32,
    pub plan: Plan,
    #[serde(default, deserialize_with = "wingfold_server::checkbox")]
    pub agree: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Plan {
    Free,
    Pro,
}

#[derive(Serialize)]
pub struct Welcome {
    pub welcome: String,
}

pub mod actions {
    use super::*;

    pub fn default(ctx: &mut Ctx, Form(s): Form<Signup>) -> Result<Welcome> {
        // Rules the types do not say: checked here, answered the same way (a message per field).
        let mut v = Issues::new();
        v.check((2..=20).contains(&s.name.chars().count()), "name", "Enter 2–20 characters");
        v.check(s.email.contains('@'), "email", "Not an email address");
        v.check((13..=120).contains(&s.age), "age", "Must be 13–120");
        v.check(s.agree, "agree", "Please accept the terms");
        v.done()?;
        ctx.cookies().set("name", &s.name, CookieOptions { max_age: Some(3600), ..Default::default() });
        let plan = match s.plan {
            Plan::Free => "free",
            Plan::Pro => "pro",
        };
        Ok(Welcome { welcome: format!("Welcome, {} ({}, {plan})", s.name, s.age) })
    }

    /// `?/full`: no room left (fail keeps the page, with a status of its own).
    pub fn full() -> Result<()> {
        Err(fail(409, Welcome { welcome: "Full".into() }))
    }

    /// `?/home`: back to the top page.
    pub fn home() -> Result<()> {
        Err(redirect(303, "/"))
    }
}
