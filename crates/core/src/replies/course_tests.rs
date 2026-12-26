//! Random orders of everything that can happen, against a model of the server and of the user. What is expected
//! comes from those two alone; of the course only what it says is looked at: the page, the steps and what is kept.

use my_mail_graph::OutsideAudience;
use my_mail_provider::{AutomaticReplies, ReplyPeriod};
use proptest::prelude::*;

use super::super::view::{LocalMinute, RepliesMode};
use super::*;

/// The texts the user and other people write; the words of each are another's in no case.
const TEXTS: [&str; 4] = ["Alpha", "Bravo", "Charlie", "Delta"];

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;
/// 2026-12-23T04:26:40Z.
const NOW: i64 = 1_798_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    Off,
    Always,
    /// From so many days after tomorrow until so many after it.
    Dates(u8, u8),
}

/// The starts and the ends of the model.
const STARTS: [u8; 2] = [0, 1];
const ENDS: [u8; 2] = [2, 3];

fn dates() -> impl Iterator<Item = When> {
    STARTS
        .into_iter()
        .flat_map(|from| ENDS.map(|until| When::Dates(from, until)))
}

impl When {
    fn moments(from: u8, until: u8) -> (Timestamp, Timestamp) {
        let tomorrow = NOW.div_euclid(DAY) * DAY + DAY;
        let after = |days| Timestamp::from_unix_millis(tomorrow + i64::from(days) * DAY);
        (after(from), after(until))
    }

    fn minutes(from: u8, until: u8) -> (LocalMinute, LocalMinute) {
        let after = |days| LocalMinute {
            year: 2026,
            month: 12,
            day: 24 + days,
            hour: 0,
            minute: 0,
        };
        (after(from), after(until))
    }

    /// This, with the `ends` of `other` where both have dates; else `other`, when it is to give one.
    fn with(self, other: Self, ends: [bool; 2]) -> Self {
        match (self, other) {
            (Self::Dates(from, until), Self::Dates(other_from, other_until)) => Self::Dates(
                if ends[0] { other_from } else { from },
                if ends[1] { other_until } else { until },
            ),
            _ if ends == [false; 2] => self,
            _ => other,
        }
    }

    /// Which ends are another's; both, where one of the two has none.
    fn differs(self, other: Self) -> [bool; 2] {
        match (self, other) {
            (Self::Dates(from, until), Self::Dates(other_from, other_until)) => {
                [from != other_from, until != other_until]
            }
            _ => [self != other; 2],
        }
    }

    fn at_the_server(self) -> ReplyPeriod {
        match self {
            Self::Off => ReplyPeriod::Off,
            Self::Always => ReplyPeriod::Always(None),
            Self::Dates(from, until) => {
                let (from, until) = Self::moments(from, until);
                ReplyPeriod::Between {
                    start: my_mail_graph::WallTime::utc(from),
                    end: my_mail_graph::WallTime::utc(until),
                }
            }
        }
    }

    fn of(period: &ReplyPeriod) -> Self {
        // Since when is this computer's to know.
        let period = match period {
            ReplyPeriod::Always(_) => &ReplyPeriod::Always(None),
            period => period,
        };
        [Self::Off, Self::Always]
            .into_iter()
            .chain(dates())
            .find(|when| when.at_the_server() == *period)
            .expect("a time of the model")
    }

    fn told(on: &RepliesOn) -> Self {
        match on {
            RepliesOn::Off => Self::Off,
            RepliesOn::On { .. } => Self::Always,
            RepliesOn::Scheduled { until: None, .. } => panic!("Microsoft has no such time"),
            RepliesOn::Scheduled {
                from,
                until: Some(until),
            } => Self::of(&ReplyPeriod::Between {
                start: my_mail_graph::WallTime::utc(*from),
                end: my_mail_graph::WallTime::utc(*until),
            }),
            RepliesOn::OnUntil { .. } => panic!("they begin tomorrow"),
        }
    }
}

/// One thing of the replies.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    When(When),
    Outside(Outside),
    /// For colleagues, or for everyone else.
    Text(usize, String),
}

/// All four, in their order.
type All = [Part; 4];

fn at_the_server(stored: &AutomaticReplies) -> All {
    [
        Part::When(When::of(&stored.period)),
        Part::Outside(match stored.outside {
            OutsideAudience::Everybody => Outside::Anyone,
            OutsideAudience::Contacts => Outside::Contacts,
            OutsideAudience::Nobody => Outside::Nobody,
        }),
        Part::Text(0, words(&stored.inside_reply)),
        Part::Text(1, words(&stored.outside_reply)),
    ]
}

fn in_the_form(form: &RepliesForm) -> All {
    let when = match form.mode {
        RepliesMode::Off => When::Off,
        RepliesMode::On => When::Always,
        RepliesMode::Between => dates()
            .find(|when| {
                matches!(when, When::Dates(from, until)
                    if When::minutes(*from, *until) == (form.from, form.until))
            })
            .expect("a time of the model"),
    };
    [
        Part::When(when),
        Part::Outside(form.outside),
        Part::Text(0, words(&form.organisation)),
        Part::Text(1, words(&form.everyone_else)),
    ]
}

