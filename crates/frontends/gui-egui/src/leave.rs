//! The question a window asks before it goes with changes that couldn't be
//! saved: Cancel, or go anyway.

use eframe::egui;

/// How wide the question is, in points.
const WIDTH: f32 = 380.0;

/// How many documents it names.
const NAMED: usize = 5;

/// What has changes that aren't on disk: a document, the settings or the
/// presets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsaved {
    /// The document's file name, or "the settings" or "the presets".
    pub name: String,
    /// Why, in words that end a sentence without its full stop.
    pub why: String,
    /// Whether notes, highlights, pins or page turns would be lost, and not
    /// just the reading place, how the document is shown, or what is quickly
    /// chosen again.
    pub lost: bool,
}

impl std::fmt::Display for Unsaved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the latest changes to {} are not saved: {}",
            self.name, self.why
        )
    }
}

/// What the reader is about to leave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaving {
    /// noido, with every window.
    App,
    /// One window among others.
    Window,
}

/// The question, while it is asked.
pub struct Question {
    leaving: Leaving,
    unsaved: Vec<Unsaved>,
    /// Goes ahead.
    anyway: Box<dyn Fn() + Send + Sync>,
    /// Whether it has been drawn, with the focus on Cancel.
    shown: bool,
}

impl Question {
    /// Asks about leaving `unsaved` behind; `anyway` is called if the
    /// reader does so all the same.
    pub fn new(
        leaving: Leaving,
        unsaved: Vec<Unsaved>,
        anyway: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            leaving,
            unsaved,
            anyway: Box::new(anyway),
            shown: false,
        }
    }

    fn heading(&self) -> &'static str {
        match self.leaving {
            Leaving::App => "Quit anyway?",
            Leaving::Window => "Close anyway?",
        }
    }

    /// The button that goes ahead.
    fn go(&self) -> &'static str {
        match self.leaving {
            Leaving::App => "Quit anyway",
            Leaving::Window => "Close anyway",
        }
    }

    /// What is lost, and why, paragraph by paragraph.
    fn text(&self) -> Vec<String> {
        let mut text = Vec::new();
        match self.unsaved.as_slice() {
            [Unsaved { name, why, .. }] => text.push(format!(
                "The latest changes to “{name}” couldn't be saved: {why}."
            )),
            many => {
                text.push("The latest changes to these documents couldn't be saved:".to_owned());
                let named = many.iter().take(NAMED);
                text.extend(named.map(|Unsaved { name, why, .. }| format!("“{name}”: {why}")));
                if let Some(more @ 1..) = many.len().checked_sub(NAMED) {
                    text.push(format!("and {more} more"));
                }
            }
        }
        text.push(
            match self.leaving {
                Leaving::App => "They are lost if noido quits now.",
                Leaving::Window => "They are lost if the window closes now.",
            }
            .to_owned(),
        );
        text
    }

    /// Goes ahead, as the button does.
    pub(crate) fn go_anyway(&self) {
        (self.anyway)();
    }

    /// Shows the question over the window; whether it was answered. Closed
    /// in any way but by the button that goes ahead, the answer is Cancel.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let mut cancel = false;
        let mut go = false;
        let theme = crate::theme::Theme::current(ctx);
        let frame = theme.frame(
            ctx.theme(),
            crate::theme::Surface::Dialog,
            &ctx.global_style(),
        );
        // Room for the buttons under a long text.
        let max_height = ctx.content_rect().height() * 0.6;
        let response = egui::Modal::new(egui::Id::unique("leave anyway"))
            .frame(frame)
            .show(ctx, |ui| {
                crate::theme::scope(ui, crate::theme::Role::Dialog, |ui| {
                    ui.set_width(WIDTH.min(ui.ctx().content_rect().width() * 0.8));
                    ui.heading(self.heading());
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical()
                        .max_height(max_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for paragraph in self.text() {
                                ui.add(egui::Label::new(paragraph).wrap());
                            }
                        });
                    ui.add_space(12.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        go = ui.button(self.go()).clicked();
                        let button = ui.button("Cancel");
                        if !self.shown {
                            button.request_focus();
                        }
                        cancel = button.clicked();
                    });
                })
            });
        self.shown = true;
        cancel |= response.should_close();
        if go && !cancel {
            self.go_anyway();
        }
        go || cancel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unsaved(count: usize) -> Vec<Unsaved> {
        (0..count)
            .map(|i| Unsaved {
                name: format!("{i}.pdf"),
                why: "the disk is full".to_owned(),
                lost: true,
            })
            .collect()
    }

    fn text(leaving: Leaving, count: usize) -> Vec<String> {
        Question::new(leaving, unsaved(count), || {}).text()
    }

    #[test]
    fn one_document_is_named_in_a_sentence() {
        assert_eq!(
            text(Leaving::App, 1),
            [
                "The latest changes to “0.pdf” couldn't be saved: the disk is full.",
                "They are lost if noido quits now.",
            ]
        );
        assert_eq!(
            text(Leaving::Window, 1).last().unwrap(),
            "They are lost if the window closes now."
        );
    }

    #[test]
    fn several_documents_are_listed_up_to_five() {
        let five = text(Leaving::App, 5);
        assert_eq!(five.len(), 7, "{five:?}");
        assert_eq!(five[1], "“0.pdf”: the disk is full");
        assert_eq!(five[5], "“4.pdf”: the disk is full");
        let eight = text(Leaving::App, 8);
        assert_eq!(eight.len(), 8, "{eight:?}");
        assert_eq!(eight[6], "and 3 more");
    }
}
