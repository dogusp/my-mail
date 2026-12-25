//! Every order of answers, losses and deaths, against a server that is only a list: a message ends at the server once, or is
//! named; and never twice, however late the server shows it.

use std::time::Duration;

use my_mail_model::Timestamp;
use my_mail_provider::ErrorKind;
use proptest::prelude::*;

use super::step::{Answer, Look, Next, Problem, Step, Tried, after_look, after_put};

/// How late the last look is.
const LAST_LOOK: i64 = (10 + 60 + 300) * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Waiting,
    Asked,
    There,
    Failed(Problem),
}

/// A row as the store has it.
#[derive(Debug, Clone, Copy)]
struct Item {
    state: State,
    tried: Tried,
    /// `None` while its answer is awaited.
    look_at: Option<i64>,
}

/// One of the things that can happen when a message is sent or looked for.
#[derive(Debug, Clone, Copy)]
enum Luck {
    Fine,
    /// The connection ends before the server has all of it.
    LostBefore,
    /// It has it, and its answer is lost.
    LostAfter,
    /// As before, and it shows the message only so many milliseconds later.
    Late(i64),
    Refuses,
    Busy,
    /// my-mail is killed; with it all that was written since the last time the disk was waited for.
    PowerCut,
    /// The account is removed, and that is undone.
    Undo,
}

struct World {
    now: i64,
    rows: Vec<Item>,
    /// What survives a power cut.
    disk: Vec<Item>,
    /// For each message when the server shows each copy.
    server: Vec<Vec<i64>>,
}

impl World {
    fn new(count: usize) -> Self {
        let item = Item {
            state: State::Waiting,
            tried: Tried { sent: 0, looked: 0 },
            look_at: None,
        };
        Self {
            now: 0,
            rows: vec![item; count],
            disk: vec![item; count],
            server: vec![Vec::new(); count],
        }
    }

    /// my-mail starts: what was on its way is looked for.
    fn start(&mut self) {
        for item in &mut self.rows {
            if item.state == State::Asked && item.look_at.is_none() {
                item.look_at = Some(self.now);
            }
        }
    }

    fn write(&mut self, index: usize, step: &Step, was_look: bool) {
        let item = &mut self.rows[index];
        assert_eq!(item.state, State::Asked);
        match step.next {
            Next::There(_) => item.state = State::There,
            Next::Failed(problem) | Next::Unsure(problem) => item.state = State::Failed(problem),
            Next::Again => item.state = State::Waiting,
            Next::Held => {
                item.state = State::Waiting;
                item.tried.sent -= 1;
            }
            Next::LookAt(at) => {
                item.look_at = Some(at.unix_millis());
                item.tried.looked += u32::from(was_look && step.hold.is_none());
            }
        }
        if let Some(until) = step.hold.and_then(|hold| hold.until) {
            self.now = self.now.max(until.unix_millis());
        }
    }

    fn put(&mut self, index: usize, luck: Luck) {
        let item = &mut self.rows[index];
        item.state = State::Asked;
        item.tried.sent += 1;
        item.tried.looked = 0;
        item.look_at = None;
        // Everything up to here is on the disk before a byte goes out.
        self.disk = self.rows.clone();
        let tried = self.rows[index].tried;
        let lost = |after| Answer::Error {
            kind: ErrorKind::OutcomeUnknown,
            after,
        };
        let shown_at = match luck {
            Luck::Fine | Luck::LostAfter | Luck::PowerCut | Luck::Undo => Some(self.now),
            Luck::Late(by) => Some(self.now + by),
            Luck::LostBefore | Luck::Refuses | Luck::Busy => None,
        };
        self.server[index].extend(shown_at);
        let answer = match luck {
            Luck::Fine => Answer::There(None),
            Luck::LostBefore | Luck::LostAfter | Luck::Late(_) => lost(None),
            Luck::Refuses => Answer::Refused { too_large: false },
            Luck::Busy => Answer::Error {
                kind: ErrorKind::Throttled,
                after: Some(Duration::from_secs(1)),
            },
            Luck::PowerCut => {
                self.rows = self.disk.clone();
                return self.start();
            }
            // The run is ended, and its row stays what it is.
            Luck::Undo => return self.start(),
        };
        let step = after_put(answer, tried, 0, Timestamp::from_unix_millis(self.now));
        self.write(index, &step, false);
    }

    fn look(&mut self, index: usize, luck: Luck) {
        let item = self.rows[index];
        self.now = self.now.max(item.look_at.unwrap());
        let is_seen = self.server[index].iter().any(|at| *at <= self.now);
        let look = match luck {
            Luck::PowerCut => {
                self.rows = self.disk.clone();
                return self.start();
            }
            Luck::Busy | Luck::LostBefore | Luck::LostAfter => Look::Error {
                kind: ErrorKind::ServiceUnavailable,
                after: None,
            },
            _ if is_seen => Look::There(None),
            _ => Look::NotSeen,
        };
        let step = after_look(look, item.tried, 0, Timestamp::from_unix_millis(self.now));
        self.write(index, &step, true);
    }

    /// Does the next thing there is to do; `false` when nothing is.
    fn go_on(&mut self, luck: Luck) -> bool {
        let find = |state| self.rows.iter().position(|item| item.state == state);
        if let Some(index) = find(State::Waiting) {
            self.put(index, luck);
        } else if let Some(index) = find(State::Asked) {
            self.look(index, luck);
        } else {
            return false;
        }
        true
    }
}

fn luck() -> impl Strategy<Value = Luck> {
    prop_oneof![
        4 => Just(Luck::Fine),
        1 => Just(Luck::LostBefore),
        1 => Just(Luck::LostAfter),
        1 => (0..2 * LAST_LOOK).prop_map(Luck::Late),
        1 => Just(Luck::Refuses),
        1 => Just(Luck::Busy),
        1 => Just(Luck::PowerCut),
        1 => Just(Luck::Undo),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4000))]
    #[test]
    fn nothing_is_lost_and_nothing_comes_twice(lucks in prop::collection::vec(luck(), 0..60), count in 1..6_usize) {
        let mut world = World::new(count);
        for luck in lucks {
            world.go_on(luck);
        }
        let mut steps = 0;
        while world.go_on(Luck::Fine) {
            steps += 1;
            prop_assert!(steps < 1000, "it never ends");
        }
        for (item, copies) in world.rows.iter().zip(&world.server) {
            match item.state {
                State::There => prop_assert!(!copies.is_empty()),
                State::Failed(Problem::Refused) => prop_assert!(copies.is_empty()),
                // It never got it, or shows it later than anybody waits.
                State::Failed(Problem::NotShown) => {}
                other => prop_assert!(false, "{other:?}"),
            }
            prop_assert!(copies.len() < 2, "twice");
        }
    }
}