/// What a change has, in the same order.
fn in_the_change(change: &AutomaticRepliesChange) -> [Option<Part>; 4] {
    let blank = AutomaticReplies {
        period: change.period.clone().unwrap_or(ReplyPeriod::Off),
        outside: change.outside.unwrap_or(OutsideAudience::Nobody),
        narrowed: None,
        inside_reply: change.inside_reply.clone().unwrap_or_default(),
        outside_reply: change.outside_reply.clone().unwrap_or_default(),
    };
    let has = [
        change.period.is_some(),
        change.outside.is_some(),
        change.inside_reply.is_some(),
        change.outside_reply.is_some(),
    ];
    let mut all = at_the_server(&blank).map(Some);
    for (part, has) in all.iter_mut().zip(has) {
        part.take_if(|_| !has);
    }
    all
}

const fn place(part: &Part) -> usize {
    match part {
        Part::When(_) => 0,
        Part::Outside(_) => 1,
        Part::Text(which, _) => 2 + *which,
    }
}

/// The text of simple HTML.
fn words(html: &str) -> String {
    let mut inside = false;
    let text = html.chars().filter(|char| match char {
        '<' => {
            inside = true;
            false
        }
        '>' => {
            inside = false;
            false
        }
        _ => !inside,
    });
    text.collect::<String>().trim().to_owned()
}

fn here() -> Here {
    Here {
        now: Timestamp::from_unix_millis(NOW),
        zone: TimeZone::get("Etc/UTC").expect("it is in every database"),
    }
}

fn problem(reason: ProblemReason) -> Problem {
    Problem {
        reason,
        details: String::new(),
    }
}

/// What becomes of a change on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Made,
    /// The server says that it is made, and has what it had.
    Ignored,
    /// Made, and the answer is lost.
    Lost,
    /// It never got there, and nobody says so.
    Vanished,
    /// No answer; it gets there later, at [`Act::Arrives`].
    Late,
    Refused,
    NoConnection,
}

#[derive(Debug, Clone)]
enum Act {
    Edit(Part),
    /// Only the start of the dates on the page, or only the end; and whether a reading crosses it.
    End {
        which: usize,
        later: bool,
        crosses: bool,
    },
    /// The server is read, and what the user changed on the page from before arrives after that.
    Crosses(Part),
    Save,
    /// Edited and saved at once.
    Write(Part),
    TurnOff,
    Undo,
    Discard,
    /// "Try again" and "Look again".
    TryAgain,
    /// The page is closed and opened again.
    Open,
    /// What is on its way ends; the server may write a text in its own words.
    Ends {
        way: Way,
        altered: bool,
    },
    /// The server is read; without a connection it is an answer from before that was still on its way.
    Read,
    NotRead,
    Arrives,
    /// Another device changes something at the server.
    Other(Part),
    Offline,
    Online,
    /// The account is removed and comes back.
    Removed,
    Quits(Way),
}

/// Few of each, so that they come back to an old one often.
fn part(texts: usize) -> impl Strategy<Value = Part> {
    prop_oneof![
        3 => prop_oneof![
            1 => Just(When::Off),
            1 => Just(When::Always),
            2 => prop::sample::select(dates().collect::<Vec<_>>()),
        ]
        .prop_map(Part::When),
        1 => prop_oneof![Just(Outside::Anyone), Just(Outside::Contacts), Just(Outside::Nobody)]
            .prop_map(Part::Outside),
        3 => (0..texts).prop_map(|text| Part::Text(0, TEXTS[text].to_owned())),
        1 => (0..texts).prop_map(|text| Part::Text(1, TEXTS[text].to_owned())),
    ]
}

fn acts() -> impl Strategy<Value = Act> {
    let way = prop_oneof![
        3 => Just(Way::Made),
        1 => Just(Way::Ignored),
        3 => Just(Way::Lost),
        2 => Just(Way::Vanished),
        1 => Just(Way::Late),
        2 => Just(Way::Refused),
        1 => Just(Way::NoConnection),
    ];
    prop_oneof![
        6 => part(3).prop_map(Act::Edit),
        3 => part(3).prop_map(Act::Crosses),
        3 => (0..2_usize, any::<bool>(), any::<bool>())
            .prop_map(|(which, later, crosses)| Act::End { which, later, crosses }),
        3 => Just(Act::Save),
        8 => part(2).prop_map(Act::Write),
        4 => Just(Act::TurnOff),
        3 => Just(Act::Undo),
        2 => Just(Act::Discard),
        3 => Just(Act::TryAgain),
        2 => Just(Act::Open),
        9 => (way.clone(), prop::bool::weighted(0.2))
            .prop_map(|(way, altered)| Act::Ends { way, altered }),
        6 => Just(Act::Read),
        3 => Just(Act::NotRead),
        1 => Just(Act::Arrives),
        2 => part(4).prop_map(Act::Other),
        1 => Just(Act::Offline),
        2 => Just(Act::Online),
        1 => Just(Act::Removed),
        1 => way.prop_map(Act::Quits),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Pressed {
    /// The form, what the user changed in it, and what an unknown change may have changed at the server.
    Save {
        form: All,
        typed: [bool; 4],
        open: [bool; 4],
    },
    TurnOff,
    Undo,
}

impl Pressed {
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Save { form, typed, open },
                Self::Save {
                    form: wanted,
                    typed: now_typed,
                    open: now_open,
                },
            ) => {
                // A text that did not go along is not there by it, whatever the page showed.
                form == wanted
                    && (2..4).all(|text| {
                        typed[text] || open[text] || !(now_typed[text] || now_open[text])
                    })
            }
            _ => self == other,
        }
    }
}

