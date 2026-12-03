//! The question dialogue: an extension, or Rick itself, asked the user
//! something while it works — an unknown host key to trust, a changed one
//! to refuse, a passphrase for an encrypted key, a password the keychain
//! does not hold, whether to run a script — and waits for the answer,
//! which goes back through `Command::AnswerQuestion`. One question at a
//! time, the oldest first.
//!
//! It takes the dialogue frame (SPEC.md *Dialogues*), as the confirmation
//! does: the `dialog/bg` window, the header with the question's title,
//! the body with its text, and the footer under a hairline with the
//! buttons right-aligned, the one Enter picks last and filled. A choice's
//! buttons are its options in their order; a secret has its field, the
//! *Remember* checkbox where the question offers one, and *Cancel* and
//! *OK*. A warning (a changed host key) carries the warning glyph in its
//! header, and Enter picks nothing but its default, *Cancel*.

use app::{App, Command};
use ext::t;
use ext::{Header, HeaderIcon};
use types::{Answer, QuestionId, QuestionKind};

use crate::shell::Request;
use crate::theme::{self, TEXT_BODY};
use crate::{dialog, icons, widgets};

/// The dialogue's width.
const WIDTH: f32 = 460.0;

/// What the dialogue holds between frames.
#[derive(Debug, Default)]
pub struct DialogState {
    /// The question the field and checkbox belong to.
    for_question: Option<QuestionId>,
    /// The secret as typed.
    pub secret: String,
    /// The *Remember* checkbox.
    pub remember: bool,
    /// Take the keyboard on the next frame.
    focus: bool,
}

/// Shows the dialogue for the oldest open question, if any.
pub fn show(ctx: &egui::Context, app: &App, state: &mut DialogState, requests: &mut Vec<Request>) {
    let Some(question) = app.model().questions.first() else {
        state.for_question = None;
        return;
    };
    if state.for_question != Some(question.id) {
        state.for_question = Some(question.id);
        state.secret.clear();
        state.remember = match &question.kind {
            QuestionKind::Secret { remember } => remember.unwrap_or(false),
            QuestionKind::Choice { .. } => false,
        };
        state.focus = true;
    }
    let mut answer: Option<Answer> = None;
    dialog::modal(ctx, egui::Id::new("question"), WIDTH, |ui| {
        let warning = question
            .warning
            .then(|| Header::new(HeaderIcon::Glyph(icons::FAILED)));
        dialog::header(ui, &question.title, warning.as_ref(), false);
        answer = match &question.kind {
            QuestionKind::Choice { options, default } => {
                choice(ui, &question.text, options, *default)
            }
            QuestionKind::Secret { remember } => {
                secret(ui, &question.text, remember.is_some(), state)
            }
        };
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            answer = Some(Answer::Cancelled);
        }
    });
    if let Some(answer) = answer {
        requests.push(Request::Command(Command::AnswerQuestion {
            id: question.id,
            answer,
        }));
        state.for_question = None;
    }
}

/// The question's text, wrapped, at the top of the body.
fn text(ui: &mut egui::Ui, text: &str) {
    let scheme = theme::scheme_of(ui.ctx());
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(TEXT_BODY)
                .color(scheme.text_primary),
        )
        .wrap(),
    );
}

/// The body and footer of a choice: the text, and the options as buttons
/// in their order, the one at `default` filled. Enter picks that one.
fn choice(ui: &mut egui::Ui, question: &str, options: &[String], default: usize) -> Option<Answer> {
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let mut answer = None;
    dialog::body(ui, |ui| text(ui, question));
    dialog::footer(
        ui,
        |_| {},
        |right| {
            // Laid out from the right edge inwards: the options read in
            // their order, the last at the edge.
            for (index, option) in options.iter().enumerate().rev() {
                if widgets::button(right, option, index == default, true).clicked() {
                    answer = Some(Answer::Choice(index));
                }
            }
        },
    );
    if enter && answer.is_none() {
        answer = Some(Answer::Choice(default));
    }
    answer
}

/// The body and footer of a secret: the text, the masked field, the
/// *Remember* checkbox where the question `offers` one, and *Cancel* and
/// *OK*. Enter in the field is *OK*.
fn secret(
    ui: &mut egui::Ui,
    question: &str,
    offers: bool,
    state: &mut DialogState,
) -> Option<Answer> {
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let mut entered = false;
    dialog::body(ui, |ui| {
        text(ui, question);
        let field = dialog::secret_field(ui, &mut state.secret, "");
        if state.focus {
            field.request_focus();
            state.focus = false;
        }
        entered = enter && field.lost_focus();
        let label = t!("question-remember-in-the-keychain");
        if offers && widgets::checkbox(ui, state.remember, &label).clicked() {
            state.remember = !state.remember;
        }
    });
    let mut cancelled = false;
    dialog::footer(
        ui,
        |_| {},
        |right| {
            entered |= widgets::button(right, &t!("ok"), true, true).clicked();
            cancelled = widgets::button(right, &t!("cancel"), false, true).clicked();
        },
    );
    if cancelled {
        Some(Answer::Cancelled)
    } else if entered {
        Some(Answer::Secret {
            secret: state.secret.clone(),
            remember: state.remember,
        })
    } else {
        None
    }
}
