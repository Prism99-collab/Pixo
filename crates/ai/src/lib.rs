//! The AI chat's engine: providers, usage and limits, memory, chat history, safety.

mod playbook_text;
mod rx;
mod util;

mod claude_desktop;
mod sse;

pub mod chat_store;
pub mod creation;
pub mod dialogue;
pub mod gemini;
pub mod groq;
pub mod guard;
pub mod journal;
pub mod keys;
pub mod learn;
pub mod ledger;
pub mod limits;
pub mod memory;
pub mod models;
pub mod openrouter;
pub mod picture;
pub mod playbook;
pub mod rates;
pub mod scope;
pub mod spending;
pub mod steps;
pub mod usage;