/// What happened at the server that the course was not told.
#[derive(Clone, Copy, Default)]
struct Behind {
    /// The server changed and the course cannot know it yet.
    changed: bool,
    /// The server has something that nothing sent explains; since the last change was sent.
    altered: bool,
    /// Such things were not read yet.
    unseen: bool,
}

impl Behind {
    /// Somebody else, or something from before.
    const ALL: Self = Self {
        changed: true,
        altered: true,
        unseen: true,
    };
}

/// The course, the server, and what somebody who sees both knows.
struct World {
    course: Course,
    server: AutomaticReplies,
    /// The server as it was when the course saw it last.
    seen: All,
    offline: bool,
    on_its_way: Option<(u64, AutomaticRepliesChange, Pressed)>,
    /// Parts of the changes that may have been made since the server was seen.
    open: [bool; 4],
    late: Vec<AutomaticRepliesChange>,
    behind: Behind,
    /// The last change was made, and the server wrote a text in its own words.
    rewritten: bool,
    /// What the user changed, and was not seen at the server since.
    typed: [Option<Part>; 4],
    /// Which ends of the dates that is, where the server has dates too; the other follows it.
    ends: [bool; 2],
    /// The button pressed last.
    pressed: Option<Pressed>,
    /// It has to go out as soon as nothing is on its way.
    waits: bool,
    /// What Undo has to bring back, where nobody else meddled.
    undo_to: Option<When>,
}

impl World {
    fn new() -> Self {
        let server = AutomaticReplies {
            period: ReplyPeriod::Off,
            outside: OutsideAudience::Everybody,
            narrowed: None,
            inside_reply: format!("<p>{}</p>", TEXTS[0]),
            outside_reply: format!("<p>{}</p>", TEXTS[1]),
        };
        let mut world = Self {
            course: Course::new(false, Kept::default(), &here()),
            seen: at_the_server(&server),
            server,
            offline: false,
            on_its_way: None,
            open: [false; 4],
            late: Vec::new(),
            behind: Behind::default(),
            rewritten: false,
            typed: [const { None }; 4],
            ends: [false; 2],
            pressed: None,
            waits: false,
            undo_to: None,
        };
        world.act(Act::Read);
        world
    }

    fn page(&self) -> RepliesPage {
        self.course
            .page(AccountId::random(), here().now, self.offline)
    }

    fn known(&self) -> Known {
        Known::of(self.server.clone()).expect("its times are in UTC")
    }

    /// The server does what `change` says and nothing else.
    fn apply(&mut self, change: &AutomaticRepliesChange, altered: bool) {
        let write = |text: &String| {
            if altered {
                format!("<div>Rewritten {}</div>", words(text))
            } else {
                text.clone()
            }
        };
        if let Some(period) = &change.period {
            // Microsoft does not take a beginning without an end.
            self.server.period = my_mail_graph::ReplyPeriod::from(period.clone()).into();
        }
        if let Some(outside) = change.outside {
            self.server.outside = outside;
        }
        if let Some(text) = &change.inside_reply {
            self.server.inside_reply = write(text);
        }
        if let Some(text) = &change.outside_reply {
            self.server.outside_reply = write(text);
        }
        let altered = altered && (change.inside_reply.is_some() || change.outside_reply.is_some());
        self.behind.altered |= altered;
        self.behind.unseen |= altered;
        // The words that were read last cannot be told from a change that was never made.
        let now = at_the_server(&self.server);
        let sent = in_the_change(change);
        self.rewritten =
            altered && (2..4).all(|text| sent[text].is_none() || now[text] != self.seen[text]);
    }

    /// Another device writes one thing.
    fn meddle(&mut self, part: Part) {
        let html = |words: String| format!("<p>{words}</p>");
        match part {
            Part::When(when) => self.server.period = when.at_the_server(),
            Part::Outside(outside) => {
                self.server.outside = match outside {
                    Outside::Anyone => OutsideAudience::Everybody,
                    Outside::Contacts => OutsideAudience::Contacts,
                    Outside::Nobody => OutsideAudience::Nobody,
                }
            }
            Part::Text(0, words) => self.server.inside_reply = html(words),
            Part::Text(_, words) => self.server.outside_reply = html(words),
        }
        (self.behind, self.undo_to) = (Behind::ALL, None);
    }

    fn press(&mut self, pressed: Pressed) {
        let same = |sent: &(u64, _, Pressed)| sent.2.is_same(&pressed);
        self.waits = !self.on_its_way.as_ref().is_some_and(same);
        self.pressed = Some(pressed);
    }

    fn press_save(&mut self) {
        let form = self.page().form.expect("the button is seen with the form");
        let open = self.may_be_changed();
        let form = in_the_form(&form);
        // Saving what nobody knows the server has is choosing it.
        for place in (0..4).filter(|place| open[*place]) {
            self.typed[place].get_or_insert_with(|| form[place].clone());
            if place == 0 {
                self.ends = [true; 2];
            }
        }
        self.press(Pressed::Save {
            form,
            typed: [0, 1, 2, 3].map(|place| self.typed[place].is_some()),
            open,
        });
    }

