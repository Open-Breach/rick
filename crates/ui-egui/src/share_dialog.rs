//! *Add network share*: the address of a share and, if need be, whom to
//! sign in as, handed to the system, which connects to it (SPEC.md
//! *Network file systems*). It is no connection of a plugin's: nothing of
//! it is kept in `rick.toml`, the share is a row under Network for as long
//! as the system is connected, and a password is asked for by the system
//! or by the question dialogue while it connects. It looks and answers
//! like the connection dialogue beside it in `side_panel`.

use app::Command;
use ext::t;
use model::PaneId;
use platform::{AddressProblem, ShareAddress};
use vfs_rick::Virtual;

use crate::shell::Request;
use crate::{dialog, icons, theme, widgets};

/// The state of the dialogue while it is open.
#[derive(Clone, Default)]
pub struct ShareDialog {
    /// The address, as typed.
    pub address: String,
    /// The user name, as typed; empty for none.
    pub user: String,
    /// Why the address was refused, until it is edited.
    error: Option<String>,
    /// The address has the keyboard from the start.
    opened: bool,
}

impl std::fmt::Debug for ShareDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Without what was typed: a password may be in an address that is
        // yet to be refused for it.
        f.debug_struct("ShareDialog").finish_non_exhaustive()
    }
}

impl ShareDialog {
    /// The address the fields give, or what is wrong with them.
    fn checked(&self) -> Result<ShareAddress, String> {
        ShareAddress::parse(&self.address)
            .map_err(problem)?
            .with_user(&self.user)
            .map_err(|_| t!("share-problem-user"))
    }
}

/// What is wrong with an address, in the user's words. Never the address
/// itself: there may be a password in it.
pub(crate) fn problem(problem: AddressProblem) -> String {
    match problem {
        AddressProblem::Empty => t!("share-problem-empty"),
        AddressProblem::Scheme => t!("share-problem-scheme"),
        AddressProblem::Host => t!("share-problem-host"),
        AddressProblem::Share => t!("share-problem-share"),
        AddressProblem::Password => t!("share-problem-password"),
        AddressProblem::Path => t!("share-problem-path"),
    }
}

/// Draws the dialogue while it is open. *Connect*, or Enter, checks the
/// address and hands it over for `pane`; one that is refused stays in the
/// field with the reason under it.
pub fn show(
    ctx: &egui::Context,
    pane: PaneId,
    open: &mut Option<ShareDialog>,
    requests: &mut Vec<Request>,
) {
    let Some(state) = open.as_mut() else {
        return;
    };
    let mut close = false;
    let mut connect = false;
    let modal = dialog::modal(ctx, egui::Id::new("add-share"), dialog::FORM_WIDTH, |ui| {
        close |= dialog::band(
            ui,
            Some(icons::NETWORK),
            &t!("share-add-title"),
            Virtual::Network.title(),
        );
        dialog::body(ui, |ui| {
            let focus = !std::mem::replace(&mut state.opened, true);
            let address = format!("{} *", t!("share-address"));
            let edited = dialog::labelled_row(ui, &address, dialog::FIELD_HEIGHT, |ui| {
                dialog::text_field(ui, &mut state.address, "", false, None, focus).changed()
            });
            dialog::field_note(ui, &t!("share-address-note"));
            let user = t!("share-user");
            let hint = t!("share-user-hint");
            let edited = edited
                | dialog::labelled_row(ui, &user, dialog::FIELD_HEIGHT, |ui| {
                    dialog::text_field(ui, &mut state.user, &hint, false, None, false).changed()
                });
            if edited {
                state.error = None;
            }
            if let Some(error) = &state.error {
                crate::side_panel::status_line(
                    ui,
                    icons::SAVE_REFUSED,
                    error,
                    theme::scheme(ui).status_danger,
                );
            }
        });
        dialog::footer(
            ui,
            |_| {},
            |right| {
                let enter = right.input(|i| i.key_pressed(egui::Key::Enter));
                connect =
                    widgets::button(right, &t!("share-connect"), true, true).clicked() || enter;
                close |= widgets::button(right, &t!("cancel"), false, true).clicked();
            },
        );
    });
    if modal.should_close() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }
    if close {
        *open = None;
    } else if connect {
        match state.checked() {
            Ok(address) => {
                requests.push(Request::Command(Command::ConnectShare { pane, address }));
                *open = None;
            }
            Err(error) => {
                state.error = Some(error);
                ctx.request_repaint();
            }
        }
    }
}
