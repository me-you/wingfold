//! A stand-in for a database: what the routes' `load` call.

pub struct User {
    pub id: i32,
    pub name: &'static str,
    pub bio: &'static str,
}

const USERS: &[User] = &[
    User {
        id: 1,
        name: "Ada",
        bio: "Wrote programs for the Analytical Engine",
    },
    User {
        id: 2,
        name: "Linus",
        bio: "<kernel> & git",
    },
];

pub async fn user(id: i32) -> Option<&'static User> {
    USERS.iter().find(|u| u.id == id)
}

pub async fn users() -> &'static [User] {
    USERS
}

/// The password of Ada (`ada-password`… here: "pw"), as @wingfold/kit's hashPassword made it (1,000 rounds, for the demo).
pub const ADA_PASSWORD_HASH: &str =
    "pbkdf2$1000$TXKe1fareQkNi4PzBzYSdw$KQs57J35BuLDwzcAJDgDn1uNUWWW1YC4Yaia29nIf_o";