    /// The user changes `part` of `before`, which was on the page.
    fn edit(&mut self, before: &RepliesForm, part: Part) {
        let mut form = before.clone();
        match &part {
            Part::When(when) => {
                form.mode = match when {
                    When::Off => RepliesMode::Off,
                    When::Always => RepliesMode::On,
                    When::Dates(from, until) => {
                        (form.from, form.until) = When::minutes(*from, *until);
                        RepliesMode::Between
                    }
                }
            }
            Part::Outside(outside) => form.outside = *outside,
            Part::Text(0, words) => form.organisation = format!("<p>{words}</p>"),
            Part::Text(_, words) => form.everyone_else = format!("<p>{words}</p>"),
        }
        let place = place(&part);
        let was = &in_the_form(before)[place];
        // Choosing what is there changes nothing.
        if *was != part {
            let mut typed = part;
            if let (Part::When(chosen), Part::When(was)) = (&mut typed, was) {
                let changed = chosen.differs(*was);
                // A reading may have brought other dates since: they get the end that was changed.
                let now = self.page().form.expect("it had one before");
                let [Part::When(now), ..] = in_the_form(&now) else {
                    unreachable!("the first is the time");
                };
                *chosen = now.with(*chosen, changed);
                self.ends = [0, 1].map(|end| self.ends[end] || changed[end]);
            }
            self.typed[place] = Some(typed);
        }
        self.course.edit(before, form);
    }

    /// The user changes one end of the dates on the page, if it has any.
    fn edit_end(&mut self, which: usize, later: bool, crosses: bool) {
        let form = self.page().form;
        let Some([Part::When(When::Dates(from, until)), ..]) = form.as_ref().map(in_the_form)
        else {
            return;
        };
        let part = Part::When(if which == 0 {
            When::Dates(STARTS[usize::from(later)], until)
        } else {
            When::Dates(from, ENDS[usize::from(later)])
        });
        self.act(if crosses {
            Act::Crosses(part)
        } else {
            Act::Edit(part)
        });
    }

    fn try_again(&mut self) {
        if self.page().state == RepliesState::Loading {
            // There is no such button then.
            return;
        }
        let failed = self.page().problem.is_some();
        let step = self.course.try_again(&here());
        if step.send.is_some() {
            assert!(failed, "only what is known to have failed");
            assert!(
                matches!(self.pressed, Some(Pressed::Save { .. })),
                "a save, and nothing was wanted since"
            );
            self.press_save();
        }
        self.follow(step);
    }

    fn not_read(&mut self) {
        if self.on_its_way.is_some() {
            return;
        }
        let before = self.page();
        let problem = (!self.offline).then(|| problem(ProblemReason::NoAnswer));
        let step = self.course.was_not_read(problem);
        self.follow(step);
        if before.state == RepliesState::Current {
            let now = self.page();
            assert!(now.state == before.state, "it stays under the user's hands");
            assert_eq!(now.form, before.form);
        }
    }

    fn act(&mut self, act: Act) {
        let here = here();
        match act {
            Act::Edit(part) => {
                let page = self.page();
                // Without a connection the page is shown and cannot be changed.
                if page.state == RepliesState::Current {
                    self.edit(&page.form.unwrap(), part);
                }
            }
            Act::Crosses(part) => {
                let before = self.page();
                self.read();
                if before.state == RepliesState::Current {
                    let form = before.form.unwrap();
                    let now = self.page();
                    self.edit(&form, part);
                    if now
                        .form
                        .is_some_and(|now| in_the_form(&now) != in_the_form(&form))
                    {
                        assert_ne!(self.page().revision, now.revision, "the page takes both");
                    }
                }
            }
            Act::End {
                which,
                later,
                crosses,
            } => self.edit_end(which, later, crosses),
            Act::Save => {
                if self.page().state == RepliesState::Current {
                    self.press_save();
                    let step = self.course.save(&here);
                    self.follow(step);
                }
            }
            Act::Write(part) => {
                self.act(Act::Edit(part));
                self.act(Act::Save);
            }
            Act::TurnOff => {
                self.press(Pressed::TurnOff);
                let step = self.course.turn_off(&here);
                self.follow(step);
            }
            Act::Undo => {
                if self.course.kept().before_off.is_some() {
                    self.press(Pressed::Undo);
                    let step = self.course.undo(&here);
                    self.follow(step);
                }
            }
            Act::Discard => {
                self.course.discard();
                self.typed = [const { None }; 4];
                (self.pressed, self.waits) = (None, false);
                assert!(!self.page().changed);
            }
            Act::TryAgain => self.try_again(),
            Act::Open => {
                let step = self.course.opened();
                assert!(self.page().state != RepliesState::Current, "not read yet");
                self.follow(step);
            }
            Act::Ends { way, altered } => self.ends(way, altered),
            Act::Read => self.read(),
            Act::NotRead => self.not_read(),
            Act::Arrives => {
                if let Some(late) = self.late.pop() {
                    self.apply(&late, false);
                    (self.behind, self.undo_to) = (Behind::ALL, None);
                }
            }
            Act::Other(part) => self.meddle(part),
            Act::Offline => {
                self.offline = true;
                self.course.went_offline();
            }
            Act::Online => {
                if std::mem::take(&mut self.offline) {
                    let state = self.page().state;
                    assert!(state != RepliesState::Current, "nobody read it since");
                }
                self.read();
            }
            Act::Removed => {
                if let Some((_, sent, _)) = self.on_its_way.take() {
                    self.apply(&sent, false);
                }
                self.starts_again();
            }
            Act::Quits(way) => {
                self.course.quits();
                (self.pressed, self.waits) = (None, false);
                self.ends(way, false);
                self.starts_again();
            }
        }
        self.settle();
        self.look();
    }

    /// Only what is kept is there.
    fn starts_again(&mut self) {
        (self.pressed, self.waits, self.undo_to) = (None, false, None);
        // What was open before is not known any more: a reading may show what nothing explains.
        self.behind = Behind::ALL;
        self.open = [true; 4];
        self.course = Course::new(false, self.course.kept(), &here());
    }

