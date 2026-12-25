//! The `cxx-qt` bridge: Qt objects that expose the core to QML, and nothing else.
//!
//! Each object lives in its own file and is registered in the `MyMail` QML module by
//! `build.rs`. The code `cxx-qt` generates for them needs `unsafe` (the C++ boundary); it is
//! allowed here and nowhere else in the application.

// The generated code also declares `pub` items that the binary cannot export, and boxes the
// Rust side of each object for C++ (`unnecessary_box_returns`), which it must.
#![allow(unsafe_code, unreachable_pub, clippy::unnecessary_box_returns)]
// An invokable is a method of its object for QML even when it needs nothing of the object.
#![allow(clippy::unused_self)]

pub(crate) mod about;
mod about_view;
pub(crate) mod account_page;
mod account_page_view;
pub(crate) mod accounts;
mod accounts_view;
pub(crate) mod acting;
pub(crate) mod actions;
mod actions_text;
mod actions_view;
pub(crate) mod add_account;
mod adding_card;
mod adding_view;
pub(crate) mod agenda;
pub(crate) mod agenda_details;
mod agenda_details_view;
mod agenda_text;
mod agenda_view;
pub(crate) mod body_text;
pub(crate) mod category_picker;
mod category_picker_view;
mod chosen;
mod clock;
pub(crate) mod command_palette;
mod command_palette_view;
pub(crate) mod commands;
mod commands_view;
pub(crate) mod compose;
pub(crate) mod crash;
pub(crate) mod desktop;
pub(crate) mod draft;
pub(crate) mod draft_files;
pub(crate) mod draft_notes;
mod draft_notes_view;
pub(crate) mod editor;
pub(crate) mod engine_policy;
pub(crate) mod folder_picker;
mod folder_picker_view;
pub(crate) mod folder_roles;
mod folder_roles_view;
pub(crate) mod folders;
mod folders_view;
pub(crate) mod hub;
pub(crate) mod licences;
pub(crate) mod links;
mod list_rows;
mod long_words;
mod mail_body;
mod mail_data;
pub(crate) mod mail_engine;
mod mail_marks;
pub(crate) mod mail_page;
pub(crate) mod mail_status;
mod mail_status_view;
pub(crate) mod mail_view;
pub(crate) mod main_view;
pub(crate) mod meeting_proposal;
mod meeting_proposal_view;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // tested on every system
pub(crate) mod menu_bar_view;
pub(crate) mod message_source;
mod message_source_view;
mod message_text;
pub(crate) mod messages;
mod messages_view;
mod new_version_view;
pub(crate) mod next_meeting;
mod next_meeting_view;
pub(crate) mod notices;
mod notices_view;
pub(crate) mod notifications;
mod notifications_view;
pub(crate) mod open_messages;
mod open_messages_view;
pub(crate) mod outbox;
mod outbox_view;
mod part_missing;
mod paste;
pub(crate) mod picture_senders;
mod picture_senders_view;
pub(crate) mod preferences;
mod preferences_view;
pub(crate) mod reading;
mod reading_aloud;
pub(crate) mod reading_part;
mod reading_room;
mod reading_text;
mod reading_view;
pub(crate) mod recipients;
pub(crate) mod replies;
pub(crate) mod replies_day;
mod replies_day_view;
mod replies_text;
pub(crate) mod replies_times;
mod replies_view;
pub(crate) mod replies_zones;
mod row_steps;
pub(crate) mod search;
pub(crate) mod search_dates;
mod search_dates_view;
mod search_view;
pub(crate) mod session;
mod session_view;
pub(crate) mod settings;
pub(crate) mod shortcuts;
mod shortcuts_view;
pub(crate) mod sign_in;
mod sign_in_view;
pub(crate) mod spelling;
mod spelling_view;
pub(crate) mod suggestions;
pub(crate) mod system_facts;
pub(crate) mod time_choices;
mod time_choices_view;
mod toast_view;
pub(crate) mod toasts;
mod values;
mod when;
pub(crate) mod window_chrome;
pub(crate) mod writing;
mod writing_desk;
mod writing_text;
mod writing_view;
