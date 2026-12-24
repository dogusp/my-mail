//! The tour on a desk of its own, which has the screen reader's bus and a pointer.

use crate::Desktop;
use crate::desk::fake::State;
use crate::desk::pointer::Eyes;
use crate::desk::{App, Desk, Log};

pub(crate) struct Stage {
    app: App,
    eyes: Eyes,
    desk: Desk,
}

impl Stage {
    /// The app with this mailbox. `None` where there is no display, or no AT-SPI.
    pub(crate) fn set(fill: impl FnOnce(&mut State)) -> Option<Self> {
        let mut desk = Desk::new()?;
        fill(&mut desk.graph.mailbox());
        let eyes = Eyes::open(&mut desk)?;
        let app = desk.app();
        Some(Self { app, eyes, desk })
    }

    /// The app has ended by itself, and its log is as it should be.
    pub(crate) fn ends(mut self) {
        let status = self.app.child.wait().unwrap();
        assert!(status.success(), "the app ended with {status}");
        self.app.assert_no_problems();
        self.app.assert_log_keeps_secrets();
    }
}

impl Desktop for Stage {
    fn log(&mut self) -> &mut Log {
        &mut self.app.log
    }

    fn names(&self) -> Vec<String> {
        self.eyes.names(&self.desk)
    }

    fn press(&self, name: &str) {
        let place = self.eyes.place_of(&self.desk, name, |role, said| {
            let row = matches!(role, "list item" | "table cell") && said.contains(name);
            row || matches!(role, "push button" | "button") && said == name
        });
        self.app.keys.as_ref().unwrap().click(place);
    }

    /// Nobody looks at a display of the tests' own.
    fn picture(&self, _name: &str) {}

    /// Every other end-to-end test looks at Linux.
    fn look_at_the_system(&self, _row: &str) -> Vec<String> {
        Vec::new()
    }

    fn leave(&self) {
        self.press("Close");
    }
}