    fn ends(&mut self, way: Way, altered: bool) {
        let Some((number, sent, pressed)) = self.on_its_way.take() else {
            return;
        };
        let parts = in_the_change(&sent);
        // A text in an answer that says "done" can only be taken for the server's own words.
        let way = match way {
            Way::Ignored
                if self.behind.unseen
                    || sent.inside_reply.is_some()
                    || sent.outside_reply.is_some() =>
            {
                Way::Made
            }
            way => way,
        };
        let ended = match way {
            Way::Made | Way::Ignored => {
                if way == Way::Made {
                    self.apply(&sent, altered);
                }
                if matches!(pressed, Pressed::Save { .. }) {
                    let now = at_the_server(&self.server);
                    for (place, sent) in parts.iter().enumerate() {
                        // "Nobody" is what an organisation that allows no more leaves, and is told on the page.
                        let is_cut = now[place] == Part::Outside(Outside::Nobody)
                            && parts[0].as_ref().is_none_or(|when| *when == now[0]);
                        let is_there =
                            way == Way::Made || is_cut || sent.as_ref() == Some(&now[place]);
                        self.typed[place]
                            .take_if(|typed| is_there && Some(&*typed) == sent.as_ref());
                    }
                }
                Ended::Made(self.known())
            }
            Way::Lost | Way::Vanished | Way::Late => {
                match way {
                    Way::Lost => self.apply(&sent, altered),
                    Way::Late => self.late.push(sent),
                    _ => {}
                }
                for (open, sent) in self.open.iter_mut().zip(&parts) {
                    *open |= sent.is_some();
                }
                Ended::Lost(problem(ProblemReason::NoAnswer))
            }
            Way::Refused => Ended::Refused(problem(ProblemReason::Unexpected)),
            Way::NoConnection => Ended::Refused(problem(ProblemReason::Offline)),
        };
        let step = self.course.ended(number, ended, self.offline, &here());
        if matches!(way, Way::Made | Way::Ignored) {
            self.saw(pressed == Pressed::TurnOff);
        }
        self.settle();
        self.follow(step);
        assert!(
            !self.waits,
            "what was asked for meanwhile goes out: {:?}",
            self.pressed
        );
    }

    fn read(&mut self) {
        // The hub does not read while something is on its way.
        if self.on_its_way.is_some() {
            return;
        }
        let step = self.course.was_read(self.known(), self.offline, &here());
        self.saw(self.pressed == Some(Pressed::TurnOff));
        self.follow(step);
        let page = self.page();
        assert!(
            !page.in_doubt || self.behind.altered,
            "a reading ends the doubt: {:?}",
            self.server
        );
        if page.problem.is_some()
            && let Some(Pressed::Save { form, typed, .. }) = &self.pressed
        {
            let now = &self.seen;
            let is_there = |place: usize| !typed[place] || now[place] == form[place];
            assert!(
                !typed.contains(&true) || !(0..4).all(is_there),
                "it is there"
            );
            let is_like_it = |place: usize| match (&now[place], &form[place]) {
                (Part::Text(_, now), Part::Text(_, wanted)) => now.contains(wanted),
                (now, wanted) => now == wanted,
            };
            assert!(
                !self.rewritten || !(0..4).all(|place| !typed[place] || is_like_it(place)),
                "it was made"
            );
        }
    }

    /// The course was told what the server has.
    fn saw(&mut self, turned_off: bool) {
        let now = at_the_server(&self.server);
        if let Part::When(before) = self.seen[0]
            && before != When::Off
            && now[0] == Part::When(When::Off)
        {
            self.undo_to = (turned_off && !self.behind.altered).then_some(before);
        }
        self.seen = now;
        self.open = [false; 4];
        (self.behind.changed, self.behind.unseen) = (false, false);
        self.follow_dates();
    }

    /// The end that the user did not change is as the server has it.
    fn follow_dates(&mut self) {
        if let (Some(Part::When(typed)), Part::When(seen @ When::Dates(..))) =
            (&mut self.typed[0], &self.seen[0])
            && matches!(typed, When::Dates(..))
        {
            *typed = seen.with(*typed, self.ends);
        }
    }

    /// What was typed is no change any more once it is known that the server has it.
    fn settle(&mut self) {
        let open = self.may_be_changed();
        for place in (0..4).filter(|place| !open[*place]) {
            self.typed[place].take_if(|typed| *typed == self.seen[place]);
        }
        match (&self.typed[0], &self.seen[0]) {
            (None, _) => self.ends = [false; 2],
            (Some(Part::When(typed)), Part::When(seen)) if !open[0] => {
                let differs = typed.differs(*seen);
                self.ends = [0, 1].map(|end| self.ends[end] && differs[end]);
            }
            _ => {}
        }
    }

    /// What the server may have in another way than it was seen, by a change that was sent.
    fn may_be_changed(&self) -> [bool; 4] {
        let mut open = self.open;
        if let Some((_, sent, _)) = &self.on_its_way {
            for (open, sent) in open.iter_mut().zip(in_the_change(sent)) {
                *open |= sent.is_some();
            }
        }
        open
    }

