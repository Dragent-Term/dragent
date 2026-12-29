//! Setting an agent up without a terminal: which plan the person has, the
//! agent's installer and its sign-in, all out of sight. Shown on the first
//! launch, from the agent menus' **+**, and from Settings.

mod engine;
mod offers;
mod pose;
mod projects;
mod render;
mod view;
mod world;

pub(crate) use offers::alone;
pub(crate) use projects::{bring_in, take_waiting};
pub(crate) use view::{AgentSetupView, Place, SetupAction, SetupEvent};
