//! What can happen to a mail, whatever server it is at: the steps, how they are put together by chance, and the runs
//! that went wrong once. A run begins with a mail the server has, mostly, and is made of [`scene`]s: a few steps
//! that belong together, since what matters happens around Send and around single requests, where chance alone
//! hardly ever strikes.

use proptest::prelude::*;

use super::support::Act;
use super::world::{Moment, Wrong};

/// Something that happens. The numbers pick among what there is.
#[derive(Debug, Clone)]
pub(super) enum Step {
    /// The user types a word; the editor says so and gives it when it is asked.
    Type,
    /// The clock asks for the text, or the interface gives it by itself.
    Give,
    /// The mail is addressed to one more.
    Address,
    Attach,
    RemoveFile(u8),
    Send,
    Close,
    Discard,
    UndoDiscard,
    /// The same, and my-mail is killed, or quits, when that is done and nobody has heard it.
    UndoUnheard(bool),
    /// However long it takes, a mail is open; there is a draft of it; or its window is closed.
    UntilOpened,
    UntilKept,
    UntilClosed,
    /// The mail is opened again: from this computer, from the list, or both at once.
    Open(u8),
    TakeBack,
    /// The buttons of the outbox, each only where the interface shows it.
    SendWithoutFiles,
    SendAgain,
    DeleteUnsent,
    /// From is changed to the other account.
    SetAccount,
    /// The other version is thrown away.
    KeepThis,
    /// The editor gives no text for now, though it is asked.
    Mute,
    /// The user turns to the other mail, or begins one.
    Turn,
    /// The next mail answers this message, or forwards it.
    Answer(bool),
    /// Another device does something to one of the drafts there.
    There(Act, u8),
    /// The same to the draft of the next such request: before it is answered, or right after.
    Around(Moment, bool, Act),
    Offline,
    Online,
    /// The first account is removed, or is back.
    AccountGoes,
    AccountIsBack,
    /// The next such request goes wrong.
    Trouble(Moment, Wrong),
    /// Once the first was answered, the next of the second kind goes wrong, however often it is asked for.
    TroubleAfter(Moment, Moment, Wrong),
    /// The requests like this take long.
    Slow(Moment),
    /// Each token does.
    SlowTokens,
    /// The time to undo a sending: none, or a moment.
    UndoTime(bool),
    Quit,
    Kill,
    /// This many milliseconds pass.
    Run(u8),
    /// It waits until the server has the mail.
    Saved,
    /// "Send without the files" while the disk takes nothing about files and the outbox. Then my-mail ends or
    /// not, and the disk has room again: before that, or only after it.
    WithoutFilesFull(Option<End>, bool),
    /// What the server has of the mail takes long to be looked at.
    SlowCopy,
    /// A first mail this computer has no room for is kept with Microsoft alone, and another device does something
    /// to that copy. Then it is thrown away, or there is room again.
    PastStore(Act, bool),
    /// The next two times a message is put in the outbox, the disk stands still for longer than [`LAST_MOMENT`].
    SlowOutbox,
    /// The next conversation with an outgoing server ends at one of its steps before the whole message is there.
    Cut(u8),
    /// The servers keep copies of what is sent, or not.
    Keeps(u8),
    /// The disk takes one of the notes about a mail that goes through an outgoing server no more, until there is room.
    Full(u8),
    Room,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum End {
    Quit,
    Kill,
}

const MOMENTS: [Moment; 8] = [
    Moment::Write,
    Moment::Make,
    Moment::Send,
    Moment::Bin,
    Moment::Files,
    Moment::Look,
    Moment::TakeOut,
    Moment::Copy,
];

fn moment() -> impl Strategy<Value = Moment> {
    proptest::sample::select(MOMENTS.as_slice())
}

fn act() -> impl Strategy<Value = Act> {
    prop_oneof![
        5 => Just(Act::Text),
        2 => Just(Act::Person),
        2 => Just(Act::File),
        3 => Just(Act::Alike),
        3 => Just(Act::Sent),
        2 => Just(Act::TextAndSent),
        1 => Just(Act::Deleted),
    ]
}

fn trouble() -> impl Strategy<Value = Wrong> {
    proptest::sample::select(vec![
        Wrong::Lost,
        Wrong::NotDone,
        Wrong::Late,
        Wrong::Busy,
        Wrong::Conflict,
    ])
}

fn step() -> impl Strategy<Value = Step> {
    let n = any::<u8>;
    prop_oneof![
        8 => Just(Step::Type),
        2 => Just(Step::Give),
        2 => Just(Step::Address),
        3 => Just(Step::Attach),
        1 => n().prop_map(Step::RemoveFile),
        6 => Just(Step::Send),
        3 => Just(Step::Close),
        2 => Just(Step::Discard),
        1 => Just(Step::UndoDiscard),
        5 => n().prop_map(Step::Open),
        2 => Just(Step::TakeBack),
        1 => Just(Step::SendWithoutFiles),
        1 => Just(Step::SendAgain),
        1 => Just(Step::DeleteUnsent),
        2 => Just(Step::SetAccount),
        1 => Just(Step::KeepThis),
        1 => Just(Step::Mute),
        2 => Just(Step::Turn),
        1 => any::<bool>().prop_map(Step::Answer),
        7 => (act(), n()).prop_map(|(act, which)| Step::There(act, which)),
        1 => Just(Step::Offline),
        2 => Just(Step::Online),
        1 => Just(Step::AccountGoes),
        2 => Just(Step::AccountIsBack),
        3 => (moment(), trouble()).prop_map(|(what, how)| Step::Trouble(what, how)),
        2 => moment().prop_map(Step::Slow),
        1 => Just(Step::SlowTokens),
        1 => any::<bool>().prop_map(Step::UndoTime),
        2 => n().prop_map(Step::Keeps),
        1 => Just(Step::Quit),
        1 => Just(Step::Kill),
        9 => (0_u8..60).prop_map(Step::Run),
    ]
}

fn end() -> impl Strategy<Value = Option<End>> {
    prop_oneof![Just(None), Just(Some(End::Quit)), Just(Some(End::Kill))]
}

/// Steps that belong together.
#[allow(clippy::too_many_lines, reason = "one scene after the other")]
fn scene() -> impl Strategy<Value = Vec<Step>> {
    // Mostly in the middle of it, and sometimes until it is done.
    let pause = || prop_oneof![3 => 0_u8..60, 1 => Just(250)].prop_map(Step::Run);
    // What makes the mail go on its way: to the server, or out.
    let going = || {
        prop_oneof![
            3 => Just(vec![Step::Send]),
            1 => Just(vec![Step::Type, Step::Send]),
            1 => Just(vec![Step::Type, Step::Give]),
            1 => Just(vec![Step::Attach]),
            1 => Just(vec![Step::Attach, Step::Send]),
            1 => Just(vec![Step::Discard]),
        ]
    };
    let whole = |steps: Vec<Vec<Step>>| steps.into_iter().flatten().collect::<Vec<_>>();
    prop_oneof![
        12 => step().prop_map(|step| vec![step]),
        // Another device is busy right around one of the requests.
        3 => (moment(), any::<bool>(), act(), going(), pause()).prop_map(
            move |(what, is_after, act, going, pause)| {
                whole(vec![vec![Step::Around(what, is_after, act)], going, vec![pause]])
            }
        ),
        // A request goes wrong, and another device is busy before it is asked for again.
        3 => (moment(), trouble(), act(), going(), pause()).prop_map(
            move |(what, how, act, going, pause)| {
                let first = vec![Step::Trouble(what, how), Step::Around(what, true, act)];
                whole(vec![first, going, vec![pause]])
            }
        ),
        // The same when it is a later one that goes wrong.
        2 => (moment(), any::<bool>(), act(), moment(), trouble(), going(), pause()).prop_map(
            move |(what, is_after, act, next, how, going, pause)| {
                let first = vec![
                    Step::Around(what, is_after, act),
                    Step::TroubleAfter(what, next, how),
                ];
                whole(vec![first, going, vec![pause]])
            }
        ),
        // It waits to go out, and another device is busy meanwhile.
        2 => (any::<bool>(), act(), pause(), pause()).prop_map(|(is_undo, act, first, then)| {
            let (stop, go_on) = if is_undo {
                (Step::UndoTime(true), Step::UndoTime(false))
            } else {
                (Step::Offline, Step::Online)
            };
            vec![stop, Step::Send, first, Step::There(act, 0), go_on, then]
        }),
        // my-mail ends while Send still waits for a file, or for the text.
        1 => (any::<bool>(), 0_u8..8, any::<bool>()).prop_map(|(is_file, pause, is_kill)| {
            let end = if is_kill { Step::Kill } else { Step::Quit };
            let mut steps = vec![Step::Type, Step::Give, Step::Send, Step::Run(pause), end];
            if is_file {
                steps.insert(2, Step::Attach);
            }
            steps
        }),
        // An upload arrives after all once it was sent again, and another device is busy when one of the two is
        // taken out.
        1 => (any::<bool>(), act(), prop_oneof![1 => pause(), 2 => Just(Step::Run(250))]).prop_map(|(is_after, act, pause)| {
            vec![
                Step::Trouble(Moment::Files, Wrong::Late),
                Step::Around(Moment::TakeOut, is_after, act),
                Step::Attach,
                Step::Send,
                pause,
            ]
        }),
        // Ours becomes a draft of its own, and the request that makes it goes wrong.
        1 => (act(), trouble(), pause()).prop_map(|(act, how, pause)| {
            vec![
                Step::There(act, 0),
                Step::Trouble(Moment::Make, how),
                Step::Type,
                Step::Send,
                pause,
            ]
        }),
        // Nobody knows whether it was sent, and another device sends it or changes it.
        1 => (trouble(), act(), pause()).prop_map(|(how, act, pause)| {
            vec![
                Step::Trouble(Moment::Send, how),
                Step::Around(Moment::Send, true, act),
                Step::Send,
                pause,
            ]
        }),
        // Its files go up, or one is refused, and it is to go without them; perhaps after a restart.
        2 => (any::<bool>(), 0_u8..3, 0_u8..60, any::<bool>(), pause()).prop_map(
            |(is_refused, more, first, is_quit, then)| {
                let trouble = if is_refused {
                    Step::Trouble(Moment::Upload, Wrong::Refused)
                } else {
                    Step::Slow(Moment::Files)
                };
                let mut steps = vec![trouble, Step::Attach];
                steps.extend(std::iter::repeat_n(Step::Attach, more.into()));
                steps.extend([Step::Send, Step::Run(first)]);
                if is_quit {
                    steps.extend([Step::Quit, Step::Run(30)]);
                }
                steps.extend([Step::SendWithoutFiles, then]);
                steps
            }
        ),
        // The same while nothing of it can be written down.
        2 => (0_u8..3, 0_u8..60, any::<bool>(), end(), any::<bool>(), pause()).prop_map(
            |(more, first, is_later, end, has_room, then)| {
                let mut steps = vec![Step::Slow(Moment::Files), Step::Attach];
                steps.extend(std::iter::repeat_n(Step::Attach, more.into()));
                steps.extend([Step::Send, Step::Run(first)]);
                steps.extend([Step::WithoutFilesFull(end, has_room), then]);
                if is_later {
                    // Much later, when the disk is long as it was.
                    steps.extend([Step::Run(250), Step::Quit, Step::Run(60)]);
                }
                steps
            }
        ),
        // Another device was busy with it before From is changed, and that is found out late, or only after a
        // restart.
        3 => (act(), end(), pause()).prop_map(|(act, end, pause)| {
            let mut steps = vec![Step::There(act, 0)];
            match end {
                None => steps.extend([Step::SlowCopy, Step::SetAccount, Step::Send]),
                Some(end) => steps.extend([
                    Step::Offline,
                    Step::SetAccount,
                    Step::Send,
                    Step::Run(30),
                    match end {
                        End::Quit => Step::Quit,
                        End::Kill => Step::Kill,
                    },
                    Step::Slow(Moment::Make),
                    Step::Online,
                ]),
            }
            steps.push(pause);
            steps
        }),
        // Something is done to the mail while it is put in the outbox, by a disk that stands still.
        1 => (0_u8..6, pause(), pause()).prop_map(|(what, first, then)| {
            let what = match what {
                0 => Step::Discard,
                1 => Step::SetAccount,
                2 => Step::Attach,
                3 => Step::Quit,
                _ => Step::Type,
            };
            let (slow, give) = (Step::SlowOutbox, Step::Give);
            vec![slow, Step::Type, Step::Send, first, what, give, then]
        }),
        // It waits, another device is busy, and it is deleted from the outbox.
        1 => (any::<bool>(), act(), pause(), any::<bool>()).prop_map(
            |(is_undo, act, pause, is_taken_back)| {
                let (stop, go_on) = if is_undo {
                    (Step::UndoTime(true), Step::UndoTime(false))
                } else {
                    (Step::Offline, Step::Online)
                };
                let mut steps = vec![stop, Step::Send, Step::There(act, 0), Step::DeleteUnsent];
                if is_taken_back {
                    steps.push(Step::UndoDiscard);
                }
                steps.extend([go_on, pause]);
                steps
            }
        ),
        // Nobody knows whether it was sent, or it was refused, and the user decides.
        1 => (prop_oneof![trouble(), Just(Wrong::Refused)], any::<bool>(), pause()).prop_map(
            |(how, is_again, pause)| {
                let button = if is_again {
                    Step::SendAgain
                } else {
                    Step::DeleteUnsent
                };
                vec![
                    Step::Trouble(Moment::Send, how),
                    Step::Send,
                    Step::Run(250),
                    button,
                    pause,
                ]
            }
        ),
        // An outgoing server hangs up before it has the mail.
        2 => (any::<u8>(), any::<bool>(), going(), pause()).prop_map(|(at, is_twice, going, pause)| {
            let cuts = std::iter::repeat_n(Step::Cut(at), if is_twice { 2 } else { 1 });
            cuts.chain(going).chain([pause]).collect()
        }),
        // It cannot be written down how a sending goes, and perhaps my-mail ends before that is mended.
        2 => (any::<u8>(), end(), proptest::option::of(trouble()), pause(), pause()).prop_map(
            |(what, end, how, first, then)| {
                let trouble = how.map(|how| Step::Trouble(Moment::Send, how));
                let end = end.map(|end| match end {
                    End::Quit => Step::Quit,
                    End::Kill => Step::Kill,
                });
                let mut steps = Vec::from_iter(trouble);
                steps.extend([Step::Full(what), Step::Type, Step::Send, first]);
                steps.extend(end);
                steps.extend([Step::Room, then]);
                steps
            }
        ),
        // From is changed while it is being saved.
        2 => (moment(), trouble(), 0_u8..60, any::<bool>(), pause()).prop_map(
            |(what, how, first, is_sent, then)| {
                let mut steps = vec![
                    Step::Trouble(what, how),
                    Step::Type,
                    Step::Give,
                    Step::Run(first),
                    Step::SetAccount,
                ];
                if is_sent {
                    steps.push(Step::Send);
                }
                steps.push(then);
                steps
            }
        ),
        // It is opened again in two ways at once, while it goes to the server.
        1 => (0_u8..60, any::<bool>()).prop_map(|(pause, is_attached)| {
            let mut steps = vec![Step::Type, Step::Close, Step::Run(pause), Step::Open(4)];
            if is_attached {
                steps.insert(1, Step::Attach);
            }
            steps
        }),
    ]
}

/// A mail the server has, mostly, and what happens then.
pub(super) fn story() -> impl Strategy<Value = Vec<Step>> {
    let start = prop_oneof![
        1 => Just(vec![]),
        2 => Just(vec![Step::Type, Step::Saved]),
        1 => Just(vec![Step::Type, Step::Attach, Step::Saved]),
        1 => any::<bool>().prop_map(|all| vec![Step::Answer(all), Step::Type, Step::Saved]),
        1 => (act(), any::<bool>()).prop_map(|(act, is_discarded)| {
            vec![Step::PastStore(act, is_discarded)]
        }),
    ];
    (start, proptest::collection::vec(scene(), 1..14)).prop_map(|(start, scenes)| {
        let scenes = scenes.into_iter().flatten();
        start.into_iter().chain(scenes).collect()
    })
}

/// A story in which my-mail reaches nobody: the steps that need no server.
pub(super) fn story_here() -> impl Strategy<Value = Vec<Step>> {
    let n = any::<u8>;
    let step = prop_oneof![
        8 => Just(vec![Step::Type]),
        2 => Just(vec![Step::Give]),
        2 => Just(vec![Step::Address]),
        3 => Just(vec![Step::Attach]),
        1 => n().prop_map(|which| vec![Step::RemoveFile(which)]),
        6 => Just(vec![Step::Send]),
        4 => Just(vec![Step::Type, Step::Attach, Step::Send, Step::Run(60)]),
        2 => Just(vec![Step::Close]),
        2 => Just(vec![Step::Discard]),
        2 => Just(vec![Step::UndoDiscard]),
        3 => n().prop_map(|how| vec![Step::Open(how)]),
        3 => Just(vec![Step::TakeBack]),
        2 => Just(vec![Step::SendWithoutFiles]),
        2 => Just(vec![Step::DeleteUnsent]),
        2 => Just(vec![Step::SetAccount]),
        1 => Just(vec![Step::Mute]),
        2 => Just(vec![Step::Turn]),
        2 => any::<bool>().prop_map(|is_long| vec![Step::UndoTime(is_long)]),
        2 => Just(vec![Step::Quit]),
        3 => Just(vec![Step::Kill]),
        1 => (end(), any::<bool>()).prop_map(|(end, room)| vec![Step::WithoutFilesFull(end, room)]),
        9 => (0_u8..60).prop_map(|millis| vec![Step::Run(millis)]),
    ];
    proptest::collection::vec(step, 1..24).prop_map(|steps| steps.into_iter().flatten().collect())
}

/// What went wrong once without a connection.
pub(super) fn cases_here() -> Vec<Vec<Step>> {
    use Step::{
        Attach, Discard, Kill, Quit, Run, Send, TakeBack, Type, UndoTime, UndoUnheard, UntilClosed,
        UntilKept, UntilOpened,
    };
    vec![
        // It ends while Send can still be undone, and at the next start nothing has to be written down.
        vec![UndoTime(true), Type, Attach, Send, Run(60), Kill],
        vec![UndoTime(true), Type, Attach, Send, Quit],
        // It ends before it hears that the mail is taken back.
        vec![Type, Attach, Send, Run(60), TakeBack, Kill],
        // It ends before it is heard that a mail is not thrown away after all.
        vec![
            UntilOpened,
            Type,
            Attach,
            UntilKept,
            Discard,
            UntilClosed,
            UndoUnheard(true),
        ],
        vec![
            UntilOpened,
            Type,
            Attach,
            UntilKept,
            Discard,
            UntilClosed,
            UndoUnheard(false),
        ],
    ]
}

/// What went wrong once, as the steps that showed it.
#[allow(clippy::too_many_lines, reason = "one case after the other")]
pub(super) fn cases() -> Vec<Vec<Step>> {
    use Act::{Alike, Deleted, File, Person, Sent, Text, TextAndSent};
    use Step::{
        AccountGoes, AccountIsBack, Answer, Around, Attach, Close, DeleteUnsent, Discard, Give,
        KeepThis, Kill, Mute, Offline, Online, Open, PastStore, Quit, RemoveFile, Run, Saved, Send,
        SendAgain, SendWithoutFiles, SetAccount, Slow, SlowCopy, SlowOutbox, SlowTokens, TakeBack,
        There, Trouble, TroubleAfter, Type, UndoTime,
    };
    vec![
        // The draft goes to another account while its first copy there is made, and another device writes in both.
        vec![
            Around(Moment::Make, true, Text),
            Send,
            Run(9),
            Trouble(Moment::Send, Wrong::NotDone),
            Type,
            Give,
            Run(45),
            SetAccount,
            Run(7),
            Around(Moment::Write, true, Text),
            Type,
            Send,
            Run(24),
        ],
        // Two mails are on their way at once when the sending of one has no answer, and another device deletes the draft of the other.
        vec![
            Answer(true),
            Type,
            Saved,
            Run(37),
            UndoTime(true),
            Send,
            Run(52),
            There(TextAndSent, 0),
            UndoTime(false),
            Run(250),
            Around(Moment::Write, true, Text),
            TroubleAfter(Moment::Write, Moment::Files, Wrong::Busy),
            Type,
            Give,
            Run(43),
            There(TextAndSent, 0),
            Trouble(Moment::Make, Wrong::NotDone),
            Type,
            Send,
            Run(250),
            Trouble(Moment::Send, Wrong::NotDone),
            SlowTokens,
            Type,
            Send,
            Run(16),
            Type,
            Trouble(Moment::Upload, Wrong::Refused),
            Attach,
            Attach,
            Send,
            Run(7),
            Quit,
            Run(30),
            SendWithoutFiles,
            Run(12),
            There(Deleted, 13),
            Trouble(Moment::Files, Wrong::Late),
            Around(Moment::Files, true, Alike),
            Type,
            Give,
            Run(35),
            Kill,
            Send,
        ],
        // The answer to a new draft is lost, and another device writes in it before anybody here could look for it.
        vec![
            Slow(Moment::Bin),
            Trouble(Moment::Make, Wrong::Lost),
            Around(Moment::Make, true, Text),
            Send,
            Run(45),
            Trouble(Moment::Write, Wrong::Lost),
            Around(Moment::Write, true, Text),
            Type,
            Give,
            Run(59),
        ],
        vec![Type, Quit, Open(4), Quit, Open(73)],
        // Another device writes in a draft the moment it was put there, before it was seen: the user hears that there are two.
        vec![
            Type,
            Saved,
            Around(Moment::Write, true, Text),
            TroubleAfter(Moment::Write, Moment::Bin, Wrong::Busy),
            Send,
            Run(55),
            Online,
            Around(Moment::Write, false, Alike),
            Attach,
            Send,
            Run(47),
            SetAccount,
            Send,
            Type,
            Attach,
            Close,
            Run(44),
            Open(4),
            Step::Turn,
        ],
        // A request is lost and its draft then deleted elsewhere; it is agreed to that the mail may arrive twice, and all of that comes
        // again: so does the question. Without a file nothing is done alike, which lets the look right before a sending pass.
        vec![
            Type,
            Run(250),
            Type,
            Saved,
            Trouble(Moment::Send, Wrong::NotDone),
            Around(Moment::Look, true, Alike),
            Around(Moment::Look, true, Deleted),
            Send,
            Run(250),
            Run(250),
            Trouble(Moment::Send, Wrong::NotDone),
            Around(Moment::Look, true, Alike),
            Around(Moment::Look, true, Deleted),
            SendAgain,
            Run(250),
            SendAgain,
        ],
        vec![
            Type,
            Open(85),
            Run(14),
            Close,
            AccountIsBack,
            Give,
            Run(21),
            Run(43),
            Offline,
            Close,
            There(Text, 111),
            Kill,
            AccountGoes,
            Run(11),
            Close,
            Trouble(Moment::Bin, Wrong::NotDone),
            AccountGoes,
            Send,
            Close,
            Open(169),
            Send,
            Close,
            AccountIsBack,
            AccountIsBack,
            Run(24),
            Type,
        ],
        vec![
            Type,
            Trouble(Moment::Send, Wrong::NotDone),
            Send,
            Quit,
            There(Sent, 0),
        ],
        vec![
            Type,
            Attach,
            Open(32),
            Run(45),
            Run(43),
            There(Sent, 119),
            Attach,
            KeepThis,
            Send,
            Open(15),
            Type,
            Slow(Moment::Files),
            Send,
            Quit,
            There(Sent, 72),
        ],
        vec![
            Type,
            Send,
            Run(12),
            Send,
            Type,
            AccountIsBack,
            There(Text, 160),
            AccountGoes,
            Give,
            Run(20),
            Slow(Moment::Files),
            Run(53),
            Offline,
            Type,
            Attach,
            Attach,
            Open(58),
            Close,
            Run(4),
            Type,
            Discard,
            AccountIsBack,
            Slow(Moment::Send),
            There(Sent, 246),
            Send,
        ],
        // Deleted from the outbox, and another button there before the list is told.
        vec![
            Type,
            Attach,
            Saved,
            Step::UndoTime(true),
            Send,
            Run(250),
            There(Alike, 0),
            Step::UndoTime(false),
            Run(52),
            There(Act::TextAndSent, 0),
            Step::DeleteUnsent,
            Step::SendWithoutFiles,
            Run(250),
        ],
        // Somebody is added between the two requests that read a message.
        vec![Type, Saved, Around(Moment::Look, true, Person), Send],
        vec![
            Type,
            Attach,
            Saved,
            Around(Moment::Files, false, Alike),
            Send,
        ],
        // It ends while the file is being copied.
        vec![Type, Saved, Attach, Send, Quit],
        // The mail is changed between taking out a file that is there twice and sending it.
        vec![
            Type,
            Saved,
            Trouble(Moment::Files, Wrong::Late),
            Around(Moment::TakeOut, true, Text),
            Attach,
            Send,
            Run(250),
        ],
        // Two windows, and two drafts: another device made one of its own of what was one.
        vec![
            Type,
            Saved,
            Type,
            Give,
            Send,
            Run(5),
            Kill,
            Offline,
            Send,
            There(Text, 0),
            DeleteUnsent,
            Online,
            Run(20),
            Open(200),
            There(Deleted, 0),
            Offline,
            SetAccount,
            Send,
            Run(30),
            Kill,
            Slow(Moment::Make),
            Online,
            Run(12),
            Trouble(Moment::Send, Wrong::Busy),
            Around(Moment::Send, true, Text),
            Type,
            Give,
            Run(250),
        ],
        // my-mail ends while it waits for the server: what was typed right before that is not heard.
        vec![
            Type,
            Saved,
            Run(40),
            Around(Moment::Send, false, TextAndSent),
            Discard,
            Run(34),
            Trouble(Moment::Send, Wrong::Lost),
            Around(Moment::Send, true, Sent),
            Send,
            Run(49),
            Trouble(Moment::Bin, Wrong::Late),
            Around(Moment::Bin, true, Text),
            Type,
            Send,
            Run(46),
            Attach,
            Type,
            Give,
            Send,
            Run(3),
            Quit,
            Send,
            There(Text, 0),
            SlowCopy,
            SetAccount,
            Send,
            Run(15),
            There(Alike, 0),
            Offline,
            SetAccount,
            Send,
            Run(30),
            Kill,
            Slow(Moment::Make),
            Online,
            Run(250),
            Trouble(Moment::Make, Wrong::Lost),
            Around(Moment::Make, true, Text),
            Send,
            Run(52),
            Mute,
            KeepThis,
        ],
        // Send in an empty window presses nothing.
        vec![
            Type,
            Saved,
            Kill,
            Trouble(Moment::Bin, Wrong::Conflict),
            Around(Moment::Bin, true, Sent),
            Type,
            Send,
            Run(57),
            SetAccount,
            Trouble(Moment::Send, Wrong::Refused),
            Send,
            Run(250),
            SendAgain,
            Run(38),
            Around(Moment::Send, false, Person),
            Type,
            Send,
            Run(250),
            Trouble(Moment::Upload, Wrong::Refused),
            Attach,
            Send,
            Run(50),
            SendWithoutFiles,
            Run(42),
            TakeBack,
            Run(40),
            Trouble(Moment::TakeOut, Wrong::Lost),
            Type,
            Give,
            Run(40),
            SetAccount,
            Send,
            Run(39),
            Around(Moment::Files, true, Alike),
            Send,
            Run(33),
            SlowTokens,
            Answer(false),
            Slow(Moment::Files),
            Attach,
            Attach,
            Attach,
            Send,
            Run(12),
            Quit,
            Run(30),
            SendWithoutFiles,
            Run(45),
        ],
        // What is typed while the message is put in the outbox is heard before the window goes, however long that takes.
        vec![
            Type,
            Saved,
            SlowOutbox,
            Send,
            Run(250),
            Type,
            Give,
            Run(250),
        ],
        // It was taken out of the outbox before its other version was opened beside it.
        vec![
            Type,
            Saved,
            Trouble(Moment::Files, Wrong::Late),
            Around(Moment::TakeOut, true, Deleted),
            Attach,
            Send,
            Run(250),
            Trouble(Moment::Upload, Wrong::Refused),
            Attach,
            Send,
            Run(41),
            Quit,
            Run(30),
            SendWithoutFiles,
            Run(14),
            Slow(Moment::Files),
            Attach,
            Send,
            Run(23),
            Quit,
            Run(30),
            SendWithoutFiles,
            Run(250),
            Trouble(Moment::Upload, Wrong::Refused),
            Attach,
            Attach,
            Send,
            Run(27),
            Quit,
            Run(30),
            SendWithoutFiles,
            Run(45),
            Open(74),
            Around(Moment::Files, false, Text),
            TroubleAfter(Moment::Files, Moment::Make, Wrong::Busy),
            Send,
            Run(250),
            Type,
            Attach,
            Close,
            Run(45),
            Open(4),
            There(Text, 0),
            SlowCopy,
            SetAccount,
            Send,
            Run(250),
            Trouble(Moment::Send, Wrong::Busy),
            Around(Moment::Send, true, TextAndSent),
            Attach,
            Run(5),
        ],
        // The user sent both versions, which begin with the same word, and each is looked for among what went.
        vec![
            Trouble(Moment::Send, Wrong::Conflict),
            Around(Moment::Send, true, Alike),
            Attach,
            Run(53),
            There(Deleted, 0),
            Trouble(Moment::Make, Wrong::Lost),
            Type,
            Send,
            Run(250),
            Online,
            Type,
            Attach,
            Close,
            Run(45),
            Open(4),
            Around(Moment::Files, false, Person),
            Attach,
            Run(250),
            Type,
            Attach,
            Close,
            Run(5),
            Open(4),
            Trouble(Moment::Send, Wrong::Busy),
            Around(Moment::Send, true, Text),
            Send,
            Run(16),
            Around(Moment::Bin, true, Sent),
            Send,
            Run(46),
            Slow(Moment::Files),
            Attach,
            Attach,
            Send,
            Run(33),
            Step::WithoutFilesFull(None, false),
            Run(50),
            Trouble(Moment::Files, Wrong::Busy),
            Type,
            Give,
            Run(13),
            SetAccount,
            Send,
            Run(250),
            RemoveFile(203),
            Around(Moment::Make, false, Alike),
            Attach,
            Send,
            Run(250),
            Answer(true),
        ],
        // my-mail ended when it had found that the copy in the other account stays, and had not said so.
        vec![
            Answer(false),
            Type,
            Saved,
            UndoTime(true),
            Send,
            Run(16),
            There(Deleted, 0),
            UndoTime(false),
            Run(7),
            Trouble(Moment::Bin, Wrong::Lost),
            Type,
            Give,
            Run(47),
            SetAccount,
            Run(19),
            SlowOutbox,
            Type,
            Send,
            Run(250),
            SetAccount,
            Give,
            Run(250),
            DeleteUnsent,
            Close,
            UndoTime(true),
            Send,
            Run(47),
            There(Person, 0),
            UndoTime(false),
            Run(11),
            Type,
            Attach,
            Close,
            Run(35),
            Open(4),
            Slow(Moment::Files),
            Attach,
            Attach,
            Send,
            Run(14),
            Step::WithoutFilesFull(Some(End::Quit), true),
            Run(58),
            Run(250),
            Quit,
            Run(60),
            There(Text, 0),
            SlowCopy,
            SetAccount,
            Send,
            Run(9),
            Around(Moment::Send, true, Text),
            Send,
            Run(36),
        ],
        // The copy made past the store could not be looked at when it was to be thrown away.
        vec![
            PastStore(Alike, false),
            Run(31),
            Trouble(Moment::Files, Wrong::Conflict),
            Type,
            Give,
            Run(14),
            SetAccount,
            Send,
            Run(8),
            Around(Moment::Files, true, File),
            Type,
            Send,
            Run(28),
            Online,
        ],
    ]
}