    /// Does what the hub does.
    fn follow(&mut self, step: Step) {
        let is_on = self.server.period != ReplyPeriod::Off;
        for said in &step.said {
            if self.behind.changed {
                continue;
            }
            match said {
                Said::TurnedOff => assert!(!is_on, "it said off"),
                Said::TurnOffFailed(_) => assert!(is_on, "it said on"),
                Said::UndoFailed(_) => assert!(!is_on, "it said still off"),
                Said::Unsure { .. } => assert!(self.page().in_doubt),
            }
        }
        let Some((number, change)) = step.send else {
            return;
        };
        assert!(self.on_its_way.is_none(), "one at a time");
        assert!(self.waits, "nobody asked for it");
        let pressed = self.pressed.clone().expect("nobody wants it any more");
        let sent = in_the_change(&change);
        match &pressed {
            Pressed::Save { form, typed, open } => {
                let nothing = !typed.contains(&true) && !open.contains(&true);
                for place in 0..4 {
                    match &sent[place] {
                        Some(part) => {
                            assert_eq!(*part, form[place], "as it was on the page");
                            assert!(
                                typed[place] || open[place] || (nothing && place == 0),
                                "the user did not change it: {part:?}"
                            );
                        }
                        None => assert!(!typed[place], "left out: {:?}", form[place]),
                    }
                }
            }
            Pressed::TurnOff => {
                assert_eq!(sent, [Some(Part::When(When::Off)), None, None, None]);
            }
            Pressed::Undo => {
                let [Some(Part::When(when)), None, None, None] = sent else {
                    panic!("more than whether they go out: {sent:?}");
                };
                assert_ne!(when, When::Off);
                assert!(self.undo_to.is_none_or(|before| before == when), "{when:?}");
            }
        }
        (self.waits, self.behind.altered, self.rewritten) = (false, self.behind.unseen, false);
        self.on_its_way = Some((number, change, pressed));
    }

    /// What holds at every moment.
    fn look(&self) {
        let page = self.page();
        assert!(!page.saving || self.on_its_way.is_some());
        let kept = self.course.kept().draft;
        let draft = kept.map(|draft| in_the_form(&draft.form));
        let form = page.form.as_ref().map(in_the_form);
        for (place, typed) in self.typed.iter().enumerate() {
            let Some(typed) = typed else { continue };
            assert!(page.changed, "typed and not saved: {typed:?}");
            let kept = draft.as_ref().expect("it is kept");
            assert_eq!(kept[place], *typed, "it is kept");
            assert!(form.as_ref().is_none_or(|form| form[place] == *typed));
        }
        let claims = page.state == RepliesState::Current
            && !page.in_doubt
            && self.on_its_way.is_none()
            && !self.behind.changed;
        if claims {
            let server = at_the_server(&self.server);
            assert_eq!(Part::When(When::told(&page.on)), server[0], "on or off");
            let form = form.expect("a form");
            for place in 0..4 {
                if self.typed[place].is_none() {
                    assert_eq!(form[place], server[place], "nobody typed it");
                }
            }
            if self.typed.iter().all(Option::is_none) {
                assert!(!page.changed, "nothing was typed");
            }
        }
    }
}

fn run(acts: impl IntoIterator<Item = Act>) -> World {
    let mut world = World::new();
    for act in acts {
        world.act(act);
    }
    world
}

const fn ends(way: Way) -> Act {
    Act::Ends {
        way,
        altered: false,
    }
}

fn text(text: usize) -> Part {
    Part::Text(0, TEXTS[text].to_owned())
}

fn first_text(world: &World) -> Part {
    let [_, _, text, _] = in_the_form(&world.page().form.unwrap());
    text
}

const ON: Part = Part::When(When::Always);

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn whatever_happens_the_page_is_honest_and_only_the_last_wish_goes_out(
        acts in prop::collection::vec(acts(), 1..40),
    ) {
        let mut world = run(acts);
        // In the end the connection is there, and everything has an end.
        world.act(ends(Way::Made));
        world.act(ends(Way::Made));
        world.act(Act::Online);
        world.act(Act::Read);
        prop_assert!(!world.page().saving);
        prop_assert!(world.page().state == RepliesState::Current);
    }
}

#[test]
fn discard_ends_a_save_that_waits() {
    let acts = [Act::Write(text(1)), Act::Write(text(2)), Act::Discard];
    let mut world = run(acts);
    world.act(ends(Way::Made));
    assert!(world.on_its_way.is_none());
    assert_eq!(at_the_server(&world.server)[2], text(1));
}

#[test]
fn a_text_put_back_over_what_another_device_wrote_is_sent() {
    let mut world = run([
        Act::Save,
        Act::Write(ON),
        Act::Other(text(1)),
        ends(Way::Made),
        // The page shows the other device's text by now; the one before it is typed again.
        Act::Write(text(0)),
    ]);
    world.act(ends(Way::Made));
    assert!(
        world.on_its_way.is_some(),
        "it goes out after the one before"
    );
    world.act(ends(Way::Made));
    assert_eq!(at_the_server(&world.server)[2], text(0));
}

#[test]
fn an_old_text_saved_after_a_lost_one_is_not_called_saved() {
    let mut world = run([
        Act::Write(text(1)),
        ends(Way::Lost),
        Act::Write(text(0)),
        ends(Way::Vanished),
    ]);
    assert!(world.page().in_doubt);
    world.act(Act::Read);
    let page = world.page();
    assert!(page.problem.is_some() && page.changed && !page.in_doubt);
    assert_eq!(first_text(&world), text(0));
}

#[test]
fn turning_off_and_on_again_leaves_what_another_device_wrote() {
    let mut world = run([Act::Write(ON), ends(Way::Made), Act::Other(text(3))]);
    world.act(Act::TurnOff);
    world.act(ends(Way::Made));
    assert_eq!(at_the_server(&world.server)[2], text(3));
    world.act(Act::Undo);
    world.act(ends(Way::Made));
    assert_eq!(
        at_the_server(&world.server)[..3],
        [ON, Part::Outside(Outside::Anyone), text(3)]
    );
}

#[test]
fn a_save_leaves_what_another_device_wrote_and_the_page_shows_it() {
    let other = Part::Outside(Outside::Nobody);
    let mut world = run([Act::Edit(text(1)), Act::Other(other.clone()), Act::Read]);
    // It came while the user was typing.
    let form = in_the_form(&world.page().form.unwrap());
    assert_eq!((&form[1], &form[2]), (&other, &text(1)));
    world.act(Act::Save);
    world.act(ends(Way::Made));
    let server = at_the_server(&world.server);
    assert_eq!((&server[1], &server[2]), (&other, &text(1)));
}

#[test]
fn what_an_earlier_version_kept_is_all_a_change_until_it_is_compared() {
    let world = run([Act::Edit(text(1))]);
    let mut kept = world.course.kept();
    let form = kept.draft.take().unwrap().form;
    let written = serde_json::to_string(&form).unwrap();
    let draft: Draft = serde_json::from_str(&written).unwrap();
    assert_eq!(draft.touched, Parts::ALL);
    kept.draft = Some(draft);
    let mut course = Course::new(false, kept, &here());
    let _ = course.was_read(world.known(), false, &here());
    let draft = course.kept().draft.unwrap();
    let again: Draft = serde_json::from_str(&serde_json::to_string(&draft).unwrap()).unwrap();
    assert_eq!(again.touched.texts, [true, false]);
    assert!(!again.touched.has_period() && !again.touched.outside);
}

/// Found by the property test (2026-12-23). "Nobody" is also what an organisation leaves of an audience; this one
/// is another device's, for the change was not made.
#[test]
fn an_audience_that_was_not_taken_is_not_called_saved_when_another_device_chooses_nobody() {
    let (contacts, nobody) = (Outside::Contacts, Outside::Nobody);
    for way in [Way::Ignored, Way::Refused] {
        let mut world = run([Act::Write(Part::Outside(contacts)), ends(way)]);
        world.act(Act::Other(Part::Outside(nobody)));
        world.act(Act::Read);
        let page = world.page();
        assert!(page.changed && page.problem.is_some(), "{way:?}");
        assert!(!page.outside_refused, "{way:?}");
        assert_eq!(page.form.unwrap().outside, contacts, "{way:?}");
    }
    // Without an answer nobody can tell the two apart: it is not called saved, and no organisation is blamed.
    let mut world = run([Act::Write(Part::Outside(contacts)), ends(Way::Lost)]);
    world.act(Act::Other(Part::Outside(nobody)));
    world.act(Act::Read);
    let page = world.page();
    assert!(page.changed && page.in_doubt && !page.outside_refused);
    // Seen not to be made, and long enough ago to be over.
    let mut world = run([Act::Write(Part::Outside(contacts)), ends(Way::Vanished)]);
    world.act(Act::Read);
    world.act(Act::Read);
    world.act(Act::Other(Part::Outside(nobody)));
    world.act(Act::Read);
    let page = world.page();
    assert!(page.changed && page.problem.is_some() && !page.outside_refused);
}

#[test]
fn a_change_that_crosses_a_reading_leaves_what_another_device_wrote() {
    let mut world = run([Act::Other(text(3))]);
    world.act(Act::Crosses(ON));
    let form = in_the_form(&world.page().form.unwrap());
    assert_eq!((&form[0], &form[2]), (&ON, &text(3)));
    world.act(Act::Save);
    world.act(ends(Way::Made));
    let server = at_the_server(&world.server);
    assert_eq!((&server[0], &server[2]), (&ON, &text(3)));
}

#[test]
fn a_start_that_crosses_another_devices_end_leaves_it() {
    let dates = |from, until| Part::When(When::Dates(from, until));
    let at_first =
        |acts: Vec<Act>| run([Act::Other(dates(0, 2)), Act::Read].into_iter().chain(acts));
    let mut world = at_first(vec![Act::Other(dates(0, 3)), Act::Crosses(dates(1, 2))]);
    assert_eq!(in_the_form(&world.page().form.unwrap())[0], dates(1, 3));
    world.act(Act::Save);
    world.act(ends(Way::Made));
    assert_eq!(at_the_server(&world.server)[0], dates(1, 3));
    // Nor does one that was changed before and is not saved yet bring the old one back.
    let world = at_first(vec![
        Act::Edit(dates(1, 2)),
        Act::Other(dates(0, 3)),
        Act::Read,
    ]);
    assert_eq!(in_the_form(&world.page().form.unwrap())[0], dates(1, 3));
    // Somebody turned them off: what the user chose stays whole, and the page is not told anew at every reading.
    let mut world = at_first(vec![
        Act::Edit(dates(1, 2)),
        Act::Other(Part::When(When::Off)),
        Act::Read,
    ]);
    let page = world.page();
    world.act(Act::Other(text(3)));
    world.act(Act::Read);
    world.act(Act::Read);
    assert_eq!(in_the_form(&world.page().form.unwrap())[0], dates(1, 2));
    assert_eq!(world.page().revision, page.revision + 1, "for the text");
}

#[test]
fn what_is_typed_into_a_text_that_is_far_too_long_is_kept() {
    let mut world = run([]);
    let mut before = world.page().form.unwrap();
    for end in ["b", "bc"] {
        let mut form = before.clone();
        form.organisation = "a".repeat(my_mail_compose::MAX_EDITOR_BYTES) + end;
        world.course.edit(&before, form.clone());
        assert!(world.page().form.unwrap() == form, "{end}");
        before = form;
    }
}

/// Found by the property test (2026-12-23): "Nobody" is one unanswered change's and "off" another's.
#[test]
fn two_changes_without_an_answer_explain_together_what_is_there() {
    let outside = |outside| Act::Edit(Part::Outside(outside));
    let mut world = run([
        Act::Edit(ON),
        outside(Outside::Nobody),
        Act::Save,
        ends(Way::Lost),
        Act::TurnOff,
        ends(Way::Lost),
        outside(Outside::Contacts),
        Act::Edit(Part::When(When::Off)),
        Act::Save,
        ends(Way::Vanished),
    ]);
    world.act(Act::Read);
    let page = world.page();
    assert!(!page.in_doubt && page.changed && page.problem.is_some());
}

/// Found by the property test (2026-12-23): the dates are those of a save without an answer.
#[test]
fn an_undo_that_finds_them_on_with_other_dates_does_not_say_still_off() {
    let mut world = run([
        Act::Write(ON),
        ends(Way::Made),
        Act::TurnOff,
        ends(Way::Made),
        Act::Write(Part::When(When::Dates(0, 2))),
        ends(Way::Lost),
        Act::Undo,
    ]);
    let (number, ..) = world.on_its_way.take().unwrap();
    let ended = Ended::Made(world.known());
    let step = world.course.ended(number, ended, false, &here());
    assert_eq!(step.said, []);
    assert!(matches!(world.page().on, RepliesOn::Scheduled { .. }));
}

/// The editor compares letters: a text in the server's own HTML would be loaded again, and the caret lost.
#[test]
fn a_text_that_says_the_same_stays_as_the_editor_has_it() {
    let mut world = run([Act::Write(text(1))]);
    let before = world.page();
    world.act(ends(Way::Made));
    world.server.inside_reply = format!("<html><body><p>{}</p></body></html>\r\n", TEXTS[1]);
    world.act(Act::Other(Part::Outside(Outside::Nobody)));
    world.act(Act::Read);
    let now = world.page();
    assert_ne!(now.revision, before.revision, "the audience is another one");
    let text = |page: RepliesPage| page.form.unwrap().organisation;
    assert_eq!(text(now), text(before));
}

#[test]
fn done_with_another_state_is_not_turned_off() {
    let mut world = run([Act::Write(ON), ends(Way::Made), Act::TurnOff]);
    let (number, ..) = world.on_its_way.take().unwrap();
    let step = world
        .course
        .ended(number, Ended::Made(world.known()), false, &here());
    assert!(
        matches!(step.said[..], [Said::TurnOffFailed(_)]),
        "{:?}",
        step.said
    );
    assert!(step.read, "it may be an old answer");
    assert_ne!(world.page().on, RepliesOn::Off);
}

#[test]
fn an_answer_from_before_the_connection_went_is_not_current() {
    let mut world = run([Act::Offline]);
    let _ = world.course.was_read(world.known(), true, &here());
    assert!(matches!(world.page().state, RepliesState::AsOf { .. }));
    world.offline = false;
    assert_eq!(world.page().state, RepliesState::Loading);
    let _ = world.course.was_read(world.known(), false, &here());
    assert_eq!(world.page().state, RepliesState::Current);
}

#[test]
fn what_waits_when_my_mail_quits_is_not_sent_and_its_text_is_kept() {
    let mut world = run([Act::Write(text(1)), Act::Write(text(2))]);
    world.act(Act::Quits(Way::Made));
    assert!(world.on_its_way.is_none());
    world.act(Act::Read);
    assert!(world.page().changed);
    assert_eq!(first_text(&world), text(2));
}

#[test]
fn a_step_that_broke_off_leaves_a_doubt_and_no_endless_wait() {
    let mut world = run([Act::Write(text(1))]);
    let step = world.course.stumbled(unexpected("Broke."));
    assert_eq!(step.said, []);
    let page = world.page();
    assert!(!page.saving && page.in_doubt && page.changed);
    assert!(matches!(page.state, RepliesState::Unavailable(_)));
    let _ = world.course.was_read(world.known(), false, &here());
    let page = world.page();
    assert!(page.problem.is_some() && !page.in_doubt);
}

#[test]
fn what_waited_for_a_step_that_broke_off_was_not_sent() {
    let mut world = run([Act::Write(text(1)), Act::Write(text(2))]);
    let _ = world.course.stumbled(unexpected("Broke."));
    let _ = world.course.was_read(world.known(), false, &here());
    let page = world.page();
    assert!(page.problem.is_some() && page.changed && !page.in_doubt && !page.saving);
    assert!(world.course.try_again(&here()).send.is_some());

    let mut world = run([
        Act::Write(ON),
        ends(Way::Made),
        Act::Write(text(1)),
        Act::TurnOff,
    ]);
    let step = world.course.stumbled(unexpected("Broke."));
    assert!(matches!(step.said[..], [Said::TurnOffFailed(_)]));
    let _ = world.course.was_read(world.known(), false, &here());
    assert!(!world.page().in_doubt);
}
